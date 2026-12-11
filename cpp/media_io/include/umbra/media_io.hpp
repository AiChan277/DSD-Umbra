// DSD Umbra — media I/O (FFmpeg). Spec: docs/ARCHITECTURE.md §8, §9 and
// docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md §3 (Media) / §6 (Deliver).
#pragma once

#include <array>
#include <cstdint>
#include <memory>
#include <string>
#include <string_view>
#include <vector>

#include "umbra/status.hpp"

namespace umbra::media {

inline constexpr std::uint32_t kDefaultLookAheadFrames = 8;
inline constexpr std::uint32_t kDefaultMaxReadersPerItem = 4;

struct BackendInfo {
    bool ffmpeg_enabled = false;
    std::string ffmpeg_version;            // e.g. "libavformat 62.3.100"
    std::string configure_line;            // avcodec_configuration() (ADR-0005 LGPL check)
    std::vector<std::string> hw_decoders;  // e.g. "cuda", "d3d11va", "vaapi", "videotoolbox"
    std::vector<std::string> hw_encoders;  // e.g. "h264_nvenc", "hevc_amf", "prores_videotoolbox"
};

struct AdapterProbeTarget {
    std::uint32_t vendor_id = 0;
    std::uint32_t device_id = 0;
    std::int64_t luid = 0;
    std::uint32_t dxgi_adapter_index = 0;
    std::string name;
    std::string backend;   // "Vulkan", "Dx12", etc.
    std::string driver;
    bool is_warp = false;
};

struct HardwareCodecEntry {
    std::string codec_key;
    std::string label;
    std::string codec;
    std::string profile;
    std::uint8_t bit_depth = 8;
    std::string chroma;
    bool decode_supported = false;
    std::string decode_backend;
    std::uint32_t decode_max_width = 0;
    std::uint32_t decode_max_height = 0;
    bool encode_supported = false;
    std::string encode_backend;
    std::uint32_t encode_max_width = 0;
    std::uint32_t encode_max_height = 0;
    std::uint32_t session_limit = 0;
    bool session_limit_open_ended = false;
    std::vector<std::string> zero_copy_surface_types;
    std::string notes;
};

struct AdapterCodecReport {
    std::uint32_t adapter_index = 0;
    std::uint32_t vendor_id = 0;
    std::uint32_t device_id = 0;
    std::int64_t luid = 0;
    std::string name;
    std::string backend;
    std::string driver;
    bool is_warp = false;
    bool cached = false;
    std::vector<HardwareCodecEntry> entries;
};

struct MediaInfo {
    std::uint32_t width = 0;
    std::uint32_t height = 0;
    std::int64_t fps_num = 0;
    std::int64_t fps_den = 1;
    std::int64_t duration_frames = 0;
    bool vfr = false;
    std::string codec;
    std::string profile;
    std::string profile_fourcc;    // container codec_tag FourCC e.g. "apco".."ap4x", "hvc1", "AVdn"
    std::string pixel_format;
    std::uint8_t bit_depth = 0;
    std::uint16_t audio_channels = 0;
    std::uint32_t audio_sample_rate = 0;
    std::uint64_t audio_duration_samples = 0;
    std::string color_range;       // e.g. "tv", "pc"
    std::string color_primaries;   // from container/bitstream VUI (e.g. "bt709")
    std::string color_transfer;    // e.g. "arib-std-b67", "smpte2084"
    std::string color_matrix;
    bool has_mastering_display = false;
    double hdr_max_luminance = 0.0;
    double hdr_min_luminance = 0.0;
    std::uint32_t hdr_max_cll = 0;
    std::uint32_t hdr_max_fall = 0;
    std::string start_timecode;    // e.g. "01:00:00:00"
    std::int64_t start_timecode_frame = 0;
};

struct PlaneDesc {
    std::uint32_t offset = 0;
    std::uint32_t row_bytes = 0;
    std::uint32_t width = 0;
    std::uint32_t height = 0;
};

struct DecodedFrame {
    std::int64_t timeline_frame = 0;
    std::int64_t source_pts = 0;
    std::int64_t pts_num = 0;
    std::int64_t pts_den = 1;
    std::uint32_t width = 0;
    std::uint32_t height = 0;
    std::uint8_t bit_depth = 0;
    std::uint8_t num_planes = 0;
    bool is_keyframe = false;
    std::string pixel_format;
    std::string color_range;
    std::string color_primaries;
    std::string color_transfer;
    std::string color_matrix;
    std::string chroma_location;
    std::array<PlaneDesc, 4> planes{};
    std::vector<std::uint8_t> data;
};

enum class DecodePreference : std::uint8_t {
    HardwareAuto = 0,
    SoftwareOnly = 1,
    PreferD3D12VA = 2,
    PreferD3D11VA = 3,
    PreferVulkan = 4,
    PreferCuda = 5,
    PreferQsv = 6,
};

class SharedHwDevice;
class VulkanFrameToken;
struct GpuDecodedFrame;

struct DecodeOptions {
    std::int64_t target_fps_num = 0;
    std::int64_t target_fps_den = 1;
    DecodePreference preference = DecodePreference::HardwareAuto;
    bool prefer_vulkan_video = false;
    // Debug/parity test hook: negative = disabled; 0 = fail at HW open; N > 0 = fail after N HW frames.
    std::int32_t force_hw_failure_after_frames = -1;
};

struct ReaderStats {
    std::uint64_t cache_hits = 0;
    std::uint64_t cache_misses = 0;
    std::uint64_t seeks = 0;
    std::uint64_t decoded_frames = 0;
    std::uint32_t cache_len = 0;
    std::uint32_t cache_capacity = kDefaultLookAheadFrames;
    bool vfr = false;
    std::int64_t duration_frames = 0;
    std::int64_t last_frame = 0;
    bool using_hardware = false;
    bool zero_copy = false;
    std::string decode_backend;
    std::string decode_notice;
    std::uint64_t hw_frames = 0;
    std::uint64_t sw_frames = 0;
    std::uint64_t hw_fallbacks = 0;
};

struct PoolStats {
    std::uint32_t max_per_item = kDefaultMaxReadersPerItem;
    std::uint32_t max_total_idle = 16;
    std::uint32_t active_leases = 0;
    std::uint32_t idle_readers = 0;
    std::uint64_t total_opens = 0;
    std::uint64_t reused_leases = 0;
};

class VideoReader {
public:
    ~VideoReader();
    VideoReader(const VideoReader&) = delete;
    VideoReader& operator=(const VideoReader&) = delete;
    VideoReader(VideoReader&&) noexcept;
    VideoReader& operator=(VideoReader&&) noexcept;

