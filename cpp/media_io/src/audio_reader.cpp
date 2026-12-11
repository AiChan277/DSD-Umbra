// DSD Umbra — planar f32 FFmpeg audio decoder with sample-accurate seeking (EMAD §7.4, M2-05).
// Uses libswresample strictly to normalize sample format to AV_SAMPLE_FMT_FLTP at native rate;
// all sample-rate conversion runs on the Rust side via `rubato` (256-tap Blackman-Harris sinc).
#include "umbra/media_io.hpp"

#include <algorithm>
#include <array>
#include <cstdint>
#include <cstring>
#include <deque>
#include <memory>
#include <string>
#include <vector>

#if defined(UMBRA_WITH_FFMPEG)
#if defined(_MSC_VER)
#pragma warning(push, 0)
#endif
extern "C" {
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/avutil.h>
#include <libavutil/channel_layout.h>
#include <libavutil/mathematics.h>
#include <libavutil/opt.h>
#include <libavutil/samplefmt.h>
#include <libswresample/swresample.h>
}
#if defined(_MSC_VER)
#pragma warning(pop)
#endif
#endif

namespace umbra::media {

#if defined(UMBRA_WITH_FFMPEG)

namespace {

std::string safe_cstr(const char* s) { return s ? std::string(s) : std::string{}; }

std::string ffmpeg_err(const char* op, int errnum) {
    std::array<char, AV_ERROR_MAX_STRING_SIZE> buf{};
    av_strerror(errnum, buf.data(), buf.size());
    return std::string(op) + ": " + buf.data();
}

struct FormatCloser {
    void operator()(AVFormatContext* f) const noexcept {
        if (f != nullptr) {
            avformat_close_input(&f);
        }
    }
};
struct CodecCloser {
    void operator()(AVCodecContext* c) const noexcept {
        if (c != nullptr) {
            avcodec_free_context(&c);
        }
    }
};
struct SwrCloser {
    void operator()(SwrContext* s) const noexcept {
        if (s != nullptr) {
            swr_free(&s);
        }
    }
};
struct PacketCloser {
    void operator()(AVPacket* p) const noexcept {
        if (p != nullptr) {
            av_packet_free(&p);
        }
    }
};
struct FrameCloser {
    void operator()(AVFrame* f) const noexcept {
        if (f != nullptr) {
            av_frame_free(&f);
        }
    }
};

using FormatPtr = std::unique_ptr<AVFormatContext, FormatCloser>;
using CodecPtr = std::unique_ptr<AVCodecContext, CodecCloser>;
using SwrPtr = std::unique_ptr<SwrContext, SwrCloser>;
using PacketPtr = std::unique_ptr<AVPacket, PacketCloser>;
using FramePtr = std::unique_ptr<AVFrame, FrameCloser>;

}  // namespace

struct AudioReader::Impl {
    AudioInfo info;
    FormatPtr fmt;
    CodecPtr codec;
    SwrPtr swr;
    PacketPtr pkt;
    FramePtr frame;
    int audio_idx = -1;
    AVRational stream_tb{1, 48000};
    std::int64_t base_pts = 0;
    bool have_base_pts = false;
    bool eof_sent = false;
    bool eof_reached = false;
    std::int64_t cursor_sample = 0;
    std::int64_t pending_start_sample = 0;
    std::vector<std::deque<float>> pending_ch;

    Result<bool> ensure_swr(const AVChannelLayout& in_layout, AVSampleFormat in_fmt, int rate) {
        AVChannelLayout out_layout{};
        const int ch = std::max(1, static_cast<int>(info.channels));
        if (in_layout.nb_channels == ch) {
            av_channel_layout_copy(&out_layout, &in_layout);
        } else {
            av_channel_layout_default(&out_layout, ch);
        }
        SwrContext* raw = nullptr;
        const int sr = swr_alloc_set_opts2(&raw, &out_layout, AV_SAMPLE_FMT_FLTP, rate,
                                           &out_layout, in_fmt, rate, 0, nullptr);
        av_channel_layout_uninit(&out_layout);
        if (sr < 0 || raw == nullptr) {
            return Result<bool>::fail(Status::DecodeError, ffmpeg_err("swr_alloc_set_opts2", sr));
        }
        const int ir = swr_init(raw);
        if (ir < 0) {
            swr_free(&raw);
            return Result<bool>::fail(Status::DecodeError, ffmpeg_err("swr_init", ir));
        }
        swr.reset(raw);
        return Result<bool>::ok(true);
    }

