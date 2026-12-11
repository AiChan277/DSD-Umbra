// DSD Umbra — frame-accurate FFmpeg decode, 8-frame look-ahead, VFR conform, and reader pool.
// Spec: docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md §7.1 (M2-02) and docs/ARCHITECTURE.md §8-9.
#include "umbra/media_io.hpp"

#include <algorithm>
#include <cmath>
#include <deque>
#include <list>
#include <mutex>
#include <optional>
#include <string>
#include <unordered_map>
#include <utility>

#if defined(UMBRA_WITH_FFMPEG)
#if defined(_MSC_VER)
#pragma warning(push, 0)
#endif
extern "C" {
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/avutil.h>
#include <libavutil/hwcontext.h>
#include <libavutil/imgutils.h>
#include <libavutil/mathematics.h>
#include <libavutil/pixdesc.h>
}
#if defined(_MSC_VER)
#pragma warning(pop)
#endif
#endif

namespace umbra::media {

#if defined(UMBRA_WITH_FFMPEG)

namespace {

std::string make_ffmpeg_err(const char* op, int errnum) {
    char buf[AV_ERROR_MAX_STRING_SIZE] = {};
    av_strerror(errnum, buf, sizeof(buf));
    return std::string(op) + ": " + buf;
}

const char* safe_cstr(const char* s) { return (s != nullptr) ? s : ""; }

bool plane_is_chroma_only(const AVPixFmtDescriptor* desc, int plane_idx) {
    if ((desc->flags & AV_PIX_FMT_FLAG_RGB) != 0 || desc->log2_chroma_h == 0) {
        return false;
    }
    bool has_comp = false;
    for (int c = 0; c < desc->nb_components; ++c) {
        if (desc->comp[c].plane == plane_idx) {
            has_comp = true;
            if (c == 0 || c == 3) {
                return false;
            }
        }
    }
    return has_comp;
}

bool plane_is_chroma_horiz(const AVPixFmtDescriptor* desc, int plane_idx) {
    if ((desc->flags & AV_PIX_FMT_FLAG_RGB) != 0 || desc->log2_chroma_w == 0) {
        return false;
    }
    bool has_comp = false;
    for (int c = 0; c < desc->nb_components; ++c) {
        if (desc->comp[c].plane == plane_idx) {
            has_comp = true;
            if (c == 0 || c == 3) {
                return false;
            }
        }
    }
    return has_comp;
}

struct HwCtxCloser {
    void operator()(AVBufferRef* b) const noexcept {
        if (b != nullptr) {
            av_buffer_unref(&b);
        }
    }
};

using HwCtxPtr = std::unique_ptr<AVBufferRef, HwCtxCloser>;

AVPixelFormat select_hw_pix_fmt(AVCodecContext* ctx, const AVPixelFormat* pix_fmts) {
    if (ctx == nullptr || ctx->opaque == nullptr) {
        return AV_PIX_FMT_NONE;
    }
    const auto target = *static_cast<const AVPixelFormat*>(ctx->opaque);
    for (const AVPixelFormat* p = pix_fmts; p != nullptr && *p != AV_PIX_FMT_NONE; ++p) {
        if (*p == target) {
            return *p;
        }
    }
    return AV_PIX_FMT_NONE;
}

std::vector<AVHWDeviceType> platform_hw_candidates(const DecodeOptions& opts) {
    switch (opts.preference) {
        case DecodePreference::SoftwareOnly:
            return {};
        case DecodePreference::PreferD3D12VA:
            return {AV_HWDEVICE_TYPE_D3D12VA};
        case DecodePreference::PreferD3D11VA:
            return {AV_HWDEVICE_TYPE_D3D11VA};
        case DecodePreference::PreferVulkan:
            return {AV_HWDEVICE_TYPE_VULKAN};
        case DecodePreference::PreferCuda:
            return {AV_HWDEVICE_TYPE_CUDA};
        case DecodePreference::PreferQsv:
            return {AV_HWDEVICE_TYPE_QSV};
        case DecodePreference::HardwareAuto:
            break;
    }
#if defined(_WIN32)
    if (opts.prefer_vulkan_video) {
        return {AV_HWDEVICE_TYPE_VULKAN, AV_HWDEVICE_TYPE_D3D12VA, AV_HWDEVICE_TYPE_D3D11VA,
                AV_HWDEVICE_TYPE_CUDA, AV_HWDEVICE_TYPE_QSV};
    }
    return {AV_HWDEVICE_TYPE_D3D12VA, AV_HWDEVICE_TYPE_D3D11VA, AV_HWDEVICE_TYPE_CUDA,
            AV_HWDEVICE_TYPE_QSV};
#elif defined(__APPLE__)
    return {AV_HWDEVICE_TYPE_VIDEOTOOLBOX};
#elif defined(__linux__)
    return {AV_HWDEVICE_TYPE_VULKAN, AV_HWDEVICE_TYPE_VAAPI, AV_HWDEVICE_TYPE_CUDA};
#else
    return {AV_HWDEVICE_TYPE_VULKAN};
#endif
}

AVPixelFormat find_hw_config_pix_fmt(const AVCodec* dec, AVHWDeviceType type) {
    if (dec == nullptr) {
        return AV_PIX_FMT_NONE;
    }
    for (int i = 0;; ++i) {
        const AVCodecHWConfig* cfg = avcodec_get_hw_config(dec, i);
        if (cfg == nullptr) {
            break;
        }
        if ((cfg->methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX) != 0 &&
            cfg->device_type == type) {
            return cfg->pix_fmt;
        }
    }
    return AV_PIX_FMT_NONE;
}

const AVCodec* select_software_decoder(AVCodecID codec_id, const AVCodec* default_dec) {
    if (codec_id == AV_CODEC_ID_AV1) {
        if (const AVCodec* dav1d = avcodec_find_decoder_by_name("libdav1d")) {
            return dav1d;
        }
    }
    return (default_dec != nullptr) ? default_dec : avcodec_find_decoder(codec_id);
}

Result<DecodedFrame> pack_av_frame(const AVFrame* frame,
                                   const AVStream* vs,
                                   std::int64_t fallback_pts,
                                   AVFrame* sw_scratch) {
    if (frame == nullptr || vs == nullptr) {
        return Result<DecodedFrame>::fail(Status::DecodeError, "null AVFrame or stream");
    }

    const AVFrame* cpu_frame = frame;
    if (frame->hw_frames_ctx != nullptr) {
        if (sw_scratch == nullptr) {
            return Result<DecodedFrame>::fail(Status::DecodeError, "missing hw transfer frame");
        }
        av_frame_unref(sw_scratch);
        const int tr = av_hwframe_transfer_data(sw_scratch, frame, 0);
        if (tr < 0) {
            return Result<DecodedFrame>::fail(Status::DecodeError,
                                              make_ffmpeg_err("av_hwframe_transfer_data", tr));
        }
        cpu_frame = sw_scratch;
    }

    const auto pix_fmt = static_cast<AVPixelFormat>(cpu_frame->format);
    const AVPixFmtDescriptor* desc = av_pix_fmt_desc_get(pix_fmt);
    if (desc == nullptr) {
        return Result<DecodedFrame>::fail(Status::DecodeError, "unknown decoded pixel format");
    }

    const int nplanes = std::min(4, std::max(0, av_pix_fmt_count_planes(pix_fmt)));
    if (nplanes <= 0 || cpu_frame->width <= 0 || cpu_frame->height <= 0) {
        return Result<DecodedFrame>::fail(Status::DecodeError, "invalid decoded frame dimensions");
    }

    DecodedFrame out;
    std::int64_t pts = frame->pts;
    if (pts == AV_NOPTS_VALUE) {
        pts = frame->best_effort_timestamp;
    }
    if (pts == AV_NOPTS_VALUE) {
        pts = cpu_frame->pts;
    }
    if (pts == AV_NOPTS_VALUE) {
        pts = fallback_pts;
    }
    out.source_pts = pts;
    out.pts_num = vs->time_base.num;
    out.pts_den = vs->time_base.den > 0 ? vs->time_base.den : 1;
    out.width = static_cast<std::uint32_t>(cpu_frame->width);
    out.height = static_cast<std::uint32_t>(cpu_frame->height);
    out.bit_depth = static_cast<std::uint8_t>(std::max(0, desc->comp[0].depth));
    out.num_planes = static_cast<std::uint8_t>(nplanes);
    out.is_keyframe = (frame->flags & AV_FRAME_FLAG_KEY) != 0;
    out.pixel_format = safe_cstr(desc->name);

    const auto range = (frame->color_range != AVCOL_RANGE_UNSPECIFIED) ? frame->color_range
                                                                        : cpu_frame->color_range;
    if (range != AVCOL_RANGE_UNSPECIFIED) {
        out.color_range = safe_cstr(av_color_range_name(range));
    }
    const auto primaries = (frame->color_primaries != AVCOL_PRI_UNSPECIFIED)
                               ? frame->color_primaries
                               : cpu_frame->color_primaries;
    out.color_primaries = safe_cstr(av_color_primaries_name(primaries));
    const auto trc =
        (frame->color_trc != AVCOL_TRC_UNSPECIFIED) ? frame->color_trc : cpu_frame->color_trc;
    out.color_transfer = safe_cstr(av_color_transfer_name(trc));
    const auto cs =
        (frame->colorspace != AVCOL_SPC_UNSPECIFIED) ? frame->colorspace : cpu_frame->colorspace;
    out.color_matrix = safe_cstr(av_color_space_name(cs));
    const auto cloc = (frame->chroma_location != AVCHROMA_LOC_UNSPECIFIED)
                          ? frame->chroma_location
                          : cpu_frame->chroma_location;
    out.chroma_location = safe_cstr(av_chroma_location_name(cloc));

    std::size_t total_bytes = 0;
    for (int p = 0; p < nplanes; ++p) {
        const int ls = av_image_get_linesize(pix_fmt, cpu_frame->width, p);
        if (ls <= 0) {
            return Result<DecodedFrame>::fail(Status::DecodeError, "invalid plane linesize");
        }
        const int pw = plane_is_chroma_horiz(desc, p)
                           ? AV_CEIL_RSHIFT(cpu_frame->width, desc->log2_chroma_w)
                           : cpu_frame->width;
        const int ph = plane_is_chroma_only(desc, p)
                           ? AV_CEIL_RSHIFT(cpu_frame->height, desc->log2_chroma_h)
                           : cpu_frame->height;
        out.planes[static_cast<std::size_t>(p)] = PlaneDesc{
            static_cast<std::uint32_t>(total_bytes),
            static_cast<std::uint32_t>(ls),
            static_cast<std::uint32_t>(pw),
            static_cast<std::uint32_t>(ph),
        };
        total_bytes += static_cast<std::size_t>(ls) * static_cast<std::size_t>(ph);
    }

    out.data.resize(total_bytes);
    for (int p = 0; p < nplanes; ++p) {
        const auto& pd = out.planes[static_cast<std::size_t>(p)];
        av_image_copy_plane(out.data.data() + pd.offset,
                            static_cast<int>(pd.row_bytes),
                            cpu_frame->data[p],
                            cpu_frame->linesize[p],
                            static_cast<int>(pd.row_bytes),
                            static_cast<int>(pd.height));
    }
    return Result<DecodedFrame>::ok(std::move(out));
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
using PacketPtr = std::unique_ptr<AVPacket, PacketCloser>;
using FramePtr = std::unique_ptr<AVFrame, FrameCloser>;

}  // namespace

struct VideoReader::Impl {
    MediaInfo info;
    DecodeOptions options;
    FormatPtr fmt;
    const AVCodec* base_dec = nullptr;
    CodecPtr codec;
    HwCtxPtr hw_dev;
    AVPixelFormat target_hw_pix_fmt = AV_PIX_FMT_NONE;
    PacketPtr pkt;
    FramePtr frame;
    FramePtr sw_frame;
    int video_idx = -1;
    AVRational stream_tb{1, 24};
    AVRational native_fps{24, 1};
    AVRational target_fps{24, 1};
    AVRational target_frame_period{1, 24};
    std::int64_t base_pts = 0;
    std::int64_t last_source_pts = 0;
    std::int64_t conformed_duration_frames = 0;
    bool eof_sent = false;
    bool eof_reached = false;
    bool is_image2 = false;
    std::deque<DecodedFrame> window;
    ReaderStats stats;
    std::int64_t last_requested_frame = 0;