    // Open a media file or printf image sequence for frame-accurate decode.
    // Pass target_fps_num <= 0 to keep the source's native rate; otherwise VFR/CFR
    // timestamps are conformed to the nearest timeline frame at target_fps.
    [[nodiscard]] static Result<std::unique_ptr<VideoReader>> open(
        std::string_view path, std::int64_t target_fps_num = 0, std::int64_t target_fps_den = 1);
    [[nodiscard]] static Result<std::unique_ptr<VideoReader>> open(
        std::string_view path, const DecodeOptions& options);
    [[nodiscard]] static Result<std::unique_ptr<VideoReader>> open_with_shared_device(
        std::string_view path,
        const DecodeOptions& options,
        std::shared_ptr<SharedHwDevice> shared_device);

    [[nodiscard]] Result<DecodedFrame> read_frame(std::int64_t timeline_frame);
    [[nodiscard]] Result<GpuDecodedFrame> read_frame_gpu(std::int64_t timeline_frame);
    [[nodiscard]] Status prefetch(std::int64_t start_timeline_frame,
                                  std::uint32_t count = kDefaultLookAheadFrames);
    [[nodiscard]] ReaderStats stats() const;
    [[nodiscard]] const MediaInfo& info() const;

private:
    struct Impl;
    explicit VideoReader(std::unique_ptr<Impl> impl);
    std::unique_ptr<Impl> impl_;
};

struct EncodedVideoPacket {
    std::int64_t frame_index = 0;
    std::int64_t pts = 0;
    bool is_keyframe = false;
    bool eof = false;
    std::vector<std::uint8_t> data;
};

/// Demux-only reader emitting compressed per-frame packets (`icpf` ProRes / VC-3 DNxHR) for the
/// T4+GPU split codec pipeline (`M2-13`, `ARCH §9.1`).
class EncodedPacketReader {
public:
    ~EncodedPacketReader();
    EncodedPacketReader(const EncodedPacketReader&) = delete;
    EncodedPacketReader& operator=(const EncodedPacketReader&) = delete;
    EncodedPacketReader(EncodedPacketReader&&) noexcept;
    EncodedPacketReader& operator=(EncodedPacketReader&&) noexcept;

