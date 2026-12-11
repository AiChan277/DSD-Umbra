// DSD Umbra — media I/O (FFmpeg). Spec: docs/ARCHITECTURE.md §8, §9 and
// docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md §3 (Media) / §6 (Deliver).
#pragma once

#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

#include "umbra/status.hpp"

namespace umbra::media {

struct BackendInfo {
    bool ffmpeg_enabled = false;
    std::string ffmpeg_version;            // e.g. "libavformat 62.3.100"
    std::string configure_line;            // avcodec_configuration() (ADR-0005 LGPL check)
    std::vector<std::string> hw_decoders;  // e.g. "cuda", "d3d11va", "vaapi", "videotoolbox"
    std::vector<std::string> hw_encoders;  // e.g. "h264_nvenc", "hevc_amf", "prores_videotoolbox"
};

struct MediaInfo {
    std::uint32_t width = 0;
    std::uint32_t height = 0;
    std::int64_t fps_num = 0;
    std::int64_t fps_den = 1;
    std::int64_t duration_frames = 0;
    std::string codec;
    std::string profile;
    std::string pixel_format;
    std::uint8_t bit_depth = 0;
    std::uint16_t audio_channels = 0;
    std::uint32_t audio_sample_rate = 0;
    std::uint64_t audio_duration_samples = 0;
    std::string color_range;       // e.g. "tv", "pc"
    std::string color_primaries;   // from container/bitstream VUI (e.g. "bt709")
    std::string color_transfer;    // e.g. "arib-std-b67", "smpte2084"
    std::string color_matrix;
    std::string start_timecode;    // e.g. "01:00:00:00"
    std::int64_t start_timecode_frame = 0;
};

[[nodiscard]] BackendInfo backend_info();

// Probe a file: container, first video and audio stream. Frame-accurate
// duration uses the stream's nb_frames when present, otherwise duration * rate.
[[nodiscard]] Result<MediaInfo> probe(std::string_view path);

}  // namespace umbra::media
