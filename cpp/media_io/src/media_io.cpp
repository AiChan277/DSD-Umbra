// DSD Umbra — media I/O backend.
// Without UMBRA_WITH_FFMPEG every entry point returns Status::Unsupported
// (tracked in docs/STATUS.md). M2 (TASKS.md) enables and verifies the FFmpeg path.
#include "umbra/media_io.hpp"

#include <algorithm>
#include <charconv>
#include <cmath>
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
#include <libavutil/dict.h>
#include <libavutil/hwcontext.h>
#include <libavutil/mastering_display_metadata.h>
#include <libavutil/mathematics.h>
#include <libavutil/pixdesc.h>
#include <libavutil/timecode.h>
}
#if defined(_MSC_VER)
#pragma warning(pop)
#endif
#endif

namespace umbra::media {

#if defined(UMBRA_WITH_FFMPEG)

namespace {

bool parse_smpte_hmsf(const std::string& tc_str, int& hh, int& mm, int& ss, char& sep, int& ff) {
    const char* p = tc_str.data();
    const char* const end = p + tc_str.size();
    auto read_int = [&](int& out) -> bool {
        auto [next, ec] = std::from_chars(p, end, out);
        if (ec != std::errc{} || next == p) {
            return false;
        }
        p = next;
        return true;
    };
    if (!read_int(hh) || p >= end || *p != ':') {
        return false;
    }
    ++p;
    if (!read_int(mm) || p >= end || *p != ':') {
        return false;
    }
    ++p;
    if (!read_int(ss) || p >= end || (*p != ':' && *p != ';')) {
        return false;
    }
    sep = *p++;
    return read_int(ff);
}

std::int64_t parse_smpte_timecode_frames(const std::string& tc_str, AVRational rate) {
    if (tc_str.empty()) {
        return 0;
    }
    const AVRational effective_rate =
        (rate.num > 0 && rate.den > 0) ? rate : AVRational{24, 1};
    AVTimecode tc{};
    if (av_timecode_init_from_string(&tc, effective_rate, tc_str.c_str(), nullptr) >= 0) {
        return static_cast<std::int64_t>(tc.start);
    }

    int hh = 0, mm = 0, ss = 0, ff = 0;
    char sep = ':';
    if (!parse_smpte_hmsf(tc_str, hh, mm, ss, sep, ff)) {
        return 0;
    }
    const std::int64_t nom_fps =
        std::max<std::int64_t>(1, (static_cast<std::int64_t>(effective_rate.num) +
                                   effective_rate.den / 2) /
                                      effective_rate.den);
    std::int64_t total_frames =
        ((static_cast<std::int64_t>(hh) * 3600) + (static_cast<std::int64_t>(mm) * 60) +
         static_cast<std::int64_t>(ss)) *
            nom_fps +
        static_cast<std::int64_t>(ff);
    const bool drop = (sep == ';') && (nom_fps == 30 || nom_fps == 60);
    if (drop) {
        const std::int64_t drop_per_min = (nom_fps == 30) ? 2 : 4;
        const std::int64_t total_minutes = static_cast<std::int64_t>(hh) * 60 + mm;
        total_frames -= drop_per_min * (total_minutes - (total_minutes / 10));
    }
    return total_frames;
}

std::string find_start_timecode(const AVFormatContext* fmt, const AVStream* video_stream) {
    if (video_stream != nullptr) {
        if (const AVDictionaryEntry* e =
                av_dict_get(video_stream->metadata, "timecode", nullptr, 0)) {
            if (e->value != nullptr) {
                return e->value;
            }
        }
    }
    if (fmt != nullptr) {
        for (unsigned i = 0; i < fmt->nb_streams; ++i) {
            const AVStream* s = fmt->streams[i];
            if (s != nullptr && s->codecpar != nullptr &&
                s->codecpar->codec_type == AVMEDIA_TYPE_DATA) {
                if (const AVDictionaryEntry* e =
                        av_dict_get(s->metadata, "timecode", nullptr, 0)) {
                    if (e->value != nullptr) {
                        return e->value;
                    }
                }
            }
        }
        if (const AVDictionaryEntry* e = av_dict_get(fmt->metadata, "timecode", nullptr, 0)) {
            if (e->value != nullptr) {
                return e->value;
            }
        }
    }
    return {};
}

const char* safe_cstr(const char* s) { return (s != nullptr) ? s : ""; }

std::string normalize_profile(AVCodecID codec_id, int profile, const char* ff_name) {
    if (ff_name != nullptr && ff_name[0] != '\0' && std::string_view(ff_name) != "unknown") {
        return ff_name;
    }
    if (codec_id == AV_CODEC_ID_DNXHD) {
        switch (profile) {
            case 1: return "DNxHR LB";
            case 2: return "DNxHR SQ";
            case 3: return "DNxHR HQ";
            case 4: return "DNxHR HQX";
            case 5: return "DNxHR 444";
            default: break;
        }
    }
    if (codec_id == AV_CODEC_ID_PRORES) {
        switch (profile) {
            case 0: return "Proxy";
            case 1: return "LT";
            case 2: return "Standard";
            case 3: return "HQ";
            case 4: return "4444";
            case 5: return "4444 XQ";
            default: break;
        }
    }
    return {};
}

std::string prores_fourcc_for_profile(int profile) {
    switch (profile) {
        case 0: return "apco";
        case 1: return "apcs";
        case 2: return "apcn";
        case 3: return "apch";
        case 4: return "ap4h";
        case 5: return "ap4x";
        default: return {};
    }
}

void extract_hdr_side_data_from_packet_list(const AVPacketSideData* list,
                                            int count,
                                            MediaInfo& mi) {
    if (list == nullptr || count <= 0) {
        return;
    }
    if (const AVPacketSideData* sd = av_packet_side_data_get(
            list, count, AV_PKT_DATA_MASTERING_DISPLAY_METADATA)) {
        if (sd->size >= sizeof(AVMasteringDisplayMetadata)) {
            const auto* mdm = reinterpret_cast<const AVMasteringDisplayMetadata*>(sd->data);
            if (mdm->has_luminance) {
                mi.has_mastering_display = true;
                mi.hdr_max_luminance = av_q2d(mdm->max_luminance);
                mi.hdr_min_luminance = av_q2d(mdm->min_luminance);
            } else if (mdm->has_primaries) {
                mi.has_mastering_display = true;
            }
        }
    }
    if (const AVPacketSideData* cll =
            av_packet_side_data_get(list, count, AV_PKT_DATA_CONTENT_LIGHT_LEVEL)) {
        if (cll->size >= sizeof(AVContentLightMetadata)) {
            const auto* meta = reinterpret_cast<const AVContentLightMetadata*>(cll->data);
            mi.hdr_max_cll = meta->MaxCLL;
            mi.hdr_max_fall = meta->MaxFALL;
        }
    }
}

}  // namespace

BackendInfo backend_info() {
    BackendInfo info;
    info.ffmpeg_enabled = true;
    const unsigned v = avformat_version();
    info.ffmpeg_version = "libavformat " + std::to_string(AV_VERSION_MAJOR(v)) + "." +
                          std::to_string(AV_VERSION_MINOR(v)) + "." +
                          std::to_string(AV_VERSION_MICRO(v));
    if (const char* cfg = avcodec_configuration()) {
        info.configure_line = cfg;
    }
    for (AVHWDeviceType t = av_hwdevice_iterate_types(AV_HWDEVICE_TYPE_NONE);
         t != AV_HWDEVICE_TYPE_NONE; t = av_hwdevice_iterate_types(t)) {
        if (const char* name = av_hwdevice_get_type_name(t)) {
            info.hw_decoders.emplace_back(name);
        }
    }
    void* it = nullptr;
    while (const AVCodec* c = av_codec_iterate(&it)) {
        if (!av_codec_is_encoder(c) || c->name == nullptr) {
            continue;
        }
        const std::string_view n(c->name);
        const bool has_hw_flag =
            (c->capabilities & (AV_CODEC_CAP_HARDWARE | AV_CODEC_CAP_HYBRID)) != 0 ||
            avcodec_get_hw_config(c, 0) != nullptr;
        const bool known_hw_suffix =
            n.ends_with("_nvenc") || n.ends_with("_qsv") || n.ends_with("_amf") ||
            n.ends_with("_d3d12va") || n.ends_with("_mf") || n.ends_with("_vulkan") ||
            n.ends_with("_vaapi") || n.ends_with("_videotoolbox");
        if (has_hw_flag || known_hw_suffix) {
            info.hw_encoders.emplace_back(n);
        }
    }
    return info;
}

Result<MediaInfo> probe(std::string_view path) {
    const std::string p(path);
    AVFormatContext* fmt = nullptr;
    if (int e = avformat_open_input(&fmt, p.c_str(), nullptr, nullptr); e < 0) {
        char buf[AV_ERROR_MAX_STRING_SIZE] = {};
        av_strerror(e, buf, sizeof(buf));
        return Result<MediaInfo>::fail(Status::IoError, std::string("avformat_open_input: ") + buf);
    }
    struct Closer {
        AVFormatContext** f;
        ~Closer() { avformat_close_input(f); }
    } closer{&fmt};
    if (avformat_find_stream_info(fmt, nullptr) < 0) {
        return Result<MediaInfo>::fail(Status::DecodeError, "avformat_find_stream_info failed");
    }

    MediaInfo mi;
    const int vi = av_find_best_stream(fmt, AVMEDIA_TYPE_VIDEO, -1, -1, nullptr, 0);
    const AVStream* vs = (vi >= 0) ? fmt->streams[vi] : nullptr;
    AVRational video_rate{24, 1};
    if (vs != nullptr) {
        const AVCodecParameters* cp = vs->codecpar;
        mi.width = static_cast<std::uint32_t>(std::max(0, cp->width));
        mi.height = static_cast<std::uint32_t>(std::max(0, cp->height));
        const AVRational r = vs->avg_frame_rate.num > 0 ? vs->avg_frame_rate : vs->r_frame_rate;
        if (r.num > 0 && r.den > 0) {
            video_rate = r;
        }
        mi.fps_num = r.num;
        mi.fps_den = r.den > 0 ? r.den : 1;
        if (vs->nb_frames > 0) {
            mi.duration_frames = vs->nb_frames;
        } else if (vs->duration != AV_NOPTS_VALUE && r.num > 0) {
            mi.duration_frames = av_rescale_q(vs->duration, vs->time_base, av_inv_q(r));
        } else if (fmt->duration != AV_NOPTS_VALUE && r.num > 0) {
            mi.duration_frames =
                av_rescale_q(fmt->duration, AVRational{1, AV_TIME_BASE}, av_inv_q(r));
        }
        mi.codec = safe_cstr(avcodec_get_name(cp->codec_id));
        mi.profile = normalize_profile(
            cp->codec_id, cp->profile, avcodec_profile_name(cp->codec_id, cp->profile));
        if (cp->codec_tag != 0) {
            char fourcc[AV_FOURCC_MAX_STRING_SIZE] = {};
            av_fourcc_make_string(fourcc, cp->codec_tag);
            mi.profile_fourcc = fourcc;
        } else if (cp->codec_id == AV_CODEC_ID_PRORES) {
            mi.profile_fourcc = prores_fourcc_for_profile(cp->profile);
        }
        if (const AVPixFmtDescriptor* d =
                av_pix_fmt_desc_get(static_cast<AVPixelFormat>(cp->format))) {
            mi.pixel_format = safe_cstr(d->name);
            mi.bit_depth = static_cast<std::uint8_t>(std::max(0, d->comp[0].depth));
        }
        if (cp->color_range != AVCOL_RANGE_UNSPECIFIED) {
            mi.color_range = safe_cstr(av_color_range_name(cp->color_range));
        }
        mi.color_primaries = safe_cstr(av_color_primaries_name(cp->color_primaries));
        mi.color_transfer = safe_cstr(av_color_transfer_name(cp->color_trc));
        mi.color_matrix = safe_cstr(av_color_space_name(cp->color_space));
        extract_hdr_side_data_from_packet_list(
            cp->coded_side_data, cp->nb_coded_side_data, mi);
        if (!mi.has_mastering_display && cp->color_trc == AVCOL_TRC_SMPTE2084) {
            const AVCodec* dec = avcodec_find_decoder(cp->codec_id);
            if (dec != nullptr) {
                AVCodecContext* dctx = avcodec_alloc_context3(dec);
                if (dctx != nullptr) {
                    if (avcodec_parameters_to_context(dctx, cp) >= 0 &&
                        avcodec_open2(dctx, dec, nullptr) >= 0) {
                        AVPacket* hpkt = av_packet_alloc();
                        AVFrame* hfrm = av_frame_alloc();
                        if (hpkt != nullptr && hfrm != nullptr) {
                            for (int probes = 0; probes < 12; ++probes) {
                                if (av_read_frame(fmt, hpkt) < 0) {
                                    break;
                                }
                                if (hpkt->stream_index == vi &&
                                    avcodec_send_packet(dctx, hpkt) >= 0 &&
                                    avcodec_receive_frame(dctx, hfrm) == 0) {
                                    if (const AVFrameSideData* md = av_frame_get_side_data(
                                            hfrm, AV_FRAME_DATA_MASTERING_DISPLAY_METADATA)) {
                                        const auto* mdm =
                                            reinterpret_cast<const AVMasteringDisplayMetadata*>(
                                                md->data);
                                        if (mdm->has_luminance) {
                                            mi.has_mastering_display = true;
                                            mi.hdr_max_luminance = av_q2d(mdm->max_luminance);
                                            mi.hdr_min_luminance = av_q2d(mdm->min_luminance);
                                        }
                                    }
                                    if (const AVFrameSideData* cl = av_frame_get_side_data(
                                            hfrm, AV_FRAME_DATA_CONTENT_LIGHT_LEVEL)) {
                                        const auto* cm =
                                            reinterpret_cast<const AVContentLightMetadata*>(
                                                cl->data);
                                        mi.hdr_max_cll = cm->MaxCLL;
                                        mi.hdr_max_fall = cm->MaxFALL;
                                    }
                                    av_packet_unref(hpkt);
                                    break;
                                }
                                av_packet_unref(hpkt);
                            }
                            (void)av_seek_frame(fmt, vi, 0, AVSEEK_FLAG_BACKWARD);
                        }
                        if (hfrm != nullptr) {
                            av_frame_free(&hfrm);
                        }
                        if (hpkt != nullptr) {
                            av_packet_free(&hpkt);
                        }
                    }
                    avcodec_free_context(&dctx);
                }
            }
        }
    }

    const int ai = av_find_best_stream(fmt, AVMEDIA_TYPE_AUDIO, -1, -1, nullptr, 0);
    if (ai >= 0) {
        const AVStream* as = fmt->streams[ai];
        const AVCodecParameters* cp = as->codecpar;
        mi.audio_channels = static_cast<std::uint16_t>(std::max(0, cp->ch_layout.nb_channels));
        mi.audio_sample_rate = static_cast<std::uint32_t>(std::max(0, cp->sample_rate));
        if (cp->sample_rate > 0) {
            if (as->duration != AV_NOPTS_VALUE) {
                const std::int64_t samples =
                    av_rescale_q(as->duration, as->time_base, AVRational{1, cp->sample_rate});
                mi.audio_duration_samples =
                    static_cast<std::uint64_t>(std::max<std::int64_t>(0, samples));
            } else if (fmt->duration != AV_NOPTS_VALUE) {
                const std::int64_t samples = av_rescale_q(
                    fmt->duration, AVRational{1, AV_TIME_BASE}, AVRational{1, cp->sample_rate});
                mi.audio_duration_samples =
                    static_cast<std::uint64_t>(std::max<std::int64_t>(0, samples));
            }
        }
        if (vs == nullptr) {
            mi.codec = safe_cstr(avcodec_get_name(cp->codec_id));
            int bps = av_get_bits_per_sample(cp->codec_id);
            if (bps <= 0) {
                bps = av_get_bytes_per_sample(static_cast<AVSampleFormat>(cp->format)) * 8;
            }
            mi.bit_depth = static_cast<std::uint8_t>(std::max(0, bps));
        }
    }

    if (vi < 0 && ai < 0) {
        return Result<MediaInfo>::fail(Status::DecodeError, "no audio or video stream");
    }

    mi.start_timecode = find_start_timecode(fmt, vs);
    if (!mi.start_timecode.empty()) {
        mi.start_timecode_frame = parse_smpte_timecode_frames(mi.start_timecode, video_rate);
    }

    if (vi >= 0 && vs != nullptr) {
        const bool is_image2 =
            fmt->iformat != nullptr && fmt->iformat->name != nullptr &&
            std::string_view(fmt->iformat->name).find("image2") != std::string_view::npos;
        if (!is_image2) {
            if (vs->r_frame_rate.num > 0 && vs->r_frame_rate.den > 0 &&
                vs->avg_frame_rate.num > 0 && vs->avg_frame_rate.den > 0) {
                const double r_fps = av_q2d(vs->r_frame_rate);
                const double avg_fps = av_q2d(vs->avg_frame_rate);
                if (avg_fps > 0.0 && std::abs(r_fps - avg_fps) / avg_fps > 0.05) {
                    mi.vfr = true;
                }
            }
            if (!mi.vfr) {
                std::vector<std::int64_t> pts_samples;
                pts_samples.reserve(48);
                bool hit_eof = false;
                AVPacket* pkt = av_packet_alloc();
                if (pkt != nullptr) {
                    while (pts_samples.size() < 48) {
                        const int rr = av_read_frame(fmt, pkt);
                        if (rr < 0) {
                            hit_eof = true;
                            break;
                        }
                        if (pkt->stream_index == vi) {
                            const std::int64_t ts =
                                (pkt->pts != AV_NOPTS_VALUE) ? pkt->pts : pkt->dts;
                            if (ts != AV_NOPTS_VALUE) {
                                pts_samples.push_back(ts);
                            }
                        }
                        av_packet_unref(pkt);
                    }
                    av_packet_free(&pkt);
                }
                std::sort(pts_samples.begin(), pts_samples.end());
                const std::size_t usable =
                    (!hit_eof && pts_samples.size() > 16) ? (pts_samples.size() - 6)
                                                          : pts_samples.size();
                if (usable >= 5) {
                    std::int64_t min_dt = 0;
                    std::int64_t max_dt = 0;
                    std::size_t count = 0;
                    for (std::size_t i = 1; i < usable; ++i) {
                        const std::int64_t dt = pts_samples[i] - pts_samples[i - 1];
                        if (dt > 0) {
                            min_dt = (count == 0) ? dt : std::min(min_dt, dt);
                            max_dt = (count == 0) ? dt : std::max(max_dt, dt);
                            ++count;
                        }
                    }
                    if (count >= 4 &&
                        (max_dt - min_dt) > std::max<std::int64_t>(2, min_dt / 10)) {
                        mi.vfr = true;
                    }
                }
            }
        }
    }

    return Result<MediaInfo>::ok(std::move(mi));
}

#else  // !UMBRA_WITH_FFMPEG

BackendInfo backend_info() {
    return BackendInfo{};
}

Result<MediaInfo> probe(std::string_view /*path*/) {
    return Result<MediaInfo>::fail(Status::Unsupported,
                                   "media backend not built (configure with UMBRA_WITH_FFMPEG=ON, TASKS.md M2-01)");
}

#endif

}  // namespace umbra::media