    [[nodiscard]] static Result<std::unique_ptr<EncodedPacketReader>> open(std::string_view path);

    [[nodiscard]] const MediaInfo& info() const;
    [[nodiscard]] Result<EncodedVideoPacket> read_next_packet();
    [[nodiscard]] Status rewind();

private:
    struct Impl;
    explicit EncodedPacketReader(std::unique_ptr<Impl> impl);
    std::unique_ptr<Impl> impl_;
};

class ReaderPool {
public:
    struct State;

    class Lease {
    public:
        Lease() = default;
        ~Lease();
        Lease(const Lease&) = delete;
        Lease& operator=(const Lease&) = delete;
        Lease(Lease&&) noexcept;
        Lease& operator=(Lease&&) noexcept;

        [[nodiscard]] VideoReader* reader() noexcept { return reader_.get(); }
        [[nodiscard]] const VideoReader* reader() const noexcept { return reader_.get(); }
        [[nodiscard]] explicit operator bool() const noexcept { return reader_ != nullptr; }

    private:
        friend class ReaderPool;
        Lease(std::shared_ptr<State> state, std::string key, std::unique_ptr<VideoReader> reader);
        std::shared_ptr<State> state_;
        std::string key_;
        std::unique_ptr<VideoReader> reader_;
    };

    explicit ReaderPool(std::uint32_t max_per_item = kDefaultMaxReadersPerItem,
                        std::uint32_t max_total_idle = 16);
    ~ReaderPool();
    ReaderPool(const ReaderPool&) = delete;
    ReaderPool& operator=(const ReaderPool&) = delete;
    ReaderPool(ReaderPool&&) noexcept;
    ReaderPool& operator=(ReaderPool&&) noexcept;

    [[nodiscard]] Result<Lease> try_acquire(std::string_view path,
                                            std::int64_t target_fps_num = 0,
                                            std::int64_t target_fps_den = 1,
                                            std::int64_t hint_frame = 0);
    [[nodiscard]] PoolStats stats() const;

private:
    std::shared_ptr<State> state_;
};

[[nodiscard]] BackendInfo backend_info();

/// Probe 64x64 hardware codec sessions, limits, and zero-copy surfaces for an adapter (M2-10).
[[nodiscard]] Result<AdapterCodecReport> probe_adapter_codecs(const AdapterProbeTarget& target);

// Probe a file: container, first video and audio stream. Frame-accurate
// duration uses the stream's nb_frames when present, otherwise duration * rate.
[[nodiscard]] Result<MediaInfo> probe(std::string_view path);

struct AudioInfo {
    std::uint32_t sample_rate = 0;
    std::uint16_t channels = 0;
    std::uint64_t duration_samples = 0;
    std::string codec;
    std::string sample_format;
};

struct DecodedAudioBlock {
    std::uint32_t sample_rate = 0;
    std::uint16_t channels = 0;
    std::int64_t start_sample = 0;
    std::uint32_t frames = 0;
    // Planar float32 PCM (channel-major: channel c frame i sits at c * frames + i).
    std::vector<float> planar_data;
};

class AudioReader {
public:
    ~AudioReader();
    AudioReader(const AudioReader&) = delete;
    AudioReader& operator=(const AudioReader&) = delete;
    AudioReader(AudioReader&&) noexcept;
    AudioReader& operator=(AudioReader&&) noexcept;

