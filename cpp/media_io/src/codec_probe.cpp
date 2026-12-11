// DSD Umbra — per-adapter 64x64 hardware video codec & zero-copy surface prober.
// Spec: docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md §7.6, docs/ARCHITECTURE.md §9.4 (M2-10, VG-HW-001).
#include "umbra/media_io.hpp"

#include <algorithm>
#include <array>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <mutex>
#include <optional>
#include <string>
#include <unordered_map>
#include <utility>
#include <vector>

#if defined(UMBRA_WITH_FFMPEG)

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <dxgi1_4.h>
#include <io.h>
#endif

#if defined(_MSC_VER)
#pragma warning(push, 0)
#endif
extern "C" {
#include <libavcodec/avcodec.h>
#include <libavutil/avutil.h>
#include <libavutil/buffer.h>
#include <libavutil/dict.h>
#include <libavutil/frame.h>
#include <libavutil/hwcontext.h>
#include <libavutil/log.h>
#include <libavutil/opt.h>
#include <libavutil/pixdesc.h>
#include <libavutil/pixfmt.h>
}
#ifdef _WIN32
#include <libavutil/hwcontext_d3d11va.h>
#include <libavutil/hwcontext_d3d12va.h>
#endif
#include <libavutil/hwcontext_vulkan.h>
#if defined(_MSC_VER)
#pragma warning(pop)
#endif