    [[nodiscard]] std::int64_t timeline_to_target_pts(std::int64_t timeline_frame) const noexcept {
        return base_pts + av_rescale_q(timeline_frame, target_frame_period, stream_tb);
    }

    [[nodiscard]] static std::int64_t pts_diff_abs(std::int64_t a, std::int64_t b) noexcept {
        return (a >= b) ? (a - b) : (b - a);
    }

    Result<bool> step_one_frame() {
        if (eof_reached) {
            return Result<bool>::ok(false);
        }
        if (stats.using_hardware && options.force_hw_failure_after_frames >= 0 &&
            stats.hw_frames >= static_cast<std::uint64_t>(options.force_hw_failure_after_frames)) {
            return Result<bool>::fail(Status::DecodeError, "injected hardware decoder failure");
        }
        const AVStream* vs = fmt->streams[video_idx];
        const std::int64_t fallback_step = std::max<std::int64_t>(
            1, av_rescale_q(1, av_inv_q(native_fps), stream_tb));

        while (true) {
            const int rx = avcodec_receive_frame(codec.get(), frame.get());
            if (rx == 0) {
                if ((frame->flags & AV_FRAME_FLAG_DISCARD) != 0) {
                    av_frame_unref(frame.get());
                    continue;
                }
                const std::int64_t fallback_pts =
                    window.empty() ? base_pts : (last_source_pts + fallback_step);
                auto packed = pack_av_frame(frame.get(), vs, fallback_pts, sw_frame.get());
                av_frame_unref(frame.get());
                if (!packed.is_ok()) {
                    return Result<bool>::fail(packed.status, std::move(packed.message));
                }
                last_source_pts = packed.value.source_pts;
                ++stats.decoded_frames;
                if (stats.using_hardware) {
                    ++stats.hw_frames;
                } else {
                    ++stats.sw_frames;
                }
                window.push_back(std::move(packed.value));
                if (window.size() > kDefaultLookAheadFrames) {
                    window.pop_front();
                }
                stats.cache_len = static_cast<std::uint32_t>(window.size());
                return Result<bool>::ok(true);
            }
            if (rx == AVERROR_EOF) {
                eof_reached = true;
                return Result<bool>::ok(false);
            }
            if (rx != AVERROR(EAGAIN)) {
                return Result<bool>::fail(Status::DecodeError,
                                          make_ffmpeg_err("avcodec_receive_frame", rx));
            }

            if (eof_sent) {
                eof_reached = true;
                return Result<bool>::ok(false);
            }

            bool sent_packet = false;
            while (!sent_packet) {
                const int rr = av_read_frame(fmt.get(), pkt.get());
                if (rr == AVERROR_EOF) {
                    const int sf = avcodec_send_packet(codec.get(), nullptr);
                    eof_sent = true;
                    if (sf < 0 && sf != AVERROR_EOF) {
                        return Result<bool>::fail(Status::DecodeError,
                                                  make_ffmpeg_err("avcodec_send_packet(flush)", sf));
                    }
                    sent_packet = true;
                    break;
                }
                if (rr < 0) {
                    return Result<bool>::fail(Status::IoError, make_ffmpeg_err("av_read_frame", rr));
                }
                if (pkt->stream_index != video_idx) {
                    av_packet_unref(pkt.get());
                    continue;
                }
                const int sp = avcodec_send_packet(codec.get(), pkt.get());
                av_packet_unref(pkt.get());
                if (sp < 0 && sp != AVERROR(EAGAIN)) {
                    return Result<bool>::fail(Status::DecodeError,
                                              make_ffmpeg_err("avcodec_send_packet", sp));
                }
                sent_packet = true;
            }
        }
    }