    /// Open first audio stream of `path` and convert decoded samples to planar `f32` at native rate.
    [[nodiscard]] static Result<std::unique_ptr<AudioReader>> open(std::string_view path);

    /// Read up to `num_frames` contiguous frames starting at native `start_sample` (sample-accurate seek).
    [[nodiscard]] Result<DecodedAudioBlock> read_frames(std::int64_t start_sample,
                                                        std::uint32_t num_frames);

    [[nodiscard]] const AudioInfo& info() const;

private:
    struct Impl;
    explicit AudioReader(std::unique_ptr<Impl> impl);
    std::unique_ptr<Impl> impl_;
};

enum class ProxyCodec : std::uint8_t {
    ProResProxy = 0,
    H264Hw = 1,
};

struct ProxyTranscodeOptions {
    std::string source_path;
    std::string output_path;
    ProxyCodec codec = ProxyCodec::ProResProxy;
    std::uint32_t target_width = 0;
    std::uint32_t target_height = 0;
    bool allow_sw_fallback = true;
};

struct ProxyTranscodeResult {
    std::uint32_t width = 0;
    std::uint32_t height = 0;
    std::int64_t frames_encoded = 0;
    std::string codec;
    std::string profile;
    std::string pixel_format;
    bool used_hardware = false;
    std::string notice;
};

/// Transcode `options.source_path` atomically into `options.output_path` as a `.mov` proxy
/// (`prores_proxy_half` default, `EMAD` §8, M2-06).
[[nodiscard]] Result<ProxyTranscodeResult> transcode_proxy(const ProxyTranscodeOptions& options);

enum class ContainerFormat : std::uint8_t {
    Mp4 = 0,
    Mov = 1,
    Mkv = 2,
    Mxf = 3,
};

enum class VideoEncodeCodec : std::uint8_t {
    H264 = 0,
    Hevc = 1,
    Av1 = 2,
    ProRes = 3,
    Dnxhr = 4,
    Ffv1 = 5,
    Vp9 = 6,
};

enum class RateControlMode : std::uint8_t {
    Auto = 0,
    ConstantQuality = 1,
    Vbr = 2,
    Cbr = 3,
};

enum class EncodeChromaSubsampling : std::uint8_t {
    Chroma420 = 0,
    Chroma422 = 1,
    Chroma444 = 2,
};

enum class AudioEncodeCodec : std::uint8_t {
    None = 0,
    Aac = 1,
    Pcm16 = 2,
    Pcm24 = 3,
    Flac = 4,
    Opus = 5,
};

enum class EncoderHwPreference : std::uint8_t {
    AutoHardwareFirst = 0,
    RequireHardware = 1,
    SoftwareOnly = 2,
};

struct HdrMetadataSpec {
    bool has_mastering_display = false;
    std::array<double, 6> display_primaries_xy{};
    std::array<double, 2> white_point_xy{};
    double max_luminance = 1000.0;
    double min_luminance = 0.0001;
    std::uint32_t max_cll = 0;
    std::uint32_t max_fall = 0;
};

struct EncodeJobSpec {
    std::string output_path;
    ContainerFormat container = ContainerFormat::Mov;
    std::uint32_t width = 1920;
    std::uint32_t height = 1080;
    std::int64_t fps_num = 24;
    std::int64_t fps_den = 1;
    VideoEncodeCodec video_codec = VideoEncodeCodec::ProRes;
    std::string video_profile;
    std::string forced_encoder_name;
    EncoderHwPreference hw_preference = EncoderHwPreference::AutoHardwareFirst;
    bool allow_sw_fallback = true;
    std::uint8_t bit_depth = 8;
    std::uint32_t bitrate_kbps = 0;
    std::uint32_t quality_crf = 0;
    std::uint32_t gop_size = 0;
    RateControlMode rate_control = RateControlMode::Auto;
    std::uint8_t preset_step = 0;  // 0 = encoder default, 1..=7 speed->quality (6 = High preset)
    EncodeChromaSubsampling chroma_subsampling = EncodeChromaSubsampling::Chroma420;
    std::uint8_t b_frames = 0;
    std::uint8_t look_ahead_frames = 0;
    std::string video_level;
    bool closed_gop = true;
    std::uint32_t encoder_device_index = 0;
    std::string color_range = "tv";
    std::string color_primaries = "bt709";
    std::string color_transfer = "bt709";
    std::string color_matrix = "bt709";
    std::string start_timecode;
    HdrMetadataSpec hdr;
    AudioEncodeCodec audio_codec = AudioEncodeCodec::None;
    std::uint32_t audio_sample_rate = 48000;
    std::uint16_t audio_channels = 2;
    std::uint32_t audio_bitrate_kbps = 0;
};

struct EncodeSummary {
    std::string output_path;
    std::int64_t frames_encoded = 0;
    std::uint64_t audio_samples_encoded = 0;
    std::string video_encoder;
    std::string audio_encoder;
    std::string profile;
    std::string profile_fourcc;
    std::string pixel_format;
    bool used_hardware = false;
    std::string notice;
};

/// Streaming multi-codec/container video + audio encoder and muxer (`EMAD` §6.3, §7.5, M2-07).
class MediaWriter {
public:
    ~MediaWriter();
    MediaWriter(const MediaWriter&) = delete;
    MediaWriter& operator=(const MediaWriter&) = delete;
    MediaWriter(MediaWriter&&) noexcept;
    MediaWriter& operator=(MediaWriter&&) noexcept;

