// DSD Umbra — frame-accurate FFmpeg decode, 8-frame look-ahead, VFR conform, and reader pool.
// Spec: docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md §7.1 (M2-02) and docs/ARCHITECTURE.md §8-9.
#include "umbra/media_io.hpp"
#include "umbra/hw_device.hpp"

#include <algorithm>
#include <cmath>
#include <cstring>
#include <deque>
#include <list>
#include <mutex>
#include <optional>
#include <string>
#include <unordered_map>
#include <utility>

#if defined(UMBRA_WITH_FFMPEG)
#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#endif
#if defined(_MSC_VER)
#pragma warning(push, 0)
#endif
extern "C" {
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/avutil.h>
#include <libavutil/hwcontext.h>
#ifdef _WIN32
#include <libavutil/hwcontext_d3d12va.h>
#include <dxgi1_4.h>
#endif
#include <libavutil/hwcontext_vulkan.h>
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

#ifdef _WIN32
/// DXGI `EnumAdapters` index matching `luid_bits` (when non-zero) or `vendor_id` (when non-zero).
std::string dxgi_find_adapter_index(std::int64_t luid_bits, UINT vendor_id) {
    if (luid_bits == 0 && vendor_id == 0) {
        return {};
    }
    IDXGIFactory1* factory = nullptr;
    if (FAILED(CreateDXGIFactory1(IID_PPV_ARGS(&factory))) || factory == nullptr) {
        return {};
    }
    std::string out;
    for (UINT i = 0;; ++i) {
        IDXGIAdapter1* adapter = nullptr;
        if (FAILED(factory->EnumAdapters1(i, &adapter)) || adapter == nullptr) {
            break;
        }
        DXGI_ADAPTER_DESC1 desc{};
        const bool ok = SUCCEEDED(adapter->GetDesc1(&desc));
        adapter->Release();
        if (!ok) {
            continue;
        }
        std::int64_t bits = 0;
        std::memcpy(&bits, &desc.AdapterLuid, sizeof(bits));
        if ((luid_bits != 0 && bits == luid_bits) ||
            (luid_bits == 0 && vendor_id != 0 && desc.VendorId == vendor_id &&
             (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) == 0)) {
            out = std::to_string(i);
            break;
        }
    }
    factory->Release();
    return out;
}

std::string dxgi_adapter_index_for_luid(std::int64_t luid_bits) {
    return dxgi_find_adapter_index(luid_bits, 0);
}
#endif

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

std::vector<AVHWDeviceType> platform_hw_candidates(const DecodeOptions& opts,
                                                   const SharedHwDevice* shared_dev) {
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
    if (shared_dev != nullptr) {
        if (shared_dev->backend() == SharedBackendKind::Dx12) {
            return {AV_HWDEVICE_TYPE_D3D12VA};
        }
        if (shared_dev->backend() == SharedBackendKind::Vulkan) {
#if defined(_WIN32)
            // PAR-MED-HW-VK10: when the Vulkan driver has no Vulkan Video profile for the stream
            // (Intel 101.6737: HEVC Main 10), decode on D3D12VA with its own device and copy the
            // planes through the CPU; the clip shows "Decode: hardware (d3d12va)" and the copy is
            // counted in frames_copied_cpu, never a silent change (HR-13).
            return {AV_HWDEVICE_TYPE_VULKAN, AV_HWDEVICE_TYPE_D3D12VA};
#else
            return {AV_HWDEVICE_TYPE_VULKAN};
#endif
        }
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

const AVCodec* select_hardware_decoder(AVCodecID codec_id,
                                       const AVCodec* default_dec,
                                       AVHWDeviceType hw_type) {
    if (hw_type == AV_HWDEVICE_TYPE_QSV) {
        const char* qsv_name = nullptr;
        switch (codec_id) {
            case AV_CODEC_ID_H264: qsv_name = "h264_qsv"; break;
            case AV_CODEC_ID_HEVC: qsv_name = "hevc_qsv"; break;
            case AV_CODEC_ID_AV1: qsv_name = "av1_qsv"; break;
            case AV_CODEC_ID_VP9: qsv_name = "vp9_qsv"; break;
            default: break;
        }
        if (qsv_name != nullptr) {
            if (const AVCodec* qsv_dec = avcodec_find_decoder_by_name(qsv_name)) {
                return qsv_dec;
            }
        }
    }
    if (codec_id == AV_CODEC_ID_AV1) {
        // FFmpeg's built-in `av1` decoder exposes D3D12VA/D3D11VA/Vulkan hwaccel configs;
        // `libdav1d` (often returned by av_find_best_stream) is software-only.
        if (const AVCodec* av1_hw = avcodec_find_decoder_by_name("av1")) {
            return av1_hw;
        }
    }
    return (default_dec != nullptr) ? default_dec : avcodec_find_decoder(codec_id);
}

void fill_frame_metadata(const AVFrame* frame,
                         const AVFrame* tag_src,
                         const AVStream* vs,
                         std::int64_t fallback_pts,
                         AVPixelFormat pix_fmt,
                         DecodedFrame& out) {
    const AVPixFmtDescriptor* desc = av_pix_fmt_desc_get(pix_fmt);
    std::int64_t pts = frame->pts;
    if (pts == AV_NOPTS_VALUE) {
        pts = frame->best_effort_timestamp;
    }
    if (pts == AV_NOPTS_VALUE && tag_src != nullptr) {
        pts = tag_src->pts;
    }
    if (pts == AV_NOPTS_VALUE) {
        pts = fallback_pts;
    }
    out.source_pts = pts;
    out.pts_num = vs->time_base.num;
    out.pts_den = vs->time_base.den > 0 ? vs->time_base.den : 1;
    out.width = static_cast<std::uint32_t>(frame->width);
    out.height = static_cast<std::uint32_t>(frame->height);
    out.bit_depth = (desc != nullptr) ? static_cast<std::uint8_t>(std::max(0, desc->comp[0].depth)) : 8;
    out.num_planes = static_cast<std::uint8_t>(std::min(4, std::max(0, av_pix_fmt_count_planes(pix_fmt))));
    out.is_keyframe = (frame->flags & AV_FRAME_FLAG_KEY) != 0;
    out.pixel_format = (desc != nullptr) ? safe_cstr(desc->name) : "";

    const AVFrame* ts = (tag_src != nullptr) ? tag_src : frame;
    const auto range = (frame->color_range != AVCOL_RANGE_UNSPECIFIED) ? frame->color_range
                                                                        : ts->color_range;
    if (range != AVCOL_RANGE_UNSPECIFIED) {
        out.color_range = safe_cstr(av_color_range_name(range));
    }
    const auto primaries =
        (frame->color_primaries != AVCOL_PRI_UNSPECIFIED) ? frame->color_primaries : ts->color_primaries;
    out.color_primaries = safe_cstr(av_color_primaries_name(primaries));
    const auto trc =
        (frame->color_trc != AVCOL_TRC_UNSPECIFIED) ? frame->color_trc : ts->color_trc;
    out.color_transfer = safe_cstr(av_color_transfer_name(trc));
    const auto cs =
        (frame->colorspace != AVCOL_SPC_UNSPECIFIED) ? frame->colorspace : ts->colorspace;
    out.color_matrix = safe_cstr(av_color_space_name(cs));
    const auto cloc = (frame->chroma_location != AVCHROMA_LOC_UNSPECIFIED)
                          ? frame->chroma_location
                          : ts->chroma_location;
    out.chroma_location = safe_cstr(av_chroma_location_name(cloc));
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
    struct CachedFrame {
        DecodedFrame meta;
        std::shared_ptr<AVFrame> hw_frame;
        std::optional<DecodedFrame> cpu_cached;
    };

    MediaInfo info;
    DecodeOptions options;
    std::shared_ptr<SharedHwDevice> shared_device;
    bool using_shared_zero_copy = false;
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
    std::deque<CachedFrame> window;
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
                CachedFrame entry;
                if (using_shared_zero_copy && frame->hw_frames_ctx != nullptr &&
                    (frame->format == AV_PIX_FMT_D3D12 || frame->format == AV_PIX_FMT_VULKAN)) {
                    auto* hfc =
                        reinterpret_cast<AVHWFramesContext*>(frame->hw_frames_ctx->data);
                    const AVPixelFormat sw_fmt = hfc->sw_format;
                    if (sw_fmt == AV_PIX_FMT_NONE || frame->width <= 0 || frame->height <= 0) {
                        av_frame_unref(frame.get());
                        return Result<bool>::fail(Status::DecodeError,
                                                  "invalid zero-copy hw frame metadata");
                    }
                    fill_frame_metadata(frame.get(), nullptr, vs, fallback_pts, sw_fmt,
                                        entry.meta);
                    AVFrame* cloned = av_frame_clone(frame.get());
                    av_frame_unref(frame.get());
                    if (cloned == nullptr) {
                        return Result<bool>::fail(Status::OutOfMemory,
                                                  "av_frame_clone failed");
                    }
                    entry.hw_frame = std::shared_ptr<AVFrame>(cloned, FrameCloser{});
                } else {
                    auto packed = pack_av_frame(frame.get(), vs, fallback_pts, sw_frame.get());
                    av_frame_unref(frame.get());
                    if (!packed.is_ok()) {
                        return Result<bool>::fail(packed.status, std::move(packed.message));
                    }
                    entry.meta = packed.value;
                    entry.cpu_cached = std::move(packed.value);
                }
                last_source_pts = entry.meta.source_pts;
                ++stats.decoded_frames;
                if (stats.using_hardware) {
                    ++stats.hw_frames;
                } else {
                    ++stats.sw_frames;
                }
                window.push_back(std::move(entry));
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
                (window.front().meta.source_pts <= target_pts || req <= base_pts)) {
                return Status::Ok;
            }
        }
        return Status::DecodeError;
    }

    [[nodiscard]] std::optional<std::size_t> find_best_in_window(std::int64_t target_pts) const {
        if (window.empty()) {
            return std::nullopt;
        }
        const bool covers_right = (target_pts <= window.back().meta.source_pts) || eof_reached;
        if (!covers_right || target_pts < window.front().meta.source_pts) {
            return std::nullopt;
        }
        std::size_t best_idx = 0;
        std::int64_t best_dist = pts_diff_abs(window[0].meta.source_pts, target_pts);
        for (std::size_t i = 1; i < window.size(); ++i) {
            const std::int64_t d = pts_diff_abs(window[i].meta.source_pts, target_pts);
            if (d < best_dist) {
                best_dist = d;
                best_idx = i;
            }
        }
        return best_idx;
    }

    Result<DecodedFrame> materialize_cpu(std::size_t idx, std::int64_t timeline_frame) {
        CachedFrame& entry = window[idx];
        if (!entry.cpu_cached.has_value()) {
            if (!entry.hw_frame) {
                return Result<DecodedFrame>::fail(Status::DecodeError, "missing frame backing");
            }
            const AVStream* vs = fmt->streams[video_idx];
            auto packed = pack_av_frame(entry.hw_frame.get(), vs, entry.meta.source_pts,
                                        sw_frame.get());
            if (!packed.is_ok()) {
                return packed;
            }
            entry.cpu_cached = std::move(packed.value);
        }
        DecodedFrame copy = *entry.cpu_cached;
        copy.timeline_frame = timeline_frame;
        return Result<DecodedFrame>::ok(std::move(copy));
    }

    Result<GpuDecodedFrame> materialize_gpu(std::size_t idx, std::int64_t timeline_frame) {
        CachedFrame& entry = window[idx];
        if (entry.hw_frame && using_shared_zero_copy &&
            (entry.hw_frame->format == AV_PIX_FMT_D3D12 ||
             entry.hw_frame->format == AV_PIX_FMT_VULKAN)) {
            GpuDecodedFrame out;
            out.is_gpu_surface = true;
            out.sw_pix_fmt = entry.meta.pixel_format;
            out.frame_meta = entry.meta;
            out.frame_meta.timeline_frame = timeline_frame;

#ifdef _WIN32
            if (entry.hw_frame->format == AV_PIX_FMT_D3D12) {
                auto* d12_frame = reinterpret_cast<AVD3D12VAFrame*>(entry.hw_frame->data[0]);
                auto* hfc =
                    reinterpret_cast<AVHWFramesContext*>(entry.hw_frame->hw_frames_ctx->data);
                auto* d12_fc = reinterpret_cast<AVD3D12VAFramesContext*>(hfc->hwctx);
                if (d12_frame == nullptr || d12_frame->texture == nullptr) {
                    return Result<GpuDecodedFrame>::fail(Status::DecodeError,
                                                         "null AVD3D12VAFrame texture");
                }
                AVFrame* owned_clone = av_frame_clone(entry.hw_frame.get());
                if (owned_clone == nullptr) {
                    return Result<GpuDecodedFrame>::fail(Status::OutOfMemory,
                                                         "av_frame_clone(d3d12) failed");
                }
                out.backend = SharedBackendKind::Dx12;
                out.dxgi_format = (d12_fc != nullptr) ? static_cast<std::uint32_t>(d12_fc->format) : 0;
                out.d3d12_resource = reinterpret_cast<std::uint64_t>(d12_frame->texture);
                out.d3d12_subresource = static_cast<std::uint32_t>(d12_frame->subresource_index);
                out.d3d12_fence = reinterpret_cast<std::uint64_t>(d12_frame->sync_ctx.fence);
                out.d3d12_fence_value = d12_frame->sync_ctx.fence_value;
                out.gpu_frame_owner = std::shared_ptr<void>(owned_clone, FrameCloser{});
                return Result<GpuDecodedFrame>::ok(std::move(out));
            }
#endif
            if (entry.hw_frame->format == AV_PIX_FMT_VULKAN) {
                AVFrame* owned_clone = av_frame_clone(entry.hw_frame.get());
                if (owned_clone == nullptr) {
                    return Result<GpuDecodedFrame>::fail(Status::OutOfMemory,
                                                         "av_frame_clone(vulkan) failed");
                }
                auto token = VulkanFrameToken::from_owned_av_frame(owned_clone);
                if (!token) {
                    return Result<GpuDecodedFrame>::fail(Status::OutOfMemory,
                                                         "VulkanFrameToken allocation failed");
                }
                out.backend = SharedBackendKind::Vulkan;
                out.vk_token = std::move(token);
                return Result<GpuDecodedFrame>::ok(std::move(out));
            }
        }

        // Software twin / Path B fallback: materialize CPU planes once.
        auto cpu = materialize_cpu(idx, timeline_frame);
        if (!cpu.is_ok()) {
            return Result<GpuDecodedFrame>::fail(cpu.status, std::move(cpu.message));
        }
        GpuDecodedFrame out;
        out.is_gpu_surface = false;
        out.backend = SharedBackendKind::None;
        out.sw_pix_fmt = cpu.value.pixel_format;
        out.frame_meta = std::move(cpu.value);
        return Result<GpuDecodedFrame>::ok(std::move(out));
    }

    Status open_codec_session(AVHWDeviceType hw_type, std::string& reason_out) {
        codec.reset();
        hw_dev.reset();
        target_hw_pix_fmt = AV_PIX_FMT_NONE;
        using_shared_zero_copy = false;
        stats.zero_copy = false;
        window.clear();
        stats.cache_len = 0;
        eof_sent = false;
        eof_reached = false;
        last_source_pts = base_pts;

        const AVStream* vs = fmt->streams[video_idx];
        if (hw_type != AV_HWDEVICE_TYPE_NONE) {
            const AVCodec* hw_dec = select_hardware_decoder(vs->codecpar->codec_id, base_dec, hw_type);
            const AVPixelFormat hw_fmt = find_hw_config_pix_fmt(hw_dec, hw_type);
            if (hw_fmt == AV_PIX_FMT_NONE) {
                reason_out = "unsupported by hardware decoder config";
                return Status::DecodeError;
            }
            HwCtxPtr dev_guard;
            bool attached_shared = false;
            if (shared_device != nullptr && shared_device->decode_hw_device_ref() != nullptr) {
                const bool matches_dx12 =
                    shared_device->backend() == SharedBackendKind::Dx12 &&
                    hw_type == AV_HWDEVICE_TYPE_D3D12VA;
                const bool matches_vk =
                    shared_device->backend() == SharedBackendKind::Vulkan &&
                    hw_type == AV_HWDEVICE_TYPE_VULKAN;
                if (matches_dx12 || matches_vk) {
                    AVBufferRef* shared_raw =
                        static_cast<AVBufferRef*>(shared_device->decode_hw_device_ref());
                    dev_guard.reset(av_buffer_ref(shared_raw));
                    attached_shared = (dev_guard != nullptr);
                }
            }
            if (!dev_guard) {
                AVBufferRef* raw_hw = nullptr;
                // Open a non-shared decoder on the renderer's adapter (PAR-MED-HW-VK10), not on
                // DXGI adapter 0.
                std::string device_index;
#ifdef _WIN32
                if (hw_type == AV_HWDEVICE_TYPE_D3D12VA && shared_device != nullptr) {
                    device_index = dxgi_adapter_index_for_luid(shared_device->adapter_luid());
                } else if (hw_type == AV_HWDEVICE_TYPE_QSV) {
                    // Derive QSV from Intel DXGI/D3D11 adapter so hybrid laptops pick Intel GPU.
                    const std::string intel_idx = dxgi_find_adapter_index(0, 0x8086U);
                    if (!intel_idx.empty()) {
                        AVBufferRef* d3d11_ref = nullptr;
                        if (av_hwdevice_ctx_create(&d3d11_ref, AV_HWDEVICE_TYPE_D3D11VA,
                                                   intel_idx.c_str(), nullptr, 0) >= 0 &&
                            d3d11_ref != nullptr) {
                            (void)av_hwdevice_ctx_create_derived(
                                &raw_hw, AV_HWDEVICE_TYPE_QSV, d3d11_ref, 0);
                            av_buffer_unref(&d3d11_ref);
                        }
                    }
                }
#endif
                const char* device_arg = device_index.empty() ? nullptr : device_index.c_str();
                if (raw_hw == nullptr) {
                    if (const int herr =
                            av_hwdevice_ctx_create(&raw_hw, hw_type, device_arg, nullptr, 0);
                        herr < 0 || raw_hw == nullptr) {
                        if (raw_hw != nullptr) {
                            av_buffer_unref(&raw_hw);
                        }
                        reason_out = make_ffmpeg_err("av_hwdevice_ctx_create", herr);
                        return Status::DecodeError;
                    }
                }
                dev_guard.reset(raw_hw);
            }
            CodecPtr c(avcodec_alloc_context3(hw_dec));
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
            if (const int oerr = avcodec_open2(c.get(), hw_dec, nullptr); oerr < 0) {
                reason_out = make_ffmpeg_err("avcodec_open2(hw)", oerr);
                return Status::DecodeError;
            }
            hw_dev = std::move(dev_guard);
            codec = std::move(c);
            stats.using_hardware = true;
            // PAR-MED-HW-VK10: D3D12VA frames on a Vulkan renderer are copied GPU to GPU through
            // a shared D3D12 buffer imported into Vulkan (umbra-gpu interop/dx12_vk.rs).
            const bool cross_api = !attached_shared && shared_device != nullptr &&
                                   hw_type == AV_HWDEVICE_TYPE_D3D12VA &&
                                   shared_device->can_import_d3d12_into_vulkan();
            using_shared_zero_copy = attached_shared || cross_api;
            stats.zero_copy = using_shared_zero_copy;
            const char* tname = av_hwdevice_get_type_name(hw_type);
            stats.decode_backend = (tname != nullptr) ? tname : "hardware";
            if (attached_shared) {
                stats.decode_notice = "Decode: hardware zero-copy (" + stats.decode_backend + ")";
            } else if (cross_api) {
                stats.decode_notice =
                    "Decode: hardware zero-copy (" + stats.decode_backend + " to vulkan)";
            } else {
                stats.decode_notice = "Decode: hardware (" + stats.decode_backend + ")";
            }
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

    Result<std::size_t> resolve_window_index(std::int64_t timeline_frame) {
        if (timeline_frame < 0) {
            return Result<std::size_t>::fail(Status::InvalidArgument,
                                             "timeline_frame must be >= 0");
        }
        if (conformed_duration_frames > 0 && timeline_frame >= conformed_duration_frames) {
            return Result<std::size_t>::fail(Status::DecodeError,
                                             "timeline_frame out of range for stream");
        }
        last_requested_frame = timeline_frame;
        stats.last_frame = timeline_frame;
        const std::int64_t target_pts = timeline_to_target_pts(timeline_frame);

        if (auto hit = find_best_in_window(target_pts)) {
            ++stats.cache_hits;
            return Result<std::size_t>::ok(*hit);
        }

        ++stats.cache_misses;
        for (int pass = 0; pass < 2; ++pass) {
            const std::int64_t frame_step =
                std::max<std::int64_t>(1, av_rescale_q(1, target_frame_period, stream_tb));
            const bool can_step_forward =
                !window.empty() && !eof_reached && target_pts > window.back().meta.source_pts &&
                ((target_pts - window.back().meta.source_pts) <= frame_step * 16);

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
                   window.back().meta.source_pts < target_pts) {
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
                return Result<std::size_t>::fail(fail_status, std::move(fail_reason));
            }

            if (auto found = find_best_in_window(target_pts)) {
                return Result<std::size_t>::ok(*found);
            }
            if (pass == 0 && stats.using_hardware) {
                if (Status sw_st = switch_to_software("hardware frame missing at target PTS");
                    sw_st == Status::Ok) {
                    continue;
                }
            }
            return Result<std::size_t>::fail(Status::DecodeError,
                                             "failed to locate frame at target PTS");
        }
        return Result<std::size_t>::fail(Status::DecodeError,
                                         "failed to decode frame after software fallback");
    }

    Result<DecodedFrame> read_frame(std::int64_t timeline_frame) {
        auto idx = resolve_window_index(timeline_frame);
        if (!idx.is_ok()) {
            return Result<DecodedFrame>::fail(idx.status, std::move(idx.message));
        }
        return materialize_cpu(idx.value, timeline_frame);
    }

    Result<GpuDecodedFrame> read_frame_gpu(std::int64_t timeline_frame) {
        auto idx = resolve_window_index(timeline_frame);
        if (!idx.is_ok()) {
            return Result<GpuDecodedFrame>::fail(idx.status, std::move(idx.message));
        }
        return materialize_gpu(idx.value, timeline_frame);
    }

    Status prefetch(std::int64_t start_timeline_frame, std::uint32_t count) {
        if (count == 0) {
            return Status::Ok;
        }
        const std::uint32_t capped = std::min(count, kDefaultLookAheadFrames);
        auto first = resolve_window_index(start_timeline_frame);
        if (!first.is_ok()) {
            return first.status;
        }
        const std::int64_t start_pts = timeline_to_target_pts(start_timeline_frame);
        auto count_ahead = [&]() {
            std::uint32_t n = 0;
            for (const auto& f : window) {
                if (f.meta.source_pts >= start_pts) {
                    ++n;
                }
            }
            return n;
        };
        while (!eof_reached && count_ahead() < capped && window.size() <= kDefaultLookAheadFrames) {
            // Avoid evicting start frame if we already hold `capped` frames ahead.
            if (window.size() == kDefaultLookAheadFrames &&
                window.front().meta.source_pts >= start_pts) {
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
    return open_with_shared_device(path, options, nullptr);
}

Result<std::unique_ptr<VideoReader>> VideoReader::open_with_shared_device(
    std::string_view path,
    const DecodeOptions& options,
    std::shared_ptr<SharedHwDevice> shared_device) {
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
    impl->shared_device = std::move(shared_device);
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
    const auto candidates = platform_hw_candidates(options, impl->shared_device.get());
    for (AVHWDeviceType hw_type : candidates) {
        const AVCodec* hw_dec = select_hardware_decoder(vs->codecpar->codec_id, dec, hw_type);
        // PAR (EMAD §7.6): upstream FFmpeg prores_vulkan deadlocks/hangs on teardown (>8s) on
        // Windows NVIDIA/Intel drivers; Umbra routes ProRes/DNxHR through its own WGSL compute +
        // T4 split codec (`shaders/codec/*.wgsl`, M2-13) uniformly on DX12 and Vulkan.
        if (hw_type == AV_HWDEVICE_TYPE_VULKAN && options.preference != DecodePreference::PreferVulkan &&
            (dec->id == AV_CODEC_ID_PRORES || dec->id == AV_CODEC_ID_DNXHD)) {
            continue;
        }
        // PAR (EMAD §7.6): Vulkan Video AV1 decode crashes in vkCreateVideoSessionKHR / vk_av1 on
        // drivers lacking VK_KHR_video_maintenance1 (observed on Intel 101.6737, -1073741819);
        // route to D3D12VA (DX12) or libdav1d software twin cleanly.
        if (hw_type == AV_HWDEVICE_TYPE_VULKAN && vs->codecpar->codec_id == AV_CODEC_ID_AV1 &&
            impl->shared_device != nullptr && !impl->shared_device->has_vulkan_video_maintenance1()) {
            continue;
        }
        if (find_hw_config_pix_fmt(hw_dec, hw_type) == AV_PIX_FMT_NONE) {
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

    impl->base_pts = impl->window.front().meta.source_pts;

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

Result<GpuDecodedFrame> VideoReader::read_frame_gpu(std::int64_t timeline_frame) {
    return impl_->read_frame_gpu(timeline_frame);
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

struct EncodedPacketReader::Impl {
    MediaInfo info;
    FormatPtr fmt;
    PacketPtr pkt;
    int video_idx = -1;
    std::int64_t next_frame_index = 0;
};

EncodedPacketReader::EncodedPacketReader(std::unique_ptr<Impl> impl) : impl_(std::move(impl)) {}
EncodedPacketReader::~EncodedPacketReader() = default;
EncodedPacketReader::EncodedPacketReader(EncodedPacketReader&&) noexcept = default;
EncodedPacketReader& EncodedPacketReader::operator=(EncodedPacketReader&&) noexcept = default;

Result<std::unique_ptr<EncodedPacketReader>> EncodedPacketReader::open(std::string_view path) {
    if (path.empty()) {
        return Result<std::unique_ptr<EncodedPacketReader>>::fail(Status::InvalidArgument,
                                                                  "empty path");
    }
    auto probed = probe(path);
    if (!probed.is_ok()) {
        return Result<std::unique_ptr<EncodedPacketReader>>::fail(probed.status,
                                                                  std::move(probed.message));
    }
    const std::string p(path);
    AVFormatContext* raw_fmt = nullptr;
    if (int err = avformat_open_input(&raw_fmt, p.c_str(), nullptr, nullptr); err < 0) {
        return Result<std::unique_ptr<EncodedPacketReader>>::fail(
            Status::IoError, make_ffmpeg_err("avformat_open_input(pkt)", err));
    }
    FormatPtr fmt(raw_fmt);
    if (int err = avformat_find_stream_info(fmt.get(), nullptr); err < 0) {
        return Result<std::unique_ptr<EncodedPacketReader>>::fail(
            Status::DecodeError, make_ffmpeg_err("avformat_find_stream_info(pkt)", err));
    }
    const int vi = av_find_best_stream(fmt.get(), AVMEDIA_TYPE_VIDEO, -1, -1, nullptr, 0);
    if (vi < 0) {
        return Result<std::unique_ptr<EncodedPacketReader>>::fail(Status::DecodeError,
                                                                  "no video stream");
    }
    PacketPtr pkt(av_packet_alloc());
    if (!pkt) {
        return Result<std::unique_ptr<EncodedPacketReader>>::fail(Status::OutOfMemory,
                                                                  "av_packet_alloc failed");
    }
    auto impl = std::make_unique<Impl>();
    impl->info = std::move(probed.value);
    impl->fmt = std::move(fmt);
    impl->pkt = std::move(pkt);
    impl->video_idx = vi;
    impl->next_frame_index = 0;
    return Result<std::unique_ptr<EncodedPacketReader>>::ok(
        std::unique_ptr<EncodedPacketReader>(new EncodedPacketReader(std::move(impl))));
}

const MediaInfo& EncodedPacketReader::info() const {
    static const MediaInfo kEmpty{};
    return impl_ ? impl_->info : kEmpty;
}

Result<EncodedVideoPacket> EncodedPacketReader::read_next_packet() {
    if (!impl_ || !impl_->fmt || !impl_->pkt) {
        return Result<EncodedVideoPacket>::fail(Status::InvalidArgument,
                                                "EncodedPacketReader is null");
    }
    while (true) {
        const int err = av_read_frame(impl_->fmt.get(), impl_->pkt.get());
        if (err == AVERROR_EOF) {
            EncodedVideoPacket eof{};
            eof.frame_index = impl_->next_frame_index;
            eof.eof = true;
            return Result<EncodedVideoPacket>::ok(std::move(eof));
        }
        if (err < 0) {
            return Result<EncodedVideoPacket>::fail(Status::DecodeError,
                                                    make_ffmpeg_err("av_read_frame", err));
        }
        if (impl_->pkt->stream_index != impl_->video_idx) {
            av_packet_unref(impl_->pkt.get());
            continue;
        }
        EncodedVideoPacket out{};
        out.frame_index = impl_->next_frame_index++;
        out.pts = (impl_->pkt->pts != AV_NOPTS_VALUE) ? impl_->pkt->pts : out.frame_index;
        out.is_keyframe = (impl_->pkt->flags & AV_PKT_FLAG_KEY) != 0;
        out.eof = false;
        out.data.assign(impl_->pkt->data, impl_->pkt->data + impl_->pkt->size);
        av_packet_unref(impl_->pkt.get());
        return Result<EncodedVideoPacket>::ok(std::move(out));
    }
}

Status EncodedPacketReader::rewind() {
    if (!impl_ || !impl_->fmt) {
        return Status::InvalidArgument;
    }
    const int err = av_seek_frame(impl_->fmt.get(), impl_->video_idx, 0, AVSEEK_FLAG_BACKWARD);
    if (err < 0) {
        return Status::IoError;
    }
    impl_->next_frame_index = 0;
    return Status::Ok;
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

Result<std::unique_ptr<VideoReader>> VideoReader::open_with_shared_device(
    std::string_view /*path*/,
    const DecodeOptions& /*options*/,
    std::shared_ptr<SharedHwDevice> /*shared_device*/) {
    return Result<std::unique_ptr<VideoReader>>::fail(
        Status::Unsupported,
        "media backend not built (configure with UMBRA_WITH_FFMPEG=ON, TASKS.md M2-12)");
}

Result<DecodedFrame> VideoReader::read_frame(std::int64_t /*timeline_frame*/) {
    return Result<DecodedFrame>::fail(Status::Unsupported, "media backend not built (M2-02)");
}

Result<GpuDecodedFrame> VideoReader::read_frame_gpu(std::int64_t /*timeline_frame*/) {
    return Result<GpuDecodedFrame>::fail(Status::Unsupported, "media backend not built (M2-12)");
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

struct EncodedPacketReader::Impl {};
EncodedPacketReader::EncodedPacketReader(std::unique_ptr<Impl> impl) : impl_(std::move(impl)) {}
EncodedPacketReader::~EncodedPacketReader() = default;
EncodedPacketReader::EncodedPacketReader(EncodedPacketReader&&) noexcept = default;
EncodedPacketReader& EncodedPacketReader::operator=(EncodedPacketReader&&) noexcept = default;

Result<std::unique_ptr<EncodedPacketReader>> EncodedPacketReader::open(std::string_view /*path*/) {
    return Result<std::unique_ptr<EncodedPacketReader>>::fail(
        Status::Unsupported,
        "media backend not built (configure with UMBRA_WITH_FFMPEG=ON, TASKS.md M2-13)");
}

const MediaInfo& EncodedPacketReader::info() const {
    static const MediaInfo kEmpty{};
    return kEmpty;
}

Result<EncodedVideoPacket> EncodedPacketReader::read_next_packet() {
    return Result<EncodedVideoPacket>::fail(Status::Unsupported,
                                            "media backend not built (M2-13)");
}

Status EncodedPacketReader::rewind() { return Status::Unsupported; }

#endif

}  // namespace umbra::media