    Status seek_and_decode_first(std::int64_t seek_pts) {
        avcodec_flush_buffers(codec.get());
        window.clear();
        stats.cache_len = 0;
        eof_sent = false;
        eof_reached = false;
        last_source_pts = base_pts;

        const std::int64_t clamped_pts = std::max(base_pts, seek_pts);
        const int sr = av_seek_frame(fmt.get(), video_idx, clamped_pts, AVSEEK_FLAG_BACKWARD);
        if (sr < 0) {
            // Some streams/image2 patterns refuse seek at exact end/start unless targeting 0.
            if (int sr0 = av_seek_frame(fmt.get(), video_idx, base_pts, AVSEEK_FLAG_BACKWARD);
                sr0 < 0) {
                return Status::IoError;
            }
        }
        avcodec_flush_buffers(codec.get());

        auto first = step_one_frame();
        if (!first.is_ok()) {
            return first.status;
        }
        if (!first.value) {
            return Status::DecodeError;
        }
        return Status::Ok;
    }

    Status seek_covering(std::int64_t target_pts) {
        ++stats.seeks;
        const std::array<std::int64_t, 5> backoffs_sec = {0, 2, 10, 30, 3600};
        for (std::size_t attempt = 0; attempt < backoffs_sec.size(); ++attempt) {
            const std::int64_t backoff_pts = av_rescale_q(
                backoffs_sec[attempt], AVRational{1, 1}, stream_tb);
            const std::int64_t req = (attempt + 1 == backoffs_sec.size())
                                         ? base_pts
                                         : std::max(base_pts, target_pts - backoff_pts);
            const Status st = seek_and_decode_first(req);
            if (st != Status::Ok) {
                if (req == base_pts) {
                    return st;
                }
                continue;
            }
            if (!window.empty() &&
                (window.front().source_pts <= target_pts || req <= base_pts)) {
                return Status::Ok;
            }
        }
        return Status::DecodeError;
    }

