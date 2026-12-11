// DSD Umbra — Multi-container, multi-codec video/audio encoder & muxer.
// Spec: docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md §6.3, §7.5 (M2-07) and ADR-0005.
#include "umbra/media_io.hpp"
#include "umbra/hw_device.hpp"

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
#include <libavutil/hwcontext.h>
#include <libavutil/imgutils.h>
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

struct BufDeleter {
    void operator()(AVBufferRef* r) const noexcept {
        if (r != nullptr) {
            av_buffer_unref(&r);
        }
    }
};

struct InFmtDeleter {
    void operator()(AVFormatContext* f) const noexcept {
        if (f != nullptr) {
            avformat_close_input(&f);
        }
    }
};

using OutFmtPtr = std::unique_ptr<AVFormatContext, FmtOutDeleter>;
using InFmtPtr = std::unique_ptr<AVFormatContext, InFmtDeleter>;
using BufPtr = std::unique_ptr<AVBufferRef, BufDeleter>;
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

AVPixelFormat choose_encoder_pix_fmt(const AVCodec* codec,
                                     std::uint8_t bit_depth,
                                     EncodeChromaSubsampling chroma) {
    if (codec == nullptr) {
        return AV_PIX_FMT_NONE;
    }
    const bool ten_bit = (bit_depth >= 10);
    if (chroma == EncodeChromaSubsampling::Chroma444) {
        if (ten_bit) {
            constexpr std::array<AVPixelFormat, 5> k444_10 = {
                AV_PIX_FMT_YUV444P16LE, AV_PIX_FMT_XV30LE, AV_PIX_FMT_X2RGB10LE,
                AV_PIX_FMT_YUV444P10LE, AV_PIX_FMT_P410LE};
            for (AVPixelFormat f : k444_10) {
                if (codec_supports_pix_fmt(codec, f)) {
                    return f;
                }
            }
            return AV_PIX_FMT_NONE;
        }
        constexpr std::array<AVPixelFormat, 4> k444_8 = {
            AV_PIX_FMT_YUV444P, AV_PIX_FMT_VUYX, AV_PIX_FMT_NV24, AV_PIX_FMT_BGRA};
        for (AVPixelFormat f : k444_8) {
            if (codec_supports_pix_fmt(codec, f)) {
                return f;
            }
        }
        return AV_PIX_FMT_NONE;
    }
    if (chroma == EncodeChromaSubsampling::Chroma422) {
        if (ten_bit) {
            constexpr std::array<AVPixelFormat, 3> k422_10 = {
                AV_PIX_FMT_P210LE, AV_PIX_FMT_Y210LE, AV_PIX_FMT_YUV422P10LE};
            for (AVPixelFormat f : k422_10) {
                if (codec_supports_pix_fmt(codec, f)) {
                    return f;
                }
            }
            return AV_PIX_FMT_NONE;
        }
        constexpr std::array<AVPixelFormat, 3> k422_8 = {
            AV_PIX_FMT_NV16, AV_PIX_FMT_YUYV422, AV_PIX_FMT_YUV422P};
        for (AVPixelFormat f : k422_8) {
            if (codec_supports_pix_fmt(codec, f)) {
                return f;
            }
        }
        return AV_PIX_FMT_NONE;
    }

    if (ten_bit) {
        constexpr std::array<AVPixelFormat, 2> k420_10 = {
            AV_PIX_FMT_P010LE, AV_PIX_FMT_YUV420P10LE};
        for (AVPixelFormat f : k420_10) {
            if (codec_supports_pix_fmt(codec, f)) {
                return f;
            }
        }
        return AV_PIX_FMT_NONE;
    }
    constexpr std::array<AVPixelFormat, 2> k420_8 = {AV_PIX_FMT_NV12, AV_PIX_FMT_YUV420P};
    for (AVPixelFormat f : k420_8) {
        if (codec_supports_pix_fmt(codec, f)) {
            return f;
        }
    }
    return AV_PIX_FMT_NONE;
}

