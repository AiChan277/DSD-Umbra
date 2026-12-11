// DSD Umbra — Multi-container, multi-codec video/audio encoder & muxer.
// Spec: docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md §6.3, §7.5 (M2-07) and ADR-0005.
#include "umbra/media_io.hpp"

#include <algorithm>
#include <array>
#include <cctype>
#include <cmath>
#include <cstring>
#include <filesystem>
#include <memory>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#if defined(UMBRA_WITH_FFMPEG)
#if defined(_MSC_VER)
#pragma warning(push, 0)
#endif
extern "C" {
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/audio_fifo.h>
#include <libavutil/avutil.h>
#include <libavutil/channel_layout.h>
#include <libavutil/dict.h>
#include <libavutil/mastering_display_metadata.h>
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

std::string to_lower_ascii(std::string_view s) {
    std::string out(s);
    for (char& ch : out) {
        ch = static_cast<char>(std::tolower(static_cast<unsigned char>(ch)));
    }
    return out;
}

struct FmtOutDeleter {
    void operator()(AVFormatContext* f) const noexcept {
        if (f != nullptr) {
            if (f->pb != nullptr &&
                (f->oformat == nullptr || (f->oformat->flags & AVFMT_NOFILE) == 0)) {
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

struct FifoDeleter {
    void operator()(AVAudioFifo* f) const noexcept {
        if (f != nullptr) {
            av_audio_fifo_free(f);
        }
    }
};

using OutFmtPtr = std::unique_ptr<AVFormatContext, FmtOutDeleter>;
using CodecPtr = std::unique_ptr<AVCodecContext, CodecDeleter>;
using PktPtr = std::unique_ptr<AVPacket, PktDeleter>;
using FramePtr = std::unique_ptr<AVFrame, FrameDeleter>;
using SwsPtr = std::unique_ptr<SwsContext, SwsDeleter>;
using SwrPtr = std::unique_ptr<SwrContext, SwrDeleter>;
using FifoPtr = std::unique_ptr<AVAudioFifo, FifoDeleter>;

const char* muxer_name_for_container(ContainerFormat c) {
    switch (c) {
        case ContainerFormat::Mp4: return "mp4";
        case ContainerFormat::Mov: return "mov";
        case ContainerFormat::Mkv: return "matroska";
        case ContainerFormat::Mxf: return "mxf";
    }
    return "mov";
}

AVColorPrimaries parse_primaries(std::string_view s) {
    const std::string l = to_lower_ascii(s);
    if (l == "bt2020" || l == "rec2020" || l == "rec2100") return AVCOL_PRI_BT2020;
    if (l == "smpte432" || l == "p3d65" || l == "p3-d65") return AVCOL_PRI_SMPTE432;
    if (l == "smpte170m" || l == "bt601") return AVCOL_PRI_SMPTE170M;
    if (l == "bt470bg") return AVCOL_PRI_BT470BG;
    return AVCOL_PRI_BT709;
}

AVColorTransferCharacteristic parse_transfer(std::string_view s) {
    const std::string l = to_lower_ascii(s);
    if (l == "smpte2084" || l == "pq") return AVCOL_TRC_SMPTE2084;
    if (l == "arib-std-b67" || l == "hlg") return AVCOL_TRC_ARIB_STD_B67;
    if (l == "iec61966-2-1" || l == "srgb") return AVCOL_TRC_IEC61966_2_1;
    if (l == "linear") return AVCOL_TRC_LINEAR;
    if (l == "smpte170m") return AVCOL_TRC_SMPTE170M;
    return AVCOL_TRC_BT709;
}

AVColorSpace parse_matrix(std::string_view s) {
    const std::string l = to_lower_ascii(s);
    if (l == "bt2020nc" || l == "bt2020") return AVCOL_SPC_BT2020_NCL;
    if (l == "smpte170m" || l == "bt601") return AVCOL_SPC_SMPTE170M;
    if (l == "bt470bg") return AVCOL_SPC_BT470BG;
    if (l == "gbr" || l == "rgb") return AVCOL_SPC_RGB;
    return AVCOL_SPC_BT709;
}

AVColorRange parse_range(std::string_view s) {
    const std::string l = to_lower_ascii(s);
    if (l == "pc" || l == "full") return AVCOL_RANGE_JPEG;
    return AVCOL_RANGE_MPEG;
}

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

struct ProResProfileInfo {
    int profile_id;
    const char* option_name;
    AVPixelFormat pix_fmt;
    std::uint32_t fourcc;
    std::string fourcc_str;
};

Result<ProResProfileInfo> resolve_prores_profile(std::string_view p) {
    const std::string l = to_lower_ascii(p);
    if (l == "apco" || l == "proxy") {
        return Result<ProResProfileInfo>::ok(
            {0, "proxy", AV_PIX_FMT_YUV422P10LE, MKTAG('a', 'p', 'c', 'o'), "apco"});
    }
    if (l == "apcs" || l == "lt") {
        return Result<ProResProfileInfo>::ok(
            {1, "lt", AV_PIX_FMT_YUV422P10LE, MKTAG('a', 'p', 'c', 's'), "apcs"});
    }
    if (l == "apcn" || l == "standard" || l == "422") {
        return Result<ProResProfileInfo>::ok(
            {2, "standard", AV_PIX_FMT_YUV422P10LE, MKTAG('a', 'p', 'c', 'n'), "apcn"});
    }
    if (l.empty() || l == "apch" || l == "hq") {
        return Result<ProResProfileInfo>::ok(
            {3, "hq", AV_PIX_FMT_YUV422P10LE, MKTAG('a', 'p', 'c', 'h'), "apch"});
    }
    if (l == "ap4h" || l == "4444") {
        return Result<ProResProfileInfo>::ok(
            {4, "4444", AV_PIX_FMT_YUV444P10LE, MKTAG('a', 'p', '4', 'h'), "ap4h"});
    }
    if (l == "ap4x" || l == "4444xq" || l == "4444 xq") {
        return Result<ProResProfileInfo>::ok(
            {5, "4444xq", AV_PIX_FMT_YUV444P10LE, MKTAG('a', 'p', '4', 'x'), "ap4x"});
    }
    return Result<ProResProfileInfo>::fail(
        Status::InvalidArgument, "unknown ProRes profile: " + std::string(p));
}

struct DnxhrProfileInfo {
    const char* option_name;
    std::string display_label;
    AVPixelFormat pix_fmt;
};

Result<DnxhrProfileInfo> resolve_dnxhr_profile(std::string_view p) {
    const std::string l = to_lower_ascii(p);
    if (l == "dnxhr_lb" || l == "lb") {
        return Result<DnxhrProfileInfo>::ok({"dnxhr_lb", "DNxHR LB", AV_PIX_FMT_YUV422P});
    }
    if (l == "dnxhr_sq" || l == "sq") {
        return Result<DnxhrProfileInfo>::ok({"dnxhr_sq", "DNxHR SQ", AV_PIX_FMT_YUV422P});
    }
    if (l == "dnxhr_hq" || l == "hq") {
        return Result<DnxhrProfileInfo>::ok({"dnxhr_hq", "DNxHR HQ", AV_PIX_FMT_YUV422P});
    }
    if (l.empty() || l == "dnxhr_hqx" || l == "hqx") {
        return Result<DnxhrProfileInfo>::ok({"dnxhr_hqx", "DNxHR HQX", AV_PIX_FMT_YUV422P10LE});
    }
    if (l == "dnxhr_444" || l == "444") {
        return Result<DnxhrProfileInfo>::ok({"dnxhr_444", "DNxHR 444", AV_PIX_FMT_YUV444P10LE});
    }
    return Result<DnxhrProfileInfo>::fail(
        Status::InvalidArgument, "unknown DNxHR profile: " + std::string(p));
}

bool codec_supports_pix_fmt(const AVCodec* codec, AVPixelFormat candidate) {
    const AVPixelFormat* fmts = nullptr;
    int count = 0;
    if (avcodec_get_supported_config(nullptr, codec, AV_CODEC_CONFIG_PIX_FORMAT, 0,
                                     reinterpret_cast<const void**>(&fmts), &count) < 0 ||
        fmts == nullptr || count <= 0) {
        return true;
    }
    for (int i = 0; i < count; ++i) {
        if (fmts[i] == candidate) {
            return true;
        }
    }
    return false;
}

AVPixelFormat choose_encoder_pix_fmt(const AVCodec* codec, std::uint8_t bit_depth) {
    const std::array<AVPixelFormat, 4> kPrefs10 = {
        AV_PIX_FMT_P010LE, AV_PIX_FMT_YUV420P10LE, AV_PIX_FMT_YUV422P10LE, AV_PIX_FMT_NV12};
    const std::array<AVPixelFormat, 4> kPrefs8 = {
        AV_PIX_FMT_NV12, AV_PIX_FMT_YUV420P, AV_PIX_FMT_YUV422P, AV_PIX_FMT_P010LE};

    if (bit_depth >= 10) {
        for (int i = 0; i < 3; ++i) {
            if (codec_supports_pix_fmt(codec, kPrefs10[i])) {
                return kPrefs10[i];
            }
        }
        return AV_PIX_FMT_NONE;
    }
    for (int i = 0; i < 3; ++i) {
        if (codec_supports_pix_fmt(codec, kPrefs8[i])) {
            return kPrefs8[i];
        }
    }
    return AV_PIX_FMT_YUV420P;
}

AVSampleFormat choose_audio_sample_fmt(const AVCodec* codec) {
    const AVSampleFormat* fmts = nullptr;
    int count = 0;
    if (avcodec_get_supported_config(nullptr, codec, AV_CODEC_CONFIG_SAMPLE_FORMAT, 0,
                                     reinterpret_cast<const void**>(&fmts), &count) >= 0 &&
        fmts != nullptr && count > 0) {
        constexpr std::array<AVSampleFormat, 4> kOrder = {
            AV_SAMPLE_FMT_FLTP, AV_SAMPLE_FMT_FLT, AV_SAMPLE_FMT_S32, AV_SAMPLE_FMT_S16};
        for (AVSampleFormat pref : kOrder) {
            for (int i = 0; i < count; ++i) {
                if (fmts[i] == pref) {
                    return pref;
                }
            }
        }
        return fmts[0];
    }
    return AV_SAMPLE_FMT_FLTP;
}

Status validate_container_and_codecs(const EncodeJobSpec& s, std::string& err_msg) {
    if (s.output_path.empty()) {
        err_msg = "output_path must not be empty";
        return Status::InvalidArgument;
    }
    if (s.width < 2 || s.height < 2 || (s.width % 2) != 0 || (s.height % 2) != 0) {
        err_msg = "width and height must be even integers >= 2";
        return Status::InvalidArgument;
    }
    if (s.fps_num <= 0 || s.fps_den <= 0) {
        err_msg = "fps_num and fps_den must be positive";
        return Status::InvalidArgument;
    }

    switch (s.container) {
        case ContainerFormat::Mp4: {
            if (s.video_codec == VideoEncodeCodec::ProRes ||
                s.video_codec == VideoEncodeCodec::Dnxhr ||
                s.video_codec == VideoEncodeCodec::Ffv1) {
                err_msg = "MP4 container supports H.264, HEVC, and AV1 (not ProRes/DNxHR/FFV1)";
                return Status::InvalidArgument;
            }
            if (s.audio_codec != AudioEncodeCodec::None &&
                s.audio_codec != AudioEncodeCodec::Aac) {
                err_msg = "MP4 container allows AAC audio only (PCM/FLAC/Opus disallowed, EMAD §6.3)";
                return Status::InvalidArgument;
            }
            break;
        }
        case ContainerFormat::Mov: {
            if (s.video_codec == VideoEncodeCodec::Av1 ||
                s.video_codec == VideoEncodeCodec::Ffv1) {
                err_msg = "MOV container supports ProRes, DNxHR, H.264, and HEVC (EMAD §6.3)";
                return Status::InvalidArgument;
            }
            if (s.audio_codec == AudioEncodeCodec::Flac ||
                s.audio_codec == AudioEncodeCodec::Opus) {
                err_msg = "MOV container allows PCM 16/24-bit and AAC audio only (EMAD §6.3)";
                return Status::InvalidArgument;
            }
            break;
        }
        case ContainerFormat::Mkv: {
            if (s.video_codec == VideoEncodeCodec::ProRes ||
                s.video_codec == VideoEncodeCodec::Dnxhr) {
                err_msg = "MKV container supports H.264, HEVC, AV1, and FFV1 (EMAD §6.3)";
                return Status::InvalidArgument;
            }
            break;
        }
        case ContainerFormat::Mxf: {
            if (s.video_codec != VideoEncodeCodec::Dnxhr) {
                err_msg = "MXF OP1a requires DNxHR/DNxHD video (EMAD §6.3)";
                return Status::InvalidArgument;
            }
            if (s.audio_codec != AudioEncodeCodec::None &&
                s.audio_codec != AudioEncodeCodec::Pcm24 &&
                s.audio_codec != AudioEncodeCodec::Pcm16) {
                err_msg = "MXF OP1a allows PCM audio only (EMAD §6.3)";
                return Status::InvalidArgument;
            }
            break;
        }
    }

    if (s.video_codec == VideoEncodeCodec::Hevc &&
        s.hw_preference == EncoderHwPreference::SoftwareOnly) {
        err_msg = "HEVC requires a hardware encoder; none available (no software fallback in v1)";
        return Status::Unsupported;
    }

    return Status::Ok;
}

void populate_mdm(AVMasteringDisplayMetadata& mdm, const HdrMetadataSpec& hdr) {
    std::memset(&mdm, 0, sizeof(mdm));
    if (hdr.has_mastering_display) {
        mdm.has_primaries = 1;
        // FFmpeg mastering display primaries follow RGB order index 0=R, 1=G, 2=B -> [x, y].
        mdm.display_primaries[0][0] = av_d2q(hdr.display_primaries_xy[0], 50000);
        mdm.display_primaries[0][1] = av_d2q(hdr.display_primaries_xy[1], 50000);
        mdm.display_primaries[1][0] = av_d2q(hdr.display_primaries_xy[2], 50000);
        mdm.display_primaries[1][1] = av_d2q(hdr.display_primaries_xy[3], 50000);
        mdm.display_primaries[2][0] = av_d2q(hdr.display_primaries_xy[4], 50000);
        mdm.display_primaries[2][1] = av_d2q(hdr.display_primaries_xy[5], 50000);
        mdm.white_point[0] = av_d2q(hdr.white_point_xy[0], 50000);
        mdm.white_point[1] = av_d2q(hdr.white_point_xy[1], 50000);
        mdm.has_luminance = 1;
        mdm.max_luminance = av_d2q(hdr.max_luminance, 10000);
        mdm.min_luminance = av_d2q(hdr.min_luminance, 10000);
    }
}

bool attach_hdr_side_data_to_codecpar(AVCodecParameters* cp, const HdrMetadataSpec& hdr) {
    if (hdr.has_mastering_display) {
        AVPacketSideData* sd = av_packet_side_data_new(
            &cp->coded_side_data, &cp->nb_coded_side_data, AV_PKT_DATA_MASTERING_DISPLAY_METADATA,
            sizeof(AVMasteringDisplayMetadata), 0);
        if (sd == nullptr) {
            return false;
        }
        auto* mdm = reinterpret_cast<AVMasteringDisplayMetadata*>(sd->data);
        populate_mdm(*mdm, hdr);
    }
    if (hdr.max_cll > 0 || hdr.max_fall > 0) {
        AVPacketSideData* cll = av_packet_side_data_new(
            &cp->coded_side_data, &cp->nb_coded_side_data, AV_PKT_DATA_CONTENT_LIGHT_LEVEL,
            sizeof(AVContentLightMetadata), 0);
        if (cll == nullptr) {
            return false;
        }
        auto* cm = reinterpret_cast<AVContentLightMetadata*>(cll->data);
        std::memset(cm, 0, sizeof(*cm));
        cm->MaxCLL = static_cast<unsigned>(hdr.max_cll);
        cm->MaxFALL = static_cast<unsigned>(hdr.max_fall);
    }
    return true;
}

void attach_hdr_side_data_to_frame(AVFrame* frame, const HdrMetadataSpec& hdr) {
    if (hdr.has_mastering_display) {
        if (AVFrameSideData* sd = av_frame_new_side_data(
                frame, AV_FRAME_DATA_MASTERING_DISPLAY_METADATA,
                sizeof(AVMasteringDisplayMetadata))) {
            populate_mdm(*reinterpret_cast<AVMasteringDisplayMetadata*>(sd->data), hdr);
        }
    }
    if (hdr.max_cll > 0 || hdr.max_fall > 0) {
        if (AVFrameSideData* sd = av_frame_new_side_data(
                frame, AV_FRAME_DATA_CONTENT_LIGHT_LEVEL, sizeof(AVContentLightMetadata))) {
            auto* cm = reinterpret_cast<AVContentLightMetadata*>(sd->data);
            std::memset(cm, 0, sizeof(*cm));
            cm->MaxCLL = static_cast<unsigned>(hdr.max_cll);
            cm->MaxFALL = static_cast<unsigned>(hdr.max_fall);
        }
    }
}

void configure_hw_or_sw_encoder_options(const EncodeJobSpec& spec,
                                        AVCodecContext* ctx,
                                        const char* enc_name) {
    const std::string name(safe_cstr(enc_name));
    const std::string prof = to_lower_ascii(spec.video_profile);

    if (spec.video_codec == VideoEncodeCodec::H264) {
        const std::string p = prof.empty() ? "high" : prof;
        if (name == "libopenh264") {
            (void)av_opt_set(ctx->priv_data, "profile", "high", 0);
        } else {
            (void)av_opt_set(ctx->priv_data, "profile", p.c_str(), 0);
        }
    } else if (spec.video_codec == VideoEncodeCodec::Hevc) {
        const std::string p =
            prof.empty() ? ((spec.bit_depth >= 10) ? "main10" : "main") : prof;
        (void)av_opt_set(ctx->priv_data, "profile", p.c_str(), 0);
    } else if (spec.video_codec == VideoEncodeCodec::Av1) {
        if (name == "libsvtav1") {
            (void)av_opt_set_int(ctx->priv_data, "preset", 8, 0);
            if (spec.bitrate_kbps > 0) {
                (void)av_opt_set(ctx->priv_data, "svtav1-params", "rc=1", 0);
            } else {
                const int crf = (spec.quality_crf > 0) ? static_cast<int>(spec.quality_crf) : 28;
                (void)av_opt_set_int(ctx->priv_data, "crf", crf, 0);
            }
        } else if (!prof.empty()) {
            (void)av_opt_set(ctx->priv_data, "profile", prof.c_str(), 0);
        }
    }

    if (spec.bitrate_kbps > 0) {
        ctx->bit_rate = static_cast<std::int64_t>(spec.bitrate_kbps) * 1000;
    } else if ((spec.video_codec == VideoEncodeCodec::H264 ||
                spec.video_codec == VideoEncodeCodec::Hevc ||
                spec.video_codec == VideoEncodeCodec::Av1) &&
               name != "libsvtav1") {
        // Ensure a sane default rate target for encoders (such as OpenH264 / MF) if unset.
        ctx->bit_rate = 8000000;
    }

    ctx->gop_size = (spec.gop_size > 0) ? static_cast<int>(spec.gop_size) : 24;
    ctx->max_b_frames = 0;  // Safe across all fixed-function encoders unless configured later (M2-11).
}

AVPixelFormat parse_src_pix_fmt(std::string_view fmt_name) {
    const std::string name(fmt_name);
    const AVPixelFormat pf = av_get_pix_fmt(name.c_str());
    if (pf != AV_PIX_FMT_NONE) {
        return pf;
    }
    if (name == "rgba32f") {
        return AV_PIX_FMT_RGBAF32LE;
    }
    return AV_PIX_FMT_NONE;
}

}  // namespace

struct MediaWriter::Impl {
    EncodeJobSpec spec;
    std::filesystem::path final_path;
    std::filesystem::path part_path;
    OutFmtPtr out_fmt;
    CodecPtr v_enc_ctx;
    AVStream* out_vs = nullptr;
    CodecPtr a_enc_ctx;
    AVStream* out_as = nullptr;
    SwsPtr sws;
    SwrPtr swr;
    FifoPtr a_fifo;
    FramePtr v_enc_frame;
    FramePtr v_src_frame;
    FramePtr a_enc_frame;
    PktPtr pkt;

    AVPixelFormat dst_pix_fmt = AV_PIX_FMT_NONE;
    AVPixelFormat cached_sws_src_fmt = AV_PIX_FMT_NONE;
    int cached_sws_src_w = 0;
    int cached_sws_src_h = 0;
    AVColorPrimaries pri = AVCOL_PRI_BT709;
    AVColorTransferCharacteristic trc = AVCOL_TRC_BT709;
    AVColorSpace spc = AVCOL_SPC_BT709;
    AVColorRange rng = AVCOL_RANGE_MPEG;

    EncodeSummary summary;
    std::int64_t next_v_pts = 0;
    std::int64_t next_a_pts = 0;
    bool finished = false;
    bool failed = false;

    ~Impl() {
        out_fmt.reset();
        if (!finished) {
            std::error_code ec;
            std::filesystem::remove(part_path, ec);
        }
    }

    Status drain_video(std::string& err_msg) {
        while (true) {
            const int rx = avcodec_receive_packet(v_enc_ctx.get(), pkt.get());
            if (rx == AVERROR(EAGAIN) || rx == AVERROR_EOF) {
                return Status::Ok;
            }
            if (rx < 0) {
                err_msg = ffmpeg_err("avcodec_receive_packet(video)", rx);
                return Status::EncodeError;
            }
            av_packet_rescale_ts(pkt.get(), v_enc_ctx->time_base, out_vs->time_base);
            pkt->stream_index = out_vs->index;
            const int wr = av_interleaved_write_frame(out_fmt.get(), pkt.get());
            av_packet_unref(pkt.get());
            if (wr < 0) {
                err_msg = ffmpeg_err("av_interleaved_write_frame(video)", wr);
                return Status::IoError;
            }
        }
    }

    Status encode_audio_chunk(int nb_samples, std::string& err_msg) {
        if (!a_enc_ctx || !a_fifo || out_as == nullptr) {
            return Status::Ok;
        }
        av_frame_unref(a_enc_frame.get());
        a_enc_frame->format = a_enc_ctx->sample_fmt;
        a_enc_frame->sample_rate = a_enc_ctx->sample_rate;
        a_enc_frame->nb_samples = nb_samples;
        if (const int cl = av_channel_layout_copy(&a_enc_frame->ch_layout, &a_enc_ctx->ch_layout);
            cl < 0) {
            err_msg = ffmpeg_err("av_channel_layout_copy(audio)", cl);
            return Status::Internal;
        }
        if (const int gb = av_frame_get_buffer(a_enc_frame.get(), 0); gb < 0) {
            err_msg = ffmpeg_err("av_frame_get_buffer(audio)", gb);
            return Status::OutOfMemory;
        }
        const int rd = av_audio_fifo_read(
            a_fifo.get(), reinterpret_cast<void**>(a_enc_frame->data), nb_samples);
        if (rd < nb_samples) {
            err_msg = "av_audio_fifo_read short read";
            return Status::Internal;
        }
        a_enc_frame->pts = next_a_pts;
        next_a_pts += nb_samples;
        if (const int sx = avcodec_send_frame(a_enc_ctx.get(), a_enc_frame.get()); sx < 0) {
            err_msg = ffmpeg_err("avcodec_send_frame(audio)", sx);
            return Status::EncodeError;
        }
        av_frame_unref(a_enc_frame.get());
        return drain_audio(err_msg);
    }

    Status drain_audio(std::string& err_msg) {
        if (!a_enc_ctx || out_as == nullptr) {
            return Status::Ok;
        }
        while (true) {
            const int rx = avcodec_receive_packet(a_enc_ctx.get(), pkt.get());
            if (rx == AVERROR(EAGAIN) || rx == AVERROR_EOF) {
                return Status::Ok;
            }
            if (rx < 0) {
                err_msg = ffmpeg_err("avcodec_receive_packet(audio)", rx);
                return Status::EncodeError;
            }
            av_packet_rescale_ts(pkt.get(), a_enc_ctx->time_base, out_as->time_base);
            pkt->stream_index = out_as->index;
            const int wr = av_interleaved_write_frame(out_fmt.get(), pkt.get());
            av_packet_unref(pkt.get());
            if (wr < 0) {
                err_msg = ffmpeg_err("av_interleaved_write_frame(audio)", wr);
                return Status::IoError;
            }
        }
    }
};

MediaWriter::MediaWriter(std::unique_ptr<Impl> impl) : impl_(std::move(impl)) {}
MediaWriter::~MediaWriter() = default;
MediaWriter::MediaWriter(MediaWriter&&) noexcept = default;
MediaWriter& MediaWriter::operator=(MediaWriter&&) noexcept = default;

Result<std::unique_ptr<MediaWriter>> MediaWriter::open(const EncodeJobSpec& spec) {
    std::string val_err;
    const Status vst = validate_container_and_codecs(spec, val_err);
    if (vst != Status::Ok) {
        return Result<std::unique_ptr<MediaWriter>>::fail(vst, val_err);
    }

    auto impl = std::make_unique<Impl>();
    impl->spec = spec;
    impl->final_path = std::filesystem::path(spec.output_path);
    if (!impl->final_path.parent_path().empty()) {
        std::error_code ec;
        std::filesystem::create_directories(impl->final_path.parent_path(), ec);
        if (ec) {
            return Result<std::unique_ptr<MediaWriter>>::fail(
                Status::IoError, "failed to create output directory: " + ec.message());
        }
    }
    impl->part_path = std::filesystem::path(spec.output_path + ".part");
    const std::string part_str = impl->part_path.string();

    AVFormatContext* raw_out = nullptr;
    const char* fmt_name = muxer_name_for_container(spec.container);
    if (const int err = avformat_alloc_output_context2(&raw_out, nullptr, fmt_name, part_str.c_str());
        err < 0 || raw_out == nullptr) {
        return Result<std::unique_ptr<MediaWriter>>::fail(
            Status::IoError, ffmpeg_err("avformat_alloc_output_context2", err));
    }
    impl->out_fmt.reset(raw_out);

    impl->pri = parse_primaries(spec.color_primaries);
    impl->trc = parse_transfer(spec.color_transfer);
    impl->spc = parse_matrix(spec.color_matrix);
    impl->rng = parse_range(spec.color_range);

    const AVRational fps{static_cast<int>(spec.fps_num), static_cast<int>(spec.fps_den)};
    const AVRational tb = av_inv_q(fps);

    // Resolve and open video encoder.
    const AVCodec* chosen_vcodec = nullptr;
    CodecPtr chosen_vctx;
    std::uint32_t container_fourcc = 0;
    std::string resolved_profile = spec.video_profile;
    std::string resolved_fourcc;
    bool used_hw = false;
    std::string notice;

    auto try_open_video_candidate = [&](const char* enc_name, AVPixelFormat pix_fmt,
                                        const char* opt_profile, int prores_prof_id) -> bool {
        const AVCodec* cand = avcodec_find_encoder_by_name(enc_name);
        if (cand == nullptr) {
            return false;
        }
        AVPixelFormat use_fmt = pix_fmt;
        if (use_fmt == AV_PIX_FMT_NONE) {
            use_fmt = choose_encoder_pix_fmt(cand, spec.bit_depth);
        }
        if (use_fmt == AV_PIX_FMT_NONE || !codec_supports_pix_fmt(cand, use_fmt)) {
            return false;
        }
        CodecPtr ctx(avcodec_alloc_context3(cand));
        if (!ctx) {
            return false;
        }
        ctx->width = static_cast<int>(spec.width);
        ctx->height = static_cast<int>(spec.height);
        ctx->pix_fmt = use_fmt;
        ctx->time_base = tb;
        ctx->framerate = fps;
        ctx->color_primaries = impl->pri;
        ctx->color_trc = impl->trc;
        ctx->colorspace = impl->spc;
        ctx->color_range = impl->rng;
        if ((impl->out_fmt->oformat->flags & AVFMT_GLOBALHEADER) != 0) {
            ctx->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
        }

        if (spec.video_codec == VideoEncodeCodec::ProRes && prores_prof_id >= 0) {
            ctx->profile = prores_prof_id;
            (void)av_opt_set(ctx->priv_data, "profile", opt_profile, 0);
            (void)av_opt_set(ctx->priv_data, "vendor", "apl0", 0);
        } else if (spec.video_codec == VideoEncodeCodec::Dnxhr && opt_profile != nullptr) {
            (void)av_opt_set(ctx->priv_data, "profile", opt_profile, 0);
        } else if (spec.video_codec == VideoEncodeCodec::Ffv1) {
            (void)av_opt_set(ctx->priv_data, "coder", "range_tab", 0);
            ctx->gop_size = 1;
        } else {
            configure_hw_or_sw_encoder_options(spec, ctx.get(), enc_name);
        }

        if (avcodec_open2(ctx.get(), cand, nullptr) < 0) {
            return false;
        }
        chosen_vcodec = cand;
        chosen_vctx = std::move(ctx);
        impl->dst_pix_fmt = use_fmt;
        used_hw = (cand->capabilities & AV_CODEC_CAP_HARDWARE) != 0;
        return true;
    };

    if (!spec.forced_encoder_name.empty()) {
        AVPixelFormat fixed_fmt = AV_PIX_FMT_NONE;
        const char* opt_prof = nullptr;
        int prores_id = -1;
        if (spec.video_codec == VideoEncodeCodec::ProRes) {
            auto pr = resolve_prores_profile(spec.video_profile);
            if (!pr.is_ok()) {
                return Result<std::unique_ptr<MediaWriter>>::fail(pr.status, pr.message);
            }
            fixed_fmt = pr.value.pix_fmt;
            opt_prof = pr.value.option_name;
            prores_id = pr.value.profile_id;
            container_fourcc = pr.value.fourcc;
            resolved_fourcc = pr.value.fourcc_str;
            resolved_profile = pr.value.fourcc_str;
        } else if (spec.video_codec == VideoEncodeCodec::Dnxhr) {
            auto dn = resolve_dnxhr_profile(spec.video_profile);
            if (!dn.is_ok()) {
                return Result<std::unique_ptr<MediaWriter>>::fail(dn.status, dn.message);
            }
            fixed_fmt = dn.value.pix_fmt;
            opt_prof = dn.value.option_name;
            resolved_profile = dn.value.display_label;
        } else if (spec.video_codec == VideoEncodeCodec::Ffv1) {
            fixed_fmt = (spec.bit_depth >= 10) ? AV_PIX_FMT_YUV422P10LE : AV_PIX_FMT_YUV420P;
        }
        if (!try_open_video_candidate(
                spec.forced_encoder_name.c_str(), fixed_fmt, opt_prof, prores_id)) {
            if (spec.video_codec == VideoEncodeCodec::Hevc) {
                return Result<std::unique_ptr<MediaWriter>>::fail(
                    Status::Unsupported,
                    "HEVC requires a hardware encoder; requested '" + spec.forced_encoder_name +
                        "' is not available");
            }
            return Result<std::unique_ptr<MediaWriter>>::fail(
                Status::Unsupported,
                "requested video encoder '" + spec.forced_encoder_name + "' is not available");
        }
    } else {
        switch (spec.video_codec) {
            case VideoEncodeCodec::ProRes: {
                auto pr = resolve_prores_profile(spec.video_profile);
                if (!pr.is_ok()) {
                    return Result<std::unique_ptr<MediaWriter>>::fail(pr.status, pr.message);
                }
                container_fourcc = pr.value.fourcc;
                resolved_fourcc = pr.value.fourcc_str;
                resolved_profile = pr.value.fourcc_str;
                if (!try_open_video_candidate(
                        "prores_ks", pr.value.pix_fmt, pr.value.option_name, pr.value.profile_id)) {
                    return Result<std::unique_ptr<MediaWriter>>::fail(
                        Status::EncodeError, "failed to open prores_ks encoder");
                }
                break;
            }
            case VideoEncodeCodec::Dnxhr: {
                auto dn = resolve_dnxhr_profile(spec.video_profile);
                if (!dn.is_ok()) {
                    return Result<std::unique_ptr<MediaWriter>>::fail(dn.status, dn.message);
                }
                resolved_profile = dn.value.display_label;
                if (!try_open_video_candidate("dnxhd", dn.value.pix_fmt, dn.value.option_name, -1)) {
                    return Result<std::unique_ptr<MediaWriter>>::fail(
                        Status::EncodeError,
                        "failed to open dnxhd encoder for " + dn.value.display_label);
                }
                break;
            }
            case VideoEncodeCodec::Ffv1: {
                const AVPixelFormat ff_fmt =
                    (spec.bit_depth >= 10) ? AV_PIX_FMT_YUV422P10LE : AV_PIX_FMT_YUV420P;
                resolved_profile = "archival";
                if (!try_open_video_candidate("ffv1", ff_fmt, nullptr, -1)) {
                    return Result<std::unique_ptr<MediaWriter>>::fail(
                        Status::EncodeError, "failed to open ffv1 encoder");
                }
                break;
            }
            case VideoEncodeCodec::H264: {
                if (spec.hw_preference != EncoderHwPreference::SoftwareOnly) {
                    constexpr std::array<const char*, 4> kHw = {
                        "h264_nvenc", "h264_qsv", "h264_amf", "h264_mf"};
                    for (const char* cname : kHw) {
                        if (try_open_video_candidate(cname, AV_PIX_FMT_NONE, nullptr, -1)) {
                            break;
                        }
                    }
                }
                if (!chosen_vctx) {
                    if (spec.hw_preference == EncoderHwPreference::RequireHardware ||
                        !spec.allow_sw_fallback) {
                        return Result<std::unique_ptr<MediaWriter>>::fail(
                            Status::Unsupported,
                            "H.264 requires a hardware encoder; none available");
                    }
                    if (!try_open_video_candidate("libopenh264", AV_PIX_FMT_YUV420P, nullptr, -1)) {
                        return Result<std::unique_ptr<MediaWriter>>::fail(
                            Status::Unsupported,
                            "no H.264 hardware encoder or libopenh264 fallback available");
                    }
                    if (spec.hw_preference != EncoderHwPreference::SoftwareOnly) {
                        notice = "H.264 hardware encoder unavailable; using libopenh264 software twin";
                    }
                }
                break;
            }
            case VideoEncodeCodec::Hevc: {
                constexpr std::array<const char*, 4> kHw = {
                    "hevc_nvenc", "hevc_qsv", "hevc_amf", "hevc_mf"};
                for (const char* cname : kHw) {
                    if (try_open_video_candidate(cname, AV_PIX_FMT_NONE, nullptr, -1)) {
                        break;
                    }
                }
                if (!chosen_vctx) {
                    return Result<std::unique_ptr<MediaWriter>>::fail(
                        Status::Unsupported,
                        "HEVC requires a hardware encoder; none available");
                }
                if (spec.container == ContainerFormat::Mov ||
                    spec.container == ContainerFormat::Mp4) {
                    container_fourcc = MKTAG('h', 'v', 'c', '1');
                    resolved_fourcc = "hvc1";
                }
                break;
            }
            case VideoEncodeCodec::Av1: {
                if (spec.hw_preference != EncoderHwPreference::SoftwareOnly) {
                    constexpr std::array<const char*, 4> kHw = {
                        "av1_nvenc", "av1_qsv", "av1_amf", "av1_mf"};
                    for (const char* cname : kHw) {
                        if (try_open_video_candidate(cname, AV_PIX_FMT_NONE, nullptr, -1)) {
                            break;
                        }
                    }
                }
                if (!chosen_vctx) {
                    if (spec.hw_preference == EncoderHwPreference::RequireHardware ||
                        !spec.allow_sw_fallback) {
                        return Result<std::unique_ptr<MediaWriter>>::fail(
                            Status::Unsupported,
                            "AV1 requires a hardware encoder; none available");
                    }
                    if (!try_open_video_candidate("libsvtav1", AV_PIX_FMT_NONE, nullptr, -1)) {
                        return Result<std::unique_ptr<MediaWriter>>::fail(
                            Status::Unsupported,
                            "no AV1 hardware encoder or libsvtav1 fallback available");
                    }
                    if (spec.hw_preference != EncoderHwPreference::SoftwareOnly) {
                        notice = "AV1 hardware encoder unavailable; using libsvtav1 software twin";
                    }
                }
                break;
            }
        }
    }

    impl->v_enc_ctx = std::move(chosen_vctx);
    impl->out_vs = avformat_new_stream(impl->out_fmt.get(), nullptr);
    if (impl->out_vs == nullptr) {
        return Result<std::unique_ptr<MediaWriter>>::fail(
            Status::OutOfMemory, "avformat_new_stream(video) failed");
    }
    if (const int err =
            avcodec_parameters_from_context(impl->out_vs->codecpar, impl->v_enc_ctx.get());
        err < 0) {
        return Result<std::unique_ptr<MediaWriter>>::fail(
            Status::EncodeError, ffmpeg_err("avcodec_parameters_from_context(video)", err));
    }
    if (container_fourcc != 0) {
        impl->out_vs->codecpar->codec_tag = container_fourcc;
    }
    impl->out_vs->codecpar->color_primaries = impl->pri;
    impl->out_vs->codecpar->color_trc = impl->trc;
    impl->out_vs->codecpar->color_space = impl->spc;
    impl->out_vs->codecpar->color_range = impl->rng;
    impl->out_vs->avg_frame_rate = fps;
    impl->out_vs->r_frame_rate = fps;
    impl->out_vs->time_base = impl->v_enc_ctx->time_base;

    if (!attach_hdr_side_data_to_codecpar(impl->out_vs->codecpar, spec.hdr)) {
        return Result<std::unique_ptr<MediaWriter>>::fail(
            Status::OutOfMemory, "failed to attach HDR side data to stream parameters");
    }

    if (!spec.start_timecode.empty()) {
        av_dict_set(&impl->out_vs->metadata, "timecode", spec.start_timecode.c_str(), 0);
        av_dict_set(&impl->out_fmt->metadata, "timecode", spec.start_timecode.c_str(), 0);
    }

    // Optional audio stream setup (`AAC`, `PCM16`, `PCM24`, `FLAC`, `Opus`).
    if (spec.audio_codec != AudioEncodeCodec::None) {
        const char* aenc_name = nullptr;
        switch (spec.audio_codec) {
            case AudioEncodeCodec::Aac: aenc_name = "aac"; break;
            case AudioEncodeCodec::Pcm16: aenc_name = "pcm_s16le"; break;
            case AudioEncodeCodec::Pcm24: aenc_name = "pcm_s24le"; break;
            case AudioEncodeCodec::Flac: aenc_name = "flac"; break;
            case AudioEncodeCodec::Opus: aenc_name = "libopus"; break;
            case AudioEncodeCodec::None: break;
        }
        const AVCodec* a_enc = avcodec_find_encoder_by_name(aenc_name);
        if (a_enc == nullptr) {
            return Result<std::unique_ptr<MediaWriter>>::fail(
                Status::Unsupported,
                std::string("audio encoder unavailable: ") + safe_cstr(aenc_name));
        }
        impl->a_enc_ctx.reset(avcodec_alloc_context3(a_enc));
        if (!impl->a_enc_ctx) {
            return Result<std::unique_ptr<MediaWriter>>::fail(
                Status::OutOfMemory, "avcodec_alloc_context3(audio) failed");
        }
        const int target_rate =
            (spec.audio_codec == AudioEncodeCodec::Opus || spec.container == ContainerFormat::Mxf)
                ? 48000
                : static_cast<int>(std::max<std::uint32_t>(8000, spec.audio_sample_rate));
        const int target_ch = static_cast<int>(std::max<std::uint16_t>(1, spec.audio_channels));
        impl->a_enc_ctx->sample_rate = target_rate;
        impl->a_enc_ctx->sample_fmt = choose_audio_sample_fmt(a_enc);
        AVChannelLayout layout{};
        av_channel_layout_default(&layout, target_ch);
        av_channel_layout_copy(&impl->a_enc_ctx->ch_layout, &layout);
        av_channel_layout_uninit(&layout);
        impl->a_enc_ctx->time_base = AVRational{1, target_rate};
        if (spec.audio_bitrate_kbps > 0) {
            impl->a_enc_ctx->bit_rate = static_cast<std::int64_t>(spec.audio_bitrate_kbps) * 1000;
        } else if (spec.audio_codec == AudioEncodeCodec::Aac ||
                   spec.audio_codec == AudioEncodeCodec::Opus) {
            impl->a_enc_ctx->bit_rate = 192000;
        }
        if ((impl->out_fmt->oformat->flags & AVFMT_GLOBALHEADER) != 0) {
            impl->a_enc_ctx->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
        }
        if (const int err = avcodec_open2(impl->a_enc_ctx.get(), a_enc, nullptr); err < 0) {
            return Result<std::unique_ptr<MediaWriter>>::fail(
                Status::EncodeError, ffmpeg_err("avcodec_open2(audio)", err));
        }

        impl->out_as = avformat_new_stream(impl->out_fmt.get(), nullptr);
        if (impl->out_as == nullptr) {
            return Result<std::unique_ptr<MediaWriter>>::fail(
                Status::OutOfMemory, "avformat_new_stream(audio) failed");
        }
        if (const int err =
                avcodec_parameters_from_context(impl->out_as->codecpar, impl->a_enc_ctx.get());
            err < 0) {
            return Result<std::unique_ptr<MediaWriter>>::fail(
                Status::EncodeError, ffmpeg_err("avcodec_parameters_from_context(audio)", err));
        }
        impl->out_as->time_base = impl->a_enc_ctx->time_base;

        impl->a_fifo.reset(av_audio_fifo_alloc(impl->a_enc_ctx->sample_fmt, target_ch, 16384));
        if (!impl->a_fifo) {
            return Result<std::unique_ptr<MediaWriter>>::fail(
                Status::OutOfMemory, "av_audio_fifo_alloc failed");
        }
        impl->a_enc_frame.reset(av_frame_alloc());
        if (!impl->a_enc_frame) {
            return Result<std::unique_ptr<MediaWriter>>::fail(
                Status::OutOfMemory, "av_frame_alloc(audio) failed");
        }
        impl->summary.audio_encoder = safe_cstr(a_enc->name);
    }

    if ((impl->out_fmt->oformat->flags & AVFMT_NOFILE) == 0) {
        if (const int err = avio_open(&impl->out_fmt->pb, part_str.c_str(), AVIO_FLAG_WRITE);
            err < 0) {
            return Result<std::unique_ptr<MediaWriter>>::fail(
                Status::IoError, ffmpeg_err("avio_open", err));
        }
    }

    AVDictionary* mux_opts = nullptr;
    if (spec.container == ContainerFormat::Mov || spec.container == ContainerFormat::Mp4) {
        av_dict_set(&mux_opts, "movflags", "+write_colr", 0);
    }
    const int hdr_err = avformat_write_header(impl->out_fmt.get(), &mux_opts);
    av_dict_free(&mux_opts);
    if (hdr_err < 0) {
        return Result<std::unique_ptr<MediaWriter>>::fail(
            Status::IoError, ffmpeg_err("avformat_write_header", hdr_err));
    }

    impl->pkt.reset(av_packet_alloc());
    impl->v_src_frame.reset(av_frame_alloc());
    impl->v_enc_frame.reset(av_frame_alloc());
    if (!impl->pkt || !impl->v_src_frame || !impl->v_enc_frame) {
        return Result<std::unique_ptr<MediaWriter>>::fail(
            Status::OutOfMemory, "av_frame_alloc/av_packet_alloc failed");
    }

    impl->v_enc_frame->format = impl->dst_pix_fmt;
    impl->v_enc_frame->width = static_cast<int>(spec.width);
    impl->v_enc_frame->height = static_cast<int>(spec.height);
    impl->v_enc_frame->color_primaries = impl->pri;
    impl->v_enc_frame->color_trc = impl->trc;
    impl->v_enc_frame->colorspace = impl->spc;
    impl->v_enc_frame->color_range = impl->rng;
    if (const int err = av_frame_get_buffer(impl->v_enc_frame.get(), 0); err < 0) {
        return Result<std::unique_ptr<MediaWriter>>::fail(
            Status::OutOfMemory, ffmpeg_err("av_frame_get_buffer(video)", err));
    }

    impl->summary.output_path = spec.output_path;
    impl->summary.video_encoder = safe_cstr(chosen_vcodec != nullptr ? chosen_vcodec->name : "");
    impl->summary.profile = resolved_profile;
    impl->summary.profile_fourcc = resolved_fourcc;
    impl->summary.pixel_format = safe_cstr(av_get_pix_fmt_name(impl->dst_pix_fmt));
    impl->summary.used_hardware = used_hw;
    impl->summary.notice = std::move(notice);

    return Result<std::unique_ptr<MediaWriter>>::ok(
        std::unique_ptr<MediaWriter>(new MediaWriter(std::move(impl))));
}

Result<bool> MediaWriter::write_video_frame(std::uint32_t width,
                                            std::uint32_t height,
                                            std::string_view pixel_format,
                                            const PlaneDesc* planes,
                                            std::size_t num_planes,
                                            const std::uint8_t* data,
                                            std::size_t data_len) {
    if (!impl_ || impl_->finished) {
        return Result<bool>::fail(Status::InvalidArgument, "MediaWriter is closed");
    }
    if (planes == nullptr || num_planes == 0 || data == nullptr || data_len == 0) {
        return Result<bool>::fail(Status::InvalidArgument, "missing input video frame planes");
    }
    const AVPixelFormat src_fmt = parse_src_pix_fmt(pixel_format);
    if (src_fmt == AV_PIX_FMT_NONE) {
        return Result<bool>::fail(Status::InvalidArgument,
                                  "unsupported input pixel_format: " + std::string(pixel_format));
    }

    std::array<const std::uint8_t*, 4> src_ptrs{};
    std::array<int, 4> src_lines{};
    const std::size_t used_planes = std::min<std::size_t>(num_planes, 4);
    for (std::size_t i = 0; i < used_planes; ++i) {
        const std::size_t off = planes[i].offset;
        const std::size_t needed =
            static_cast<std::size_t>(planes[i].row_bytes) * static_cast<std::size_t>(planes[i].height);
        if (off + needed > data_len) {
            return Result<bool>::fail(Status::InvalidArgument, "video plane out of bounds");
        }
        src_ptrs[i] = data + off;
        src_lines[i] = static_cast<int>(planes[i].row_bytes);
    }

    const int src_w = static_cast<int>(width);
    const int src_h = static_cast<int>(height);
    if (!impl_->sws || impl_->cached_sws_src_fmt != src_fmt ||
        impl_->cached_sws_src_w != src_w || impl_->cached_sws_src_h != src_h) {
        SwsContext* cached = sws_getCachedContext(
            impl_->sws.get(), src_w, src_h, src_fmt, static_cast<int>(impl_->spec.width),
            static_cast<int>(impl_->spec.height), impl_->dst_pix_fmt, SWS_BICUBIC, nullptr,
            nullptr, nullptr);
        if (cached == nullptr) {
            return Result<bool>::fail(Status::Internal, "sws_getCachedContext failed");
        }
        if (impl_->sws.get() != cached) {
            impl_->sws.release();
            impl_->sws.reset(cached);
        }
        impl_->cached_sws_src_fmt = src_fmt;
        impl_->cached_sws_src_w = src_w;
        impl_->cached_sws_src_h = src_h;
        const int dst_full = (impl_->rng == AVCOL_RANGE_JPEG) ? 1 : 0;
        (void)sws_setColorspaceDetails(
            impl_->sws.get(), sws_getCoefficients(sws_cs_for_av_spc(impl_->spc)), dst_full,
            sws_getCoefficients(sws_cs_for_av_spc(impl_->spc)), dst_full, 0, 1 << 16, 1 << 16);
    }

    if (const int mk = av_frame_make_writable(impl_->v_enc_frame.get()); mk < 0) {
        return Result<bool>::fail(Status::OutOfMemory, ffmpeg_err("av_frame_make_writable", mk));
    }
    sws_scale(impl_->sws.get(), src_ptrs.data(), src_lines.data(), 0, src_h,
              impl_->v_enc_frame->data, impl_->v_enc_frame->linesize);

    av_frame_remove_side_data(impl_->v_enc_frame.get(), AV_FRAME_DATA_MASTERING_DISPLAY_METADATA);
    av_frame_remove_side_data(impl_->v_enc_frame.get(), AV_FRAME_DATA_CONTENT_LIGHT_LEVEL);
    if (impl_->next_v_pts == 0) {
        attach_hdr_side_data_to_frame(impl_->v_enc_frame.get(), impl_->spec.hdr);
    }

    impl_->v_enc_frame->pts = impl_->next_v_pts++;
    if (const int sx = avcodec_send_frame(impl_->v_enc_ctx.get(), impl_->v_enc_frame.get());
        sx < 0) {
        return Result<bool>::fail(Status::EncodeError, ffmpeg_err("avcodec_send_frame(video)", sx));
    }

    std::string err_msg;
    const Status dr = impl_->drain_video(err_msg);
    if (dr != Status::Ok) {
        return Result<bool>::fail(dr, err_msg);
    }
    impl_->summary.frames_encoded = impl_->next_v_pts;
    return Result<bool>::ok(true);
}

Result<bool> MediaWriter::write_audio_planar_f32(std::uint32_t sample_rate,
                                                 std::uint16_t channels,
                                                 std::uint32_t frames,
                                                 const float* planar_data,
                                                 std::size_t data_len) {
    if (!impl_ || impl_->finished) {
        return Result<bool>::fail(Status::InvalidArgument, "MediaWriter is closed");
    }
    if (!impl_->a_enc_ctx || !impl_->a_fifo) {
        return Result<bool>::fail(Status::InvalidArgument,
                                  "audio track was not configured on MediaWriter");
    }
    if (frames == 0) {
        return Result<bool>::ok(true);
    }
    if (planar_data == nullptr ||
        data_len < static_cast<std::size_t>(channels) * static_cast<std::size_t>(frames)) {
        return Result<bool>::fail(Status::InvalidArgument, "planar audio buffer too small");
    }

    if (!impl_->swr) {
        AVChannelLayout in_layout{};
        av_channel_layout_default(&in_layout, std::max(1, static_cast<int>(channels)));
        SwrContext* raw_swr = nullptr;
        const int sr = swr_alloc_set_opts2(
            &raw_swr, &impl_->a_enc_ctx->ch_layout, impl_->a_enc_ctx->sample_fmt,
            impl_->a_enc_ctx->sample_rate, &in_layout, AV_SAMPLE_FMT_FLTP,
            static_cast<int>(sample_rate), 0, nullptr);
        av_channel_layout_uninit(&in_layout);
        if (sr < 0 || raw_swr == nullptr) {
            return Result<bool>::fail(Status::EncodeError,
                                      ffmpeg_err("swr_alloc_set_opts2(writer)", sr));
        }
        if (const int ir = swr_init(raw_swr); ir < 0) {
            swr_free(&raw_swr);
            return Result<bool>::fail(Status::EncodeError, ffmpeg_err("swr_init(writer)", ir));
        }
        impl_->swr.reset(raw_swr);
    }

    const int dst_cap = static_cast<int>(
        av_rescale_rnd(swr_get_delay(impl_->swr.get(), static_cast<int>(sample_rate)) +
                           static_cast<std::int64_t>(frames),
                       impl_->a_enc_ctx->sample_rate, static_cast<int>(sample_rate), AV_ROUND_UP)) +
        64;
    const int enc_ch = impl_->a_enc_ctx->ch_layout.nb_channels;
    const int is_planar = av_sample_fmt_is_planar(impl_->a_enc_ctx->sample_fmt);
    const int bps = av_get_bytes_per_sample(impl_->a_enc_ctx->sample_fmt);
    const int planes = is_planar ? enc_ch : 1;
    const std::size_t plane_bytes =
        static_cast<std::size_t>(dst_cap) * static_cast<std::size_t>(bps) *
        static_cast<std::size_t>(is_planar ? 1 : enc_ch);

    std::vector<std::vector<std::uint8_t>> conv_planes(
        static_cast<std::size_t>(planes), std::vector<std::uint8_t>(plane_bytes));
    std::vector<std::uint8_t*> out_ptrs(static_cast<std::size_t>(planes));
    for (int p = 0; p < planes; ++p) {
        out_ptrs[static_cast<std::size_t>(p)] = conv_planes[static_cast<std::size_t>(p)].data();
    }

    std::vector<const std::uint8_t*> in_ptrs(channels);
    for (std::uint16_t c = 0; c < channels; ++c) {
        in_ptrs[c] =
            reinterpret_cast<const std::uint8_t*>(planar_data + static_cast<std::size_t>(c) * frames);
    }

    const int converted = swr_convert(impl_->swr.get(), out_ptrs.data(), dst_cap, in_ptrs.data(),
                                      static_cast<int>(frames));
    if (converted < 0) {
        return Result<bool>::fail(Status::EncodeError, ffmpeg_err("swr_convert(writer)", converted));
    }

    if (converted > 0) {
        const int needed = av_audio_fifo_size(impl_->a_fifo.get()) + converted;
        if (av_audio_fifo_realloc(impl_->a_fifo.get(), needed) < 0) {
            return Result<bool>::fail(Status::OutOfMemory, "av_audio_fifo_realloc failed");
        }
        const int wrote = av_audio_fifo_write(
            impl_->a_fifo.get(), reinterpret_cast<void**>(out_ptrs.data()), converted);
        if (wrote < converted) {
            return Result<bool>::fail(Status::OutOfMemory, "av_audio_fifo_write short write");
        }
        impl_->summary.audio_samples_encoded += static_cast<std::uint64_t>(wrote);
    }

    std::string err_msg;
    const int frame_sz = impl_->a_enc_ctx->frame_size;
    if (frame_sz > 0) {
        while (av_audio_fifo_size(impl_->a_fifo.get()) >= frame_sz) {
            const Status st = impl_->encode_audio_chunk(frame_sz, err_msg);
            if (st != Status::Ok) {
                return Result<bool>::fail(st, err_msg);
            }
        }
    } else {
        const int avail = av_audio_fifo_size(impl_->a_fifo.get());
        if (avail > 0) {
            const Status st = impl_->encode_audio_chunk(avail, err_msg);
            if (st != Status::Ok) {
                return Result<bool>::fail(st, err_msg);
            }
        }
    }
    return Result<bool>::ok(true);
}

Result<EncodeSummary> MediaWriter::finish() {
    if (!impl_) {
        return Result<EncodeSummary>::fail(Status::Internal, "null MediaWriter");
    }
    if (impl_->finished) {
        return Result<EncodeSummary>::fail(Status::InvalidArgument, "MediaWriter already finished");
    }

    std::string err_msg;
    avcodec_send_frame(impl_->v_enc_ctx.get(), nullptr);
    const Status v_st = impl_->drain_video(err_msg);
    if (v_st != Status::Ok) {
        return Result<EncodeSummary>::fail(v_st, err_msg);
    }

    if (impl_->a_enc_ctx && impl_->a_fifo && impl_->out_as != nullptr) {
        const int rem = av_audio_fifo_size(impl_->a_fifo.get());
        if (rem > 0) {
            const Status a_st = impl_->encode_audio_chunk(rem, err_msg);
            if (a_st != Status::Ok) {
                return Result<EncodeSummary>::fail(a_st, err_msg);
            }
        }
        avcodec_send_frame(impl_->a_enc_ctx.get(), nullptr);
        const Status ad_st = impl_->drain_audio(err_msg);
        if (ad_st != Status::Ok) {
            return Result<EncodeSummary>::fail(ad_st, err_msg);
        }
    }

    if (const int tr = av_write_trailer(impl_->out_fmt.get()); tr < 0) {
        return Result<EncodeSummary>::fail(Status::IoError, ffmpeg_err("av_write_trailer", tr));
    }

    impl_->out_fmt.reset();
    std::error_code ec;
    std::filesystem::remove(impl_->final_path, ec);
    ec.clear();
    std::filesystem::rename(impl_->part_path, impl_->final_path, ec);
    if (ec) {
        return Result<EncodeSummary>::fail(
            Status::IoError, "rename completed render file failed: " + ec.message());
    }

    impl_->finished = true;
    return Result<EncodeSummary>::ok(impl_->summary);
}

#else  // !UMBRA_WITH_FFMPEG

struct MediaWriter::Impl {};

MediaWriter::MediaWriter(std::unique_ptr<Impl> impl) : impl_(std::move(impl)) {}
MediaWriter::~MediaWriter() = default;
MediaWriter::MediaWriter(MediaWriter&&) noexcept = default;
MediaWriter& MediaWriter::operator=(MediaWriter&&) noexcept = default;

Result<std::unique_ptr<MediaWriter>> MediaWriter::open(const EncodeJobSpec&) {
    return Result<std::unique_ptr<MediaWriter>>::fail(
        Status::Unsupported,
        "ffmpeg backend is not enabled in this build (UMBRA_WITH_FFMPEG=OFF, M2-07)");
}

Result<bool> MediaWriter::write_video_frame(std::uint32_t,
                                            std::uint32_t,
                                            std::string_view,
                                            const PlaneDesc*,
                                            std::size_t,
                                            const std::uint8_t*,
                                            std::size_t) {
    return Result<bool>::fail(
        Status::Unsupported,
        "ffmpeg backend is not enabled in this build (UMBRA_WITH_FFMPEG=OFF, M2-07)");
}

Result<bool> MediaWriter::write_audio_planar_f32(std::uint32_t,
                                                 std::uint16_t,
                                                 std::uint32_t,
                                                 const float*,
                                                 std::size_t) {
    return Result<bool>::fail(
        Status::Unsupported,
        "ffmpeg backend is not enabled in this build (UMBRA_WITH_FFMPEG=OFF, M2-07)");
}

Result<EncodeSummary> MediaWriter::finish() {
    return Result<EncodeSummary>::fail(
        Status::Unsupported,
        "ffmpeg backend is not enabled in this build (UMBRA_WITH_FFMPEG=OFF, M2-07)");
}

#endif

}  // namespace umbra::media