    [[nodiscard]] std::optional<std::size_t> find_best_in_window(std::int64_t target_pts) const {
        if (window.empty()) {
            return std::nullopt;
        }
        const bool covers_right = (target_pts <= window.back().source_pts) || eof_reached;
        if (!covers_right || target_pts < window.front().source_pts) {
            return std::nullopt;
        }
        std::size_t best_idx = 0;
        std::int64_t best_dist = pts_diff_abs(window[0].source_pts, target_pts);
        for (std::size_t i = 1; i < window.size(); ++i) {
            const std::int64_t d = pts_diff_abs(window[i].source_pts, target_pts);
            if (d < best_dist) {
                best_dist = d;
                best_idx = i;
            }
        }
        return best_idx;
    }

    Status open_codec_session(AVHWDeviceType hw_type, std::string& reason_out) {
        codec.reset();
        hw_dev.reset();
        target_hw_pix_fmt = AV_PIX_FMT_NONE;
        window.clear();
        stats.cache_len = 0;
        eof_sent = false;
        eof_reached = false;
        last_source_pts = base_pts;

        const AVStream* vs = fmt->streams[video_idx];
        if (hw_type != AV_HWDEVICE_TYPE_NONE) {
            const AVPixelFormat hw_fmt = find_hw_config_pix_fmt(base_dec, hw_type);
            if (hw_fmt == AV_PIX_FMT_NONE) {
                reason_out = "unsupported by hardware decoder config";
                return Status::DecodeError;
            }
            AVBufferRef* raw_hw = nullptr;
            if (const int herr = av_hwdevice_ctx_create(&raw_hw, hw_type, nullptr, nullptr, 0);
                herr < 0 || raw_hw == nullptr) {
                if (raw_hw != nullptr) {
                    av_buffer_unref(&raw_hw);
                }
                reason_out = make_ffmpeg_err("av_hwdevice_ctx_create", herr);
                return Status::DecodeError;
            }
            HwCtxPtr dev_guard(raw_hw);
            CodecPtr c(avcodec_alloc_context3(base_dec));
            if (!c) {
                reason_out = "avcodec_alloc_context3 failed";
                return Status::OutOfMemory;
            }
            if (const int perr = avcodec_parameters_to_context(c.get(), vs->codecpar); perr < 0) {
                reason_out = make_ffmpeg_err("avcodec_parameters_to_context", perr);
                return Status::DecodeError;
            }
            c->pkt_timebase = vs->time_base;
            target_hw_pix_fmt = hw_fmt;
            c->opaque = &target_hw_pix_fmt;
            c->get_format = select_hw_pix_fmt;
            c->hw_device_ctx = av_buffer_ref(dev_guard.get());
            if (c->hw_device_ctx == nullptr) {
                reason_out = "av_buffer_ref(hw_device_ctx) failed";
                return Status::OutOfMemory;
            }
            if (const int oerr = avcodec_open2(c.get(), base_dec, nullptr); oerr < 0) {
                reason_out = make_ffmpeg_err("avcodec_open2(hw)", oerr);
                return Status::DecodeError;
            }
            hw_dev = std::move(dev_guard);
            codec = std::move(c);
            stats.using_hardware = true;
            const char* tname = av_hwdevice_get_type_name(hw_type);
            stats.decode_backend = (tname != nullptr) ? tname : "hardware";
            stats.decode_notice = "Decode: hardware (" + stats.decode_backend + ")";
            return Status::Ok;
        }

        const AVCodec* sw_dec = select_software_decoder(vs->codecpar->codec_id, base_dec);
        if (sw_dec == nullptr) {
            reason_out = "no software decoder found";
            return Status::DecodeError;
        }
        CodecPtr c(avcodec_alloc_context3(sw_dec));
        if (!c) {
            reason_out = "avcodec_alloc_context3 failed";
            return Status::OutOfMemory;
        }
        if (const int perr = avcodec_parameters_to_context(c.get(), vs->codecpar); perr < 0) {
            reason_out = make_ffmpeg_err("avcodec_parameters_to_context", perr);
            return Status::DecodeError;
        }
        c->pkt_timebase = vs->time_base;
        if ((sw_dec->capabilities & (AV_CODEC_CAP_FRAME_THREADS | AV_CODEC_CAP_SLICE_THREADS)) !=
            0) {
            c->thread_count = 4;
        }
        if (const int oerr = avcodec_open2(c.get(), sw_dec, nullptr); oerr < 0) {
            reason_out = make_ffmpeg_err("avcodec_open2(sw)", oerr);
            return Status::DecodeError;
        }
        codec = std::move(c);
        stats.using_hardware = false;
        stats.decode_backend = (sw_dec->name != nullptr) ? sw_dec->name : "software";
        return Status::Ok;
    }