    void append_converted_frame(const AVFrame* f) {
        const std::size_t ch = info.channels;
        if (pending_ch.size() != ch) {
            pending_ch.assign(ch, {});
        }
        if (f == nullptr || f->nb_samples <= 0) {
            return;
        }
        const int nb = f->nb_samples;
        std::vector<std::vector<float>> tmp(ch, std::vector<float>(static_cast<std::size_t>(nb)));
        std::vector<std::uint8_t*> out_ptrs(ch);
        for (std::size_t c = 0; c < ch; ++c) {
            out_ptrs[c] = reinterpret_cast<std::uint8_t*>(tmp[c].data());
        }
        const int got = swr_convert(swr.get(), out_ptrs.data(), nb,
                                    const_cast<const std::uint8_t**>(f->extended_data), nb);
        if (got > 0) {
            const std::size_t n = static_cast<std::size_t>(got);
            for (std::size_t c = 0; c < ch; ++c) {
                pending_ch[c].insert(pending_ch[c].end(), tmp[c].begin(), tmp[c].begin() + n);
            }
        }
    }

    Result<bool> decode_one_packet_or_frame() {
        if (eof_reached) {
            return Result<bool>::ok(false);
        }
        while (true) {
            const int rx = avcodec_receive_frame(codec.get(), frame.get());
            if (rx == 0) {
                const AVSampleFormat fmt_in = static_cast<AVSampleFormat>(frame->format);
                if (!swr || frame->sample_rate != static_cast<int>(info.sample_rate)) {
                    auto sr = ensure_swr(frame->ch_layout, fmt_in,
                                         static_cast<int>(info.sample_rate));
                    if (!sr.is_ok()) {
                        av_frame_unref(frame.get());
                        return Result<bool>::fail(sr.status, sr.message);
                    }
                }
                if (frame->pts != AV_NOPTS_VALUE && !have_base_pts) {
                    base_pts = frame->pts;
                    have_base_pts = true;
                }
                if (pending_ch.empty() || pending_ch[0].empty()) {
                    if (frame->pts != AV_NOPTS_VALUE && have_base_pts) {
                        const AVRational out_tb{1, static_cast<int>(info.sample_rate)};
                        const std::int64_t s =
                            av_rescale_q(frame->pts - base_pts, stream_tb, out_tb);
                        pending_start_sample = std::max<std::int64_t>(0, s);
                    }
                }
                append_converted_frame(frame.get());
                av_frame_unref(frame.get());
                return Result<bool>::ok(true);
            }
            if (rx == AVERROR_EOF) {
                eof_reached = true;
                return Result<bool>::ok(false);
            }
            if (rx != AVERROR(EAGAIN)) {
                return Result<bool>::fail(Status::DecodeError,
                                          ffmpeg_err("avcodec_receive_frame", rx));
            }
            if (eof_sent) {
                eof_reached = true;
                return Result<bool>::ok(false);
            }
            bool fed = false;
            while (!fed) {
                av_packet_unref(pkt.get());
                const int rr = av_read_frame(fmt.get(), pkt.get());
                if (rr == AVERROR_EOF) {
                    avcodec_send_packet(codec.get(), nullptr);
                    eof_sent = true;
                    fed = true;
                } else if (rr < 0) {
                    return Result<bool>::fail(Status::IoError, ffmpeg_err("av_read_frame", rr));
                } else if (pkt->stream_index == audio_idx) {
                    const int sr = avcodec_send_packet(codec.get(), pkt.get());
                    if (sr < 0 && sr != AVERROR(EAGAIN)) {
                        return Result<bool>::fail(Status::DecodeError,
                                                  ffmpeg_err("avcodec_send_packet", sr));
                    }
                    fed = true;
                }
            }
        }
    }

