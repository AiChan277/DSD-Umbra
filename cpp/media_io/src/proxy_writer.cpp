// DSD Umbra — FFmpeg-backed proxy transcoder (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §8, M2-06).
#include "umbra/media_io.hpp"

#include <algorithm>
#include <array>
#include <filesystem>
#include <memory>
#include <string>
#include <utility>

#if defined(UMBRA_WITH_FFMPEG)
#if defined(_MSC_VER)
#pragma warning(push, 0)
#endif
extern "C" {
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/channel_layout.h>
#include <libavutil/dict.h>
#include <libavutil/mathematics.h>
#include <libavutil/opt.h>
#include <libavutil/pixdesc.h>
#include <libswresample/swresample.h>
#include <libswscale/swscale.h>
}
#if defined(_MSC_VER)
#pragma warning(pop)
#endif
#endif

namespace umbra::media {

#if defined(UMBRA_WITH_FFMPEG)

namespace {

std::string ffmpeg_err(const char* op, int errnum) {
    char buf[AV_ERROR_MAX_STRING_SIZE] = {};
    av_strerror(errnum, buf, sizeof(buf));
    return std::string(op) + ": " + buf;
}

const char* safe_cstr(const char* s) { return (s != nullptr) ? s : ""; }

struct FmtInputDeleter {
    void operator()(AVFormatContext* f) const noexcept {
        if (f != nullptr) {
            avformat_close_input(&f);
        }
    }
};

struct FmtOutputDeleter {
    void operator()(AVFormatContext* f) const noexcept {
        if (f != nullptr) {
            if (f->pb != nullptr && (f->oformat == nullptr || (f->oformat->flags & AVFMT_NOFILE) == 0)) {
                avio_closep(&f->pb);
            }
            avformat_free_context(f);
        }
    }
};

struct CodecDeleter {
    void operator()(AVCodecContext* c) const noexcept {
        if (c != nullptr) {
            avcodec_free_context(&c);
        }
    }
};

struct PktDeleter {
    void operator()(AVPacket* p) const noexcept {
        if (p != nullptr) {
            av_packet_free(&p);
        }
    }
};

struct FrameDeleter {
    void operator()(AVFrame* f) const noexcept {
        if (f != nullptr) {
            av_frame_free(&f);
        }
    }
};

struct SwsDeleter {
    void operator()(SwsContext* s) const noexcept {
        if (s != nullptr) {
            sws_freeContext(s);
        }
    }
};

struct SwrDeleter {
    void operator()(SwrContext* s) const noexcept {
        if (s != nullptr) {
            swr_free(&s);
        }
    }
};

using InFmtPtr = std::unique_ptr<AVFormatContext, FmtInputDeleter>;
using OutFmtPtr = std::unique_ptr<AVFormatContext, FmtOutputDeleter>;
using CodecPtr = std::unique_ptr<AVCodecContext, CodecDeleter>;
using PktPtr = std::unique_ptr<AVPacket, PktDeleter>;
using FramePtr = std::unique_ptr<AVFrame, FrameDeleter>;
using SwsPtr = std::unique_ptr<SwsContext, SwsDeleter>;
using SwrPtr = std::unique_ptr<SwrContext, SwrDeleter>;

int sws_cs_for_av_spc(AVColorSpace spc) {
    switch (spc) {
    case AVCOL_SPC_BT2020_NCL:
    case AVCOL_SPC_BT2020_CL:
        return SWS_CS_BT2020;
    case AVCOL_SPC_BT470BG:
    case AVCOL_SPC_SMPTE170M:
        return SWS_CS_ITU601;
    default:
        return SWS_CS_ITU709;
    }
}

std::uint32_t even_dim(std::uint32_t v) {
    const std::uint32_t clamped = std::max<std::uint32_t>(2, v);
    return std::max<std::uint32_t>(2, clamped & ~1u);
}

Status drain_video_encoder(AVCodecContext* enc,
                           AVStream* stream,
                           AVFormatContext* out_fmt,
                           AVPacket* enc_pkt,
                           std::string& out_msg) {
    while (true) {
        const int rx = avcodec_receive_packet(enc, enc_pkt);
        if (rx == AVERROR(EAGAIN) || rx == AVERROR_EOF) {
            return Status::Ok;
        }
        if (rx < 0) {
            out_msg = ffmpeg_err("avcodec_receive_packet(video)", rx);
            return Status::EncodeError;
        }
        av_packet_rescale_ts(enc_pkt, enc->time_base, stream->time_base);
        enc_pkt->stream_index = stream->index;
        const int wr = av_interleaved_write_frame(out_fmt, enc_pkt);
        av_packet_unref(enc_pkt);
        if (wr < 0) {
            out_msg = ffmpeg_err("av_interleaved_write_frame(video)", wr);
            return Status::IoError;
        }
    }
}

Status drain_audio_encoder(AVCodecContext* enc,
                           AVStream* stream,
                           AVFormatContext* out_fmt,
                           AVPacket* enc_pkt,
                           std::string& out_msg) {
    while (true) {
        const int rx = avcodec_receive_packet(enc, enc_pkt);
        if (rx == AVERROR(EAGAIN) || rx == AVERROR_EOF) {
            return Status::Ok;
        }
        if (rx < 0) {
            out_msg = ffmpeg_err("avcodec_receive_packet(audio)", rx);
            return Status::EncodeError;
        }
        av_packet_rescale_ts(enc_pkt, enc->time_base, stream->time_base);
        enc_pkt->stream_index = stream->index;
        const int wr = av_interleaved_write_frame(out_fmt, enc_pkt);
        av_packet_unref(enc_pkt);
        if (wr < 0) {
            out_msg = ffmpeg_err("av_interleaved_write_frame(audio)", wr);
            return Status::IoError;
        }
    }
}

}  // namespace

Result<ProxyTranscodeResult> transcode_proxy(const ProxyTranscodeOptions& options) {
    if (options.source_path.empty() || options.output_path.empty()) {
        return Result<ProxyTranscodeResult>::fail(
            Status::InvalidArgument, "proxy transcode requires non-empty source and output paths");
    }

    AVFormatContext* raw_in = nullptr;
    if (const int err = avformat_open_input(&raw_in, options.source_path.c_str(), nullptr, nullptr);
        err < 0) {
        return Result<ProxyTranscodeResult>::fail(Status::IoError,
                                                  ffmpeg_err("avformat_open_input", err));
    }
    InFmtPtr in_fmt(raw_in);

    if (const int err = avformat_find_stream_info(in_fmt.get(), nullptr); err < 0) {
        return Result<ProxyTranscodeResult>::fail(Status::DecodeError,
                                                  ffmpeg_err("avformat_find_stream_info", err));
    }

    const AVCodec* v_dec = nullptr;
    const int v_idx = av_find_best_stream(in_fmt.get(), AVMEDIA_TYPE_VIDEO, -1, -1, &v_dec, 0);
    if (v_idx < 0 || v_dec == nullptr) {
        return Result<ProxyTranscodeResult>::fail(Status::DecodeError,
                                                  "no decodable video stream for proxy transcode");
    }
    AVStream* in_vs = in_fmt->streams[v_idx];

    CodecPtr v_dec_ctx(avcodec_alloc_context3(v_dec));
    if (!v_dec_ctx) {
        return Result<ProxyTranscodeResult>::fail(Status::OutOfMemory,
                                                  "avcodec_alloc_context3(vdec) failed");
    }
    if (const int err = avcodec_parameters_to_context(v_dec_ctx.get(), in_vs->codecpar); err < 0) {
        return Result<ProxyTranscodeResult>::fail(
            Status::DecodeError, ffmpeg_err("avcodec_parameters_to_context(vdec)", err));
    }
    if (const int err = avcodec_open2(v_dec_ctx.get(), v_dec, nullptr); err < 0) {
        return Result<ProxyTranscodeResult>::fail(Status::DecodeError,
                                                  ffmpeg_err("avcodec_open2(vdec)", err));
    }

    const std::uint32_t src_w = static_cast<std::uint32_t>(std::max(2, v_dec_ctx->width));
    const std::uint32_t src_h = static_cast<std::uint32_t>(std::max(2, v_dec_ctx->height));
    std::uint32_t dst_w = options.target_width;
    std::uint32_t dst_h = options.target_height;
    if (dst_w == 0 || dst_h == 0) {
        const std::uint32_t div = (options.codec == ProxyCodec::H264Hw) ? 4u : 2u;
        dst_w = even_dim(src_w / div);
        dst_h = even_dim(src_h / div);
    } else {
        dst_w = even_dim(dst_w);
        dst_h = even_dim(dst_h);
    }

    // Optional audio decode setup.
    const AVCodec* a_dec = nullptr;
    const int a_idx = av_find_best_stream(in_fmt.get(), AVMEDIA_TYPE_AUDIO, -1, -1, &a_dec, 0);
    CodecPtr a_dec_ctx;
    if (a_idx >= 0 && a_dec != nullptr) {
        a_dec_ctx.reset(avcodec_alloc_context3(a_dec));
        if (a_dec_ctx &&
            avcodec_parameters_to_context(a_dec_ctx.get(), in_fmt->streams[a_idx]->codecpar) >= 0 &&
            avcodec_open2(a_dec_ctx.get(), a_dec, nullptr) >= 0) {
        } else {
            a_dec_ctx.reset();
        }
    }

    const std::filesystem::path final_path(options.output_path);
    std::error_code fs_ec;
    if (!final_path.parent_path().empty()) {
        std::filesystem::create_directories(final_path.parent_path(), fs_ec);
        if (fs_ec) {
            return Result<ProxyTranscodeResult>::fail(
                Status::IoError, "create proxy cache dir failed: " + fs_ec.message());
        }
    }
    const std::filesystem::path tmp_path =
        final_path.parent_path() / (final_path.stem().string() + ".tmp.mov");
    const std::string tmp_path_str = tmp_path.string();

    auto cleanup_tmp = [&]() {
        std::error_code rm_ec;
        std::filesystem::remove(tmp_path, rm_ec);
    };

    AVFormatContext* raw_out = nullptr;
    if (const int err = avformat_alloc_output_context2(&raw_out, nullptr, "mov", tmp_path_str.c_str());
        err < 0 || raw_out == nullptr) {
        cleanup_tmp();
        return Result<ProxyTranscodeResult>::fail(Status::IoError,
                                                  ffmpeg_err("avformat_alloc_output_context2", err));
    }
    OutFmtPtr out_fmt(raw_out);

    // Select encoder matching `options.codec`.
    const AVCodec* v_enc = nullptr;
    CodecPtr v_enc_ctx;
    AVPixelFormat dst_pix_fmt = AV_PIX_FMT_YUV422P10LE;
    bool used_hardware = false;
    std::string notice;
    std::string profile_label = "apco";

    AVRational fps = av_guess_frame_rate(in_fmt.get(), in_vs, nullptr);
    if (fps.num <= 0 || fps.den <= 0) {
        fps = AVRational{24, 1};
    }

    const AVColorPrimaries pri =
        (v_dec_ctx->color_primaries != AVCOL_PRI_UNSPECIFIED) ? v_dec_ctx->color_primaries
                                                              : AVCOL_PRI_BT709;
    const AVColorTransferCharacteristic trc =
        (v_dec_ctx->color_trc != AVCOL_TRC_UNSPECIFIED) ? v_dec_ctx->color_trc : AVCOL_TRC_BT709;
    const AVColorSpace spc =
        (v_dec_ctx->colorspace != AVCOL_SPC_UNSPECIFIED) ? v_dec_ctx->colorspace : AVCOL_SPC_BT709;
    const AVColorRange rng =
        (v_dec_ctx->color_range != AVCOL_RANGE_UNSPECIFIED) ? v_dec_ctx->color_range
                                                            : AVCOL_RANGE_MPEG;

    bool opened_during_probe = false;
    if (options.codec == ProxyCodec::ProResProxy) {
        v_enc = avcodec_find_encoder_by_name("prores_ks");
        if (v_enc == nullptr) {
            cleanup_tmp();
            return Result<ProxyTranscodeResult>::fail(
                Status::Unsupported, "prores_ks encoder not built into FFmpeg");
        }
        v_enc_ctx.reset(avcodec_alloc_context3(v_enc));
        dst_pix_fmt = AV_PIX_FMT_YUV422P10LE;
        profile_label = "apco";
    } else {
        dst_pix_fmt = AV_PIX_FMT_YUV420P;
        profile_label = "high";
        constexpr std::array<const char*, 4> kHwH264 = {
            "h264_nvenc", "h264_qsv", "h264_amf", "h264_mf"};
        for (const char* name : kHwH264) {
            const AVCodec* cand = avcodec_find_encoder_by_name(name);
            if (cand == nullptr) {
                continue;
            }
            CodecPtr probe_ctx(avcodec_alloc_context3(cand));
            if (!probe_ctx) {
                continue;
            }
            probe_ctx->width = static_cast<int>(dst_w);
            probe_ctx->height = static_cast<int>(dst_h);
            probe_ctx->pix_fmt = dst_pix_fmt;
            probe_ctx->time_base = av_inv_q(fps);
            probe_ctx->framerate = fps;
            probe_ctx->color_primaries = pri;
            probe_ctx->color_trc = trc;
            probe_ctx->colorspace = spc;
            probe_ctx->color_range = rng;
            if ((out_fmt->oformat->flags & AVFMT_GLOBALHEADER) != 0) {
                probe_ctx->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
            }
            if (avcodec_open2(probe_ctx.get(), cand, nullptr) == 0) {
                v_enc = cand;
                v_enc_ctx = std::move(probe_ctx);
                used_hardware = true;
                opened_during_probe = true;
                break;
            }
        }
        if (!v_enc_ctx) {
            if (!options.allow_sw_fallback) {
                cleanup_tmp();
                return Result<ProxyTranscodeResult>::fail(
                    Status::Unsupported, "H.264 hardware encoder unavailable for proxy");
            }
            v_enc = avcodec_find_encoder_by_name("libopenh264");
            if (v_enc == nullptr) {
                cleanup_tmp();
                return Result<ProxyTranscodeResult>::fail(
                    Status::Unsupported,
                    "no H.264 hardware or libopenh264 encoder available for proxy");
            }
            v_enc_ctx.reset(avcodec_alloc_context3(v_enc));
            notice = "hardware H.264 unavailable; using libopenh264 software twin";
        }
    }

    if (!v_enc_ctx) {
        cleanup_tmp();
        return Result<ProxyTranscodeResult>::fail(Status::OutOfMemory,
                                                  "avcodec_alloc_context3(venc) failed");
    }

    // Configure and open the selected video encoder when not opened by H.264 hardware probing.
    if (!opened_during_probe) {
        v_enc_ctx->width = static_cast<int>(dst_w);
        v_enc_ctx->height = static_cast<int>(dst_h);
        v_enc_ctx->pix_fmt = dst_pix_fmt;
        v_enc_ctx->time_base = av_inv_q(fps);
        v_enc_ctx->framerate = fps;
        v_enc_ctx->color_primaries = pri;
        v_enc_ctx->color_trc = trc;
        v_enc_ctx->colorspace = spc;
        v_enc_ctx->color_range = rng;
        if (options.codec == ProxyCodec::ProResProxy) {
            v_enc_ctx->profile = 0;  // ProRes 422 Proxy (apco)
            (void)av_opt_set(v_enc_ctx->priv_data, "profile", "proxy", 0);
            (void)av_opt_set(v_enc_ctx->priv_data, "vendor", "apl0", 0);
        }
        if ((out_fmt->oformat->flags & AVFMT_GLOBALHEADER) != 0) {
            v_enc_ctx->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
        }
        if (const int err = avcodec_open2(v_enc_ctx.get(), v_enc, nullptr); err < 0) {
            cleanup_tmp();
            return Result<ProxyTranscodeResult>::fail(Status::EncodeError,
                                                      ffmpeg_err("avcodec_open2(venc)", err));
        }
    }

    AVStream* out_vs = avformat_new_stream(out_fmt.get(), nullptr);
    if (out_vs == nullptr) {
        cleanup_tmp();
        return Result<ProxyTranscodeResult>::fail(Status::OutOfMemory,
                                                  "avformat_new_stream(video) failed");
    }
    if (const int err = avcodec_parameters_from_context(out_vs->codecpar, v_enc_ctx.get());
        err < 0) {
        cleanup_tmp();
        return Result<ProxyTranscodeResult>::fail(
            Status::EncodeError, ffmpeg_err("avcodec_parameters_from_context(video)", err));
    }
    out_vs->codecpar->color_primaries = pri;
    out_vs->codecpar->color_trc = trc;
    out_vs->codecpar->color_space = spc;
    out_vs->codecpar->color_range = rng;
    out_vs->avg_frame_rate = fps;
    out_vs->time_base = v_enc_ctx->time_base;

    if (const AVDictionaryEntry* tc = av_dict_get(in_vs->metadata, "timecode", nullptr, 0)) {
        av_dict_set(&out_vs->metadata, "timecode", tc->value, 0);
        av_dict_set(&out_fmt->metadata, "timecode", tc->value, 0);
    } else if (const AVDictionaryEntry* tc2 = av_dict_get(in_fmt->metadata, "timecode", nullptr, 0)) {
        av_dict_set(&out_vs->metadata, "timecode", tc2->value, 0);
        av_dict_set(&out_fmt->metadata, "timecode", tc2->value, 0);
    }

    // Optional audio stream encoded as uncompressed PCM 24-bit in MOV.
    CodecPtr a_enc_ctx;
    AVStream* out_as = nullptr;
    SwrPtr swr;
    if (a_dec_ctx) {
        const AVCodec* a_enc = avcodec_find_encoder(AV_CODEC_ID_PCM_S24LE);
        if (a_enc != nullptr) {
            a_enc_ctx.reset(avcodec_alloc_context3(a_enc));
            if (a_enc_ctx) {
                a_enc_ctx->sample_rate = std::max(8000, a_dec_ctx->sample_rate);
                a_enc_ctx->sample_fmt = AV_SAMPLE_FMT_S32;
                AVChannelLayout layout{};
                if (a_dec_ctx->ch_layout.nb_channels > 0) {
                    av_channel_layout_copy(&layout, &a_dec_ctx->ch_layout);
                } else {
                    av_channel_layout_default(&layout, 2);
                }
                av_channel_layout_copy(&a_enc_ctx->ch_layout, &layout);
                a_enc_ctx->time_base = AVRational{1, a_enc_ctx->sample_rate};
                if (avcodec_open2(a_enc_ctx.get(), a_enc, nullptr) == 0) {
                    SwrContext* raw_swr = nullptr;
                    if (swr_alloc_set_opts2(&raw_swr, &a_enc_ctx->ch_layout, AV_SAMPLE_FMT_S32,
                                            a_enc_ctx->sample_rate, &layout, a_dec_ctx->sample_fmt,
                                            a_enc_ctx->sample_rate, 0, nullptr) >= 0 &&
                        raw_swr != nullptr && swr_init(raw_swr) >= 0) {
                        swr.reset(raw_swr);
                        out_as = avformat_new_stream(out_fmt.get(), nullptr);
                        if (out_as != nullptr) {
                            avcodec_parameters_from_context(out_as->codecpar, a_enc_ctx.get());
                            out_as->time_base = a_enc_ctx->time_base;
                        }
                    } else if (raw_swr != nullptr) {
                        swr_free(&raw_swr);
                    }
                }
                av_channel_layout_uninit(&layout);
            }
        }
    }

    if ((out_fmt->oformat->flags & AVFMT_NOFILE) == 0) {
        if (const int err = avio_open(&out_fmt->pb, tmp_path_str.c_str(), AVIO_FLAG_WRITE);
            err < 0) {
            cleanup_tmp();
            return Result<ProxyTranscodeResult>::fail(Status::IoError,
                                                      ffmpeg_err("avio_open", err));
        }
    }

    AVDictionary* mux_opts = nullptr;
    av_dict_set(&mux_opts, "movflags", "+write_colr", 0);
    const int hdr_err = avformat_write_header(out_fmt.get(), &mux_opts);
    av_dict_free(&mux_opts);
    if (hdr_err < 0) {
        cleanup_tmp();
        return Result<ProxyTranscodeResult>::fail(Status::IoError,
                                                  ffmpeg_err("avformat_write_header", hdr_err));
    }

    PktPtr pkt(av_packet_alloc());
    PktPtr enc_pkt(av_packet_alloc());
    FramePtr src_frame(av_frame_alloc());
    FramePtr dst_frame(av_frame_alloc());
    FramePtr a_frame(av_frame_alloc());
    FramePtr a_out_frame(av_frame_alloc());
    if (!pkt || !enc_pkt || !src_frame || !dst_frame || !a_frame || !a_out_frame) {
        cleanup_tmp();
        return Result<ProxyTranscodeResult>::fail(Status::OutOfMemory,
                                                  "failed to allocate FFmpeg proxy buffers");
    }

    dst_frame->format = dst_pix_fmt;
    dst_frame->width = static_cast<int>(dst_w);
    dst_frame->height = static_cast<int>(dst_h);
    dst_frame->color_primaries = pri;
    dst_frame->color_trc = trc;
    dst_frame->colorspace = spc;
    dst_frame->color_range = rng;
    if (const int err = av_frame_get_buffer(dst_frame.get(), 0); err < 0) {
        cleanup_tmp();
        return Result<ProxyTranscodeResult>::fail(Status::OutOfMemory,
                                                  ffmpeg_err("av_frame_get_buffer", err));
    }

    SwsPtr sws;
    std::int64_t next_v_pts = 0;
    std::int64_t next_a_pts = 0;

    auto process_decoded_video = [&](std::string& err_msg) -> Status {
        while (true) {
            const int rx = avcodec_receive_frame(v_dec_ctx.get(), src_frame.get());
            if (rx == AVERROR(EAGAIN) || rx == AVERROR_EOF) {
                return Status::Ok;
            }
            if (rx < 0) {
                err_msg = ffmpeg_err("avcodec_receive_frame(video)", rx);
                return Status::DecodeError;
            }
            if ((src_frame->flags & AV_FRAME_FLAG_DISCARD) != 0) {
                av_frame_unref(src_frame.get());
                continue;
            }

            const AVPixelFormat src_fmt = static_cast<AVPixelFormat>(src_frame->format);
            SwsContext* cached_sws = sws_getCachedContext(
                sws.get(), src_frame->width, src_frame->height, src_fmt,
                static_cast<int>(dst_w), static_cast<int>(dst_h), dst_pix_fmt, SWS_AREA,
                nullptr, nullptr, nullptr);
            if (cached_sws == nullptr) {
                av_frame_unref(src_frame.get());
                err_msg = "sws_getCachedContext failed";
                return Status::DecodeError;
            }
            if (sws.get() != cached_sws) {
                sws.release();
                sws.reset(cached_sws);
                const int src_full = (src_frame->color_range == AVCOL_RANGE_JPEG) ? 1 : 0;
                const int dst_full = (rng == AVCOL_RANGE_JPEG) ? 1 : 0;
                (void)sws_setColorspaceDetails(
                    sws.get(), sws_getCoefficients(sws_cs_for_av_spc(src_frame->colorspace)),
                    src_full, sws_getCoefficients(sws_cs_for_av_spc(spc)), dst_full, 0,
                    1 << 16, 1 << 16);
            }

            if (const int mk = av_frame_make_writable(dst_frame.get()); mk < 0) {
                av_frame_unref(src_frame.get());
                err_msg = ffmpeg_err("av_frame_make_writable", mk);
                return Status::OutOfMemory;
            }
            sws_scale(sws.get(), src_frame->data, src_frame->linesize, 0, src_frame->height,
                      dst_frame->data, dst_frame->linesize);
            av_frame_unref(src_frame.get());

            dst_frame->pts = next_v_pts++;
            if (const int sx = avcodec_send_frame(v_enc_ctx.get(), dst_frame.get()); sx < 0) {
                err_msg = ffmpeg_err("avcodec_send_frame(video)", sx);
                return Status::EncodeError;
            }
            const Status dr = drain_video_encoder(v_enc_ctx.get(), out_vs, out_fmt.get(),
                                                  enc_pkt.get(), err_msg);
            if (dr != Status::Ok) {
                return dr;
            }
        }
    };

    auto process_decoded_audio = [&](std::string& err_msg) -> Status {
        if (!a_dec_ctx || !a_enc_ctx || out_as == nullptr || !swr) {
            return Status::Ok;
        }
        while (true) {
            const int rx = avcodec_receive_frame(a_dec_ctx.get(), a_frame.get());
            if (rx == AVERROR(EAGAIN) || rx == AVERROR_EOF) {
                return Status::Ok;
            }
            if (rx < 0) {
                err_msg = ffmpeg_err("avcodec_receive_frame(audio)", rx);
                return Status::DecodeError;
            }
            const int nb = a_frame->nb_samples;
            if (nb > 0) {
                av_frame_unref(a_out_frame.get());
                a_out_frame->format = AV_SAMPLE_FMT_S32;
                a_out_frame->sample_rate = a_enc_ctx->sample_rate;
                a_out_frame->nb_samples = nb;
                av_channel_layout_copy(&a_out_frame->ch_layout, &a_enc_ctx->ch_layout);
                if (const int ab = av_frame_get_buffer(a_out_frame.get(), 0); ab < 0) {
                    av_frame_unref(a_frame.get());
                    err_msg = ffmpeg_err("av_frame_get_buffer(audio)", ab);
                    return Status::OutOfMemory;
                }
                const int got = swr_convert(
                    swr.get(), a_out_frame->data, nb,
                    const_cast<const std::uint8_t**>(a_frame->extended_data), nb);
                if (got > 0) {
                    a_out_frame->nb_samples = got;
                    a_out_frame->pts = next_a_pts;
                    next_a_pts += got;
                    if (const int sx = avcodec_send_frame(a_enc_ctx.get(), a_out_frame.get());
                        sx < 0) {
                        av_frame_unref(a_frame.get());
                        err_msg = ffmpeg_err("avcodec_send_frame(audio)", sx);
                        return Status::EncodeError;
                    }
                    const Status dr = drain_audio_encoder(a_enc_ctx.get(), out_as, out_fmt.get(),
                                                          enc_pkt.get(), err_msg);
                    if (dr != Status::Ok) {
                        av_frame_unref(a_frame.get());
                        return dr;
                    }
                }
                av_frame_unref(a_out_frame.get());
            }
            av_frame_unref(a_frame.get());
        }
    };

    std::string err_msg;
    while (true) {
        av_packet_unref(pkt.get());
        const int rr = av_read_frame(in_fmt.get(), pkt.get());
        if (rr == AVERROR_EOF) {
            break;
        }
        if (rr < 0) {
            cleanup_tmp();
            return Result<ProxyTranscodeResult>::fail(Status::IoError,
                                                      ffmpeg_err("av_read_frame", rr));
        }

        if (pkt->stream_index == v_idx) {
            if (const int sx = avcodec_send_packet(v_dec_ctx.get(), pkt.get()); sx < 0) {
                cleanup_tmp();
                return Result<ProxyTranscodeResult>::fail(Status::DecodeError,
                                                          ffmpeg_err("avcodec_send_packet(v)", sx));
            }
            const Status st = process_decoded_video(err_msg);
            if (st != Status::Ok) {
                cleanup_tmp();
                return Result<ProxyTranscodeResult>::fail(st, err_msg);
            }
        } else if (pkt->stream_index == a_idx && a_dec_ctx) {
            if (const int sx = avcodec_send_packet(a_dec_ctx.get(), pkt.get()); sx < 0) {
                cleanup_tmp();
                return Result<ProxyTranscodeResult>::fail(Status::DecodeError,
                                                          ffmpeg_err("avcodec_send_packet(a)", sx));
            }
            const Status st = process_decoded_audio(err_msg);
            if (st != Status::Ok) {
                cleanup_tmp();
                return Result<ProxyTranscodeResult>::fail(st, err_msg);
            }
        }
    }

    // Flush decoders and encoders cleanly.
    avcodec_send_packet(v_dec_ctx.get(), nullptr);
    if (const Status st = process_decoded_video(err_msg); st != Status::Ok) {
        cleanup_tmp();
        return Result<ProxyTranscodeResult>::fail(st, err_msg);
    }
    avcodec_send_frame(v_enc_ctx.get(), nullptr);
    if (const Status st = drain_video_encoder(v_enc_ctx.get(), out_vs, out_fmt.get(),
                                              enc_pkt.get(), err_msg);
        st != Status::Ok) {
        cleanup_tmp();
        return Result<ProxyTranscodeResult>::fail(st, err_msg);
    }

    if (a_dec_ctx && a_enc_ctx && out_as != nullptr) {
        avcodec_send_packet(a_dec_ctx.get(), nullptr);
        if (const Status st = process_decoded_audio(err_msg); st != Status::Ok) {
            cleanup_tmp();
            return Result<ProxyTranscodeResult>::fail(st, err_msg);
        }
        avcodec_send_frame(a_enc_ctx.get(), nullptr);
        if (const Status st = drain_audio_encoder(a_enc_ctx.get(), out_as, out_fmt.get(),
                                                  enc_pkt.get(), err_msg);
            st != Status::Ok) {
            cleanup_tmp();
            return Result<ProxyTranscodeResult>::fail(st, err_msg);
        }
    }

    if (const int tr = av_write_trailer(out_fmt.get()); tr < 0) {
        cleanup_tmp();
        return Result<ProxyTranscodeResult>::fail(Status::IoError,
                                                  ffmpeg_err("av_write_trailer", tr));
    }

    // Close output container before atomic rename (required on Windows).
    out_fmt.reset();
    std::filesystem::rename(tmp_path, final_path, fs_ec);
    if (fs_ec) {
        cleanup_tmp();
        return Result<ProxyTranscodeResult>::fail(
            Status::IoError, "rename proxy file failed: " + fs_ec.message());
    }

    ProxyTranscodeResult res;
    res.width = dst_w;
    res.height = dst_h;
    res.frames_encoded = next_v_pts;
    res.codec = safe_cstr(v_enc != nullptr ? v_enc->name : "");
    res.profile = std::move(profile_label);
    res.pixel_format = safe_cstr(av_get_pix_fmt_name(dst_pix_fmt));
    res.used_hardware = used_hardware;
    res.notice = std::move(notice);
    return Result<ProxyTranscodeResult>::ok(std::move(res));
}

#else

Result<ProxyTranscodeResult> transcode_proxy(const ProxyTranscodeOptions&) {
    return Result<ProxyTranscodeResult>::fail(
        Status::Unsupported,
        "ffmpeg backend is not enabled in this build (UMBRA_WITH_FFMPEG=OFF, M2-06)");
}

#endif

}  // namespace umbra::media