namespace umbra::media {

namespace {

constexpr int kProbeDim = 64;
constexpr int kFallbackProbeDim = 256;
constexpr std::uint32_t kMaxSessionProbeCap = 16;

bool probe_trace_enabled() {
#ifdef _WIN32
    return ::GetEnvironmentVariableA("UMBRA_PROBE_TRACE", nullptr, 0) > 0;
#else
    return false;
#endif
}

void trace_step(const char* msg, const std::string& detail = {}) {
    if (probe_trace_enabled()) {
#ifdef _WIN32
        const ULONGLONG ms = ::GetTickCount64();
        if (detail.empty()) {
            std::fprintf(stderr, "[probe +%llu ms] %s\n", static_cast<unsigned long long>(ms), msg);
        } else {
            std::fprintf(stderr, "[probe +%llu ms] %s: %s\n", static_cast<unsigned long long>(ms),
                         msg, detail.c_str());
        }
#else
        if (detail.empty()) {
            std::fprintf(stderr, "[probe] %s\n", msg);
        } else {
            std::fprintf(stderr, "[probe] %s: %s\n", msg, detail.c_str());
        }
#endif
        std::fflush(stderr);
    }
}

// Suppress expected driver rejection logs during 64x64 negative probes so CLI JSON stays clean.
class QuietFfmpegLog {
public:
    QuietFfmpegLog() : lock_(mu()), prev_(av_log_get_level()) {
        av_log_set_level(probe_trace_enabled() ? AV_LOG_WARNING : AV_LOG_QUIET);
    }
    ~QuietFfmpegLog() { av_log_set_level(prev_); }
    QuietFfmpegLog(const QuietFfmpegLog&) = delete;
    QuietFfmpegLog& operator=(const QuietFfmpegLog&) = delete;

private:
    static std::mutex& mu() {
        static std::mutex m;
        return m;
    }
    std::unique_lock<std::mutex> lock_;
    int prev_;
};

// Redirect C stdout (FD 1) and Win32 STD_OUTPUT_HANDLE to NUL during driver probing because GPU
// ICDs (e.g. NVIDIA nvVideoPhysicalDevice) log diagnostic lines directly to stdout on session cap.
class ScopedRedirectDriverStdout {
public:
    ScopedRedirectDriverStdout() {
#ifdef _WIN32
        std::fflush(stdout);
        saved_fd_ = _dup(1);
        if (fopen_s(&nul_file_, "NUL", "w") == 0 && nul_file_ != nullptr) {
            const int nul_fd = _fileno(nul_file_);
            if (nul_fd >= 0) {
                (void)_dup2(nul_fd, 1);
                const auto h_nul = _get_osfhandle(1);
                if (h_nul != -1) {
                    ::SetStdHandle(STD_OUTPUT_HANDLE, reinterpret_cast<HANDLE>(h_nul));
                }
            }
        }
#endif
    }
    ~ScopedRedirectDriverStdout() {
#ifdef _WIN32
        std::fflush(stdout);
        if (saved_fd_ >= 0) {
            (void)_dup2(saved_fd_, 1);
            _close(saved_fd_);
            const auto h_restored = _get_osfhandle(1);
            if (h_restored != -1) {
                ::SetStdHandle(STD_OUTPUT_HANDLE, reinterpret_cast<HANDLE>(h_restored));
            }
        }
        if (nul_file_ != nullptr) {
            std::fclose(nul_file_);
        }
#endif
    }
    ScopedRedirectDriverStdout(const ScopedRedirectDriverStdout&) = delete;
    ScopedRedirectDriverStdout& operator=(const ScopedRedirectDriverStdout&) = delete;

private:
#ifdef _WIN32
    int saved_fd_ = -1;
    FILE* nul_file_ = nullptr;
#endif
};

struct BufRefCloser {
    void operator()(AVBufferRef* r) const noexcept {
        if (r != nullptr) {
            av_buffer_unref(&r);
        }
    }
};
using BufRefPtr = std::unique_ptr<AVBufferRef, BufRefCloser>;

struct CodecCtxCloser {
    void operator()(AVCodecContext* c) const noexcept {
        if (c != nullptr) {
            avcodec_free_context(&c);
        }
    }
};
using CodecCtxPtr = std::unique_ptr<AVCodecContext, CodecCtxCloser>;

struct FrameCloser {
    void operator()(AVFrame* f) const noexcept {
        if (f != nullptr) {
            av_frame_free(&f);
        }
    }
};
using FramePtr = std::unique_ptr<AVFrame, FrameCloser>;

struct PacketCloser {
    void operator()(AVPacket* p) const noexcept {
        if (p != nullptr) {
            av_packet_free(&p);
        }
    }
};
using PacketPtr = std::unique_ptr<AVPacket, PacketCloser>;

struct DictCloser {
    void operator()(AVDictionary* d) const noexcept {
        if (d != nullptr) {
            av_dict_free(&d);
        }
    }
};
using DictPtr = std::unique_ptr<AVDictionary, DictCloser>;

AVPixelFormat select_exact_hw_fmt(AVCodecContext* ctx, const AVPixelFormat* fmts) {
    if (ctx == nullptr || ctx->opaque == nullptr) {
        return AV_PIX_FMT_NONE;
    }
    const auto target = *static_cast<const AVPixelFormat*>(ctx->opaque);
    for (const AVPixelFormat* p = fmts; p != nullptr && *p != AV_PIX_FMT_NONE; ++p) {
        if (*p == target) {
            return *p;
        }
    }
    return AV_PIX_FMT_NONE;
}

bool codec_has_hw_type(const AVCodec* codec, AVHWDeviceType dev_type, AVPixelFormat& out_hw_fmt) {
    if (codec == nullptr) {
        return false;
    }
    for (int i = 0;; ++i) {
        const AVCodecHWConfig* cfg = avcodec_get_hw_config(codec, i);
        if (cfg == nullptr) {
            break;
        }
        if (cfg->device_type == dev_type &&
            (cfg->methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX) != 0) {
            out_hw_fmt = cfg->pix_fmt;
            return true;
        }
    }
    return false;
}

struct AdapterHwContexts {
    BufRefPtr d3d12;
    BufRefPtr d3d11;
    BufRefPtr cuda;
    BufRefPtr qsv;
    BufRefPtr amf;
    BufRefPtr vulkan;
};

#ifdef _WIN32
bool d3d12_matches_target(AVBufferRef* dev_ref, const AdapterProbeTarget& target) {
    if (dev_ref == nullptr) {
        return false;
    }
    if (target.luid == 0) {
        return true;
    }
    auto* hw = reinterpret_cast<AVHWDeviceContext*>(dev_ref->data);
    auto* d12 = static_cast<AVD3D12VADeviceContext*>(hw->hwctx);
    if (d12 == nullptr || d12->device == nullptr) {
        return false;
    }
    const LUID luid = d12->device->GetAdapterLuid();
    std::int64_t val = 0;
    static_assert(sizeof(val) == sizeof(luid), "LUID size");
    std::memcpy(&val, &luid, sizeof(val));
    return val == target.luid;
}

bool d3d11_matches_target(AVBufferRef* dev_ref, const AdapterProbeTarget& target) {
    if (dev_ref == nullptr) {
        return false;
    }
    auto* hw = reinterpret_cast<AVHWDeviceContext*>(dev_ref->data);
    auto* d11 = static_cast<AVD3D11VADeviceContext*>(hw->hwctx);
    if (d11 == nullptr || d11->device == nullptr) {
        return false;
    }
    IDXGIDevice* dxgi_dev = nullptr;
    if (FAILED(d11->device->QueryInterface(IID_PPV_ARGS(&dxgi_dev))) || dxgi_dev == nullptr) {
        return false;
    }
    IDXGIAdapter* adapter = nullptr;
    const HRESULT ad_hr = dxgi_dev->GetAdapter(&adapter);
    dxgi_dev->Release();
    if (FAILED(ad_hr) || adapter == nullptr) {
        return false;
    }
    DXGI_ADAPTER_DESC desc{};
    const HRESULT desc_hr = adapter->GetDesc(&desc);
    adapter->Release();
    if (FAILED(desc_hr)) {
        return false;
    }
    if (target.luid != 0) {
        std::int64_t val = 0;
        std::memcpy(&val, &desc.AdapterLuid, sizeof(val));
        return val == target.luid;
    }
    return desc.VendorId == target.vendor_id &&
           (target.device_id == 0 || desc.DeviceId == target.device_id);
}
#endif

bool vulkan_matches_target(AVBufferRef* dev_ref, const AdapterProbeTarget& target) {
    if (dev_ref == nullptr) {
        return false;
    }
    auto* hw = reinterpret_cast<AVHWDeviceContext*>(dev_ref->data);
    auto* vk = static_cast<AVVulkanDeviceContext*>(hw->hwctx);
    if (vk == nullptr || vk->get_proc_addr == nullptr || vk->phys_dev == VK_NULL_HANDLE) {
        return false;
    }
    auto get_props = reinterpret_cast<PFN_vkGetPhysicalDeviceProperties>(
        vk->get_proc_addr(vk->inst, "vkGetPhysicalDeviceProperties"));
    if (get_props == nullptr) {
        return false;
    }
    VkPhysicalDeviceProperties props{};
    get_props(vk->phys_dev, &props);
    return props.vendorID == target.vendor_id &&
           (target.device_id == 0 || props.deviceID == target.device_id);
}

AdapterHwContexts open_adapter_hw_contexts(const AdapterProbeTarget& target) {
    AdapterHwContexts out{};
    if (target.is_warp) {
        return out;
    }
    trace_step("open_adapter_hw_contexts", target.name + " (" + target.backend + ")");

    const std::string idx_str = std::to_string(target.dxgi_adapter_index);
#ifdef _WIN32
    trace_step("try d3d12va idx", idx_str);
    {
        AVBufferRef* ref = nullptr;
        if (av_hwdevice_ctx_create(&ref, AV_HWDEVICE_TYPE_D3D12VA, idx_str.c_str(), nullptr, 0) >=
            0) {
            BufRefPtr cand(ref);
            if (d3d12_matches_target(cand.get(), target)) {
                out.d3d12 = std::move(cand);
            }
        }
        // Fallback scan if DXGI enumeration order differed.
        if (!out.d3d12) {
            trace_step("scan d3d12va");
            for (int i = 0; i < 6; ++i) {
                const std::string s = std::to_string(i);
                if (av_hwdevice_ctx_create(&ref, AV_HWDEVICE_TYPE_D3D12VA, s.c_str(), nullptr, 0) >=
                    0) {
                    BufRefPtr cand(ref);
                    if (d3d12_matches_target(cand.get(), target)) {
                        out.d3d12 = std::move(cand);
                        break;
                    }
                }
            }
        }
    }
    {
        AVBufferRef* ref = nullptr;
        if (av_hwdevice_ctx_create(&ref, AV_HWDEVICE_TYPE_D3D11VA, idx_str.c_str(), nullptr, 0) >=
            0) {
            BufRefPtr cand(ref);
            if (d3d11_matches_target(cand.get(), target)) {
                out.d3d11 = std::move(cand);
            }
        }
        if (!out.d3d11) {
            trace_step("scan d3d11va");
            for (int i = 0; i < 6; ++i) {
                const std::string s = std::to_string(i);
                if (av_hwdevice_ctx_create(&ref, AV_HWDEVICE_TYPE_D3D11VA, s.c_str(), nullptr, 0) >=
                    0) {
                    BufRefPtr cand(ref);
                    if (d3d11_matches_target(cand.get(), target)) {
                        out.d3d11 = std::move(cand);
                        break;
                    }
                }
            }
        }
    }
#else
    (void)idx_str;
#endif

    // Vendor-gated native APIs prevent cross-adapter misattribution on hybrid GPUs.
    trace_step("try vendor ctx");
    if (target.vendor_id == 0x10DEU) {
        AVBufferRef* ref = nullptr;
        if (av_hwdevice_ctx_create(&ref, AV_HWDEVICE_TYPE_CUDA, "0", nullptr, 0) >= 0) {
            out.cuda.reset(ref);
        }
    } else if (target.vendor_id == 0x8086U) {
        AVBufferRef* ref = nullptr;
        if (out.d3d11 &&
            av_hwdevice_ctx_create_derived(&ref, AV_HWDEVICE_TYPE_QSV, out.d3d11.get(), 0) >= 0) {
            out.qsv.reset(ref);
        } else if (av_hwdevice_ctx_create(&ref, AV_HWDEVICE_TYPE_QSV, nullptr, nullptr, 0) >= 0) {
            out.qsv.reset(ref);
        }
    } else if (target.vendor_id == 0x1002U) {
        AVBufferRef* ref = nullptr;
        if (out.d3d11 &&
            av_hwdevice_ctx_create_derived(&ref, AV_HWDEVICE_TYPE_AMF, out.d3d11.get(), 0) >= 0) {
            out.amf.reset(ref);
        } else if (av_hwdevice_ctx_create(&ref, AV_HWDEVICE_TYPE_AMF, nullptr, nullptr, 0) >= 0) {
            out.amf.reset(ref);
        }
    }

    trace_step("try vulkan ctx");
    for (int i = 0; i < 6; ++i) {
        AVBufferRef* ref = nullptr;
        const std::string dev_i = std::to_string(i);
        if (av_hwdevice_ctx_create(&ref, AV_HWDEVICE_TYPE_VULKAN, dev_i.c_str(), nullptr, 0) >= 0) {
            BufRefPtr cand(ref);
            if (vulkan_matches_target(cand.get(), target)) {
                out.vulkan = std::move(cand);
                break;
            }
        }
    }

    return out;
}

BufRefPtr make_hw_frames_ctx(AVBufferRef* hw_dev,
                             AVPixelFormat hw_fmt,
                             AVPixelFormat sw_fmt,
                             int width,
                             int height,
                             int pool_size) {
    if (hw_dev == nullptr) {
        return nullptr;
    }
    BufRefPtr frames_ref(av_hwframe_ctx_alloc(hw_dev));
    if (!frames_ref) {
        return nullptr;
    }
    auto* fctx = reinterpret_cast<AVHWFramesContext*>(frames_ref->data);
    fctx->format = hw_fmt;
    fctx->sw_format = sw_fmt;
    fctx->width = width;
    fctx->height = height;
    // D3D11 and QSV child-D3D11 textures for encode match FFmpeg hwupload (individual/dynamic
    // frames when pool_size == 0) and avoid D3D11_BIND_DECODER array-texture rejection (0x80070057).
    fctx->initial_pool_size =
        (hw_fmt == AV_PIX_FMT_D3D11 || hw_fmt == AV_PIX_FMT_QSV) ? 0 : pool_size;
    if (av_hwframe_ctx_init(frames_ref.get()) < 0) {
        return nullptr;
    }
    return frames_ref;
}

bool fill_black_sw_frame(AVFrame* f, AVPixelFormat fmt, int w, int h) {
    f->format = fmt;
    f->width = w;
    f->height = h;
    if (av_frame_get_buffer(f, 32) < 0) {
        return false;
    }
    const AVPixFmtDescriptor* desc = av_pix_fmt_desc_get(fmt);
    if (desc == nullptr) {
        return false;
    }
    const int depth = std::max(1, desc->comp[0].depth);
    for (int p = 0; p < 4 && f->data[p] != nullptr && f->linesize[p] > 0; ++p) {
        const int ph = (p == 0 || desc->log2_chroma_h == 0) ? h : std::max(1, h >> desc->log2_chroma_h);
        const std::size_t row_bytes = static_cast<std::size_t>(f->linesize[p]);
        const std::uint8_t fill = (p == 0) ? ((depth > 8) ? 0x10U : 0x10U) : 0x80U;
        for (int y = 0; y < ph; ++y) {
            std::memset(f->data[p] + y * f->linesize[p], fill, row_bytes);
        }
    }
    return true;
}

struct EncSpec {
    const char* encoder_name;
    const char* surface_tag;
    AVPixelFormat hw_fmt;
    std::vector<AVPixelFormat> sw_fmts;
    const char* opt_profile;
    int av_profile;
    bool use_hw_frames_ctx;
    int pool_size;
};

struct EncAttemptResult {
    bool ok = false;
    bool sw_fmt_unsupported = false;
    std::vector<std::uint8_t> packet_bytes;
};

EncAttemptResult try_open_and_encode(const AVCodec* enc,
                                     AVBufferRef* hw_dev,
                                     const EncSpec& spec,
                                     AVPixelFormat chosen_sw_fmt,
                                     int width,
                                     int height,
                                     bool encode_one_frame,
                                     CodecCtxPtr* keep_open = nullptr) {
    EncAttemptResult res{};
    if (enc == nullptr || hw_dev == nullptr) {
        return res;
    }

    CodecCtxPtr ctx(avcodec_alloc_context3(enc));
    if (!ctx) {
        return res;
    }
    ctx->width = width;
    ctx->height = height;
    ctx->time_base = AVRational{1, 24};
    ctx->framerate = AVRational{24, 1};
    // NVENC rejects gop_size <= max_b_frames + 1; 24 satisfies all hardware encoders.
    ctx->gop_size = 24;
    ctx->max_b_frames = 0;
    // D3D12VA single-frame CQP (bit_rate = 0) avoids 0-byte CBR output on black probe frames.
    ctx->bit_rate = (spec.hw_fmt == AV_PIX_FMT_D3D12) ? 0 : 2'000'000;
    if (spec.av_profile != AV_PROFILE_UNKNOWN) {
        ctx->profile = spec.av_profile;
    }
    if (spec.opt_profile != nullptr && spec.opt_profile[0] != '\0' && ctx->priv_data != nullptr) {
        av_opt_set(ctx->priv_data, "profile", spec.opt_profile, 0);
    }

    BufRefPtr frames_ref;
    if (spec.use_hw_frames_ctx) {
        frames_ref = make_hw_frames_ctx(
            hw_dev, spec.hw_fmt, chosen_sw_fmt, width, height, spec.pool_size);
        if (!frames_ref) {
            return res;
        }
        ctx->pix_fmt = spec.hw_fmt;
        ctx->sw_pix_fmt = chosen_sw_fmt;
        ctx->hw_frames_ctx = av_buffer_ref(frames_ref.get());
    } else {
        ctx->pix_fmt = chosen_sw_fmt;
        ctx->hw_device_ctx = av_buffer_ref(hw_dev);
    }

    trace_step("      open2", spec.encoder_name);
    if (avcodec_open2(ctx.get(), enc, nullptr) < 0) {
        trace_step("    enc open2 failed", spec.encoder_name);
        return res;
    }
    trace_step("      open2 ok", spec.encoder_name);

    if (!encode_one_frame) {
        res.ok = true;
        if (keep_open != nullptr) {
            *keep_open = std::move(ctx);
        } else {
            trace_step("      close unused", spec.encoder_name);
            ctx.reset();
            trace_step("      closed unused", spec.encoder_name);
        }
        return res;
    }

    FramePtr send_frm(av_frame_alloc());
    PacketPtr pkt(av_packet_alloc());
    if (!send_frm || !pkt) {
        return res;
    }
    send_frm->pts = 0;

    if (spec.use_hw_frames_ctx) {
        send_frm->format = spec.hw_fmt;
        send_frm->width = width;
        send_frm->height = height;
        if (av_hwframe_get_buffer(frames_ref.get(), send_frm.get(), 0) < 0) {
            trace_step("    enc hwframe_get_buffer failed", spec.encoder_name);
            return res;
        }
        FramePtr sw_frm(av_frame_alloc());
        if (sw_frm && fill_black_sw_frame(sw_frm.get(), chosen_sw_fmt, width, height)) {
            if (av_hwframe_transfer_data(send_frm.get(), sw_frm.get(), 0) < 0) {
                trace_step("    enc transfer_data failed", spec.encoder_name);
                return res;
            }
        }
    } else {
        if (!fill_black_sw_frame(send_frm.get(), chosen_sw_fmt, width, height)) {
            return res;
        }
    }

    if (avcodec_send_frame(ctx.get(), send_frm.get()) < 0) {
        trace_step("    enc send_frame failed", spec.encoder_name);
        return res;
    }
    int r = avcodec_receive_packet(ctx.get(), pkt.get());
    if (r == AVERROR(EAGAIN)) {
        avcodec_send_frame(ctx.get(), nullptr);
        r = avcodec_receive_packet(ctx.get(), pkt.get());
    }
    if (r < 0 || pkt->size <= 0) {
        trace_step("    enc receive_packet failed", spec.encoder_name);
        return res;
    }

    res.ok = true;
    res.packet_bytes.assign(pkt->data, pkt->data + pkt->size);
    if (keep_open != nullptr) {
        *keep_open = std::move(ctx);
    }
    return res;
}

std::vector<std::uint8_t> make_sw_probe_packet(AVCodecID codec_id,
                                               AVPixelFormat pix_fmt,
                                               int profile = AV_PROFILE_UNKNOWN) {
#ifdef _WIN32
    struct ScopedSvtQuiet {
        std::string prev;
        bool had_prev = false;
        ScopedSvtQuiet() {
            char buf[64]{};
            DWORD n = ::GetEnvironmentVariableA("SVT_LOG", buf, sizeof(buf));
            if (n > 0 && n < sizeof(buf)) {
                had_prev = true;
                prev.assign(buf, n);
            }
            _putenv_s("SVT_LOG", "1");
        }
        ~ScopedSvtQuiet() {
            _putenv_s("SVT_LOG", had_prev ? prev.c_str() : "");
        }
    };
#endif
    const AVCodec* enc = nullptr;
    switch (codec_id) {
        case AV_CODEC_ID_H264: enc = avcodec_find_encoder_by_name("libopenh264"); break;
        case AV_CODEC_ID_AV1: enc = avcodec_find_encoder_by_name("libsvtav1"); break;
        case AV_CODEC_ID_VP9: enc = avcodec_find_encoder_by_name("libvpx-vp9"); break;
        case AV_CODEC_ID_PRORES: enc = avcodec_find_encoder_by_name("prores_ks"); break;
        default: enc = avcodec_find_encoder(codec_id); break;
    }
    if (enc == nullptr) {
        return {};
    }
#ifdef _WIN32
    std::optional<ScopedSvtQuiet> svt_quiet;
    if (codec_id == AV_CODEC_ID_AV1) {
        svt_quiet.emplace();
    }
#endif
    CodecCtxPtr ctx(avcodec_alloc_context3(enc));
    if (!ctx) {
        return {};
    }
    ctx->width = kFallbackProbeDim;
    ctx->height = kFallbackProbeDim;
    ctx->pix_fmt = pix_fmt;
    ctx->time_base = AVRational{1, 24};
    ctx->framerate = AVRational{24, 1};
    ctx->gop_size = 1;
    ctx->max_b_frames = 0;
    if (profile != AV_PROFILE_UNKNOWN) {
        ctx->profile = profile;
    }
    if (std::string_view(enc->name) == "libsvtav1" && ctx->priv_data != nullptr) {
        av_opt_set(ctx->priv_data, "preset", "12", 0);
    } else if (std::string_view(enc->name) == "prores_ks" && ctx->priv_data != nullptr) {
        av_opt_set(ctx->priv_data, "profile", "hq", 0);
    }
    if (avcodec_open2(ctx.get(), enc, nullptr) < 0) {
        return {};
    }
    FramePtr f(av_frame_alloc());
    PacketPtr pkt(av_packet_alloc());
    if (!f || !pkt || !fill_black_sw_frame(f.get(), pix_fmt, kFallbackProbeDim, kFallbackProbeDim)) {
        return {};
    }
    f->pts = 0;
    if (avcodec_send_frame(ctx.get(), f.get()) < 0) {
        return {};
    }
    int r = avcodec_receive_packet(ctx.get(), pkt.get());
    if (r == AVERROR(EAGAIN)) {
        avcodec_send_frame(ctx.get(), nullptr);
        r = avcodec_receive_packet(ctx.get(), pkt.get());
    }
    if (r < 0 || pkt->size <= 0) {
        return {};
    }
    return std::vector<std::uint8_t>(pkt->data, pkt->data + pkt->size);
}

bool try_hw_decode_packet(const AVCodec* dec,
                          AVHWDeviceType dev_type,
                          AVBufferRef* hw_dev,
                          const std::vector<std::uint8_t>& pkt_bytes) {
    if (dec == nullptr || hw_dev == nullptr || pkt_bytes.empty()) {
        return false;
    }
    AVPixelFormat hw_fmt = AV_PIX_FMT_NONE;
    if (!codec_has_hw_type(dec, dev_type, hw_fmt)) {
        return false;
    }
    int r = -1;
    AVPixelFormat out_fmt = AV_PIX_FMT_NONE;
    {
        CodecCtxPtr ctx(avcodec_alloc_context3(dec));
        if (!ctx) {
            return false;
        }
        ctx->opaque = &hw_fmt;
        ctx->get_format = select_exact_hw_fmt;
        ctx->hw_device_ctx = av_buffer_ref(hw_dev);
        if (avcodec_open2(ctx.get(), dec, nullptr) < 0) {
            trace_step("    dec open2 failed", dec->name);
            return false;
        }
        PacketPtr pkt(av_packet_alloc());
        FramePtr frm(av_frame_alloc());
        if (!pkt || !frm || av_new_packet(pkt.get(), static_cast<int>(pkt_bytes.size())) < 0) {
            return false;
        }
        std::memcpy(pkt->data, pkt_bytes.data(), pkt_bytes.size());
        pkt->pts = 0;
        pkt->dts = 0;
        trace_step("    dec send_packet", dec->name);
        if (avcodec_send_packet(ctx.get(), pkt.get()) < 0) {
            trace_step("    dec send_packet failed", dec->name);
            return false;
        }
        trace_step("    dec receive_frame", dec->name);
        r = avcodec_receive_frame(ctx.get(), frm.get());
        if (r == AVERROR(EAGAIN)) {
            trace_step("    dec drain", dec->name);
            avcodec_send_packet(ctx.get(), nullptr);
            r = avcodec_receive_frame(ctx.get(), frm.get());
        }
        out_fmt = static_cast<AVPixelFormat>(frm->format);
        trace_step("    dec done", std::to_string(r) + " fmt=" + std::to_string(frm->format));
    }
    trace_step("    dec freed", dec->name);
    return r == 0 && out_fmt == hw_fmt;
}

#ifdef _WIN32
struct D3D12DecodeProbe {
    bool supported = false;
    std::uint32_t max_w = 0;
    std::uint32_t max_h = 0;
};

D3D12DecodeProbe probe_d3d12_decode_profile(AVBufferRef* d3d12_ref,
                                            GUID profile_guid,
                                            DXGI_FORMAT fmt) {
    D3D12DecodeProbe out{};
    if (d3d12_ref == nullptr) {
        return out;
    }
    auto* hw = reinterpret_cast<AVHWDeviceContext*>(d3d12_ref->data);
    auto* d12 = static_cast<AVD3D12VADeviceContext*>(hw->hwctx);
    if (d12 == nullptr || d12->video_device == nullptr) {
        return out;
    }
    D3D12_FEATURE_DATA_VIDEO_DECODE_SUPPORT s{};
    s.NodeIndex = 0;
    s.Configuration.DecodeProfile = profile_guid;
    s.Configuration.BitstreamEncryption = D3D12_BITSTREAM_ENCRYPTION_TYPE_NONE;
    s.Configuration.InterlaceType = D3D12_VIDEO_FRAME_CODED_INTERLACE_TYPE_NONE;
    s.Width = 1920;
    s.Height = 1080;
    s.DecodeFormat = fmt;
    s.FrameRate = DXGI_RATIONAL{60, 1};
    s.BitRate = 50'000'000;
    if (FAILED(d12->video_device->CheckFeatureSupport(
            D3D12_FEATURE_VIDEO_DECODE_SUPPORT, &s, sizeof(s))) ||
        (s.SupportFlags & D3D12_VIDEO_DECODE_SUPPORT_FLAG_SUPPORTED) == 0) {
        return out;
    }
    out.supported = true;
    static constexpr std::array<std::pair<std::uint32_t, std::uint32_t>, 7> kSizes = {{
        {1920U, 1080U},
        {3840U, 2160U},
        {4096U, 2160U},
        {4096U, 4096U},
        {7680U, 4320U},
        {8192U, 4320U},
        {8192U, 8192U},
    }};
    for (const auto& sz : kSizes) {
        D3D12_FEATURE_DATA_VIDEO_DECODE_SUPPORT q = s;
        q.Width = sz.first;
        q.Height = sz.second;
        q.SupportFlags = D3D12_VIDEO_DECODE_SUPPORT_FLAG_NONE;
        if (SUCCEEDED(d12->video_device->CheckFeatureSupport(
                D3D12_FEATURE_VIDEO_DECODE_SUPPORT, &q, sizeof(q))) &&
            (q.SupportFlags & D3D12_VIDEO_DECODE_SUPPORT_FLAG_SUPPORTED) != 0) {
            out.max_w = sz.first;
            out.max_h = sz.second;
        }
    }
    return out;
}
#endif

void probe_constraints_max_dims(AVBufferRef* hw_dev,
                                std::uint32_t& out_w,
                                std::uint32_t& out_h) {
    if (hw_dev == nullptr) {
        return;
    }
    AVHWFramesConstraints* c = av_hwdevice_get_hwframe_constraints(hw_dev, nullptr);
    if (c == nullptr) {
        return;
    }
    if (c->max_width > 0 && c->max_width < 65536) {
        out_w = std::max(out_w, static_cast<std::uint32_t>(c->max_width));
    }
    if (c->max_height > 0 && c->max_height < 65536) {
        out_h = std::max(out_h, static_cast<std::uint32_t>(c->max_height));
    }
    av_hwframe_constraints_free(&c);
}

void push_unique(std::vector<std::string>& dst, std::string_view v) {
    if (std::find(dst.begin(), dst.end(), v) == dst.end()) {
        dst.emplace_back(v);
    }
}

void probe_max_encode_dims(const AVCodec* enc,
                           AVBufferRef* hw_dev,
                           const EncSpec& spec,
                           AVPixelFormat sw_fmt,
                           std::uint32_t& max_w,
                           std::uint32_t& max_h) {
    static constexpr std::array<std::pair<int, int>, 6> kResolutions = {{
        {1920, 1080},
        {3840, 2160},
        {4096, 2160},
        {4096, 4096},
        {7680, 4320},
        {8192, 8192},
    }};
    const bool is_compute_enc = (std::string_view(spec.encoder_name) == "prores_ks_vulkan");
    // MV-HEVC NVENC deadlocks inside ff_nvenc_encode_close if closed without encoding a frame.
    const bool need_frame_for_close = (spec.av_profile == AV_PROFILE_HEVC_MULTIVIEW_MAIN);
    max_w = kProbeDim;
    max_h = kProbeDim;
    for (const auto& r : kResolutions) {
        if (is_compute_enc && r.first > 4096) {
            break;
        }
        EncSpec quick = spec;
        quick.pool_size = 1;
        trace_step("    try max_dim", std::to_string(r.first) + "x" + std::to_string(r.second));
        auto attempt = try_open_and_encode(
            enc, hw_dev, quick, sw_fmt, r.first, r.second, need_frame_for_close);
        if (attempt.ok) {
            max_w = static_cast<std::uint32_t>(r.first);
            max_h = static_cast<std::uint32_t>(r.second);
        } else if (r.first >= 7680) {
            break;
        }
    }
}

std::pair<std::uint32_t, bool> probe_concurrent_session_limit(const AVCodec* enc,
                                                              AVBufferRef* hw_dev,
                                                              const EncSpec& spec,
                                                              AVPixelFormat sw_fmt,
                                                              int probe_w,
                                                              int probe_h) {
    // Compute shader encoders (prores_ks_vulkan) have no fixed-function session ceiling; verify 2
    // concurrent pipelines without recompiling 16 Vulkan compute shaders.
    const bool is_compute_enc = (std::string_view(spec.encoder_name) == "prores_ks_vulkan");
    const std::uint32_t cap = is_compute_enc ? 2U : kMaxSessionProbeCap;
    std::vector<CodecCtxPtr> active;
    active.reserve(cap);
    for (std::uint32_t i = 0; i < cap; ++i) {
        CodecCtxPtr opened;
        EncSpec lightweight = spec;
        lightweight.pool_size = 2;
        auto attempt = try_open_and_encode(
            enc, hw_dev, lightweight, sw_fmt, probe_w, probe_h, false, &opened);
        if (!attempt.ok || !opened) {
            return {static_cast<std::uint32_t>(active.size()), false};
        }
        active.push_back(std::move(opened));
    }
    return {kMaxSessionProbeCap, true};
}

struct RowDef {
    const char* key;
    const char* label;
    const char* codec;
    const char* profile;
    std::uint8_t bit_depth;
    const char* chroma;
    AVCodecID codec_id;
    int av_profile;
    AVPixelFormat sw_pkt_pix_fmt;
#ifdef _WIN32
    std::optional<GUID> d3d12_decode_guid;
    DXGI_FORMAT d3d12_decode_dxgi_fmt;
#endif
};

AVBufferRef* resolve_dev(const AdapterHwContexts& hw, AVHWDeviceType t) {
    switch (t) {
        case AV_HWDEVICE_TYPE_D3D12VA: return hw.d3d12.get();
        case AV_HWDEVICE_TYPE_D3D11VA: return hw.d3d11.get();
        case AV_HWDEVICE_TYPE_CUDA: return hw.cuda.get();
        case AV_HWDEVICE_TYPE_QSV: return hw.qsv.get();
        case AV_HWDEVICE_TYPE_AMF: return hw.amf.get();
        case AV_HWDEVICE_TYPE_VULKAN: return hw.vulkan.get();
        default: return nullptr;
    }
}

const char* dev_type_tag(AVHWDeviceType t) {
    switch (t) {
        case AV_HWDEVICE_TYPE_D3D12VA: return "d3d12va";
        case AV_HWDEVICE_TYPE_D3D11VA: return "d3d11va";
        case AV_HWDEVICE_TYPE_CUDA: return "cuda";
        case AV_HWDEVICE_TYPE_QSV: return "qsv";
        case AV_HWDEVICE_TYPE_AMF: return "amf";
        case AV_HWDEVICE_TYPE_VULKAN: return "vulkan";
        default: return "unknown";
    }
}

std::vector<EncSpec> encoder_candidates_for(std::string_view key, std::uint32_t vendor_id) {
    std::vector<EncSpec> out;
    const bool is_nv = vendor_id == 0x10DEU;
    const bool is_intel = vendor_id == 0x8086U;
    const bool is_amd = vendor_id == 0x1002U;

    if (key == "h264_high_8_420") {
        if (is_nv) {
            out.push_back({"h264_nvenc", "d3d11", AV_PIX_FMT_D3D11, {AV_PIX_FMT_NV12}, "high",
                           AV_PROFILE_H264_HIGH, true, 4});
            out.push_back({"h264_nvenc", "cuda", AV_PIX_FMT_CUDA, {AV_PIX_FMT_NV12}, "high",
                           AV_PROFILE_H264_HIGH, true, 4});
        }
        if (is_intel) {
            out.push_back({"h264_qsv", "qsv", AV_PIX_FMT_QSV, {AV_PIX_FMT_NV12}, "high",
                           AV_PROFILE_H264_HIGH, true, 8});
        }
        if (is_amd) {
            out.push_back({"h264_amf", "d3d11", AV_PIX_FMT_D3D11, {AV_PIX_FMT_NV12}, "high",
                           AV_PROFILE_H264_HIGH, true, 4});
        }
        out.push_back({"h264_d3d12va", "d3d12", AV_PIX_FMT_D3D12, {AV_PIX_FMT_NV12}, nullptr,
                       AV_PROFILE_H264_HIGH, true, 4});
        out.push_back({"h264_vulkan", "vulkan", AV_PIX_FMT_VULKAN, {AV_PIX_FMT_NV12}, nullptr,
                       AV_PROFILE_H264_HIGH, true, 4});
    } else if (key == "h264_high10_422") {
        if (is_nv) {
            out.push_back({"h264_nvenc", "d3d11", AV_PIX_FMT_D3D11,
                           {AV_PIX_FMT_P210, AV_PIX_FMT_P010}, "high422", AV_PROFILE_UNKNOWN, true, 4});
            out.push_back({"h264_nvenc", "cuda", AV_PIX_FMT_CUDA,
                           {AV_PIX_FMT_P210, AV_PIX_FMT_P010}, "high422", AV_PROFILE_UNKNOWN, true, 4});
            out.push_back({"h264_nvenc", "d3d11", AV_PIX_FMT_D3D11, {AV_PIX_FMT_P010}, "high10",
                           AV_PROFILE_UNKNOWN, true, 4});
            out.push_back({"h264_nvenc", "cuda", AV_PIX_FMT_CUDA, {AV_PIX_FMT_P010}, "high10",
                           AV_PROFILE_UNKNOWN, true, 4});
        }
    } else if (key == "hevc_main_8_420") {
        if (is_nv) {
            out.push_back({"hevc_nvenc", "d3d11", AV_PIX_FMT_D3D11, {AV_PIX_FMT_NV12}, "main",
                           AV_PROFILE_HEVC_MAIN, true, 4});
            out.push_back({"hevc_nvenc", "cuda", AV_PIX_FMT_CUDA, {AV_PIX_FMT_NV12}, "main",
                           AV_PROFILE_HEVC_MAIN, true, 4});
        }
        if (is_intel) {
            out.push_back({"hevc_qsv", "qsv", AV_PIX_FMT_QSV, {AV_PIX_FMT_NV12}, "main",
                           AV_PROFILE_HEVC_MAIN, true, 8});
        }
        if (is_amd) {
            out.push_back({"hevc_amf", "d3d11", AV_PIX_FMT_D3D11, {AV_PIX_FMT_NV12}, "main",
                           AV_PROFILE_HEVC_MAIN, true, 4});
        }
        out.push_back({"hevc_d3d12va", "d3d12", AV_PIX_FMT_D3D12, {AV_PIX_FMT_NV12}, nullptr,
                       AV_PROFILE_HEVC_MAIN, true, 4});
        out.push_back({"hevc_vulkan", "vulkan", AV_PIX_FMT_VULKAN, {AV_PIX_FMT_NV12}, nullptr,
                       AV_PROFILE_HEVC_MAIN, true, 4});
    } else if (key == "hevc_main10_420") {
        if (is_nv) {
            out.push_back({"hevc_nvenc", "d3d11", AV_PIX_FMT_D3D11, {AV_PIX_FMT_P010}, "main10",
                           AV_PROFILE_HEVC_MAIN_10, true, 4});
            out.push_back({"hevc_nvenc", "cuda", AV_PIX_FMT_CUDA, {AV_PIX_FMT_P010}, "main10",
                           AV_PROFILE_HEVC_MAIN_10, true, 4});
        }
        if (is_intel) {
            out.push_back({"hevc_qsv", "qsv", AV_PIX_FMT_QSV, {AV_PIX_FMT_P010}, "main10",
                           AV_PROFILE_HEVC_MAIN_10, true, 8});
        }
        if (is_amd) {
            out.push_back({"hevc_amf", "d3d11", AV_PIX_FMT_D3D11, {AV_PIX_FMT_P010}, "main10",
                           AV_PROFILE_HEVC_MAIN_10, true, 4});
        }
        out.push_back({"hevc_d3d12va", "d3d12", AV_PIX_FMT_D3D12, {AV_PIX_FMT_P010}, nullptr,
                       AV_PROFILE_HEVC_MAIN_10, true, 4});
        out.push_back({"hevc_vulkan", "vulkan", AV_PIX_FMT_VULKAN, {AV_PIX_FMT_P010}, nullptr,
                       AV_PROFILE_HEVC_MAIN_10, true, 4});
    } else if (key == "hevc_rext_422_10") {
        if (is_nv) {
            out.push_back({"hevc_nvenc", "d3d11", AV_PIX_FMT_D3D11, {AV_PIX_FMT_P210}, "rext",
                           AV_PROFILE_UNKNOWN, true, 4});
            out.push_back({"hevc_nvenc", "cuda", AV_PIX_FMT_CUDA, {AV_PIX_FMT_P210}, "rext",
                           AV_PROFILE_UNKNOWN, true, 4});
        }
        if (is_intel) {
            out.push_back({"hevc_qsv", "qsv", AV_PIX_FMT_QSV, {AV_PIX_FMT_Y210}, nullptr,
                           AV_PROFILE_UNKNOWN, true, 8});
        }
    } else if (key == "hevc_rext_444_8") {
        if (is_nv) {
            out.push_back({"hevc_nvenc", "d3d11", AV_PIX_FMT_D3D11,
                           {AV_PIX_FMT_NV24, AV_PIX_FMT_YUV444P, AV_PIX_FMT_BGRA}, "rext",
                           AV_PROFILE_UNKNOWN, true, 4});
            out.push_back({"hevc_nvenc", "cuda", AV_PIX_FMT_CUDA,
                           {AV_PIX_FMT_NV24, AV_PIX_FMT_YUV444P, AV_PIX_FMT_BGRA}, "rext",
                           AV_PROFILE_UNKNOWN, true, 4});
        }
        if (is_intel) {
            out.push_back({"hevc_qsv", "qsv", AV_PIX_FMT_QSV, {AV_PIX_FMT_VUYX, AV_PIX_FMT_BGRA},
                           nullptr, AV_PROFILE_UNKNOWN, true, 8});
        }
    } else if (key == "hevc_rext_444_10") {
        if (is_nv) {
            out.push_back({"hevc_nvenc", "d3d11", AV_PIX_FMT_D3D11,
                           {AV_PIX_FMT_P410, AV_PIX_FMT_X2RGB10, AV_PIX_FMT_YUV444P16}, "rext",
                           AV_PROFILE_UNKNOWN, true, 4});
            out.push_back({"hevc_nvenc", "cuda", AV_PIX_FMT_CUDA,
                           {AV_PIX_FMT_P410, AV_PIX_FMT_X2RGB10, AV_PIX_FMT_YUV444P16}, "rext",
                           AV_PROFILE_UNKNOWN, true, 4});
        }
        if (is_intel) {
            out.push_back({"hevc_qsv", "qsv", AV_PIX_FMT_QSV,
                           {AV_PIX_FMT_XV30, AV_PIX_FMT_X2RGB10}, nullptr, AV_PROFILE_UNKNOWN, true,
                           8});
        }
    } else if (key == "mv_hevc") {
        if (is_nv) {
            out.push_back({"hevc_nvenc", "d3d11", AV_PIX_FMT_D3D11, {AV_PIX_FMT_NV12},
                           "mv", AV_PROFILE_HEVC_MULTIVIEW_MAIN, true, 4});
            out.push_back({"hevc_nvenc", "cuda", AV_PIX_FMT_CUDA, {AV_PIX_FMT_NV12}, "mv",
                           AV_PROFILE_HEVC_MULTIVIEW_MAIN, true, 4});
        }
    } else if (key == "av1_main_8_420") {
        if (is_nv) {
            out.push_back({"av1_nvenc", "d3d11", AV_PIX_FMT_D3D11, {AV_PIX_FMT_NV12}, nullptr,
                           AV_PROFILE_AV1_MAIN, true, 4});
            out.push_back({"av1_nvenc", "cuda", AV_PIX_FMT_CUDA, {AV_PIX_FMT_NV12}, nullptr,
                           AV_PROFILE_AV1_MAIN, true, 4});
        }
        if (is_intel) {
            out.push_back({"av1_qsv", "qsv", AV_PIX_FMT_QSV, {AV_PIX_FMT_NV12}, nullptr,
                           AV_PROFILE_AV1_MAIN, true, 8});
        }
        if (is_amd) {
            out.push_back({"av1_amf", "d3d11", AV_PIX_FMT_D3D11, {AV_PIX_FMT_NV12}, nullptr,
                           AV_PROFILE_AV1_MAIN, true, 4});
        }
        out.push_back({"av1_d3d12va", "d3d12", AV_PIX_FMT_D3D12, {AV_PIX_FMT_NV12}, nullptr,
                       AV_PROFILE_AV1_MAIN, true, 4});
        out.push_back({"av1_vulkan", "vulkan", AV_PIX_FMT_VULKAN, {AV_PIX_FMT_NV12}, nullptr,
                       AV_PROFILE_AV1_MAIN, true, 4});
    } else if (key == "av1_main_10_420") {
        if (is_nv) {
            out.push_back({"av1_nvenc", "d3d11", AV_PIX_FMT_D3D11, {AV_PIX_FMT_P010}, nullptr,
                           AV_PROFILE_AV1_MAIN, true, 4});
            out.push_back({"av1_nvenc", "cuda", AV_PIX_FMT_CUDA, {AV_PIX_FMT_P010}, nullptr,
                           AV_PROFILE_AV1_MAIN, true, 4});
        }
        if (is_intel) {
            out.push_back({"av1_qsv", "qsv", AV_PIX_FMT_QSV, {AV_PIX_FMT_P010}, nullptr,
                           AV_PROFILE_AV1_MAIN, true, 8});
        }
        if (is_amd) {
            out.push_back({"av1_amf", "d3d11", AV_PIX_FMT_D3D11, {AV_PIX_FMT_P010}, nullptr,
                           AV_PROFILE_AV1_MAIN, true, 4});
        }
        out.push_back({"av1_d3d12va", "d3d12", AV_PIX_FMT_D3D12, {AV_PIX_FMT_P010}, nullptr,
                       AV_PROFILE_AV1_MAIN, true, 4});
        out.push_back({"av1_vulkan", "vulkan", AV_PIX_FMT_VULKAN, {AV_PIX_FMT_P010}, nullptr,
                       AV_PROFILE_AV1_MAIN, true, 4});
    } else if (key == "vp9_profile0_8_420") {
        if (is_intel) {
            out.push_back({"vp9_qsv", "qsv", AV_PIX_FMT_QSV, {AV_PIX_FMT_NV12}, nullptr,
                           AV_PROFILE_VP9_0, true, 8});
        }
    } else if (key == "vp9_profile2_10_420") {
        if (is_intel) {
            out.push_back({"vp9_qsv", "qsv", AV_PIX_FMT_QSV, {AV_PIX_FMT_P010}, nullptr,
                           AV_PROFILE_VP9_2, true, 8});
        }
    } else if (key == "prores") {
        out.push_back({"prores_ks_vulkan", "vulkan", AV_PIX_FMT_VULKAN,
                       {AV_PIX_FMT_YUV422P10LE, AV_PIX_FMT_P210}, "hq",
                       AV_PROFILE_PRORES_HQ, true, 4});
    }
    return out;
}

const std::unordered_map<std::string, std::vector<std::uint8_t>>& shared_sw_probe_packets() {
    static const auto* const kPackets = new std::unordered_map<std::string, std::vector<std::uint8_t>>([] {
        trace_step("make_sw_probe_packet start");
        std::unordered_map<std::string, std::vector<std::uint8_t>> m;
        m["h264_high_8_420"] = make_sw_probe_packet(AV_CODEC_ID_H264, AV_PIX_FMT_YUV420P);
        m["av1_main_8_420"] = make_sw_probe_packet(AV_CODEC_ID_AV1, AV_PIX_FMT_YUV420P);
        m["av1_main_10_420"] = make_sw_probe_packet(AV_CODEC_ID_AV1, AV_PIX_FMT_YUV420P10LE);
        m["vp9_profile0_8_420"] = make_sw_probe_packet(AV_CODEC_ID_VP9, AV_PIX_FMT_YUV420P);
        m["vp9_profile2_10_420"] =
            make_sw_probe_packet(AV_CODEC_ID_VP9, AV_PIX_FMT_YUV420P10LE, AV_PROFILE_VP9_2);
        m["mpeg2_main"] = make_sw_probe_packet(AV_CODEC_ID_MPEG2VIDEO, AV_PIX_FMT_YUV420P);
        m["prores"] = make_sw_probe_packet(
            AV_CODEC_ID_PRORES, AV_PIX_FMT_YUV422P10LE, AV_PROFILE_PRORES_HQ);
        trace_step("make_sw_probe_packet end");
        return m;
    }());
    return *kPackets;
}

}  // namespace

Result<AdapterCodecReport> probe_adapter_codecs(const AdapterProbeTarget& target) {
    QuietFfmpegLog quiet_log;
    ScopedRedirectDriverStdout suppress_driver_stdout;

    AdapterCodecReport report;
    report.vendor_id = target.vendor_id;
    report.device_id = target.device_id;
    report.luid = target.luid;
    report.name = target.name;
    report.backend = target.backend;
    report.driver = target.driver;
    report.is_warp = target.is_warp;
    report.cached = false;

    const AdapterHwContexts hw = open_adapter_hw_contexts(target);
    trace_step("hw_contexts_ready",
               "d3d12=" + std::to_string(static_cast<bool>(hw.d3d12)) +
                   " d3d11=" + std::to_string(static_cast<bool>(hw.d3d11)) +
                   " cuda=" + std::to_string(static_cast<bool>(hw.cuda)) +
                   " qsv=" + std::to_string(static_cast<bool>(hw.qsv)) +
                   " vk=" + std::to_string(static_cast<bool>(hw.vulkan)));

    // Copy shared software-encoded probe bitstreams (256x256, computed once per process).
    std::unordered_map<std::string, std::vector<std::uint8_t>> pkt_cache;
    if (!target.is_warp) {
        pkt_cache = shared_sw_probe_packets();
    }

    static const std::array<RowDef, 16> kRows = {{
        {"h264_high_8_420", "H.264 High 8-bit 4:2:0", "h264", "High", 8, "4:2:0",
         AV_CODEC_ID_H264, AV_PROFILE_H264_HIGH, AV_PIX_FMT_YUV420P
#ifdef _WIN32
         , D3D12_VIDEO_DECODE_PROFILE_H264, DXGI_FORMAT_NV12
#endif
        },
        {"h264_high10_422", "H.264 High 10 / High 4:2:2 10-bit", "h264", "High 10 / High 4:2:2",
         10, "4:2:2", AV_CODEC_ID_H264, AV_PROFILE_H264_HIGH_422, AV_PIX_FMT_YUV422P10LE
#ifdef _WIN32
         , std::nullopt, DXGI_FORMAT_P010
#endif
        },
        {"hevc_main_8_420", "HEVC Main 8-bit 4:2:0", "hevc", "Main", 8, "4:2:0",
         AV_CODEC_ID_HEVC, AV_PROFILE_HEVC_MAIN, AV_PIX_FMT_YUV420P
#ifdef _WIN32
         , D3D12_VIDEO_DECODE_PROFILE_HEVC_MAIN, DXGI_FORMAT_NV12
#endif
        },
        {"hevc_main10_420", "HEVC Main 10 4:2:0", "hevc", "Main 10", 10, "4:2:0",
         AV_CODEC_ID_HEVC, AV_PROFILE_HEVC_MAIN_10, AV_PIX_FMT_YUV420P10LE
#ifdef _WIN32
         , D3D12_VIDEO_DECODE_PROFILE_HEVC_MAIN10, DXGI_FORMAT_P010
#endif
        },
        {"hevc_rext_422_10", "HEVC 4:2:2 10-bit", "hevc", "Main 4:2:2 10", 10, "4:2:2",
         AV_CODEC_ID_HEVC, AV_PROFILE_HEVC_REXT, AV_PIX_FMT_YUV422P10LE
#ifdef _WIN32
         , D3D12_VIDEO_DECODE_PROFILE_HEVC_MAIN10_422, DXGI_FORMAT_Y210
#endif
        },
        {"hevc_rext_444_8", "HEVC 4:4:4 8-bit", "hevc", "Main 4:4:4", 8, "4:4:4",
         AV_CODEC_ID_HEVC, AV_PROFILE_HEVC_REXT, AV_PIX_FMT_YUV444P
#ifdef _WIN32
         , D3D12_VIDEO_DECODE_PROFILE_HEVC_MAIN_444, DXGI_FORMAT_AYUV
#endif
        },
        {"hevc_rext_444_10", "HEVC 4:4:4 10-bit", "hevc", "Main 4:4:4 10", 10, "4:4:4",
         AV_CODEC_ID_HEVC, AV_PROFILE_HEVC_REXT, AV_PIX_FMT_YUV444P10LE
#ifdef _WIN32
         , D3D12_VIDEO_DECODE_PROFILE_HEVC_MAIN10_444, DXGI_FORMAT_Y410
#endif
        },
        {"mv_hevc", "MV-HEVC (stereo, spatial)", "mv-hevc", "Multiview Main", 8, "stereo-4:2:0",
         AV_CODEC_ID_HEVC, AV_PROFILE_HEVC_MULTIVIEW_MAIN, AV_PIX_FMT_YUV420P
#ifdef _WIN32
         , std::nullopt, DXGI_FORMAT_NV12
#endif
        },
        {"av1_main_8_420", "AV1 Main 8-bit 4:2:0", "av1", "Main", 8, "4:2:0",
         AV_CODEC_ID_AV1, AV_PROFILE_AV1_MAIN, AV_PIX_FMT_YUV420P
#ifdef _WIN32
         , D3D12_VIDEO_DECODE_PROFILE_AV1_PROFILE0, DXGI_FORMAT_NV12
#endif
        },
        {"av1_main_10_420", "AV1 Main 10 4:2:0", "av1", "Main 10", 10, "4:2:0",
         AV_CODEC_ID_AV1, AV_PROFILE_AV1_MAIN, AV_PIX_FMT_YUV420P10LE
#ifdef _WIN32
         , D3D12_VIDEO_DECODE_PROFILE_AV1_PROFILE0, DXGI_FORMAT_P010
#endif
        },
        {"vp9_profile0_8_420", "VP9 Profile 0 8-bit 4:2:0", "vp9", "Profile 0", 8, "4:2:0",
         AV_CODEC_ID_VP9, AV_PROFILE_VP9_0, AV_PIX_FMT_YUV420P
#ifdef _WIN32
         , D3D12_VIDEO_DECODE_PROFILE_VP9, DXGI_FORMAT_NV12
#endif
        },
        {"vp9_profile2_10_420", "VP9 Profile 2 10-bit 4:2:0", "vp9", "Profile 2", 10, "4:2:0",
         AV_CODEC_ID_VP9, AV_PROFILE_VP9_2, AV_PIX_FMT_YUV420P10LE
#ifdef _WIN32
         , D3D12_VIDEO_DECODE_PROFILE_VP9_10BIT_PROFILE2, DXGI_FORMAT_P010
#endif
        },
        {"mpeg2_main", "MPEG-2 Main 8-bit 4:2:0", "mpeg2", "Main", 8, "4:2:0",
         AV_CODEC_ID_MPEG2VIDEO, AV_PROFILE_MPEG2_MAIN, AV_PIX_FMT_YUV420P
#ifdef _WIN32
         , D3D12_VIDEO_DECODE_PROFILE_MPEG2, DXGI_FORMAT_NV12
#endif
        },
        {"vc1_advanced", "VC-1 Advanced 8-bit 4:2:0", "vc1", "Advanced", 8, "4:2:0",
         AV_CODEC_ID_VC1, AV_PROFILE_VC1_ADVANCED, AV_PIX_FMT_YUV420P
#ifdef _WIN32
         , D3D12_VIDEO_DECODE_PROFILE_VC1_D2010, DXGI_FORMAT_NV12
#endif
        },
        {"prores", "ProRes 422 Proxy to 4444 XQ", "prores", "Proxy..4444 XQ", 10, "4:2:2/4:4:4",
         AV_CODEC_ID_PRORES, AV_PROFILE_PRORES_HQ, AV_PIX_FMT_YUV422P10LE
#ifdef _WIN32
         , std::nullopt, DXGI_FORMAT_Y210
#endif
        },
        {"dnxhr", "DNxHR LB to 444", "dnxhr", "LB..444", 10, "4:2:2/4:4:4",
         AV_CODEC_ID_DNXHD, AV_PROFILE_DNXHR_HQX, AV_PIX_FMT_YUV422P10LE
#ifdef _WIN32
         , std::nullopt, DXGI_FORMAT_Y210
#endif
        },
    }};

    // Preferred backend order matching this Vulkan/DX12 adapter view cleanly.
    const bool prefer_vk = (target.backend.find("Vulkan") != std::string::npos);

    // Track measured session limit per primary encoder name so we open 16 sessions only once per family.
    std::unordered_map<std::string, std::pair<std::uint32_t, bool>> session_limit_cache;

    for (const auto& row : kRows) {
        HardwareCodecEntry entry;
        entry.codec_key = row.key;
        entry.label = row.label;
        entry.codec = row.codec;
        entry.profile = row.profile;
        entry.bit_depth = row.bit_depth;
        entry.chroma = row.chroma;

        if (target.is_warp) {
            entry.decode_backend = "none";
            entry.encode_backend = "none";
            entry.notes = "WARP software rasterizer has no fixed-function HW engine; uses CPU twins";
            report.entries.push_back(std::move(entry));
            continue;
        }

        // 1. Probe hardware encode first so HW encoders (e.g. HEVC 4:2:2 10-bit) can feed real
        // bitstreams into the decoder probe on this same adapter.
        const auto candidates = encoder_candidates_for(row.key, target.vendor_id);
        std::string primary_enc_name;
        const AVCodec* primary_enc = nullptr;
        AVBufferRef* primary_enc_dev = nullptr;
        EncSpec primary_spec{};
        AVPixelFormat primary_sw_fmt = AV_PIX_FMT_NONE;
        int primary_probe_w = kProbeDim;
        int primary_probe_h = kProbeDim;

        trace_step("row encode probe", row.key);
        for (const auto& spec : candidates) {
            const AVCodec* enc = avcodec_find_encoder_by_name(spec.encoder_name);
            if (enc == nullptr) {
                continue;
            }
            AVHWDeviceType needed_dev = AV_HWDEVICE_TYPE_NONE;
            switch (spec.hw_fmt) {
                case AV_PIX_FMT_D3D11: needed_dev = AV_HWDEVICE_TYPE_D3D11VA; break;
                case AV_PIX_FMT_D3D12: needed_dev = AV_HWDEVICE_TYPE_D3D12VA; break;
                case AV_PIX_FMT_CUDA: needed_dev = AV_HWDEVICE_TYPE_CUDA; break;
                case AV_PIX_FMT_QSV: needed_dev = AV_HWDEVICE_TYPE_QSV; break;
                case AV_PIX_FMT_VULKAN: needed_dev = AV_HWDEVICE_TYPE_VULKAN; break;
                default: break;
            }
            AVBufferRef* dev = resolve_dev(hw, needed_dev);
            if (dev == nullptr) {
                continue;
            }

            for (AVPixelFormat sw_fmt : spec.sw_fmts) {
                trace_step("  try enc 64", std::string(spec.encoder_name) + " (" + spec.surface_tag + ")");
                int tried_w = kProbeDim;
                int tried_h = kProbeDim;
                auto attempt = try_open_and_encode(
                    enc, dev, spec, sw_fmt, kProbeDim, kProbeDim, true);
                if (!attempt.ok && !attempt.sw_fmt_unsupported) {
                    trace_step("  try enc 256", std::string(spec.encoder_name) + " (" + spec.surface_tag + ")");
                    tried_w = kFallbackProbeDim;
                    tried_h = kFallbackProbeDim;
                    attempt = try_open_and_encode(
                        enc, dev, spec, sw_fmt, kFallbackProbeDim, kFallbackProbeDim, true);
                }
                if (attempt.ok) {
                    push_unique(entry.zero_copy_surface_types, spec.surface_tag);
                    if (!attempt.packet_bytes.empty() && pkt_cache.find(row.key) == pkt_cache.end()) {
                        pkt_cache[row.key] = std::move(attempt.packet_bytes);
                    }
                    const bool take_as_primary =
                        primary_enc_name.empty() ||
                        (prefer_vk && std::string_view(spec.surface_tag) == "vulkan") ||
                        (!prefer_vk && std::string_view(spec.surface_tag) == "d3d12" &&
                         std::string_view(primary_enc_name).find("_nvenc") == std::string_view::npos &&
                         std::string_view(primary_enc_name).find("_qsv") == std::string_view::npos);
                    if (take_as_primary) {
                        primary_enc_name = spec.encoder_name;
                        primary_enc = enc;
                        primary_enc_dev = dev;
                        primary_spec = spec;
                        primary_sw_fmt = sw_fmt;
                        primary_probe_w = tried_w;
                        primary_probe_h = tried_h;
                    }
                    break;
                }
            }
        }

        if (!primary_enc_name.empty()) {
            entry.encode_supported = true;
            entry.encode_backend = primary_enc_name;
            trace_step("  max_dims", primary_enc_name);
            probe_max_encode_dims(primary_enc, primary_enc_dev, primary_spec, primary_sw_fmt,
                                  entry.encode_max_width, entry.encode_max_height);
            const std::string limit_key = primary_enc_name + "@" + std::to_string(primary_probe_w);
            auto cache_it = session_limit_cache.find(limit_key);
            if (cache_it == session_limit_cache.end()) {
                trace_step("  session_limit", primary_enc_name);
                auto lim = probe_concurrent_session_limit(
                    primary_enc, primary_enc_dev, primary_spec, primary_sw_fmt,
                    primary_probe_w, primary_probe_h);
                session_limit_cache[limit_key] = lim;
                entry.session_limit = lim.first;
                entry.session_limit_open_ended = lim.second;
            } else {
                entry.session_limit = cache_it->second.first;
                entry.session_limit_open_ended = cache_it->second.second;
            }
        } else {
            entry.encode_backend = "none";
        }

        // 2. Probe hardware decode on this adapter (packet-driven + D3D12 Video caps).
        std::vector<AVHWDeviceType> dec_order;
        if (prefer_vk) {
            dec_order.push_back(AV_HWDEVICE_TYPE_VULKAN);
        }
        if (target.vendor_id == 0x8086U) {
            dec_order.push_back(AV_HWDEVICE_TYPE_QSV);
            dec_order.push_back(AV_HWDEVICE_TYPE_D3D12VA);
            dec_order.push_back(AV_HWDEVICE_TYPE_D3D11VA);
        } else if (target.vendor_id == 0x10DEU) {
            dec_order.push_back(AV_HWDEVICE_TYPE_D3D12VA);
            dec_order.push_back(AV_HWDEVICE_TYPE_CUDA);
            dec_order.push_back(AV_HWDEVICE_TYPE_D3D11VA);
        } else if (target.vendor_id == 0x1002U) {
            dec_order.push_back(AV_HWDEVICE_TYPE_AMF);
            dec_order.push_back(AV_HWDEVICE_TYPE_D3D12VA);
            dec_order.push_back(AV_HWDEVICE_TYPE_D3D11VA);
        } else {
            dec_order.push_back(AV_HWDEVICE_TYPE_D3D12VA);
            dec_order.push_back(AV_HWDEVICE_TYPE_D3D11VA);
        }
        if (!prefer_vk) {
            dec_order.push_back(AV_HWDEVICE_TYPE_VULKAN);
        }

        const AVCodec* sw_dec = avcodec_find_decoder(row.codec_id);
        const auto pkt_it = pkt_cache.find(row.key);
        const bool has_pkt = (pkt_it != pkt_cache.end() && !pkt_it->second.empty());

        for (AVHWDeviceType dt : dec_order) {
            // FFmpeg 9.1 prores_vulkan compute decoder deadlocks inside avcodec_free_context
            // on Windows NVIDIA/Intel Vulkan drivers (observed in standalone ffmpeg CLI too).
            // Skip probing Vulkan HW decode for ProRes; M2-13 gpu_compute + SW prores handle it.
            if (row.codec_id == AV_CODEC_ID_PRORES && dt == AV_HWDEVICE_TYPE_VULKAN) {
                continue;
            }
            AVBufferRef* dev = resolve_dev(hw, dt);
            if (dev == nullptr) {
                continue;
            }
            trace_step("  try dec", std::string(row.key) + " on " + dev_type_tag(dt));
            bool matched_dt = false;
            if (has_pkt && sw_dec != nullptr) {
                matched_dt = try_hw_decode_packet(sw_dec, dt, dev, pkt_it->second);
            }
            if (matched_dt) {
                trace_step("  matched_dt", dev_type_tag(dt));
                if (!entry.decode_supported) {
                    entry.decode_supported = true;
                    entry.decode_backend = dev_type_tag(dt);
                }
                probe_constraints_max_dims(dev, entry.decode_max_width, entry.decode_max_height);
                trace_step("  constraints_done", dev_type_tag(dt));
            }
        }

#ifdef _WIN32
        if (hw.d3d12 && row.d3d12_decode_guid.has_value()) {
            const auto d12_cap =
                probe_d3d12_decode_profile(hw.d3d12.get(), *row.d3d12_decode_guid, row.d3d12_decode_dxgi_fmt);
            if (d12_cap.supported) {
                if (!entry.decode_supported) {
                    entry.decode_supported = true;
                    entry.decode_backend = "d3d12va";
                }
                entry.decode_max_width = std::max(entry.decode_max_width, d12_cap.max_w);
                entry.decode_max_height = std::max(entry.decode_max_height, d12_cap.max_h);
            }
        }
#endif

        // Clamp / populate fallback decoder/encoder notes per EMAD §7.6.
        if (entry.decode_supported && entry.decode_max_width == 0) {
            entry.decode_max_width = 4096;
            entry.decode_max_height = 2160;
        }
        if (!entry.decode_supported) {
            if (std::string_view(row.codec) == "av1") {
                entry.notes = "HW decode unavailable on this path; SW fallback: libdav1d";
            } else if (std::string_view(row.codec) == "prores") {
                entry.notes =
                    "GPU compute split active (T4 entropy + prores_dequant/idct8x8/fdct8x8 WGSL); SW twin: FFmpeg prores; upstream prores_vulkan skipped (driver hang)";
            } else if (std::string_view(row.codec) == "dnxhr") {
                entry.notes =
                    "GPU compute split active (T4 entropy + dnx_dequant/idct8x8/fdct8x8 WGSL); SW twin: FFmpeg dnxhd";
            }
        }
        if (!entry.encode_supported) {
            if (std::string_view(row.codec) == "h264" && row.bit_depth == 8) {
                entry.notes += (entry.notes.empty() ? "" : "; ");
                entry.notes += "SW twin: libopenh264";
            } else if (std::string_view(row.codec) == "av1") {
                entry.notes += (entry.notes.empty() ? "" : "; ");
                entry.notes += "SW twin: libsvtav1";
            } else if (std::string_view(row.codec) == "prores") {
                entry.notes += (entry.notes.empty() ? "" : "; ");
                entry.notes += "SW twin: prores_ks";
            } else if (std::string_view(row.codec) == "dnxhr") {
                entry.notes += (entry.notes.empty() ? "" : "; ");
                entry.notes += "SW twin: dnxhd";
            }
        }

        report.entries.push_back(std::move(entry));
    }

    return Result<AdapterCodecReport>::ok(std::move(report));
}

}  // namespace umbra::media

#else  // !UMBRA_WITH_FFMPEG

namespace umbra::media {

Result<AdapterCodecReport> probe_adapter_codecs(const AdapterProbeTarget& /*target*/) {
    return Result<AdapterCodecReport>::fail(
        Status::Unsupported,
        "hardware codec session probe requires UMBRA_WITH_FFMPEG=ON (TASKS.md M2-10)");
}

}  // namespace umbra::media

#endif