    Status switch_to_software(const std::string& reason) {
        const std::string prev = stats.decode_backend;
        std::string open_err;
        const Status st = open_codec_session(AV_HWDEVICE_TYPE_NONE, open_err);
        if (st != Status::Ok) {
            return st;
        }
        ++stats.hw_fallbacks;
        stats.decode_notice =
            "Decode: software (fallback from " + prev + ": " + reason + ")";
        return Status::Ok;
    }

    Result<DecodedFrame> read_frame(std::int64_t timeline_frame) {
        if (timeline_frame < 0) {
            return Result<DecodedFrame>::fail(Status::InvalidArgument,
                                              "timeline_frame must be >= 0");
        }
        if (conformed_duration_frames > 0 && timeline_frame >= conformed_duration_frames) {
            return Result<DecodedFrame>::fail(Status::DecodeError,
                                              "timeline_frame out of range for stream");
        }
        last_requested_frame = timeline_frame;
        stats.last_frame = timeline_frame;
        const std::int64_t target_pts = timeline_to_target_pts(timeline_frame);

        // 1. Check sliding 8-frame window first (cache hit).
        if (auto hit = find_best_in_window(target_pts)) {
            ++stats.cache_hits;
            DecodedFrame copy = window[*hit];
            copy.timeline_frame = timeline_frame;
            return Result<DecodedFrame>::ok(std::move(copy));
        }

        ++stats.cache_misses;
        for (int pass = 0; pass < 2; ++pass) {
            const std::int64_t frame_step =
                std::max<std::int64_t>(1, av_rescale_q(1, target_frame_period, stream_tb));
            const bool can_step_forward =
                !window.empty() && !eof_reached && target_pts > window.back().source_pts &&
                ((target_pts - window.back().source_pts) <= frame_step * 16);

            bool need_fallback = false;
            std::string fail_reason;
            Status fail_status = Status::DecodeError;

            if (!can_step_forward) {
                if (Status st = seek_covering(target_pts); st != Status::Ok) {
                    need_fallback = true;
                    fail_status = st;
                    fail_reason = "hardware seek failed";
                }
            }

            while (!need_fallback && !window.empty() && !eof_reached &&
                   window.back().source_pts < target_pts) {
                auto r = step_one_frame();
                if (!r.is_ok()) {
                    need_fallback = true;
                    fail_status = r.status;
                    fail_reason = std::move(r.message);
                    break;
                }
                if (!r.value) {
                    break;
                }
            }

            if (need_fallback) {
                if (pass == 0 && stats.using_hardware) {
                    if (Status sw_st = switch_to_software(fail_reason); sw_st == Status::Ok) {
                        continue;
                    }
                }
                return Result<DecodedFrame>::fail(fail_status, std::move(fail_reason));
            }

            if (auto found = find_best_in_window(target_pts)) {
                DecodedFrame copy = window[*found];
                copy.timeline_frame = timeline_frame;
                return Result<DecodedFrame>::ok(std::move(copy));
            }
            if (pass == 0 && stats.using_hardware) {
                if (Status sw_st = switch_to_software("hardware frame missing at target PTS");
                    sw_st == Status::Ok) {
                    continue;
                }
            }
            return Result<DecodedFrame>::fail(Status::DecodeError,
                                              "failed to locate frame at target PTS");
        }
        return Result<DecodedFrame>::fail(Status::DecodeError,
                                          "failed to decode frame after software fallback");
    }