    Result<bool> seek_to_sample(std::int64_t target_sample) {
        const std::int64_t pre_roll = static_cast<std::int64_t>(info.sample_rate) / 4;
        const std::int64_t seek_sample = std::max<std::int64_t>(0, target_sample - pre_roll);
        const AVRational rate_tb{1, static_cast<int>(info.sample_rate)};
        const std::int64_t seek_ts = base_pts + av_rescale_q(seek_sample, rate_tb, stream_tb);
        if (av_seek_frame(fmt.get(), audio_idx, seek_ts, AVSEEK_FLAG_BACKWARD) < 0) {
            (void)av_seek_frame(fmt.get(), audio_idx, base_pts, AVSEEK_FLAG_BACKWARD);
        }
        avcodec_flush_buffers(codec.get());
        if (swr) {
            (void)swr_init(swr.get());
        }
        eof_sent = false;
        eof_reached = false;
        for (auto& dq : pending_ch) {
            dq.clear();
        }
        pending_start_sample = 0;

        // Decode until pending buffer reaches `target_sample` or EOF.
        while (true) {
            const std::size_t avail = pending_ch.empty() ? 0 : pending_ch[0].size();
            const std::int64_t pending_end =
                pending_start_sample + static_cast<std::int64_t>(avail);
            if (pending_end > target_sample || eof_reached) {
                break;
            }
            if (avail > 0) {
                for (auto& dq : pending_ch) {
                    dq.clear();
                }
                pending_start_sample = pending_end;
            }
            auto step = decode_one_packet_or_frame();
            if (!step.is_ok()) {
                return Result<bool>::fail(step.status, step.message);
            }
            if (!step.value) {
                break;
            }
        }

        if (pending_start_sample < target_sample && !pending_ch.empty() &&
            !pending_ch[0].empty()) {
            const std::size_t drop = static_cast<std::size_t>(
                std::min<std::int64_t>(target_sample - pending_start_sample,
                                       static_cast<std::int64_t>(pending_ch[0].size())));
            for (auto& dq : pending_ch) {
                dq.erase(dq.begin(), dq.begin() + static_cast<std::ptrdiff_t>(drop));
            }
            pending_start_sample += static_cast<std::int64_t>(drop);
        }
        cursor_sample = target_sample;
        return Result<bool>::ok(true);
    }
};

AudioReader::AudioReader(std::unique_ptr<Impl> impl) : impl_(std::move(impl)) {}
AudioReader::~AudioReader() = default;
AudioReader::AudioReader(AudioReader&&) noexcept = default;
AudioReader& AudioReader::operator=(AudioReader&&) noexcept = default;

Result<std::unique_ptr<AudioReader>> AudioReader::open(std::string_view path) {
    std::string path_str(path);
    if (path_str.empty()) {
        return Result<std::unique_ptr<AudioReader>>::fail(Status::InvalidArgument,
                                                          "empty audio path");
    }

    AVFormatContext* raw_fmt = nullptr;
    const int open_rc = avformat_open_input(&raw_fmt, path_str.c_str(), nullptr, nullptr);
    if (open_rc < 0 || raw_fmt == nullptr) {
        return Result<std::unique_ptr<AudioReader>>::fail(Status::IoError,
                                                          ffmpeg_err("avformat_open_input", open_rc));
    }
    FormatPtr fmt(raw_fmt);

    const int find_rc = avformat_find_stream_info(fmt.get(), nullptr);
    if (find_rc < 0) {
        return Result<std::unique_ptr<AudioReader>>::fail(
            Status::IoError, ffmpeg_err("avformat_find_stream_info", find_rc));
    }

    const int a_idx = av_find_best_stream(fmt.get(), AVMEDIA_TYPE_AUDIO, -1, -1, nullptr, 0);
    if (a_idx < 0) {
        return Result<std::unique_ptr<AudioReader>>::fail(Status::IoError,
                                                          "no audio stream found");
    }

    const AVStream* st = fmt->streams[a_idx];
    const AVCodec* dec = avcodec_find_decoder(st->codecpar->codec_id);
    if (dec == nullptr) {
        return Result<std::unique_ptr<AudioReader>>::fail(Status::Unsupported,
                                                          "unsupported audio codec");
    }

    CodecPtr codec(avcodec_alloc_context3(dec));
    if (!codec) {
        return Result<std::unique_ptr<AudioReader>>::fail(Status::OutOfMemory,
                                                          "avcodec_alloc_context3");
    }
    const int p2c = avcodec_parameters_to_context(codec.get(), st->codecpar);
    if (p2c < 0) {
        return Result<std::unique_ptr<AudioReader>>::fail(Status::DecodeError,
                                                          ffmpeg_err("avcodec_parameters_to_context", p2c));
    }
    const int open_c = avcodec_open2(codec.get(), dec, nullptr);
    if (open_c < 0) {
        return Result<std::unique_ptr<AudioReader>>::fail(Status::DecodeError,
                                                          ffmpeg_err("avcodec_open2", open_c));
    }

    auto impl = std::make_unique<Impl>();
    impl->audio_idx = a_idx;
    impl->stream_tb = st->time_base.den > 0 ? st->time_base : AVRational{1, 48000};
    impl->info.sample_rate = static_cast<std::uint32_t>(std::max(1, codec->sample_rate));
    impl->info.channels =
        static_cast<std::uint16_t>(std::max(1, codec->ch_layout.nb_channels));
    impl->info.codec = safe_cstr(dec->name);
    impl->info.sample_format = safe_cstr(av_get_sample_fmt_name(codec->sample_fmt));
    if (st->duration != AV_NOPTS_VALUE && st->duration > 0) {
        const AVRational out_tb{1, static_cast<int>(impl->info.sample_rate)};
        impl->info.duration_samples = static_cast<std::uint64_t>(
            std::max<std::int64_t>(0, av_rescale_q(st->duration, impl->stream_tb, out_tb)));
    } else if (fmt->duration != AV_NOPTS_VALUE && fmt->duration > 0) {
        impl->info.duration_samples = static_cast<std::uint64_t>(av_rescale(
            fmt->duration, static_cast<std::int64_t>(impl->info.sample_rate), AV_TIME_BASE));
    }
    if (st->start_time != AV_NOPTS_VALUE) {
        impl->base_pts = st->start_time;
        impl->have_base_pts = true;
    }

    auto swr_r = impl->ensure_swr(codec->ch_layout, codec->sample_fmt,
                                  static_cast<int>(impl->info.sample_rate));
    if (!swr_r.is_ok()) {
        return Result<std::unique_ptr<AudioReader>>::fail(swr_r.status, swr_r.message);
    }

    impl->fmt = std::move(fmt);
    impl->codec = std::move(codec);
    impl->pkt.reset(av_packet_alloc());
    impl->frame.reset(av_frame_alloc());
    impl->pending_ch.assign(impl->info.channels, {});

    return Result<std::unique_ptr<AudioReader>>::ok(
        std::unique_ptr<AudioReader>(new AudioReader(std::move(impl))));
}

Result<DecodedAudioBlock> AudioReader::read_frames(std::int64_t start_sample,
                                                   std::uint32_t num_frames) {
    if (!impl_) {
        return Result<DecodedAudioBlock>::fail(Status::Internal, "null AudioReader");
    }
    if (start_sample < 0) {
        return Result<DecodedAudioBlock>::fail(Status::InvalidArgument,
                                               "negative audio start_sample");
    }

    if (impl_->pending_start_sample > start_sample ||
        (start_sample - impl_->pending_start_sample) >
            static_cast<std::int64_t>(impl_->info.sample_rate) * 2) {
        auto sk = impl_->seek_to_sample(start_sample);
        if (!sk.is_ok()) {
            return Result<DecodedAudioBlock>::fail(sk.status, sk.message);
        }
    }

    // Consume any skipped samples forward if target lies ahead of `pending_start_sample`.
    while (impl_->pending_start_sample < start_sample) {
        const std::size_t avail = impl_->pending_ch.empty() ? 0 : impl_->pending_ch[0].size();
        if (avail > 0) {
            const std::size_t drop = static_cast<std::size_t>(std::min<std::int64_t>(
                start_sample - impl_->pending_start_sample, static_cast<std::int64_t>(avail)));
            for (auto& dq : impl_->pending_ch) {
                dq.erase(dq.begin(), dq.begin() + static_cast<std::ptrdiff_t>(drop));
            }
            impl_->pending_start_sample += static_cast<std::int64_t>(drop);
        } else {
            auto step = impl_->decode_one_packet_or_frame();
            if (!step.is_ok()) {
                return Result<DecodedAudioBlock>::fail(step.status, step.message);
            }
            if (!step.value) {
                break;
            }
        }
    }

    while ((impl_->pending_ch.empty() ? 0 : impl_->pending_ch[0].size()) < num_frames &&
           !impl_->eof_reached) {
        auto step = impl_->decode_one_packet_or_frame();
        if (!step.is_ok()) {
            return Result<DecodedAudioBlock>::fail(step.status, step.message);
        }
        if (!step.value) {
            break;
        }
    }

    const std::size_t avail = impl_->pending_ch.empty() ? 0 : impl_->pending_ch[0].size();
    const std::size_t take = std::min<std::size_t>(avail, num_frames);
    const std::size_t ch = impl_->info.channels;

    DecodedAudioBlock out;
    out.sample_rate = impl_->info.sample_rate;
    out.channels = impl_->info.channels;
    out.start_sample = start_sample;
    out.frames = static_cast<std::uint32_t>(take);
    out.planar_data.resize(ch * take);

    for (std::size_t c = 0; c < ch; ++c) {
        auto& dq = impl_->pending_ch[c];
        std::copy_n(dq.begin(), take, out.planar_data.begin() + static_cast<std::ptrdiff_t>(c * take));
        dq.erase(dq.begin(), dq.begin() + static_cast<std::ptrdiff_t>(take));
    }
    impl_->pending_start_sample += static_cast<std::int64_t>(take);
    impl_->cursor_sample = impl_->pending_start_sample;
    return Result<DecodedAudioBlock>::ok(std::move(out));
}

const AudioInfo& AudioReader::info() const { return impl_->info; }

#else

struct AudioReader::Impl {
    AudioInfo info;
};

AudioReader::AudioReader(std::unique_ptr<Impl> impl) : impl_(std::move(impl)) {}
AudioReader::~AudioReader() = default;
AudioReader::AudioReader(AudioReader&&) noexcept = default;
AudioReader& AudioReader::operator=(AudioReader&&) noexcept = default;

Result<std::unique_ptr<AudioReader>> AudioReader::open(std::string_view) {
    return Result<std::unique_ptr<AudioReader>>::fail(
        Status::Unsupported, "audio decode requires UMBRA_WITH_FFMPEG=ON");
}

Result<DecodedAudioBlock> AudioReader::read_frames(std::int64_t, std::uint32_t) {
    return Result<DecodedAudioBlock>::fail(
        Status::Unsupported, "audio decode requires UMBRA_WITH_FFMPEG=ON");
}

const AudioInfo& AudioReader::info() const {
    static const AudioInfo kEmpty{};
    return impl_ ? impl_->info : kEmpty;
}

#endif

}  // namespace umbra::media
