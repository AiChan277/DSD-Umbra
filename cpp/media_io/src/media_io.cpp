// DSD Umbra — media I/O backend.
// Without UMBRA_WITH_FFMPEG every entry point returns Status::Unsupported
// (tracked in docs/STATUS.md). M2 (TASKS.md) enables and verifies the FFmpeg path.
#include "umbra/media_io.hpp"

#include <string>

#if defined(UMBRA_WITH_FFMPEG)
extern "C" {
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/hwcontext.h>
#include <libavutil/pixdesc.h>
}
#endif

namespace umbra::media {

#if defined(UMBRA_WITH_FFMPEG)

BackendInfo backend_info() {
    BackendInfo info;
    info.ffmpeg_enabled = true;
    const unsigned v = avformat_version();
    info.ffmpeg_version = "libavformat " + std::to_string(AV_VERSION_MAJOR(v)) + "." +
                          std::to_string(AV_VERSION_MINOR(v)) + "." + std::to_string(AV_VERSION_MICRO(v));
    for (AVHWDeviceType t = av_hwdevice_iterate_types(AV_HWDEVICE_TYPE_NONE); t != AV_HWDEVICE_TYPE_NONE;
         t = av_hwdevice_iterate_types(t)) {
        info.hw_decoders.emplace_back(av_hwdevice_get_type_name(t));
    }
    void* it = nullptr;
    while (const AVCodec* c = av_codec_iterate(&it)) {
        if (av_codec_is_encoder(c) && (c->capabilities & AV_CODEC_CAP_HARDWARE) != 0) {
            info.hw_encoders.emplace_back(c->name);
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
    if (vi >= 0) {
        const AVStream* s = fmt->streams[vi];
        const AVCodecParameters* cp = s->codecpar;
        mi.width = static_cast<std::uint32_t>(cp->width);
        mi.height = static_cast<std::uint32_t>(cp->height);
        const AVRational r = s->avg_frame_rate.num > 0 ? s->avg_frame_rate : s->r_frame_rate;
        mi.fps_num = r.num;
        mi.fps_den = r.den > 0 ? r.den : 1;
        if (s->nb_frames > 0) {
            mi.duration_frames = s->nb_frames;
        } else if (s->duration != AV_NOPTS_VALUE && r.num > 0) {
            mi.duration_frames = av_rescale_q(s->duration, s->time_base, av_inv_q(r));
        }
        mi.codec = avcodec_get_name(cp->codec_id);
        if (const AVPixFmtDescriptor* d = av_pix_fmt_desc_get(static_cast<AVPixelFormat>(cp->format))) {
            mi.pixel_format = d->name;
            mi.bit_depth = static_cast<std::uint8_t>(d->comp[0].depth);
        }
        mi.color_primaries = av_color_primaries_name(cp->color_primaries) ? av_color_primaries_name(cp->color_primaries) : "";
        mi.color_transfer = av_color_transfer_name(cp->color_trc) ? av_color_transfer_name(cp->color_trc) : "";
        mi.color_matrix = av_color_space_name(cp->color_space) ? av_color_space_name(cp->color_space) : "";
    }
    const int ai = av_find_best_stream(fmt, AVMEDIA_TYPE_AUDIO, -1, -1, nullptr, 0);
    if (ai >= 0) {
        const AVCodecParameters* cp = fmt->streams[ai]->codecpar;
        mi.audio_channels = static_cast<std::uint16_t>(cp->ch_layout.nb_channels);
        mi.audio_sample_rate = static_cast<std::uint32_t>(cp->sample_rate);
    }
    if (vi < 0 && ai < 0) {
        return Result<MediaInfo>::fail(Status::DecodeError, "no audio or video stream");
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