    Status prefetch(std::int64_t start_timeline_frame, std::uint32_t count) {
        if (count == 0) {
            return Status::Ok;
        }
        const std::uint32_t capped = std::min(count, kDefaultLookAheadFrames);
        auto first = read_frame(start_timeline_frame);
        if (!first.is_ok()) {
            return first.status;
        }
        const std::int64_t start_pts = timeline_to_target_pts(start_timeline_frame);
        auto count_ahead = [&]() {
            std::uint32_t n = 0;
            for (const auto& f : window) {
                if (f.source_pts >= start_pts) {
                    ++n;
                }
            }
            return n;
        };
        while (!eof_reached && count_ahead() < capped && window.size() <= kDefaultLookAheadFrames) {
            // Avoid evicting start frame if we already hold `capped` frames ahead.
            if (window.size() == kDefaultLookAheadFrames &&
                window.front().source_pts >= start_pts) {
                break;
            }
            auto r = step_one_frame();
            if (!r.is_ok()) {
                return r.status;
            }
            if (!r.value) {
                break;
            }
        }
        return Status::Ok;
    }
};

VideoReader::VideoReader(std::unique_ptr<Impl> impl) : impl_(std::move(impl)) {}
VideoReader::~VideoReader() = default;
VideoReader::VideoReader(VideoReader&&) noexcept = default;
VideoReader& VideoReader::operator=(VideoReader&&) noexcept = default;

Result<std::unique_ptr<VideoReader>> VideoReader::open(std::string_view path,
                                                       std::int64_t target_fps_num,
                                                       std::int64_t target_fps_den) {
    DecodeOptions opts;
    opts.target_fps_num = target_fps_num;
    opts.target_fps_den = target_fps_den;
    return open(path, opts);
}

Result<std::unique_ptr<VideoReader>> VideoReader::open(std::string_view path,
                                                       const DecodeOptions& options) {
    if (path.empty()) {
        return Result<std::unique_ptr<VideoReader>>::fail(Status::InvalidArgument, "empty path");
    }

    auto probed = probe(path);
    if (!probed.is_ok()) {
        return Result<std::unique_ptr<VideoReader>>::fail(probed.status, std::move(probed.message));
    }

    const std::string p(path);
    AVFormatContext* raw_fmt = nullptr;
    if (int err = avformat_open_input(&raw_fmt, p.c_str(), nullptr, nullptr); err < 0) {
        return Result<std::unique_ptr<VideoReader>>::fail(
            Status::IoError, make_ffmpeg_err("avformat_open_input", err));
    }
    FormatPtr fmt(raw_fmt);
    if (int err = avformat_find_stream_info(fmt.get(), nullptr); err < 0) {
        return Result<std::unique_ptr<VideoReader>>::fail(
            Status::DecodeError, make_ffmpeg_err("avformat_find_stream_info", err));
    }

    const AVCodec* dec = nullptr;
    const int vi = av_find_best_stream(fmt.get(), AVMEDIA_TYPE_VIDEO, -1, -1, &dec, 0);
    if (vi < 0 || dec == nullptr) {
        return Result<std::unique_ptr<VideoReader>>::fail(Status::DecodeError,
                                                          "no decodable video stream");
    }
    const AVStream* vs = fmt->streams[vi];

    PacketPtr pkt(av_packet_alloc());
    FramePtr frame(av_frame_alloc());
    FramePtr sw_frame(av_frame_alloc());
    if (!pkt || !frame || !sw_frame) {
        return Result<std::unique_ptr<VideoReader>>::fail(Status::OutOfMemory,
                                                          "packet/frame allocation failed");
    }

    auto impl = std::make_unique<Impl>();
    impl->info = std::move(probed.value);
    impl->options = options;
    impl->fmt = std::move(fmt);
    impl->base_dec = dec;
    impl->pkt = std::move(pkt);
    impl->frame = std::move(frame);
    impl->sw_frame = std::move(sw_frame);
    impl->video_idx = vi;
    impl->stream_tb = (vs->time_base.num > 0 && vs->time_base.den > 0) ? vs->time_base
                                                                       : AVRational{1, 24};
    impl->native_fps = (vs->avg_frame_rate.num > 0 && vs->avg_frame_rate.den > 0)
                           ? vs->avg_frame_rate
                           : ((vs->r_frame_rate.num > 0 && vs->r_frame_rate.den > 0)
                                  ? vs->r_frame_rate
                                  : AVRational{24, 1});
    if (options.target_fps_num > 0 && options.target_fps_den > 0) {
        impl->target_fps = AVRational{static_cast<int>(options.target_fps_num),
                                      static_cast<int>(options.target_fps_den)};
    } else {
        impl->target_fps = impl->native_fps;
    }
    impl->target_frame_period = av_inv_q(impl->target_fps);
    impl->is_image2 =
        impl->fmt->iformat != nullptr && impl->fmt->iformat->name != nullptr &&
        std::string_view(impl->fmt->iformat->name).find("image2") != std::string_view::npos;

    impl->base_pts = (vs->start_time != AV_NOPTS_VALUE) ? vs->start_time : 0;
    impl->last_source_pts = impl->base_pts;

    // Hardware first (HR-13, EMAD §7.2); probe frame 0 on open and fall back cleanly to software.
    bool decoded_first = false;
    bool attempted_hw = false;
    std::string hw_failure_reason;
    const auto candidates = platform_hw_candidates(options);
    for (AVHWDeviceType hw_type : candidates) {
        // TODO(M2-13): probe Vulkan compute ProRes decoder when Vulkan compute codec path lands.
        if (hw_type == AV_HWDEVICE_TYPE_VULKAN && options.preference != DecodePreference::PreferVulkan &&
            (dec->id == AV_CODEC_ID_PRORES || dec->id == AV_CODEC_ID_DNXHD)) {
            continue;
        }
        if (find_hw_config_pix_fmt(dec, hw_type) == AV_PIX_FMT_NONE) {
            continue;
        }
        if (options.force_hw_failure_after_frames == 0) {
            attempted_hw = true;
            hw_failure_reason = "forced hardware failure at init";
            break;
        }
        attempted_hw = true;
        av_seek_frame(impl->fmt.get(), vi, 0, AVSEEK_FLAG_BACKWARD);
        std::string err_msg;
        if (impl->open_codec_session(hw_type, err_msg) == Status::Ok) {
            auto first = impl->step_one_frame();
            if (first.is_ok() && first.value && !impl->window.empty()) {
                decoded_first = true;
                break;
            }
            hw_failure_reason = !first.is_ok() ? first.message : "hardware decoder produced 0 frames";
        } else {
            hw_failure_reason = err_msg;
        }
    }

    if (!decoded_first) {
        impl->hw_dev.reset();
        impl->codec.reset();
        impl->stats.hw_frames = 0;
        impl->stats.sw_frames = 0;
        impl->stats.decoded_frames = 0;
        if (attempted_hw) {
            ++impl->stats.hw_fallbacks;
        }
        av_seek_frame(impl->fmt.get(), vi, 0, AVSEEK_FLAG_BACKWARD);
        std::string sw_err;
        if (Status st = impl->open_codec_session(AV_HWDEVICE_TYPE_NONE, sw_err); st != Status::Ok) {
            return Result<std::unique_ptr<VideoReader>>::fail(st, sw_err);
        }
        auto first = impl->step_one_frame();
        if (!first.is_ok()) {
            return Result<std::unique_ptr<VideoReader>>::fail(first.status,
                                                              std::move(first.message));
        }
        if (!first.value || impl->window.empty()) {
            return Result<std::unique_ptr<VideoReader>>::fail(Status::DecodeError,
                                                              "stream decoded 0 frames");
        }
        if (attempted_hw) {
            impl->stats.decode_notice = "Decode: software (fallback: " + hw_failure_reason + ")";
        } else if (options.preference == DecodePreference::SoftwareOnly) {
            impl->stats.decode_notice =
                "Decode: software (" + impl->stats.decode_backend + ", requested)";
        } else {
            impl->stats.decode_notice =
                "Decode: software (" + impl->stats.decode_backend + ", no hardware decoder)";
        }
    }

    impl->base_pts = impl->window.front().source_pts;

    // Compute duration at conformed target_fps so timeline bounds are exact.
    if (options.target_fps_num > 0 && options.target_fps_den > 0 && impl->info.fps_num > 0 &&
        impl->info.duration_frames > 0) {
        if (vs->duration != AV_NOPTS_VALUE) {
            impl->conformed_duration_frames = std::max<std::int64_t>(
                1, av_rescale_q(vs->duration, impl->stream_tb, impl->target_frame_period));
        } else {
            impl->conformed_duration_frames = std::max<std::int64_t>(
                1,
                av_rescale_q(impl->info.duration_frames,
                             AVRational{static_cast<int>(impl->info.fps_den),
                                        static_cast<int>(impl->info.fps_num)},
                             impl->target_frame_period));
        }
    } else {
        impl->conformed_duration_frames = impl->info.duration_frames;
    }
    impl->stats.vfr = impl->info.vfr;
    impl->stats.duration_frames = impl->conformed_duration_frames;
    impl->stats.cache_capacity = kDefaultLookAheadFrames;

    return Result<std::unique_ptr<VideoReader>>::ok(
        std::unique_ptr<VideoReader>(new VideoReader(std::move(impl))));
}

Result<DecodedFrame> VideoReader::read_frame(std::int64_t timeline_frame) {
    return impl_->read_frame(timeline_frame);
}

Status VideoReader::prefetch(std::int64_t start_timeline_frame, std::uint32_t count) {
    return impl_->prefetch(start_timeline_frame, count);
}

ReaderStats VideoReader::stats() const { return impl_->stats; }

const MediaInfo& VideoReader::info() const { return impl_->info; }

// -----------------------------------------------------------------------------
// ReaderPool (max 4 concurrent readers per media item, EMAD §7.1)
// -----------------------------------------------------------------------------

struct ReaderPool::State {
    struct IdleEntry {
        std::string key;
        std::int64_t hint_frame = 0;
        std::unique_ptr<VideoReader> reader;
    };