    [[nodiscard]] static Result<std::unique_ptr<MediaWriter>> open(const EncodeJobSpec& spec);
    [[nodiscard]] static Result<std::unique_ptr<MediaWriter>> open_with_shared_device(
        const EncodeJobSpec& spec, std::shared_ptr<SharedHwDevice> shared_device);

    [[nodiscard]] bool accepts_gpu_encode_surfaces() const noexcept;
    [[nodiscard]] Result<bool> write_video_gpu_dx12_shared(std::uint64_t res_nt_handle,
                                                           std::uint64_t fence_nt_handle,
                                                           std::uint64_t fence_wait_value,
                                                           std::uint32_t width,
                                                           std::uint32_t height,
                                                           std::uint32_t dxgi_format);
    [[nodiscard]] Result<std::shared_ptr<VulkanFrameToken>> acquire_vulkan_encode_frame();
    [[nodiscard]] Result<bool> submit_vulkan_encode_frame(
        const std::shared_ptr<VulkanFrameToken>& token);

    [[nodiscard]] Result<bool> write_video_frame(std::uint32_t width,
                                                 std::uint32_t height,
                                                 std::string_view pixel_format,
                                                 const PlaneDesc* planes,
                                                 std::size_t num_planes,
                                                 const std::uint8_t* data,
                                                 std::size_t data_len);

    [[nodiscard]] Result<bool> write_encoded_video_packet(const std::uint8_t* data,
                                                          std::size_t data_len,
                                                          bool is_keyframe);

    [[nodiscard]] Result<bool> write_audio_planar_f32(std::uint32_t sample_rate,
                                                      std::uint16_t channels,
                                                      std::uint32_t frames,
                                                      const float* planar_data,
                                                      std::size_t data_len);

    [[nodiscard]] Result<EncodeSummary> finish();

private:
    struct Impl;
    explicit MediaWriter(std::unique_ptr<Impl> impl);
    std::unique_ptr<Impl> impl_;
};

struct JoinSegmentsSummary {
    std::string output_path;
    std::int64_t total_frames = 0;
    std::uint32_t segments_joined = 0;
    bool decode_verified = false;
};

/// Remux closed-GOP IDR-aligned video segments sequentially at IDR boundaries into `final_output_path`
/// (with optional muxed audio track) and verify every frame decodes cleanly (`M2-11`, `EMAD §7.5`).
[[nodiscard]] Result<JoinSegmentsSummary> remux_segments_idr_join(
    const std::vector<std::string>& segment_paths,
    std::string_view audio_source_path,
    std::string_view final_output_path,
    ContainerFormat container,
    std::string_view start_timecode = {});

}  // namespace umbra::media