AVPixelFormat choose_sw_upload_fmt_for_hw_surface(AVPixelFormat hw_fmt,
                                                  std::uint8_t bit_depth,
                                                  EncodeChromaSubsampling chroma) {
    (void)hw_fmt;
    if (chroma == EncodeChromaSubsampling::Chroma444) {
        return (bit_depth >= 10) ? AV_PIX_FMT_X2RGB10LE : AV_PIX_FMT_YUV444P;
    }
    if (chroma == EncodeChromaSubsampling::Chroma422) {
        return (bit_depth >= 10) ? AV_PIX_FMT_Y210LE : AV_PIX_FMT_NV16;
    }
    return (bit_depth >= 10) ? AV_PIX_FMT_P010LE : AV_PIX_FMT_NV12;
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
                s.video_codec == VideoEncodeCodec::Ffv1 ||
                s.video_codec == VideoEncodeCodec::Vp9) {
                err_msg =
                    "MP4 container supports H.264, HEVC, and AV1 (not ProRes/DNxHR/FFV1/VP9)";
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
                s.video_codec == VideoEncodeCodec::Ffv1 ||
                s.video_codec == VideoEncodeCodec::Vp9) {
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
                err_msg = "MKV container supports H.264, HEVC, AV1, VP9, and FFV1 (EMAD §6.3)";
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

    if (s.b_frames > 4) {
        err_msg = "b_frames must be in range 0..=4";
        return Status::InvalidArgument;
    }
    if (s.b_frames > 0 &&
        (s.video_codec == VideoEncodeCodec::Vp9 || s.video_codec == VideoEncodeCodec::ProRes ||
         s.video_codec == VideoEncodeCodec::Dnxhr || s.video_codec == VideoEncodeCodec::Ffv1)) {
        err_msg = "B-frames are unsupported for the selected video codec";
        return Status::InvalidArgument;
    }
    if (s.gop_size > 0 && !(s.gop_size == 1 && s.b_frames == 0) &&
        s.gop_size <= static_cast<std::uint32_t>(s.b_frames) + 1 &&
        s.video_codec != VideoEncodeCodec::Ffv1) {
        err_msg = "gop_size must be greater than b_frames + 1";
        return Status::InvalidArgument;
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

std::string resolve_video_profile(const EncodeJobSpec& spec, const std::string& enc_name) {
    const std::string prof = to_lower_ascii(spec.video_profile);
    if (!prof.empty()) {
        return prof;
    }
    if (spec.video_codec == VideoEncodeCodec::H264) {
        if (spec.chroma_subsampling == EncodeChromaSubsampling::Chroma444) {
            return (enc_name == "libopenh264") ? "high" : "high444p";
        }
        if (spec.chroma_subsampling == EncodeChromaSubsampling::Chroma422) {
            return (enc_name == "libopenh264") ? "high" : "high422";
        }
        if (spec.bit_depth >= 10 && enc_name != "libopenh264") {
            return "high10";
        }
        return "high";
    }
    if (spec.video_codec == VideoEncodeCodec::Hevc) {
        if (spec.chroma_subsampling == EncodeChromaSubsampling::Chroma422 ||
            spec.chroma_subsampling == EncodeChromaSubsampling::Chroma444) {
            // hevc_qsv infers Range Extensions directly from Y210/VUYX/XV30 pixel formats.
            return (enc_name == "hevc_qsv") ? std::string{} : "rext";
        }
        return (spec.bit_depth >= 10) ? "main10" : "main";
    }
    return {};
}

RateControlMode resolve_rate_control(const EncodeJobSpec& spec) {
    if (spec.rate_control != RateControlMode::Auto) {
        return spec.rate_control;
    }
    if (spec.quality_crf > 0 && spec.bitrate_kbps == 0) {
        return RateControlMode::ConstantQuality;
    }
    return RateControlMode::Vbr;
}

void apply_video_level(const EncodeJobSpec& spec, AVCodecContext* ctx) {
    if (spec.video_level.empty()) {
        return;
    }
    if (av_opt_set(ctx->priv_data, "level", spec.video_level.c_str(), 0) >= 0) {
        return;
    }
    // Numeric fallback (e.g. "5.1" -> 51 for H.264 or 153 for HEVC).
    const std::size_t dot = spec.video_level.find('.');
    int major = 0;
    int minor = 0;
    try {
        if (dot == std::string::npos) {
            major = std::stoi(spec.video_level);
        } else {
            major = std::stoi(spec.video_level.substr(0, dot));
            minor = std::stoi(spec.video_level.substr(dot + 1));
        }
        const int tens = major * 10 + minor;
        ctx->level = (spec.video_codec == VideoEncodeCodec::Hevc) ? (tens * 3) : tens;
    } catch (...) {
        // Ignore unparseable custom level string when driver handles auto level.
    }
}

void configure_hw_or_sw_encoder_options(const EncodeJobSpec& spec,
                                        AVCodecContext* ctx,
                                        const char* enc_name) {
    const std::string name(safe_cstr(enc_name));
    const bool is_nvenc = name.ends_with("_nvenc");
    const bool is_qsv = name.ends_with("_qsv");
    const bool is_amf = name.ends_with("_amf");
    const bool is_mf = name.ends_with("_mf");
    const bool is_vulkan = name.ends_with("_vulkan");
    const std::string p = resolve_video_profile(spec, name);

    if (!p.empty()) {
        if (name == "libopenh264") {
            (void)av_opt_set(ctx->priv_data, "profile", "high", 0);
        } else {
            (void)av_opt_set(ctx->priv_data, "profile", p.c_str(), 0);
        }
    }

    if (spec.preset_step > 0 && ctx->priv_data != nullptr) {
        const std::size_t idx =
            static_cast<std::size_t>(std::clamp<int>(spec.preset_step, 1, 7) - 1);
        if (is_nvenc) {
            static constexpr std::array<const char*, 7> kNvPresets = {
                "p1", "p2", "p3", "p4", "p5", "p6", "p7"};
            (void)av_opt_set(ctx->priv_data, "preset", kNvPresets[idx], 0);
        } else if (is_qsv) {
            static constexpr std::array<const char*, 7> kQsvPresets = {
                "veryfast", "faster", "fast", "medium", "slow", "slower", "veryslow"};
            (void)av_opt_set(ctx->priv_data, "preset", kQsvPresets[idx], 0);
        } else if (is_amf) {
            static constexpr std::array<const char*, 7> kAmfPresets = {
                "speed", "speed", "balanced", "balanced", "balanced", "quality", "high_quality"};
            (void)av_opt_set(ctx->priv_data, "preset", kAmfPresets[idx], 0);
        } else if (is_vulkan) {
            if (idx >= 4) {
                (void)av_opt_set(ctx->priv_data, "tune", "hq", 0);
            }
            const int vk_quality = std::clamp(static_cast<int>((idx * 5) / 6), 0, 5);
            (void)av_opt_set_int(ctx->priv_data, "quality", vk_quality, 0);
        } else if (name == "libsvtav1") {
            static constexpr std::array<int, 7> kSvtPresets = {11, 10, 8, 7, 6, 5, 4};
            (void)av_opt_set_int(ctx->priv_data, "preset", kSvtPresets[idx], 0);
        }
    } else if (name == "libsvtav1") {
        (void)av_opt_set_int(ctx->priv_data, "preset", 8, 0);
    }

    const RateControlMode rc = resolve_rate_control(spec);
    const int cq = (spec.quality_crf > 0) ? static_cast<int>(spec.quality_crf) : 16;
    const std::int64_t target_bps =
        (spec.bitrate_kbps > 0) ? (static_cast<std::int64_t>(spec.bitrate_kbps) * 1000) : 16'000'000;

    if (rc == RateControlMode::ConstantQuality) {
        if (is_nvenc) {
            (void)av_opt_set(ctx->priv_data, "rc", "constqp", 0);
            (void)av_opt_set_int(ctx->priv_data, "qp", std::clamp(cq, 1, 51), 0);
            ctx->bit_rate = 0;
        } else if (is_qsv) {
            ctx->global_quality = std::clamp(cq, 1, 51);
            ctx->bit_rate = 0;
        } else if (is_amf) {
            (void)av_opt_set(ctx->priv_data, "rc", "qvbr", 0);
            (void)av_opt_set_int(ctx->priv_data, "qvbr_quality_level", std::clamp(cq, 1, 51), 0);
            ctx->bit_rate = 0;
        } else if (is_mf) {
            (void)av_opt_set(ctx->priv_data, "rate_control", "quality", 0);
            (void)av_opt_set_int(ctx->priv_data, "quality", std::clamp(100 - cq * 2, 1, 100), 0);
        } else if (is_vulkan) {
            (void)av_opt_set(ctx->priv_data, "rc_mode", "cqp", 0);
            (void)av_opt_set_int(ctx->priv_data, "qp", std::clamp(cq, 1, 51), 0);
        } else if (name == "libsvtav1") {
            const int svt_crf = (spec.quality_crf > 0) ? static_cast<int>(spec.quality_crf) : 28;
            (void)av_opt_set_int(ctx->priv_data, "crf", svt_crf, 0);
        } else if (name == "libvpx-vp9") {
            (void)av_opt_set_int(ctx->priv_data, "crf", std::clamp(cq, 4, 63), 0);
            ctx->bit_rate = 0;
        } else {
            ctx->bit_rate = target_bps;
        }
    } else if (rc == RateControlMode::Cbr) {
        ctx->bit_rate = target_bps;
        ctx->rc_min_rate = target_bps;
        ctx->rc_max_rate = target_bps;
        ctx->rc_buffer_size = static_cast<int>(std::min<std::int64_t>(target_bps, 100'000'000));
        if (is_nvenc || is_amf) {
            (void)av_opt_set(ctx->priv_data, "rc", "cbr", 0);
        } else if (is_mf) {
            (void)av_opt_set(ctx->priv_data, "rate_control", "cbr", 0);
        } else if (is_vulkan) {
            (void)av_opt_set(ctx->priv_data, "rc_mode", "cbr", 0);
        } else if (name == "libsvtav1") {
            (void)av_opt_set(ctx->priv_data, "svtav1-params", "rc=2", 0);
        }
    } else {
        // VBR mode (and Auto default when bitrate_kbps > 0 or both unset).
        ctx->bit_rate =
            (spec.bitrate_kbps > 0) ? target_bps : ((name == "libsvtav1") ? 0 : 8'000'000);
        if (ctx->bit_rate > 0) {
            ctx->rc_max_rate = (ctx->bit_rate * 3) / 2;
        }
        if (is_nvenc) {
            (void)av_opt_set(ctx->priv_data, "rc", "vbr", 0);
        } else if (is_amf) {
            (void)av_opt_set(ctx->priv_data, "rc", "vbr_peak", 0);
        } else if (is_mf) {
            (void)av_opt_set(ctx->priv_data, "rate_control", "pc_vbr", 0);
        } else if (is_vulkan) {
            (void)av_opt_set(ctx->priv_data, "rc_mode", "vbr", 0);
        } else if (name == "libsvtav1") {
            if (spec.bitrate_kbps > 0) {
                (void)av_opt_set(ctx->priv_data, "svtav1-params", "rc=1", 0);
            } else {
                (void)av_opt_set_int(ctx->priv_data, "crf", 28, 0);
            }
        }
    }

    ctx->gop_size = (spec.gop_size > 0) ? static_cast<int>(spec.gop_size) : 24;
    if (name == "libopenh264" || spec.video_codec == VideoEncodeCodec::Vp9) {
        ctx->max_b_frames = 0;
    } else {
        ctx->max_b_frames = static_cast<int>(spec.b_frames);
    }

    if (spec.look_ahead_frames > 0 && ctx->priv_data != nullptr) {
        const int depth = std::clamp<int>(spec.look_ahead_frames, 1, 32);
        if (is_nvenc) {
            (void)av_opt_set_int(ctx->priv_data, "rc-lookahead", depth, 0);
        } else if (is_qsv) {
            if (name == "h264_qsv" && rc != RateControlMode::ConstantQuality) {
                (void)av_opt_set_int(ctx->priv_data, "look_ahead", 1, 0);
            }
            (void)av_opt_set_int(ctx->priv_data, "look_ahead_depth", depth, 0);
        }
    }

    if (spec.closed_gop) {
        ctx->flags |= AV_CODEC_FLAG_CLOSED_GOP;
        if (is_nvenc) {
            (void)av_opt_set_int(ctx->priv_data, "strict_gop", 1, 0);
            (void)av_opt_set_int(ctx->priv_data, "forced-idr", 1, 0);
        } else if (is_qsv) {
            (void)av_opt_set_int(ctx->priv_data, "forced_idr", 1, 0);
        }
    }

    if (is_nvenc && spec.encoder_device_index > 0 && ctx->priv_data != nullptr) {
        (void)av_opt_set_int(ctx->priv_data, "gpu", static_cast<int>(spec.encoder_device_index), 0);
    }

    apply_video_level(spec, ctx);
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
    std::shared_ptr<SharedHwDevice> shared_device;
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
    BufPtr v_hw_dev;
    BufPtr v_hw_frames;
    AVPixelFormat v_hw_pix_fmt = AV_PIX_FMT_NONE;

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
    bool wrote_raw_packets = false;

    ~Impl() {
        out_fmt.reset();
        if (!finished) {
            std::error_code ec;
            std::filesystem::remove(part_path, ec);
        }
    }

    Status send_prepared_hw_frame(AVFrame* hw_frm, std::string& err_msg) {
        const int gop = std::max(1, (v_enc_ctx->gop_size > 0) ? v_enc_ctx->gop_size : 24);
        const bool attach_hdr =
            (next_v_pts == 0) || (spec.closed_gop && (next_v_pts % gop) == 0);
        hw_frm->pts = next_v_pts++;
        hw_frm->color_primaries = pri;
        hw_frm->color_trc = trc;
        hw_frm->colorspace = spc;
        hw_frm->color_range = rng;
        if (attach_hdr) {
            attach_hdr_side_data_to_frame(hw_frm, spec.hdr);
        }
        if (const int sx = avcodec_send_frame(v_enc_ctx.get(), hw_frm); sx < 0) {
            err_msg = ffmpeg_err("avcodec_send_frame(hw)", sx);
            return Status::EncodeError;
        }
        const Status dr = drain_video(err_msg);
        if (dr != Status::Ok) {
            return dr;
        }
        summary.frames_encoded = next_v_pts;
        return Status::Ok;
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
    return open_with_shared_device(spec, nullptr);
}

Result<std::unique_ptr<MediaWriter>> MediaWriter::open_with_shared_device(
    const EncodeJobSpec& spec, std::shared_ptr<SharedHwDevice> shared_device) {
    std::string val_err;
    const Status vst = validate_container_and_codecs(spec, val_err);
    if (vst != Status::Ok) {
        return Result<std::unique_ptr<MediaWriter>>::fail(vst, val_err);
    }

    auto impl = std::make_unique<Impl>();
    impl->spec = spec;
    impl->shared_device = std::move(shared_device);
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
        const std::string cname_str(safe_cstr(enc_name));
        AVPixelFormat use_fmt = pix_fmt;
        BufPtr hw_dev_ref;
        BufPtr hw_frames_ref;
        AVPixelFormat ctx_fmt = AV_PIX_FMT_NONE;
        AVPixelFormat sw_upload_fmt = AV_PIX_FMT_NONE;

        // When sharing the renderer GPU device, open compatible HW encoders with a native GPU
        // frames context so Deliver can submit frames without CPU readback (ARCH §9.2).
        if (use_fmt == AV_PIX_FMT_NONE && impl->shared_device != nullptr &&
            spec.hw_preference != EncoderHwPreference::SoftwareOnly &&
            spec.chroma_subsampling == EncodeChromaSubsampling::Chroma420) {
            if (impl->shared_device->backend() == SharedBackendKind::Dx12) {
                if ((cname_str.ends_with("_nvenc") || cname_str.ends_with("_amf")) &&
                    codec_supports_pix_fmt(cand, AV_PIX_FMT_D3D11)) {
                    auto d11_res = impl->shared_device->ensure_d3d11_encode_device_ref();
                    if (d11_res.is_ok() && d11_res.value != nullptr) {
                        hw_dev_ref.reset(av_buffer_ref(static_cast<AVBufferRef*>(d11_res.value)));
                        sw_upload_fmt =
                            (spec.bit_depth >= 10) ? AV_PIX_FMT_P010LE : AV_PIX_FMT_NV12;
                        hw_frames_ref.reset(av_hwframe_ctx_alloc(hw_dev_ref.get()));
                        if (hw_frames_ref) {
                            auto* fctx = reinterpret_cast<AVHWFramesContext*>(hw_frames_ref->data);
                            fctx->format = AV_PIX_FMT_D3D11;
                            fctx->sw_format = sw_upload_fmt;
                            fctx->width = static_cast<int>(spec.width);
                            fctx->height = static_cast<int>(spec.height);
                            // Match codec_probe: dynamic D3D11 frames avoid D3D11_BIND_DECODER 0x80070057.
                            fctx->initial_pool_size = 0;
                            if (av_hwframe_ctx_init(hw_frames_ref.get()) == 0) {
                                ctx_fmt = AV_PIX_FMT_D3D11;
                                use_fmt = sw_upload_fmt;
                            } else {
                                hw_frames_ref.reset();
                                hw_dev_ref.reset();
                            }
                        }
                    }
                } else if (cname_str.ends_with("_qsv") &&
                           codec_supports_pix_fmt(cand, AV_PIX_FMT_QSV)) {
                    auto qsv_res = impl->shared_device->ensure_qsv_encode_device_ref();
                    if (qsv_res.is_ok() && qsv_res.value != nullptr) {
                        hw_dev_ref.reset(av_buffer_ref(static_cast<AVBufferRef*>(qsv_res.value)));
                        sw_upload_fmt =
                            (spec.bit_depth >= 10) ? AV_PIX_FMT_P010LE : AV_PIX_FMT_NV12;
                        hw_frames_ref.reset(av_hwframe_ctx_alloc(hw_dev_ref.get()));
                        if (hw_frames_ref) {
                            auto* fctx = reinterpret_cast<AVHWFramesContext*>(hw_frames_ref->data);
                            fctx->format = AV_PIX_FMT_QSV;
                            fctx->sw_format = sw_upload_fmt;
                            fctx->width = static_cast<int>(spec.width);
                            fctx->height = static_cast<int>(spec.height);
                            // Match codec_probe: dynamic D3D11 frames avoid D3D11_BIND_DECODER 0x80070057.
                            fctx->initial_pool_size = 0;
                            if (av_hwframe_ctx_init(hw_frames_ref.get()) == 0) {
                                ctx_fmt = AV_PIX_FMT_QSV;
                                use_fmt = sw_upload_fmt;
                            } else {
                                hw_frames_ref.reset();
                                hw_dev_ref.reset();
                            }
                        }
                    }
                }
            }
        }

        if (use_fmt == AV_PIX_FMT_NONE) {
            use_fmt = choose_encoder_pix_fmt(cand, spec.bit_depth, spec.chroma_subsampling);
        }

        // If candidate only exposes HW surfaces (e.g. *_vulkan, *_d3d12va), attach the shared
        // renderer device when matching or allocate an HW device + frames context.
        if (use_fmt == AV_PIX_FMT_NONE) {
            AVHWDeviceType hw_dev_type = AV_HWDEVICE_TYPE_NONE;
            AVPixelFormat hw_surface_fmt = AV_PIX_FMT_NONE;
            if (cname_str.ends_with("_vulkan") &&
                codec_supports_pix_fmt(cand, AV_PIX_FMT_VULKAN)) {
                hw_dev_type = AV_HWDEVICE_TYPE_VULKAN;
                hw_surface_fmt = AV_PIX_FMT_VULKAN;
            } else if (cname_str.ends_with("_d3d12va") &&
                       codec_supports_pix_fmt(cand, AV_PIX_FMT_D3D12)) {
                hw_dev_type = AV_HWDEVICE_TYPE_D3D12VA;
                hw_surface_fmt = AV_PIX_FMT_D3D12;
            }
            if (hw_dev_type == AV_HWDEVICE_TYPE_NONE) {
                return false;
            }
            if (impl->shared_device != nullptr &&
                ((impl->shared_device->backend() == SharedBackendKind::Vulkan &&
                  hw_dev_type == AV_HWDEVICE_TYPE_VULKAN) ||
                 (impl->shared_device->backend() == SharedBackendKind::Dx12 &&
                  hw_dev_type == AV_HWDEVICE_TYPE_D3D12VA)) &&
                impl->shared_device->decode_hw_device_ref() != nullptr) {
                hw_dev_ref.reset(av_buffer_ref(
                    static_cast<AVBufferRef*>(impl->shared_device->decode_hw_device_ref())));
            } else {
                const std::string dev_idx = std::to_string(spec.encoder_device_index);
                AVBufferRef* raw_dev = nullptr;
                if (av_hwdevice_ctx_create(&raw_dev, hw_dev_type, dev_idx.c_str(), nullptr, 0) < 0) {
                    return false;
                }
                hw_dev_ref.reset(raw_dev);
            }
            sw_upload_fmt = choose_sw_upload_fmt_for_hw_surface(
                hw_surface_fmt, spec.bit_depth, spec.chroma_subsampling);
            hw_frames_ref.reset(av_hwframe_ctx_alloc(hw_dev_ref.get()));
            if (!hw_frames_ref) {
                return false;
            }
            auto* fctx = reinterpret_cast<AVHWFramesContext*>(hw_frames_ref->data);
            fctx->format = hw_surface_fmt;
            fctx->sw_format = sw_upload_fmt;
            fctx->width = static_cast<int>(spec.width);
            fctx->height = static_cast<int>(spec.height);
            fctx->initial_pool_size = 4;
            if (av_hwframe_ctx_init(hw_frames_ref.get()) < 0) {
                return false;
            }
            ctx_fmt = hw_surface_fmt;
            use_fmt = sw_upload_fmt;
        } else if (!hw_frames_ref) {
            if (!codec_supports_pix_fmt(cand, use_fmt)) {
                return false;
            }
            ctx_fmt = use_fmt;
        }

        CodecPtr ctx(avcodec_alloc_context3(cand));
        if (!ctx) {
            return false;
        }
        ctx->width = static_cast<int>(spec.width);
        ctx->height = static_cast<int>(spec.height);
        ctx->pix_fmt = ctx_fmt;
        ctx->time_base = tb;
        ctx->framerate = fps;
        ctx->color_primaries = impl->pri;
        ctx->color_trc = impl->trc;
        ctx->colorspace = impl->spc;
        ctx->color_range = impl->rng;
        if (hw_frames_ref) {
            ctx->sw_pix_fmt = sw_upload_fmt;
            ctx->hw_frames_ctx = av_buffer_ref(hw_frames_ref.get());
        }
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
        impl->v_hw_dev = std::move(hw_dev_ref);
        impl->v_hw_frames = std::move(hw_frames_ref);
        impl->v_hw_pix_fmt = (impl->v_hw_frames) ? ctx_fmt : AV_PIX_FMT_NONE;
        used_hw = ((cand->capabilities & AV_CODEC_CAP_HARDWARE) != 0) ||
                  avcodec_get_hw_config(cand, 0) != nullptr ||
                  cname_str.ends_with("_nvenc") || cname_str.ends_with("_qsv") ||
                  cname_str.ends_with("_amf") || cname_str.ends_with("_mf") ||
                  cname_str.ends_with("_d3d12va") || cname_str.ends_with("_vulkan");
        if (resolved_profile.empty() &&
            spec.video_codec != VideoEncodeCodec::ProRes &&
            spec.video_codec != VideoEncodeCodec::Dnxhr &&
            spec.video_codec != VideoEncodeCodec::Ffv1) {
            resolved_profile = resolve_video_profile(spec, cname_str);
        }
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
                    if (impl->shared_device != nullptr &&
                        impl->shared_device->backend() == SharedBackendKind::Vulkan) {
                        (void)try_open_video_candidate("h264_vulkan", AV_PIX_FMT_NONE, nullptr, -1);
                    }
                    constexpr std::array<const char*, 4> kHw = {
                        "h264_nvenc", "h264_qsv", "h264_amf", "h264_mf"};
                    for (const char* cname : kHw) {
                        if (chosen_vctx) {
                            break;
                        }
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
                if (impl->shared_device != nullptr &&
                    impl->shared_device->backend() == SharedBackendKind::Vulkan) {
                    (void)try_open_video_candidate("hevc_vulkan", AV_PIX_FMT_NONE, nullptr, -1);
                }
                constexpr std::array<const char*, 4> kHw = {
                    "hevc_nvenc", "hevc_qsv", "hevc_amf", "hevc_mf"};
                for (const char* cname : kHw) {
                    if (chosen_vctx) {
                        break;
                    }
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
                    // SPEC §7.6: upstream FFmpeg 9.1 av1_vulkan only passes intra-only (gop_size=1).
                    if (spec.gop_size == 1 && impl->shared_device != nullptr &&
                        impl->shared_device->backend() == SharedBackendKind::Vulkan) {
                        (void)try_open_video_candidate("av1_vulkan", AV_PIX_FMT_NONE, nullptr, -1);
                    }
                    constexpr std::array<const char*, 4> kHw = {
                        "av1_nvenc", "av1_qsv", "av1_amf", "av1_mf"};
                    for (const char* cname : kHw) {
                        if (chosen_vctx) {
                            break;
                        }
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
            case VideoEncodeCodec::Vp9: {
                if (spec.hw_preference != EncoderHwPreference::SoftwareOnly) {
                    (void)try_open_video_candidate("vp9_qsv", AV_PIX_FMT_NONE, nullptr, -1);
                }
                if (!chosen_vctx) {
                    if (spec.hw_preference == EncoderHwPreference::RequireHardware ||
                        !spec.allow_sw_fallback) {
                        return Result<std::unique_ptr<MediaWriter>>::fail(
                            Status::Unsupported,
                            "VP9 requires a hardware encoder; none available");
                    }
                    if (!try_open_video_candidate("libvpx-vp9", AV_PIX_FMT_NONE, nullptr, -1)) {
                        return Result<std::unique_ptr<MediaWriter>>::fail(
                            Status::Unsupported,
                            "no VP9 hardware encoder or libvpx-vp9 fallback available");
                    }
                    if (spec.hw_preference != EncoderHwPreference::SoftwareOnly) {
                        notice = "VP9 hardware encoder unavailable; using libvpx-vp9 software twin";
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

bool MediaWriter::accepts_gpu_encode_surfaces() const noexcept {
    if (!impl_ || impl_->finished || !impl_->shared_device || !impl_->v_hw_frames) {
        return false;
    }
    return impl_->v_hw_pix_fmt == AV_PIX_FMT_D3D11 || impl_->v_hw_pix_fmt == AV_PIX_FMT_QSV ||
           impl_->v_hw_pix_fmt == AV_PIX_FMT_VULKAN;
}

Result<bool> MediaWriter::write_video_gpu_dx12_shared(std::uint64_t res_nt_handle,
                                                      std::uint64_t fence_nt_handle,
                                                      std::uint64_t fence_wait_value,
                                                      std::uint32_t width,
                                                      std::uint32_t height,
                                                      std::uint32_t /*dxgi_format*/) {
    if (!impl_ || impl_->finished) {
        return Result<bool>::fail(Status::InvalidArgument, "MediaWriter is closed");
    }
    if (!impl_->shared_device || !impl_->v_hw_frames ||
        (impl_->v_hw_pix_fmt != AV_PIX_FMT_D3D11 && impl_->v_hw_pix_fmt != AV_PIX_FMT_QSV)) {
        return Result<bool>::fail(Status::Unsupported,
                                  "MediaWriter is not configured for D3D12->D3D11/QSV GPU encode");
    }
    if (width != impl_->spec.width || height != impl_->spec.height) {
        return Result<bool>::fail(Status::InvalidArgument, "GPU encode frame dimensions mismatch");
    }

    FramePtr hw_frm(av_frame_alloc());
    if (!hw_frm) {
        return Result<bool>::fail(Status::OutOfMemory, "av_frame_alloc(hw_frm) failed");
    }
    hw_frm->format = impl_->v_hw_pix_fmt;
    hw_frm->width = static_cast<int>(impl_->spec.width);
    hw_frm->height = static_cast<int>(impl_->spec.height);
    if (const int gb = av_hwframe_get_buffer(impl_->v_hw_frames.get(), hw_frm.get(), 0); gb < 0) {
        return Result<bool>::fail(Status::OutOfMemory, ffmpeg_err("av_hwframe_get_buffer", gb));
    }

    if (impl_->v_hw_pix_fmt == AV_PIX_FMT_D3D11) {
        const auto dst_sub = static_cast<std::uint32_t>(
            reinterpret_cast<std::uintptr_t>(hw_frm->data[1]));
        std::string cp_err;
        const Status cp = impl_->shared_device->copy_dx12_shared_surface_to_d3d11_texture(
            res_nt_handle, fence_nt_handle, fence_wait_value, hw_frm->data[0], dst_sub, &cp_err);
        if (cp != Status::Ok) {
            return Result<bool>::fail(
                cp, cp_err.empty() ? "D3D12->D3D11 GPU surface copy failed" : cp_err);
        }
    } else {
        FramePtr mapped_d11(av_frame_alloc());
        if (!mapped_d11) {
            return Result<bool>::fail(Status::OutOfMemory, "av_frame_alloc(mapped_d11) failed");
        }
        mapped_d11->format = AV_PIX_FMT_D3D11;
        if (const int mp = av_hwframe_map(mapped_d11.get(), hw_frm.get(),
                                          AV_HWFRAME_MAP_WRITE | AV_HWFRAME_MAP_OVERWRITE);
            mp < 0) {
            return Result<bool>::fail(Status::EncodeError,
                                      ffmpeg_err("av_hwframe_map(QSV->D3D11)", mp));
        }
        const auto dst_sub = static_cast<std::uint32_t>(
            reinterpret_cast<std::uintptr_t>(mapped_d11->data[1]));
        std::string cp_err;
        const Status cp = impl_->shared_device->copy_dx12_shared_surface_to_d3d11_texture(
            res_nt_handle, fence_nt_handle, fence_wait_value, mapped_d11->data[0], dst_sub, &cp_err);
        av_frame_unref(mapped_d11.get());
        if (cp != Status::Ok) {
            return Result<bool>::fail(
                cp, cp_err.empty() ? "D3D12->QSV GPU surface copy failed" : cp_err);
        }
    }

    std::string err_msg;
    const Status st = impl_->send_prepared_hw_frame(hw_frm.get(), err_msg);
    if (st != Status::Ok) {
        return Result<bool>::fail(st, err_msg);
    }
    return Result<bool>::ok(true);
}

Result<std::shared_ptr<VulkanFrameToken>> MediaWriter::acquire_vulkan_encode_frame() {
    if (!impl_ || impl_->finished) {
        return Result<std::shared_ptr<VulkanFrameToken>>::fail(Status::InvalidArgument,
                                                               "MediaWriter is closed");
    }
    if (!impl_->shared_device || !impl_->v_hw_frames ||
        impl_->v_hw_pix_fmt != AV_PIX_FMT_VULKAN) {
        return Result<std::shared_ptr<VulkanFrameToken>>::fail(
            Status::Unsupported, "MediaWriter is not configured for Vulkan GPU encode");
    }
    AVFrame* raw_frm = av_frame_alloc();
    if (raw_frm == nullptr) {
        return Result<std::shared_ptr<VulkanFrameToken>>::fail(Status::OutOfMemory,
                                                               "av_frame_alloc(vk) failed");
    }
    raw_frm->format = AV_PIX_FMT_VULKAN;
    raw_frm->width = static_cast<int>(impl_->spec.width);
    raw_frm->height = static_cast<int>(impl_->spec.height);
    if (const int gb = av_hwframe_get_buffer(impl_->v_hw_frames.get(), raw_frm, 0); gb < 0) {
        av_frame_free(&raw_frm);
        return Result<std::shared_ptr<VulkanFrameToken>>::fail(
            Status::OutOfMemory, ffmpeg_err("av_hwframe_get_buffer(vk)", gb));
    }
    auto tok = VulkanFrameToken::from_owned_av_frame(raw_frm);
    if (!tok) {
        return Result<std::shared_ptr<VulkanFrameToken>>::fail(
            Status::OutOfMemory, "VulkanFrameToken allocation failed");
    }
    return Result<std::shared_ptr<VulkanFrameToken>>::ok(std::move(tok));
}

Result<bool> MediaWriter::submit_vulkan_encode_frame(
    const std::shared_ptr<VulkanFrameToken>& token) {
    if (!impl_ || impl_->finished) {
        return Result<bool>::fail(Status::InvalidArgument, "MediaWriter is closed");
    }
    if (!token || token->raw_av_frame() == nullptr) {
        return Result<bool>::fail(Status::InvalidArgument, "null VulkanFrameToken");
    }
    std::string err_msg;
    const Status st =
        impl_->send_prepared_hw_frame(static_cast<AVFrame*>(token->raw_av_frame()), err_msg);
    if (st != Status::Ok) {
        return Result<bool>::fail(st, err_msg);
    }
    return Result<bool>::ok(true);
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
    if (const int mk = av_frame_make_writable(impl_->v_enc_frame.get()); mk < 0) {
        return Result<bool>::fail(Status::OutOfMemory, ffmpeg_err("av_frame_make_writable", mk));
    }

    if (src_fmt == impl_->dst_pix_fmt &&
        src_w == static_cast<int>(impl_->spec.width) &&
        src_h == static_cast<int>(impl_->spec.height)) {
        av_image_copy(impl_->v_enc_frame->data, impl_->v_enc_frame->linesize,
                      src_ptrs.data(), src_lines.data(), src_fmt, src_w, src_h);
    } else {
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
        sws_scale(impl_->sws.get(), src_ptrs.data(), src_lines.data(), 0, src_h,
                  impl_->v_enc_frame->data, impl_->v_enc_frame->linesize);
    }

    const int gop = std::max(1, (impl_->v_enc_ctx->gop_size > 0) ? impl_->v_enc_ctx->gop_size : 24);
    const bool attach_hdr = (impl_->next_v_pts == 0) ||
                            (impl_->spec.closed_gop && (impl_->next_v_pts % gop) == 0);
    const std::int64_t pts_val = impl_->next_v_pts++;

    if (impl_->v_hw_frames) {
        FramePtr hw_frm(av_frame_alloc());
        if (!hw_frm) {
            return Result<bool>::fail(Status::OutOfMemory, "av_frame_alloc(hw_frm) failed");
        }
        hw_frm->format = impl_->v_hw_pix_fmt;
        hw_frm->width = static_cast<int>(impl_->spec.width);
        hw_frm->height = static_cast<int>(impl_->spec.height);
        if (const int gb = av_hwframe_get_buffer(impl_->v_hw_frames.get(), hw_frm.get(), 0);
            gb < 0) {
            return Result<bool>::fail(Status::OutOfMemory, ffmpeg_err("av_hwframe_get_buffer", gb));
        }
        if (const int tx = av_hwframe_transfer_data(hw_frm.get(), impl_->v_enc_frame.get(), 0);
            tx < 0) {
            return Result<bool>::fail(Status::EncodeError,
                                      ffmpeg_err("av_hwframe_transfer_data(enc)", tx));
        }
        hw_frm->pts = pts_val;
        hw_frm->color_primaries = impl_->pri;
        hw_frm->color_trc = impl_->trc;
        hw_frm->colorspace = impl_->spc;
        hw_frm->color_range = impl_->rng;
        if (attach_hdr) {
            attach_hdr_side_data_to_frame(hw_frm.get(), impl_->spec.hdr);
        }
        if (const int sx = avcodec_send_frame(impl_->v_enc_ctx.get(), hw_frm.get()); sx < 0) {
            return Result<bool>::fail(Status::EncodeError,
                                      ffmpeg_err("avcodec_send_frame(hw)", sx));
        }
    } else {
        av_frame_remove_side_data(impl_->v_enc_frame.get(), AV_FRAME_DATA_MASTERING_DISPLAY_METADATA);
        av_frame_remove_side_data(impl_->v_enc_frame.get(), AV_FRAME_DATA_CONTENT_LIGHT_LEVEL);
        if (attach_hdr) {
            attach_hdr_side_data_to_frame(impl_->v_enc_frame.get(), impl_->spec.hdr);
        }
        impl_->v_enc_frame->pts = pts_val;
        if (const int sx = avcodec_send_frame(impl_->v_enc_ctx.get(), impl_->v_enc_frame.get());
            sx < 0) {
            return Result<bool>::fail(Status::EncodeError, ffmpeg_err("avcodec_send_frame(video)", sx));
        }
    }

    std::string err_msg;
    const Status dr = impl_->drain_video(err_msg);
    if (dr != Status::Ok) {
        return Result<bool>::fail(dr, err_msg);
    }
    impl_->summary.frames_encoded = impl_->next_v_pts;
    return Result<bool>::ok(true);
}

Result<bool> MediaWriter::write_encoded_video_packet(const std::uint8_t* data,
                                                     std::size_t data_len,
                                                     bool is_keyframe) {
    if (!impl_ || impl_->finished) {
        return Result<bool>::fail(Status::InvalidArgument, "MediaWriter is closed");
    }
    if (data == nullptr || data_len == 0 || !impl_->out_fmt || !impl_->out_vs ||
        !impl_->v_enc_ctx || !impl_->pkt) {
        return Result<bool>::fail(Status::InvalidArgument, "missing encoded video packet data");
    }
    impl_->wrote_raw_packets = true;
    av_packet_unref(impl_->pkt.get());
    if (const int np = av_new_packet(impl_->pkt.get(), static_cast<int>(data_len)); np < 0) {
        return Result<bool>::fail(Status::OutOfMemory, ffmpeg_err("av_new_packet", np));
    }
    std::memcpy(impl_->pkt->data, data, data_len);
    const std::int64_t pts_val = impl_->next_v_pts++;
    impl_->pkt->pts = pts_val;
    impl_->pkt->dts = pts_val;
    impl_->pkt->duration = 1;
    impl_->pkt->flags = is_keyframe ? AV_PKT_FLAG_KEY : 0;
    av_packet_rescale_ts(impl_->pkt.get(), impl_->v_enc_ctx->time_base, impl_->out_vs->time_base);
    impl_->pkt->stream_index = impl_->out_vs->index;
    const int wr = av_interleaved_write_frame(impl_->out_fmt.get(), impl_->pkt.get());
    av_packet_unref(impl_->pkt.get());
    if (wr < 0) {
        return Result<bool>::fail(Status::IoError,
                                  ffmpeg_err("av_interleaved_write_frame(raw packet)", wr));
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
    if (!impl_->wrote_raw_packets) {
        avcodec_send_frame(impl_->v_enc_ctx.get(), nullptr);
        const Status v_st = impl_->drain_video(err_msg);
        if (v_st != Status::Ok) {
            return Result<EncodeSummary>::fail(v_st, err_msg);
        }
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

Result<JoinSegmentsSummary> remux_segments_idr_join(const std::vector<std::string>& segment_paths,
                                                    std::string_view audio_source_path,
                                                    std::string_view final_output_path,
                                                    ContainerFormat container,
                                                    std::string_view start_timecode) {
    if (segment_paths.empty() || final_output_path.empty()) {
        return Result<JoinSegmentsSummary>::fail(
            Status::InvalidArgument, "segment_paths and final_output_path must be non-empty");
    }

    const std::filesystem::path final_path(final_output_path);
    if (!final_path.parent_path().empty()) {
        std::error_code ec;
        std::filesystem::create_directories(final_path.parent_path(), ec);
        if (ec) {
            return Result<JoinSegmentsSummary>::fail(
                Status::IoError, "failed to create output directory: " + ec.message());
        }
    }
    const std::filesystem::path part_path(std::string(final_output_path) + ".part");
    const std::string part_str = part_path.string();
    struct PartCleanup {
        std::filesystem::path p;
        bool active = true;
        ~PartCleanup() {
            if (active) {
                std::error_code ec;
                std::filesystem::remove(p, ec);
            }
        }
    } cleanup{part_path, true};

    auto open_input_fmt = [](const std::string& path, InFmtPtr& out_in) -> Result<bool> {
        AVFormatContext* raw = nullptr;
        if (const int err = avformat_open_input(&raw, path.c_str(), nullptr, nullptr); err < 0) {
            return Result<bool>::fail(Status::IoError, ffmpeg_err("avformat_open_input(seg)", err));
        }
        out_in.reset(raw);
        if (const int fi = avformat_find_stream_info(out_in.get(), nullptr); fi < 0) {
            return Result<bool>::fail(Status::IoError,
                                      ffmpeg_err("avformat_find_stream_info(seg)", fi));
        }
        return Result<bool>::ok(true);
    };

    InFmtPtr seg0;
    auto seg0_res = open_input_fmt(segment_paths[0], seg0);
    if (!seg0_res.is_ok()) {
        return Result<JoinSegmentsSummary>::fail(seg0_res.status, seg0_res.message);
    }
    const int v_in_idx0 = av_find_best_stream(seg0.get(), AVMEDIA_TYPE_VIDEO, -1, -1, nullptr, 0);
    if (v_in_idx0 < 0) {
        return Result<JoinSegmentsSummary>::fail(
            Status::InvalidArgument, "segment 0 contains no video stream");
    }
    const AVStream* vs0 = seg0->streams[v_in_idx0];

    AVFormatContext* raw_out = nullptr;
    const char* fmt_name = muxer_name_for_container(container);
    if (const int err = avformat_alloc_output_context2(&raw_out, nullptr, fmt_name, part_str.c_str());
        err < 0 || raw_out == nullptr) {
        return Result<JoinSegmentsSummary>::fail(
            Status::IoError, ffmpeg_err("avformat_alloc_output_context2(join)", err));
    }
    OutFmtPtr out_fmt(raw_out);

    AVStream* out_vs = avformat_new_stream(out_fmt.get(), nullptr);
    if (out_vs == nullptr) {
        return Result<JoinSegmentsSummary>::fail(
            Status::OutOfMemory, "avformat_new_stream(join video) failed");
    }
    if (const int cp = avcodec_parameters_copy(out_vs->codecpar, vs0->codecpar); cp < 0) {
        return Result<JoinSegmentsSummary>::fail(
            Status::EncodeError, ffmpeg_err("avcodec_parameters_copy(video)", cp));
    }
    if (container == ContainerFormat::Mp4 || container == ContainerFormat::Mov) {
        if (vs0->codecpar->codec_id == AV_CODEC_ID_HEVC) {
            out_vs->codecpar->codec_tag = MKTAG('h', 'v', 'c', '1');
        }
    } else if (container == ContainerFormat::Mkv) {
        out_vs->codecpar->codec_tag = 0;
    }
    out_vs->time_base = vs0->time_base;
    out_vs->avg_frame_rate = vs0->avg_frame_rate;
    out_vs->r_frame_rate = vs0->r_frame_rate;

    if (!start_timecode.empty()) {
        const std::string tc(start_timecode);
        av_dict_set(&out_vs->metadata, "timecode", tc.c_str(), 0);
        av_dict_set(&out_fmt->metadata, "timecode", tc.c_str(), 0);
    }

    InFmtPtr audio_in;
    int a_in_idx = -1;
    AVStream* out_as = nullptr;
    if (!audio_source_path.empty()) {
        auto ar = open_input_fmt(std::string(audio_source_path), audio_in);
        if (!ar.is_ok()) {
            return Result<JoinSegmentsSummary>::fail(ar.status, ar.message);
        }
        a_in_idx = av_find_best_stream(audio_in.get(), AVMEDIA_TYPE_AUDIO, -1, -1, nullptr, 0);
        if (a_in_idx >= 0) {
            const AVStream* as_in = audio_in->streams[a_in_idx];
            out_as = avformat_new_stream(out_fmt.get(), nullptr);
            if (out_as == nullptr) {
                return Result<JoinSegmentsSummary>::fail(
                    Status::OutOfMemory, "avformat_new_stream(join audio) failed");
            }
            if (const int cp = avcodec_parameters_copy(out_as->codecpar, as_in->codecpar); cp < 0) {
                return Result<JoinSegmentsSummary>::fail(
                    Status::EncodeError, ffmpeg_err("avcodec_parameters_copy(audio)", cp));
            }
            if (container == ContainerFormat::Mkv) {
                out_as->codecpar->codec_tag = 0;
            }
            out_as->time_base = as_in->time_base;
        }
    }

    if ((out_fmt->oformat->flags & AVFMT_NOFILE) == 0) {
        if (const int err = avio_open(&out_fmt->pb, part_str.c_str(), AVIO_FLAG_WRITE); err < 0) {
            return Result<JoinSegmentsSummary>::fail(Status::IoError, ffmpeg_err("avio_open(join)", err));
        }
    }
    AVDictionary* mux_opts = nullptr;
    if (container == ContainerFormat::Mov || container == ContainerFormat::Mp4) {
        av_dict_set(&mux_opts, "movflags", "+write_colr", 0);
    }
    const int hdr_err = avformat_write_header(out_fmt.get(), &mux_opts);
    av_dict_free(&mux_opts);
    if (hdr_err < 0) {
        return Result<JoinSegmentsSummary>::fail(
            Status::IoError, ffmpeg_err("avformat_write_header(join)", hdr_err));
    }

    PktPtr pkt(av_packet_alloc());
    if (!pkt) {
        return Result<JoinSegmentsSummary>::fail(Status::OutOfMemory, "av_packet_alloc failed");
    }

    std::int64_t seg_offset_pts = 0;
    std::int64_t last_dts = 0;
    bool has_last_dts = false;
    std::int64_t total_packets = 0;

    for (std::size_t s_idx = 0; s_idx < segment_paths.size(); ++s_idx) {
        InFmtPtr in_seg;
        if (s_idx == 0) {
            in_seg = std::move(seg0);
        } else {
            auto sr = open_input_fmt(segment_paths[s_idx], in_seg);
            if (!sr.is_ok()) {
                return Result<JoinSegmentsSummary>::fail(sr.status, sr.message);
            }
        }
        const int v_idx =
            av_find_best_stream(in_seg.get(), AVMEDIA_TYPE_VIDEO, -1, -1, nullptr, 0);
        if (v_idx < 0) {
            return Result<JoinSegmentsSummary>::fail(
                Status::InvalidArgument, "segment missing video stream");
        }
        const AVStream* in_vs = in_seg->streams[v_idx];

        bool saw_first_pkt = false;
        std::int64_t first_pts = 0;
        std::int64_t max_pts_end = seg_offset_pts;
        std::int64_t seg_pkt_count = 0;
        const AVRational fps_q =
            (in_vs->r_frame_rate.num > 0 && in_vs->r_frame_rate.den > 0)
                ? in_vs->r_frame_rate
                : AVRational{24, 1};
        const std::int64_t fallback_dur =
            std::max<std::int64_t>(1, av_rescale_q(1, av_inv_q(fps_q), out_vs->time_base));

        while (av_read_frame(in_seg.get(), pkt.get()) >= 0) {
            if (pkt->stream_index != v_idx) {
                av_packet_unref(pkt.get());
                continue;
            }
            if (!saw_first_pkt) {
                if ((pkt->flags & AV_PKT_FLAG_KEY) == 0) {
                    av_packet_unref(pkt.get());
                    return Result<JoinSegmentsSummary>::fail(
                        Status::EncodeError,
                        "IDR join failure: split segment does not start on a keyframe");
                }
                saw_first_pkt = true;
                first_pts = (pkt->pts != AV_NOPTS_VALUE) ? pkt->pts : 0;
            }

            if (pkt->pts == AV_NOPTS_VALUE) {
                pkt->pts = (pkt->dts != AV_NOPTS_VALUE) ? pkt->dts : seg_pkt_count;
            }
            if (pkt->dts == AV_NOPTS_VALUE) {
                pkt->dts = pkt->pts;
            }
            pkt->pts -= first_pts;
            pkt->dts -= first_pts;
            av_packet_rescale_ts(pkt.get(), in_vs->time_base, out_vs->time_base);
            if (pkt->duration <= 0) {
                pkt->duration = fallback_dur;
            }
            pkt->pts += seg_offset_pts;
            pkt->dts += seg_offset_pts;
            if (has_last_dts && pkt->dts <= last_dts) {
                pkt->dts = last_dts + 1;
            }
            if (pkt->pts < pkt->dts) {
                pkt->pts = pkt->dts;
            }
            last_dts = pkt->dts;
            has_last_dts = true;
            max_pts_end = std::max(max_pts_end, pkt->pts + pkt->duration);

            pkt->stream_index = out_vs->index;
            pkt->pos = -1;
            if (const int wr = av_interleaved_write_frame(out_fmt.get(), pkt.get()); wr < 0) {
                av_packet_unref(pkt.get());
                return Result<JoinSegmentsSummary>::fail(
                    Status::IoError, ffmpeg_err("av_interleaved_write_frame(video)", wr));
            }
            av_packet_unref(pkt.get());
            ++seg_pkt_count;
            ++total_packets;
        }
        if (!saw_first_pkt) {
            return Result<JoinSegmentsSummary>::fail(
                Status::InvalidArgument, "split segment contained zero video packets");
        }
        seg_offset_pts = max_pts_end;
    }

    if (audio_in && out_as != nullptr && a_in_idx >= 0) {
        const AVStream* in_as = audio_in->streams[a_in_idx];
        while (av_read_frame(audio_in.get(), pkt.get()) >= 0) {
            if (pkt->stream_index != a_in_idx) {
                av_packet_unref(pkt.get());
                continue;
            }
            av_packet_rescale_ts(pkt.get(), in_as->time_base, out_as->time_base);
            pkt->stream_index = out_as->index;
            pkt->pos = -1;
            if (const int wr = av_interleaved_write_frame(out_fmt.get(), pkt.get()); wr < 0) {
                av_packet_unref(pkt.get());
                return Result<JoinSegmentsSummary>::fail(
                    Status::IoError, ffmpeg_err("av_interleaved_write_frame(audio)", wr));
            }
            av_packet_unref(pkt.get());
        }
    }

    if (const int tr = av_write_trailer(out_fmt.get()); tr < 0) {
        return Result<JoinSegmentsSummary>::fail(
            Status::IoError, ffmpeg_err("av_write_trailer(join)", tr));
    }
    out_fmt.reset();

    std::error_code ec;
    std::filesystem::remove(final_path, ec);
    ec.clear();
    std::filesystem::rename(part_path, final_path, ec);
    if (ec) {
        return Result<JoinSegmentsSummary>::fail(
            Status::IoError, "rename joined file failed: " + ec.message());
    }
    cleanup.active = false;

    // Verify the joined stream by decoding every frame via VideoReader (`EMAD §7.5`).
    DecodeOptions dec_opts;
    dec_opts.preference = DecodePreference::SoftwareOnly;
    auto vr = VideoReader::open(final_output_path, dec_opts);
    if (!vr.is_ok()) {
        return Result<JoinSegmentsSummary>::fail(vr.status, "joined decode verify failed: " + vr.message);
    }
    const std::int64_t expected_frames = vr.value->info().duration_frames;
    const std::int64_t to_verify = (expected_frames > 0) ? expected_frames : total_packets;
    for (std::int64_t f = 0; f < to_verify; ++f) {
        auto fr = vr.value->read_frame(f);
        if (!fr.is_ok()) {
            return Result<JoinSegmentsSummary>::fail(
                fr.status, "joined decode verify error at frame " + std::to_string(f) + ": " + fr.message);
        }
    }

    JoinSegmentsSummary sum;
    sum.output_path = std::string(final_output_path);
    sum.total_frames = to_verify;
    sum.segments_joined = static_cast<std::uint32_t>(segment_paths.size());
    sum.decode_verified = true;
    return Result<JoinSegmentsSummary>::ok(std::move(sum));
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

Result<std::unique_ptr<MediaWriter>> MediaWriter::open_with_shared_device(
    const EncodeJobSpec&, std::shared_ptr<SharedHwDevice>) {
    return Result<std::unique_ptr<MediaWriter>>::fail(
        Status::Unsupported,
        "ffmpeg backend is not enabled in this build (UMBRA_WITH_FFMPEG=OFF, M2-12)");
}

bool MediaWriter::accepts_gpu_encode_surfaces() const noexcept { return false; }

Result<bool> MediaWriter::write_video_gpu_dx12_shared(std::uint64_t,
                                                      std::uint64_t,
                                                      std::uint64_t,
                                                      std::uint32_t,
                                                      std::uint32_t,
                                                      std::uint32_t) {
    return Result<bool>::fail(
        Status::Unsupported,
        "ffmpeg backend is not enabled in this build (UMBRA_WITH_FFMPEG=OFF, M2-12)");
}

Result<std::shared_ptr<VulkanFrameToken>> MediaWriter::acquire_vulkan_encode_frame() {
    return Result<std::shared_ptr<VulkanFrameToken>>::fail(
        Status::Unsupported,
        "ffmpeg backend is not enabled in this build (UMBRA_WITH_FFMPEG=OFF, M2-12)");
}

Result<bool> MediaWriter::submit_vulkan_encode_frame(const std::shared_ptr<VulkanFrameToken>&) {
    return Result<bool>::fail(
        Status::Unsupported,
        "ffmpeg backend is not enabled in this build (UMBRA_WITH_FFMPEG=OFF, M2-12)");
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

Result<bool> MediaWriter::write_encoded_video_packet(const std::uint8_t*,
                                                     std::size_t,
                                                     bool) {
    return Result<bool>::fail(
        Status::Unsupported,
        "ffmpeg backend is not enabled in this build (UMBRA_WITH_FFMPEG=OFF, M2-13)");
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

Result<JoinSegmentsSummary> remux_segments_idr_join(const std::vector<std::string>&,
                                                    std::string_view,
                                                    std::string_view,
                                                    ContainerFormat,
                                                    std::string_view) {
    return Result<JoinSegmentsSummary>::fail(
        Status::Unsupported,
        "ffmpeg backend is not enabled in this build (UMBRA_WITH_FFMPEG=OFF, M2-11)");
}

#endif

}  // namespace umbra::media