    explicit State(std::uint32_t max_item, std::uint32_t max_idle)
        : max_per_item(std::max<std::uint32_t>(1, max_item)), max_total_idle(max_idle) {}

    mutable std::mutex mu;
    std::uint32_t max_per_item = kDefaultMaxReadersPerItem;
    std::uint32_t max_total_idle = 16;
    std::unordered_map<std::string, std::uint32_t> active_per_key;
    std::list<IdleEntry> idle_lru;  // back = most recently used
    std::uint32_t total_active = 0;
    std::uint64_t total_opens = 0;
    std::uint64_t reused_leases = 0;

    void return_reader(std::string key, std::unique_ptr<VideoReader> reader) {
        if (!reader) {
            return;
        }
        std::lock_guard lock(mu);
        if (auto it = active_per_key.find(key); it != active_per_key.end() && it->second > 0) {
            --it->second;
            if (it->second == 0) {
                active_per_key.erase(it);
            }
        }
        if (total_active > 0) {
            --total_active;
        }
        const std::int64_t hint = reader->stats().last_frame;
        idle_lru.push_back(IdleEntry{std::move(key), hint, std::move(reader)});
        while (idle_lru.size() > max_total_idle) {
            idle_lru.pop_front();
        }
    }
};

ReaderPool::Lease::Lease(std::shared_ptr<State> state,
                         std::string key,
                         std::unique_ptr<VideoReader> reader)
    : state_(std::move(state)), key_(std::move(key)), reader_(std::move(reader)) {}

ReaderPool::Lease::~Lease() {
    if (state_ && reader_) {
        state_->return_reader(std::move(key_), std::move(reader_));
    }
}

ReaderPool::Lease::Lease(Lease&& other) noexcept = default;
ReaderPool::Lease& ReaderPool::Lease::operator=(Lease&& other) noexcept {
    if (this != &other) {
        if (state_ && reader_) {
            state_->return_reader(std::move(key_), std::move(reader_));
        }
        state_ = std::move(other.state_);
        key_ = std::move(other.key_);
        reader_ = std::move(other.reader_);
    }
    return *this;
}

ReaderPool::ReaderPool(std::uint32_t max_per_item, std::uint32_t max_total_idle)
    : state_(std::make_shared<State>(max_per_item, max_total_idle)) {}

ReaderPool::~ReaderPool() = default;
ReaderPool::ReaderPool(ReaderPool&&) noexcept = default;
ReaderPool& ReaderPool::operator=(ReaderPool&&) noexcept = default;

Result<ReaderPool::Lease> ReaderPool::try_acquire(std::string_view path,
                                                  std::int64_t target_fps_num,
                                                  std::int64_t target_fps_den,
                                                  std::int64_t hint_frame) {
    if (path.empty()) {
        return Result<Lease>::fail(Status::InvalidArgument, "empty media path");
    }
    const std::string key =
        std::string(path) + "|" + std::to_string(target_fps_num) + "/" +
        std::to_string(target_fps_den > 0 ? target_fps_den : 1);

    std::unique_ptr<VideoReader> recycled;
    {
        std::lock_guard lock(state_->mu);
        const std::uint32_t active = state_->active_per_key[key];
        if (active >= state_->max_per_item) {
            return Result<Lease>::fail(
                Status::OutOfMemory,
                "concurrent reader pool limit reached (max " +
                    std::to_string(state_->max_per_item) + " per media item)");
        }

        // Reuse idle reader for the same item whose cursor is closest to hint_frame.
        auto best_it = state_->idle_lru.end();
        std::int64_t best_dist = 0;
        for (auto it = state_->idle_lru.begin(); it != state_->idle_lru.end(); ++it) {
            if (it->key != key) {
                continue;
            }
            const std::int64_t dist =
                (it->hint_frame >= hint_frame) ? (it->hint_frame - hint_frame)
                                               : (hint_frame - it->hint_frame);
            if (best_it == state_->idle_lru.end() || dist < best_dist) {
                best_it = it;
                best_dist = dist;
            }
        }
        if (best_it != state_->idle_lru.end()) {
            recycled = std::move(best_it->reader);
            state_->idle_lru.erase(best_it);
            ++state_->reused_leases;
            state_->active_per_key[key] = active + 1;
            ++state_->total_active;
        }
    }

    if (recycled) {
        return Result<Lease>::ok(Lease(state_, key, std::move(recycled)));
    }

    auto opened = VideoReader::open(path, target_fps_num, target_fps_den);
    if (!opened.is_ok()) {
        return Result<Lease>::fail(opened.status, std::move(opened.message));
    }

    {
        std::lock_guard lock(state_->mu);
        const std::uint32_t active = state_->active_per_key[key];
        if (active >= state_->max_per_item) {
            return Result<Lease>::fail(
                Status::OutOfMemory,
                "concurrent reader pool limit reached (max " +
                    std::to_string(state_->max_per_item) + " per media item)");
        }
        state_->active_per_key[key] = active + 1;
        ++state_->total_active;
        ++state_->total_opens;
    }

    return Result<Lease>::ok(Lease(state_, key, std::move(opened.value)));
}

PoolStats ReaderPool::stats() const {
    std::lock_guard lock(state_->mu);
    PoolStats s;
    s.max_per_item = state_->max_per_item;
    s.max_total_idle = state_->max_total_idle;
    s.active_leases = state_->total_active;
    s.idle_readers = static_cast<std::uint32_t>(state_->idle_lru.size());
    s.total_opens = state_->total_opens;
    s.reused_leases = state_->reused_leases;
    return s;
}

#else  // !UMBRA_WITH_FFMPEG

struct VideoReader::Impl {};
VideoReader::VideoReader(std::unique_ptr<Impl> impl) : impl_(std::move(impl)) {}
VideoReader::~VideoReader() = default;
VideoReader::VideoReader(VideoReader&&) noexcept = default;
VideoReader& VideoReader::operator=(VideoReader&&) noexcept = default;

Result<std::unique_ptr<VideoReader>> VideoReader::open(std::string_view /*path*/,
                                                       std::int64_t /*target_fps_num*/,
                                                       std::int64_t /*target_fps_den*/) {
    return Result<std::unique_ptr<VideoReader>>::fail(
        Status::Unsupported,
        "media backend not built (configure with UMBRA_WITH_FFMPEG=ON, TASKS.md M2-02)");
}

Result<std::unique_ptr<VideoReader>> VideoReader::open(std::string_view /*path*/,
                                                       const DecodeOptions& /*options*/) {
    return Result<std::unique_ptr<VideoReader>>::fail(
        Status::Unsupported,
        "media backend not built (configure with UMBRA_WITH_FFMPEG=ON, TASKS.md M2-03)");
}

Result<DecodedFrame> VideoReader::read_frame(std::int64_t /*timeline_frame*/) {
    return Result<DecodedFrame>::fail(Status::Unsupported, "media backend not built (M2-02)");
}

Status VideoReader::prefetch(std::int64_t /*start_timeline_frame*/, std::uint32_t /*count*/) {
    return Status::Unsupported;
}

ReaderStats VideoReader::stats() const { return ReaderStats{}; }

const MediaInfo& VideoReader::info() const {
    static const MediaInfo kEmpty{};
    return kEmpty;
}

struct ReaderPool::State {
    std::uint32_t max_per_item = kDefaultMaxReadersPerItem;
    std::uint32_t max_total_idle = 16;
};

ReaderPool::Lease::Lease(std::shared_ptr<State> state,
                         std::string key,
                         std::unique_ptr<VideoReader> reader)
    : state_(std::move(state)), key_(std::move(key)), reader_(std::move(reader)) {}
ReaderPool::Lease::~Lease() = default;
ReaderPool::Lease::Lease(Lease&&) noexcept = default;
ReaderPool::Lease& ReaderPool::Lease::operator=(Lease&&) noexcept = default;

ReaderPool::ReaderPool(std::uint32_t max_per_item, std::uint32_t max_total_idle)
    : state_(std::make_shared<State>(State{max_per_item, max_total_idle})) {}
ReaderPool::~ReaderPool() = default;
ReaderPool::ReaderPool(ReaderPool&&) noexcept = default;
ReaderPool& ReaderPool::operator=(ReaderPool&&) noexcept = default;

Result<ReaderPool::Lease> ReaderPool::try_acquire(std::string_view /*path*/,
                                                  std::int64_t /*target_fps_num*/,
                                                  std::int64_t /*target_fps_den*/,
                                                  std::int64_t /*hint_frame*/) {
    return Result<Lease>::fail(
        Status::Unsupported,
        "media backend not built (configure with UMBRA_WITH_FFMPEG=ON, TASKS.md M2-02)");
}

PoolStats ReaderPool::stats() const {
    PoolStats s;
    s.max_per_item = state_->max_per_item;
    s.max_total_idle = state_->max_total_idle;
    return s;
}

#endif

}  // namespace umbra::media