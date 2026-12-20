// DSD Umbra — cxx bridge shim implementation. Converts between the pure C++20
// library API (umbra::media / umbra::color / umbra::model3d) and cxx shared types.
// No exceptions escape except through functions declared `Result<>` in the
// bridge, which cxx turns into Rust `Err` (HR-04).
#include "umbra_bridge.hpp"

#include <atomic>
#include <mutex>
#include <stdexcept>
#include <string>
#include <unordered_map>

#include "umbra-ffi/src/lib.rs.h"
#include "umbra/hw_device.hpp"
#include "umbra/media_io.hpp"
#include "umbra/model_3d.hpp"
#include "umbra/ocio_backend.hpp"

namespace umbra::ffi {

namespace {
rust::Vec<rust::String> to_rust(const std::vector<std::string>& v) {
    rust::Vec<rust::String> out;
    out.reserve(v.size());
    for (const auto& s : v) out.push_back(rust::String(s));
    return out;
}
Rgb to_rgb(const umbra::color::Rgb& c) { return Rgb{c[0], c[1], c[2]}; }
umbra::color::Rgb from_rgb(const Rgb& c) { return {c.r, c.g, c.b}; }
DxgiMemorySegment to_seg(const umbra::gpu_sys::DxgiMemorySegment& s) {
    return DxgiMemorySegment{s.queried, s.budget_bytes, s.current_usage_bytes,
                             s.available_for_reservation_bytes, s.current_reservation_bytes};
}
DxgiAdapterMemoryInfo to_dxgi_info(const umbra::gpu_sys::DxgiAdapterMemoryInfo& i) {
    return DxgiAdapterMemoryInfo{
        i.found,
        i.adapter_index,
        i.vendor_id,
        i.device_id,
        i.subsys_id,
        i.revision,
        i.luid,
        rust::String(i.description),
        i.dedicated_vram_bytes,
        i.dedicated_sys_bytes,
        i.shared_sys_bytes,
        i.dxgi_flags,
        to_seg(i.local),
        to_seg(i.non_local),
    };
}
ProbeResult to_probe_result(std::int32_t status,
                            const std::string& message,
                            const umbra::media::MediaInfo& m) {
    return ProbeResult{status,
                       rust::String(message),
                       m.width,
                       m.height,
                       m.fps_num,
                       m.fps_den,
                       m.duration_frames,
                       m.vfr,
                       rust::String(m.codec),
                       rust::String(m.profile),
                       rust::String(m.profile_fourcc),
                       rust::String(m.pixel_format),
                       m.bit_depth,
                       m.audio_channels,
                       m.audio_sample_rate,
                       m.audio_duration_samples,
                       rust::String(m.color_range),
                       rust::String(m.color_primaries),
                       rust::String(m.color_transfer),
                       rust::String(m.color_matrix),
                       m.has_mastering_display,
                       m.hdr_max_luminance,
                       m.hdr_min_luminance,
                       m.hdr_max_cll,
                       m.hdr_max_fall,
                       rust::String(m.start_timecode),
                       m.start_timecode_frame};
}
struct HandleRegistry {
    std::mutex mu;
    std::atomic<std::uint64_t> next_id{1};
    std::unordered_map<std::uint64_t, std::shared_ptr<umbra::media::SharedHwDevice>> shared_devs;
    std::unordered_map<std::uint64_t, std::shared_ptr<void>> dx12_leases;
    std::unordered_map<std::uint64_t, std::shared_ptr<umbra::media::VulkanFrameToken>> vk_tokens;
};

HandleRegistry& handle_registry() {
    static auto* reg = new HandleRegistry();
    return *reg;
}

std::shared_ptr<umbra::media::SharedHwDevice> lookup_shared_device(std::uint64_t id) {
    if (id == 0) {
        return nullptr;
    }
    auto& reg = handle_registry();
    std::lock_guard<std::mutex> lock(reg.mu);
    auto it = reg.shared_devs.find(id);
    return (it != reg.shared_devs.end()) ? it->second : nullptr;
}

FfiVulkanFrameSnapshot to_ffi_vk_snap(std::int32_t status,
                                      const std::string& msg,
                                      const umbra::media::VulkanFrameSnapshot& s) {
    return FfiVulkanFrameSnapshot{status,
                                  rust::String(msg),
                                  s.vk_images,
                                  s.vk_layouts,
                                  s.vk_sems,
                                  s.vk_sem_values,
                                  s.vk_queue_families,
                                  s.vk_formats,
                                  s.num_images};
}

umbra::media::DecodeOptions to_native_decode_options(const FfiDecodeOptions& options) {
    umbra::media::DecodeOptions opts;
    opts.target_fps_num = options.target_fps_num;
    opts.target_fps_den = options.target_fps_den;
    opts.preference =
        (options.preference <= static_cast<std::uint8_t>(umbra::media::DecodePreference::PreferQsv))
            ? static_cast<umbra::media::DecodePreference>(options.preference)
            : umbra::media::DecodePreference::HardwareAuto;
    opts.prefer_vulkan_video = options.prefer_vulkan_video;
    opts.force_hw_failure_after_frames = options.force_hw_failure_after_frames;
    return opts;
}

umbra::media::EncodeJobSpec to_native_encode_spec(const FfiEncodeJobSpec& spec) {
    umbra::media::EncodeJobSpec native;
    native.output_path = std::string(spec.output_path.data(), spec.output_path.size());
    native.container = static_cast<umbra::media::ContainerFormat>(spec.container);
    native.width = spec.width;
    native.height = spec.height;
    native.fps_num = spec.fps_num;
    native.fps_den = spec.fps_den;
    native.video_codec = static_cast<umbra::media::VideoEncodeCodec>(spec.video_codec);
    native.video_profile = std::string(spec.video_profile.data(), spec.video_profile.size());
    native.forced_encoder_name =
        std::string(spec.forced_encoder_name.data(), spec.forced_encoder_name.size());
    native.hw_preference = static_cast<umbra::media::EncoderHwPreference>(spec.hw_preference);
    native.allow_sw_fallback = spec.allow_sw_fallback;
    native.bit_depth = spec.bit_depth;
    native.bitrate_kbps = spec.bitrate_kbps;
    native.quality_crf = spec.quality_crf;
    native.gop_size = spec.gop_size;
    native.rate_control = static_cast<umbra::media::RateControlMode>(spec.rate_control);
    native.preset_step = spec.preset_step;
    native.chroma_subsampling =
        static_cast<umbra::media::EncodeChromaSubsampling>(spec.chroma_subsampling);
    native.b_frames = spec.b_frames;
    native.look_ahead_frames = spec.look_ahead_frames;
    native.video_level = std::string(spec.video_level.data(), spec.video_level.size());
    native.closed_gop = spec.closed_gop;
    native.encoder_device_index = spec.encoder_device_index;
    native.color_range = std::string(spec.color_range.data(), spec.color_range.size());
    native.color_primaries = std::string(spec.color_primaries.data(), spec.color_primaries.size());
    native.color_transfer = std::string(spec.color_transfer.data(), spec.color_transfer.size());
    native.color_matrix = std::string(spec.color_matrix.data(), spec.color_matrix.size());
    native.start_timecode = std::string(spec.start_timecode.data(), spec.start_timecode.size());
    native.hdr.has_mastering_display = spec.hdr_has_mastering_display;
    native.hdr.display_primaries_xy = {spec.hdr_primaries_xy[0], spec.hdr_primaries_xy[1],
                                       spec.hdr_primaries_xy[2], spec.hdr_primaries_xy[3],
                                       spec.hdr_primaries_xy[4], spec.hdr_primaries_xy[5]};
    native.hdr.white_point_xy = {spec.hdr_white_point_xy[0], spec.hdr_white_point_xy[1]};
    native.hdr.max_luminance = spec.hdr_max_luminance;
    native.hdr.min_luminance = spec.hdr_min_luminance;
    native.hdr.max_cll = spec.hdr_max_cll;
    native.hdr.max_fall = spec.hdr_max_fall;
    native.audio_codec = static_cast<umbra::media::AudioEncodeCodec>(spec.audio_codec);
    native.audio_sample_rate = spec.audio_sample_rate;
    native.audio_channels = spec.audio_channels;
    native.audio_bitrate_kbps = spec.audio_bitrate_kbps;
    return native;
}

DecodedVideoFrame to_decoded_frame(const umbra::Result<umbra::media::DecodedFrame>& r) {
    DecodedVideoFrame out{};
    out.status = static_cast<std::int32_t>(r.status);
    out.message = rust::String(r.message);
    if (!r.is_ok()) {
        return out;
    }
    const auto& f = r.value;
    out.timeline_frame = f.timeline_frame;
    out.source_pts = f.source_pts;
    out.pts_num = f.pts_num;
    out.pts_den = f.pts_den;
    out.width = f.width;
    out.height = f.height;
    out.bit_depth = f.bit_depth;
    out.num_planes = f.num_planes;
    out.is_keyframe = f.is_keyframe;
    out.pixel_format = rust::String(f.pixel_format);
    out.color_range = rust::String(f.color_range);
    out.color_primaries = rust::String(f.color_primaries);
    out.color_transfer = rust::String(f.color_transfer);
    out.color_matrix = rust::String(f.color_matrix);
    out.chroma_location = rust::String(f.chroma_location);
    out.planes.reserve(f.num_planes);
    for (std::uint8_t p = 0; p < f.num_planes && p < 4; ++p) {
        const auto& pd = f.planes[p];
        out.planes.push_back(FramePlane{pd.offset, pd.row_bytes, pd.width, pd.height});
    }
    out.data.reserve(f.data.size());
    for (std::uint8_t b : f.data) {
        out.data.push_back(b);
    }
    return out;
}
MediaReaderStats to_reader_stats(const umbra::media::ReaderStats& s) {
    return MediaReaderStats{s.cache_hits,
                            s.cache_misses,
                            s.seeks,
                            s.decoded_frames,
                            s.cache_len,
                            s.cache_capacity,
                            s.vfr,
                            s.duration_frames,
                            s.last_frame,
                            s.using_hardware,
                            s.zero_copy,
                            rust::String(s.decode_backend),
                            rust::String(s.decode_notice),
                            s.hw_frames,
                            s.sw_frames,
                            s.hw_fallbacks};
}
AudioInfo to_audio_info(const umbra::media::AudioInfo& a) {
    return AudioInfo{a.sample_rate, a.channels, a.duration_samples, rust::String(a.codec),
                     rust::String(a.sample_format)};
}
DecodedAudioBlock to_decoded_audio_block(const umbra::Result<umbra::media::DecodedAudioBlock>& r) {
    DecodedAudioBlock out{};
    out.status = static_cast<std::int32_t>(r.status);
    out.message = rust::String(r.message);
    if (!r.is_ok()) {
        return out;
    }
    const auto& b = r.value;
    out.sample_rate = b.sample_rate;
    out.channels = b.channels;
    out.start_sample = b.start_sample;
    out.frames = b.frames;
    out.planar_data.reserve(b.planar_data.size());
    for (float s : b.planar_data) {
        out.planar_data.push_back(s);
    }
    return out;
}
}  // namespace

DxgiAdapterMemoryInfo DxgiBudgetWatcherHandle::current() const {
    if (watcher_ == nullptr) {
        return DxgiAdapterMemoryInfo{};
    }
    return to_dxgi_info(watcher_->current());
}

bool DxgiBudgetWatcherHandle::poll_changed(DxgiAdapterMemoryInfo& out) const {
    if (watcher_ == nullptr) {
        return false;
    }
    umbra::gpu_sys::DxgiAdapterMemoryInfo native{};
    if (watcher_->poll_changed(native)) {
        out = to_dxgi_info(native);
        return true;
    }
    return false;
}

Rgb CubeLutHandle::apply_tetrahedral(Rgb in) const {
    return to_rgb(lut_.apply(from_rgb(in), umbra::color::Interp3d::Tetrahedral));
}

Rgb CubeLutHandle::apply_trilinear(Rgb in) const {
    return to_rgb(lut_.apply(from_rgb(in), umbra::color::Interp3d::Trilinear));
}

OcioBakedLutData CubeLutHandle::export_data() const {
    OcioBakedLutData out{};
    out.status = static_cast<std::int32_t>(umbra::Status::Ok);
    out.cache_id = rust::String(lut_.title);
    out.size_1d = lut_.size_1d;
    out.size_3d = lut_.size_3d;
    out.shaper_min = lut_.domain_min_1d[0];
    out.shaper_max = lut_.domain_max_1d[0];
    out.shaper_mode = 0;
    out.domain_min = lut_.domain_min_3d[0];
    out.domain_max = lut_.domain_max_3d[0];
    out.table_1d.reserve(lut_.table_1d.size() * 3);
    for (const auto& rgb : lut_.table_1d) {
        out.table_1d.push_back(rgb[0]);
        out.table_1d.push_back(rgb[1]);
        out.table_1d.push_back(rgb[2]);
    }
    out.table_3d.reserve(lut_.table_3d.size() * 3);
    for (const auto& rgb : lut_.table_3d) {
        out.table_3d.push_back(rgb[0]);
        out.table_3d.push_back(rgb[1]);
        out.table_3d.push_back(rgb[2]);
    }
    return out;
}

MediaBackendInfo media_backend_info() {
    const auto i = umbra::media::backend_info();
    return MediaBackendInfo{i.ffmpeg_enabled, rust::String(i.ffmpeg_version),
                            rust::String(i.configure_line), to_rust(i.hw_decoders),
                            to_rust(i.hw_encoders)};
}

ProbeResult probe_media(rust::Str path) {
    const auto r = umbra::media::probe(std::string_view(path.data(), path.size()));
    return to_probe_result(static_cast<std::int32_t>(r.status), r.message, r.value);
}

DecodedVideoFrame MediaReaderHandle::read_frame(std::int64_t timeline_frame) {
    if (reader_ == nullptr) {
        return DecodedVideoFrame{};
    }
    return to_decoded_frame(reader_->read_frame(timeline_frame));
}

FfiGpuDecodedFrame MediaReaderHandle::read_frame_gpu(std::int64_t timeline_frame) {
    if (reader_ == nullptr) {
        return FfiGpuDecodedFrame{};
    }
    auto r = reader_->read_frame_gpu(timeline_frame);
    FfiGpuDecodedFrame out{};
    out.status = static_cast<std::int32_t>(r.status);
    out.message = rust::String(r.message);
    if (!r.is_ok()) {
        return out;
    }
    auto& g = r.value;
    out.is_gpu_surface = g.is_gpu_surface;
    out.backend_kind = static_cast<std::uint8_t>(g.backend);
    out.sw_pix_fmt = rust::String(g.sw_pix_fmt);
    out.dxgi_format = g.dxgi_format;
    out.d3d12_resource = g.d3d12_resource;
    out.d3d12_subresource = g.d3d12_subresource;
    out.d3d12_fence = g.d3d12_fence;
    out.d3d12_fence_value = g.d3d12_fence_value;
    if (g.is_gpu_surface) {
        auto& reg = handle_registry();
        if (g.gpu_frame_owner) {
            const std::uint64_t id = reg.next_id.fetch_add(1, std::memory_order_relaxed);
            std::lock_guard<std::mutex> lock(reg.mu);
            reg.dx12_leases.emplace(id, std::move(g.gpu_frame_owner));
            out.dx12_lease_id = id;
        }
        if (g.vk_token) {
            const std::uint64_t id = reg.next_id.fetch_add(1, std::memory_order_relaxed);
            std::lock_guard<std::mutex> lock(reg.mu);
            reg.vk_tokens.emplace(id, std::move(g.vk_token));
            out.vk_token_id = id;
        }
    }
    out.cpu_frame = to_decoded_frame(
        umbra::Result<umbra::media::DecodedFrame>::ok(std::move(g.frame_meta)));
    return out;
}

std::int32_t MediaReaderHandle::prefetch(std::int64_t start_timeline_frame, std::uint32_t count) {
    if (reader_ == nullptr) {
        return static_cast<std::int32_t>(umbra::Status::Internal);
    }
    return static_cast<std::int32_t>(reader_->prefetch(start_timeline_frame, count));
}

MediaReaderStats MediaReaderHandle::stats() const {
    if (reader_ == nullptr) {
        return MediaReaderStats{};
    }
    return to_reader_stats(reader_->stats());
}

ProbeResult MediaReaderHandle::info() const {
    if (reader_ == nullptr) {
        return ProbeResult{};
    }
    return to_probe_result(static_cast<std::int32_t>(umbra::Status::Ok), "", reader_->info());
}

DecodedVideoFrame PooledMediaReaderHandle::read_frame(std::int64_t timeline_frame) {
    if (lease_.reader() == nullptr) {
        return DecodedVideoFrame{};
    }
    return to_decoded_frame(lease_.reader()->read_frame(timeline_frame));
}

std::int32_t PooledMediaReaderHandle::prefetch(std::int64_t start_timeline_frame,
                                               std::uint32_t count) {
    if (lease_.reader() == nullptr) {
        return static_cast<std::int32_t>(umbra::Status::Internal);
    }
    return static_cast<std::int32_t>(lease_.reader()->prefetch(start_timeline_frame, count));
}

MediaReaderStats PooledMediaReaderHandle::stats() const {
    if (lease_.reader() == nullptr) {
        return MediaReaderStats{};
    }
    return to_reader_stats(lease_.reader()->stats());
}

ProbeResult PooledMediaReaderHandle::info() const {
    if (lease_.reader() == nullptr) {
        return ProbeResult{};
    }
    return to_probe_result(static_cast<std::int32_t>(umbra::Status::Ok), "",
                           lease_.reader()->info());
}

std::unique_ptr<PooledMediaReaderHandle> MediaReaderPoolHandle::acquire(
    rust::Str path,
    std::int64_t target_fps_num,
    std::int64_t target_fps_den,
    std::int64_t hint_frame,
    std::int32_t& out_status,
    rust::String& out_message) const {
    auto r = pool_.try_acquire(std::string_view(path.data(), path.size()), target_fps_num,
                               target_fps_den, hint_frame);
    out_status = static_cast<std::int32_t>(r.status);
    out_message = rust::String(r.message);
    if (!r.is_ok()) {
        return nullptr;
    }
    return std::make_unique<PooledMediaReaderHandle>(std::move(r.value));
}

MediaPoolStats MediaReaderPoolHandle::stats() const {
    const auto s = pool_.stats();
    return MediaPoolStats{s.max_per_item, s.max_total_idle, s.active_leases,
                          s.idle_readers, s.total_opens,    s.reused_leases};
}

std::uint64_t create_shared_hw_device(const FfiSharedDeviceDesc& desc,
                                         std::int32_t& out_status,
                                         rust::String& out_message) {
    umbra::media::SharedDeviceDesc native;
    native.backend = (desc.backend_kind == 1)
                         ? umbra::media::SharedBackendKind::Dx12
                         : ((desc.backend_kind == 2) ? umbra::media::SharedBackendKind::Vulkan
                                                     : umbra::media::SharedBackendKind::None);
    native.adapter_vendor_id = desc.adapter_vendor_id;
    native.adapter_device_id = desc.adapter_device_id;
    native.adapter_luid = desc.adapter_luid;
    native.d3d12_device = desc.d3d12_device;
    native.d3d12_queue = desc.d3d12_queue;
    native.vk_instance = desc.vk_instance;
    native.vk_physical_device = desc.vk_physical_device;
    native.vk_device = desc.vk_device;
    native.vk_get_instance_proc_addr = desc.vk_get_instance_proc_addr;
    native.vk_graphics_queue_family = desc.vk_graphics_queue_family;
    native.vk_graphics_queue_index = desc.vk_graphics_queue_index;
    native.vk_inst_extensions.reserve(desc.vk_inst_extensions.size());
    for (const auto& s : desc.vk_inst_extensions) {
        native.vk_inst_extensions.emplace_back(s.data(), s.size());
    }
    native.vk_dev_extensions.reserve(desc.vk_dev_extensions.size());
    for (const auto& s : desc.vk_dev_extensions) {
        native.vk_dev_extensions.emplace_back(s.data(), s.size());
    }
    native.vk_queue_families.reserve(desc.vk_queue_families.size());
    for (const auto& q : desc.vk_queue_families) {
        native.vk_queue_families.push_back(
            umbra::media::SharedVulkanQueueFamily{q.index, q.queue_count, q.flags, q.video_caps});
    }
    auto r = umbra::media::SharedHwDevice::create(native);
    out_status = static_cast<std::int32_t>(r.status);
    out_message = rust::String(r.message);
    if (!r.is_ok() || !r.value) {
        return 0;
    }
    auto& reg = handle_registry();
    const std::uint64_t id = reg.next_id.fetch_add(1, std::memory_order_relaxed);
    std::lock_guard<std::mutex> lock(reg.mu);
    reg.shared_devs.emplace(id, std::move(r.value));
    return id;
}

FfiSharedEncodeHandles create_d3d11_shared_encode_handles(std::uint64_t shared_device_id,
                                                          std::uint32_t width,
                                                          std::uint32_t height,
                                                          std::uint8_t bit_depth) {
    FfiSharedEncodeHandles out{};
    auto shared = lookup_shared_device(shared_device_id);
    if (!shared) {
        out.status = static_cast<std::int32_t>(umbra::Status::InvalidArgument);
        out.message = rust::String("unknown shared_device handle");
        return out;
    }
    auto r = shared->create_shared_d3d11_encode_surface(width, height, bit_depth);
    out.status = static_cast<std::int32_t>(r.status);
    out.message = rust::String(r.message);
    if (r.is_ok()) {
        out.resource_nt_handle = r.value.resource_nt_handle;
        out.fence_nt_handle = r.value.fence_nt_handle;
        out.dxgi_format = r.value.dxgi_format;
    }
    return out;
}

void release_shared_hw_device(std::uint64_t id) {
    if (id == 0) return;
    auto& reg = handle_registry();
    std::shared_ptr<umbra::media::SharedHwDevice> dropped;
    {
        std::lock_guard<std::mutex> lock(reg.mu);
        auto it = reg.shared_devs.find(id);
        if (it != reg.shared_devs.end()) {
            dropped = std::move(it->second);
            reg.shared_devs.erase(it);
        }
    }
}

void release_dx12_frame_lease(std::uint64_t id) {
    if (id == 0) return;
    auto& reg = handle_registry();
    std::shared_ptr<void> dropped;
    {
        std::lock_guard<std::mutex> lock(reg.mu);
        auto it = reg.dx12_leases.find(id);
        if (it != reg.dx12_leases.end()) {
            dropped = std::move(it->second);
            reg.dx12_leases.erase(it);
        }
    }
}

void release_vulkan_frame_token(std::uint64_t id) {
    if (id == 0) return;
    auto& reg = handle_registry();
    std::shared_ptr<umbra::media::VulkanFrameToken> dropped;
    {
        std::lock_guard<std::mutex> lock(reg.mu);
        auto it = reg.vk_tokens.find(id);
        if (it != reg.vk_tokens.end()) {
            dropped = std::move(it->second);
            reg.vk_tokens.erase(it);
        }
    }
}

FfiVulkanFrameSnapshot vulkan_token_snapshot(std::uint64_t token_id) {
    std::shared_ptr<umbra::media::VulkanFrameToken> tok;
    {
        auto& reg = handle_registry();
        std::lock_guard<std::mutex> lock(reg.mu);
        auto it = reg.vk_tokens.find(token_id);
        if (it != reg.vk_tokens.end()) tok = it->second;
    }
    if (!tok) {
        return to_ffi_vk_snap(static_cast<std::int32_t>(umbra::Status::InvalidArgument),
                              "unknown VulkanFrameToken", {});
    }
    auto r = tok->snapshot_unlocked();
    return to_ffi_vk_snap(static_cast<std::int32_t>(r.status), r.message, r.value);
}

FfiVulkanFrameSnapshot vulkan_token_lock(std::uint64_t token_id) {
    std::shared_ptr<umbra::media::VulkanFrameToken> tok;
    {
        auto& reg = handle_registry();
        std::lock_guard<std::mutex> lock(reg.mu);
        auto it = reg.vk_tokens.find(token_id);
        if (it != reg.vk_tokens.end()) tok = it->second;
    }
    if (!tok) {
        return to_ffi_vk_snap(static_cast<std::int32_t>(umbra::Status::InvalidArgument),
                              "unknown VulkanFrameToken", {});
    }
    auto r = tok->lock_frame();
    return to_ffi_vk_snap(static_cast<std::int32_t>(r.status), r.message, r.value);
}

std::int32_t vulkan_token_unlock(std::uint64_t token_id,
                                 std::array<std::int32_t, 4> layouts,
                                 std::array<std::uint64_t, 4> sem_values) {
    std::shared_ptr<umbra::media::VulkanFrameToken> tok;
    {
        auto& reg = handle_registry();
        std::lock_guard<std::mutex> lock(reg.mu);
        auto it = reg.vk_tokens.find(token_id);
        if (it != reg.vk_tokens.end()) tok = it->second;
    }
    if (!tok) {
        return static_cast<std::int32_t>(umbra::Status::InvalidArgument);
    }
    return static_cast<std::int32_t>(tok->unlock_frame(layouts, sem_values));
}

std::unique_ptr<MediaReaderHandle> open_media_reader_with_options(rust::Str path,
                                                                  const FfiDecodeOptions& options,
                                                                  std::int32_t& out_status,
                                                                  rust::String& out_message) {
    return open_media_reader_shared(path, options, 0, out_status, out_message);
}

std::unique_ptr<MediaReaderHandle> open_media_reader_shared(rust::Str path,
                                                            const FfiDecodeOptions& options,
                                                            std::uint64_t shared_device_id,
                                                            std::int32_t& out_status,
                                                            rust::String& out_message) {
    const auto opts = to_native_decode_options(options);
    auto shared = lookup_shared_device(shared_device_id);
    auto r = umbra::media::VideoReader::open_with_shared_device(
        std::string_view(path.data(), path.size()), opts, std::move(shared));
    out_status = static_cast<std::int32_t>(r.status);
    out_message = rust::String(r.message);
    if (!r.is_ok()) {
        return nullptr;
    }
    return std::make_unique<MediaReaderHandle>(std::move(r.value));
}

std::unique_ptr<MediaReaderPoolHandle> new_media_reader_pool(std::uint32_t max_per_item,
                                                             std::uint32_t max_total_idle) {
    return std::make_unique<MediaReaderPoolHandle>(max_per_item, max_total_idle);
}

DecodedAudioBlock AudioReaderHandle::read_frames(std::int64_t start_sample,
                                                 std::uint32_t num_frames) {
    if (reader_ == nullptr) {
        return DecodedAudioBlock{static_cast<std::int32_t>(umbra::Status::Internal),
                                 rust::String("null AudioReader"),
                                 0,
                                 0,
                                 0,
                                 0,
                                 {}};
    }
    return to_decoded_audio_block(reader_->read_frames(start_sample, num_frames));
}

AudioInfo AudioReaderHandle::info() const {
    if (reader_ == nullptr) {
        return AudioInfo{};
    }
    return to_audio_info(reader_->info());
}

std::unique_ptr<AudioReaderHandle> open_audio_reader(rust::Str path,
                                                     std::int32_t& out_status,
                                                     rust::String& out_message) {
    auto r = umbra::media::AudioReader::open(std::string_view(path.data(), path.size()));
    out_status = static_cast<std::int32_t>(r.status);
    out_message = rust::String(r.message);
    if (!r.is_ok()) {
        return nullptr;
    }
    return std::make_unique<AudioReaderHandle>(std::move(r.value));
}

ProbeResult EncodedPacketReaderHandle::info() const {
    if (reader_ == nullptr) {
        return ProbeResult{};
    }
    return to_probe_result(static_cast<std::int32_t>(umbra::Status::Ok), {}, reader_->info());
}

FfiEncodedVideoPacket EncodedPacketReaderHandle::read_next_packet() {
    if (reader_ == nullptr) {
        return FfiEncodedVideoPacket{
            static_cast<std::int32_t>(umbra::Status::Internal),
            rust::String("null EncodedPacketReader"),
            0,
            0,
            false,
            true,
            {},
        };
    }
    auto r = reader_->read_next_packet();
    FfiEncodedVideoPacket out{};
    out.status = static_cast<std::int32_t>(r.status);
    out.message = rust::String(r.message);
    if (!r.is_ok()) {
        return out;
    }
    out.frame_index = r.value.frame_index;
    out.pts = r.value.pts;
    out.is_keyframe = r.value.is_keyframe;
    out.eof = r.value.eof;
    out.data.reserve(r.value.data.size());
    for (std::uint8_t b : r.value.data) {
        out.data.push_back(b);
    }
    return out;
}

std::int32_t EncodedPacketReaderHandle::rewind() {
    if (reader_ == nullptr) {
        return static_cast<std::int32_t>(umbra::Status::Internal);
    }
    return static_cast<std::int32_t>(reader_->rewind());
}

std::unique_ptr<EncodedPacketReaderHandle> open_encoded_packet_reader(rust::Str path,
                                                                      std::int32_t& out_status,
                                                                      rust::String& out_message) {
    auto r = umbra::media::EncodedPacketReader::open(std::string_view(path.data(), path.size()));
    out_status = static_cast<std::int32_t>(r.status);
    out_message = rust::String(r.message);
    if (!r.is_ok()) {
        return nullptr;
    }
    return std::make_unique<EncodedPacketReaderHandle>(std::move(r.value));
}

ProxyTranscodeResult transcode_proxy(const ProxyTranscodeOptions& options) {
    umbra::media::ProxyTranscodeOptions opts;
    opts.source_path = std::string(options.source_path.data(), options.source_path.size());
    opts.output_path = std::string(options.output_path.data(), options.output_path.size());
    opts.codec = (options.codec == 1) ? umbra::media::ProxyCodec::H264Hw
                                      : umbra::media::ProxyCodec::ProResProxy;
    opts.target_width = options.target_width;
    opts.target_height = options.target_height;
    opts.allow_sw_fallback = options.allow_sw_fallback;

    auto r = umbra::media::transcode_proxy(opts);
    return ProxyTranscodeResult{static_cast<std::int32_t>(r.status),
                                rust::String(r.message),
                                r.value.width,
                                r.value.height,
                                r.value.frames_encoded,
                                rust::String(r.value.codec),
                                rust::String(r.value.profile),
                                rust::String(r.value.pixel_format),
                                r.value.used_hardware,
                                rust::String(r.value.notice)};
}

std::unique_ptr<MediaWriterHandle> open_media_writer(const FfiEncodeJobSpec& spec,
                                                     std::int32_t& out_status,
                                                     rust::String& out_message) {
    return open_media_writer_shared(spec, 0, out_status, out_message);
}

std::unique_ptr<MediaWriterHandle> open_media_writer_shared(const FfiEncodeJobSpec& spec,
                                                            std::uint64_t shared_device_id,
                                                            std::int32_t& out_status,
                                                            rust::String& out_message) {
    const auto native = to_native_encode_spec(spec);
    auto shared = lookup_shared_device(shared_device_id);
    auto r = umbra::media::MediaWriter::open_with_shared_device(native, std::move(shared));
    out_status = static_cast<std::int32_t>(r.status);
    out_message = rust::String(r.message);
    if (!r.is_ok()) {
        return nullptr;
    }
    return std::make_unique<MediaWriterHandle>(std::move(r.value));
}

bool MediaWriterHandle::accepts_gpu_encode_surfaces() const {
    return writer_ != nullptr && writer_->accepts_gpu_encode_surfaces();
}

FfiEncodeStatus MediaWriterHandle::write_video_gpu_dx12_shared(std::uint64_t res_nt_handle,
                                                               std::uint64_t fence_nt_handle,
                                                               std::uint64_t fence_wait_value,
                                                               std::uint32_t width,
                                                               std::uint32_t height,
                                                               std::uint32_t dxgi_format) {
    if (writer_ == nullptr) {
        return FfiEncodeStatus{static_cast<std::int32_t>(umbra::Status::Internal),
                               rust::String("null MediaWriter")};
    }
    auto r = writer_->write_video_gpu_dx12_shared(res_nt_handle, fence_nt_handle,
                                                   fence_wait_value, width, height, dxgi_format);
    return FfiEncodeStatus{static_cast<std::int32_t>(r.status), rust::String(r.message)};
}

FfiEncodeStatus MediaWriterHandle::acquire_vulkan_encode_frame(std::uint64_t& out_token_id) {
    out_token_id = 0;
    if (writer_ == nullptr) {
        return FfiEncodeStatus{static_cast<std::int32_t>(umbra::Status::Internal),
                               rust::String("null MediaWriter")};
    }
    auto r = writer_->acquire_vulkan_encode_frame();
    if (!r.is_ok() || !r.value) {
        return FfiEncodeStatus{static_cast<std::int32_t>(r.status), rust::String(r.message)};
    }
    auto& reg = handle_registry();
    const std::uint64_t id = reg.next_id.fetch_add(1, std::memory_order_relaxed);
    std::lock_guard<std::mutex> lock(reg.mu);
    reg.vk_tokens.emplace(id, std::move(r.value));
    out_token_id = id;
    return FfiEncodeStatus{static_cast<std::int32_t>(umbra::Status::Ok), rust::String()};
}

FfiEncodeStatus MediaWriterHandle::submit_vulkan_encode_frame(std::uint64_t token_id) {
    if (writer_ == nullptr) {
        return FfiEncodeStatus{static_cast<std::int32_t>(umbra::Status::Internal),
                               rust::String("null MediaWriter")};
    }
    std::shared_ptr<umbra::media::VulkanFrameToken> tok;
    {
        auto& reg = handle_registry();
        std::lock_guard<std::mutex> lock(reg.mu);
        auto it = reg.vk_tokens.find(token_id);
        if (it != reg.vk_tokens.end()) tok = it->second;
    }
    auto r = writer_->submit_vulkan_encode_frame(tok);
    return FfiEncodeStatus{static_cast<std::int32_t>(r.status), rust::String(r.message)};
}

FfiEncodeStatus MediaWriterHandle::write_video_frame(std::uint32_t width,
                                                     std::uint32_t height,
                                                     rust::Str pixel_format,
                                                     rust::Slice<const FramePlane> planes,
                                                     rust::Slice<const std::uint8_t> data) {
    if (writer_ == nullptr) {
        return FfiEncodeStatus{static_cast<std::int32_t>(umbra::Status::Internal),
                               rust::String("null MediaWriter")};
    }
    std::array<umbra::media::PlaneDesc, 4> native_planes{};
    const std::size_t n = std::min<std::size_t>(planes.size(), 4);
    for (std::size_t i = 0; i < n; ++i) {
        native_planes[i] = umbra::media::PlaneDesc{
            planes[i].offset, planes[i].row_bytes, planes[i].width, planes[i].height};
    }
    auto r = writer_->write_video_frame(
        width, height, std::string_view(pixel_format.data(), pixel_format.size()),
        native_planes.data(), n, data.data(), data.size());
    return FfiEncodeStatus{static_cast<std::int32_t>(r.status), rust::String(r.message)};
}

FfiEncodeStatus MediaWriterHandle::write_encoded_video_packet(
    rust::Slice<const std::uint8_t> data, bool is_keyframe) {
    if (writer_ == nullptr) {
        return FfiEncodeStatus{static_cast<std::int32_t>(umbra::Status::Internal),
                               rust::String("null MediaWriter")};
    }
    auto r = writer_->write_encoded_video_packet(data.data(), data.size(), is_keyframe);
    return FfiEncodeStatus{static_cast<std::int32_t>(r.status), rust::String(r.message)};
}

FfiEncodeStatus MediaWriterHandle::write_audio_planar_f32(std::uint32_t sample_rate,
                                                          std::uint16_t channels,
                                                          std::uint32_t frames,
                                                          rust::Slice<const float> planar_data) {
    if (writer_ == nullptr) {
        return FfiEncodeStatus{static_cast<std::int32_t>(umbra::Status::Internal),
                               rust::String("null MediaWriter")};
    }
    auto r = writer_->write_audio_planar_f32(
        sample_rate, channels, frames, planar_data.data(), planar_data.size());
    return FfiEncodeStatus{static_cast<std::int32_t>(r.status), rust::String(r.message)};
}

FfiEncodeSummary MediaWriterHandle::finish() {
    if (writer_ == nullptr) {
        return FfiEncodeSummary{static_cast<std::int32_t>(umbra::Status::Internal),
                                rust::String("null MediaWriter"),
                                rust::String(),
                                0,
                                0,
                                rust::String(),
                                rust::String(),
                                rust::String(),
                                rust::String(),
                                rust::String(),
                                false,
                                rust::String()};
    }
    auto r = writer_->finish();
    return FfiEncodeSummary{static_cast<std::int32_t>(r.status),
                            rust::String(r.message),
                            rust::String(r.value.output_path),
                            r.value.frames_encoded,
                            r.value.audio_samples_encoded,
                            rust::String(r.value.video_encoder),
                            rust::String(r.value.audio_encoder),
                            rust::String(r.value.profile),
                            rust::String(r.value.profile_fourcc),
                            rust::String(r.value.pixel_format),
                            r.value.used_hardware,
                            rust::String(r.value.notice)};
}

ColorBackendInfo color_backend_info() {
    const auto r = umbra::color::ocio_load("builtin://umbra-studio-v1");
    return ColorBackendInfo{r.value.enabled, rust::String(r.value.version), rust::String(r.message)};
}

OcioConfigInfo ocio_load_config(rust::Str config) {
    const auto r = umbra::color::ocio_load(std::string_view(config.data(), config.size()));
    rust::Vec<rust::String> spaces;
    for (const auto& s : r.value.color_spaces) {
        spaces.emplace_back(s);
    }
    rust::Vec<rust::String> displays;
    for (const auto& d : r.value.displays) {
        displays.emplace_back(d);
    }
    return OcioConfigInfo{static_cast<std::int32_t>(r.status),
                          rust::String(r.message),
                          r.value.enabled,
                          rust::String(r.value.version),
                          rust::String(r.value.config_name),
                          rust::String(r.value.config_path),
                          std::move(spaces),
                          std::move(displays)};
}

OcioBakedLutData ocio_bake_transform(rust::Str config,
                                     rust::Str src,
                                     rust::Str dst,
                                     std::uint32_t cube_size,
                                     bool input_is_linear) {
    auto r = umbra::color::ocio_bake_transform(
        std::string_view(config.data(), config.size()),
        std::string_view(src.data(), src.size()),
        std::string_view(dst.data(), dst.size()),
        cube_size,
        input_is_linear);
    rust::Vec<float> t1;
    t1.reserve(r.value.table_1d.size());
    for (float v : r.value.table_1d) {
        t1.push_back(v);
    }
    rust::Vec<float> t3;
    t3.reserve(r.value.table_3d.size());
    for (float v : r.value.table_3d) {
        t3.push_back(v);
    }
    return OcioBakedLutData{static_cast<std::int32_t>(r.status),
                            rust::String(r.message),
                            rust::String(r.value.cache_id),
                            r.value.size_1d,
                            r.value.size_3d,
                            r.value.shaper_min,
                            r.value.shaper_max,
                            r.value.shaper_mode,
                            r.value.domain_min,
                            r.value.domain_max,
                            std::move(t1),
                            std::move(t3)};
}

OcioEvalResult ocio_eval_cpu(rust::Str config,
                             rust::Str src,
                             rust::Str dst,
                             rust::Slice<const float> rgb_in) {
    auto r = umbra::color::ocio_eval_cpu(
        std::string_view(config.data(), config.size()),
        std::string_view(src.data(), src.size()),
        std::string_view(dst.data(), dst.size()),
        rgb_in.data(),
        rgb_in.size() / 3U);
    rust::Vec<float> out;
    out.reserve(r.value.size());
    for (float v : r.value) {
        out.push_back(v);
    }
    return OcioEvalResult{static_cast<std::int32_t>(r.status),
                          rust::String(r.message),
                          std::move(out)};
}

Model3dBackendInfo model3d_backend_info() {
    const auto i = umbra::model3d::backend_info();
    return Model3dBackendInfo{i.assimp_enabled, i.ozz_enabled};
}

FfiModelSummary import_model_summary(rust::Str path) {
    auto r = umbra::model3d::import_model(std::string_view(path.data(), path.size()));
    FfiModelSummary out{};
    out.status = static_cast<std::int32_t>(r.status);
    out.message = rust::String(r.message);
    if (!r.is_ok()) return out;
    out.mesh_count = static_cast<std::uint32_t>(r.value.meshes.size());
    out.bone_count = static_cast<std::uint32_t>(r.value.skeleton.size());
    out.material_count = static_cast<std::uint32_t>(r.value.materials.size());
    out.animation_names = to_rust(r.value.animations);
    out.expression_names = to_rust(r.value.expressions);
    out.humanoid_count = static_cast<std::uint32_t>(r.value.humanoid_bones.size());
    std::uint32_t verts = 0;
    std::uint32_t tris = 0;
    for (const auto& m : r.value.meshes) {
        verts += static_cast<std::uint32_t>(m.vertices.size());
        tris += static_cast<std::uint32_t>(m.indices.size() / 3u);
    }
    out.vertex_count = verts;
    out.triangle_count = tris;
    return out;
}

FfiOzzCheck verify_ozz_runtime_ffi() {
    const auto c = umbra::model3d::verify_ozz_runtime();
    return FfiOzzCheck{c.ok, c.max_error, c.joint_count, rust::String(c.message)};
}

FfiModelAnimCheck verify_model_ozz_playback_ffi(rust::Str path, std::int32_t clip_index) {
    const auto c = umbra::model3d::verify_model_ozz_playback(
        std::string_view(path.data(), path.size()), clip_index);
    return FfiModelAnimCheck{c.ok,          c.max_ref_error, c.pose_motion_delta,
                             c.joint_count, c.anim_count,    c.sample_count,
                             rust::String(c.message)};
}

std::unique_ptr<CubeLutHandle> parse_cube_lut(rust::Str text) {
    auto r = umbra::color::parse_cube(std::string_view(text.data(), text.size()));
    if (!r.is_ok()) {
        throw std::runtime_error(std::string(umbra::to_string(r.status)) + ": " + r.message);
    }
    return std::make_unique<CubeLutHandle>(std::move(r.value));
}

ProcessMemoryInfo process_memory_info() {
    const auto p = umbra::gpu_sys::query_process_memory();
    return ProcessMemoryInfo{p.queried, p.working_set_bytes, p.peak_working_set_bytes,
                             p.private_bytes};
}

rust::Vec<DxgiAdapterMemoryInfo> dxgi_enumerate_adapters() {
    rust::Vec<DxgiAdapterMemoryInfo> out;
    for (const auto& info : umbra::gpu_sys::enumerate_dxgi_adapters()) {
        out.push_back(to_dxgi_info(info));
    }
    return out;
}

FfiAdapterCodecReport probe_adapter_codecs(const FfiAdapterProbeTarget& target) {
    umbra::media::AdapterProbeTarget native_target;
    native_target.vendor_id = target.vendor_id;
    native_target.device_id = target.device_id;
    native_target.luid = target.luid;
    native_target.dxgi_adapter_index = target.dxgi_adapter_index;
    native_target.name = std::string(target.name.data(), target.name.size());
    native_target.backend = std::string(target.backend.data(), target.backend.size());
    native_target.driver = std::string(target.driver.data(), target.driver.size());
    native_target.is_warp = target.is_warp;

    auto r = umbra::media::probe_adapter_codecs(native_target);
    FfiAdapterCodecReport out{};
    out.status = static_cast<std::int32_t>(r.status);
    out.message = rust::String(r.message);
    if (!r.is_ok()) {
        return out;
    }
    out.vendor_id = r.value.vendor_id;
    out.device_id = r.value.device_id;
    out.luid = r.value.luid;
    out.name = rust::String(r.value.name);
    out.backend = rust::String(r.value.backend);
    out.driver = rust::String(r.value.driver);
    out.is_warp = r.value.is_warp;
    for (const auto& e : r.value.entries) {
        out.entries.push_back(FfiHardwareCodecEntry{
            rust::String(e.codec_key),
            rust::String(e.label),
            rust::String(e.codec),
            rust::String(e.profile),
            e.bit_depth,
            rust::String(e.chroma),
            e.decode_supported,
            rust::String(e.decode_backend),
            e.decode_max_width,
            e.decode_max_height,
            e.encode_supported,
            rust::String(e.encode_backend),
            e.encode_max_width,
            e.encode_max_height,
            e.session_limit,
            e.session_limit_open_ended,
            to_rust(e.zero_copy_surface_types),
            rust::String(e.notes),
        });
    }
    return out;
}

DxgiAdapterMemoryInfo dxgi_query_adapter_memory(
    std::uint32_t vendor_id, std::uint32_t device_id, rust::Str preferred_name) {
    return to_dxgi_info(umbra::gpu_sys::query_dxgi_adapter_memory(
        vendor_id, device_id, std::string(preferred_name.data(), preferred_name.size())));
}

std::unique_ptr<DxgiBudgetWatcherHandle> dxgi_open_budget_watcher(
    std::uint32_t vendor_id, std::uint32_t device_id, rust::Str preferred_name) {
    return std::make_unique<DxgiBudgetWatcherHandle>(umbra::gpu_sys::DxgiBudgetWatcher::open(
        vendor_id, device_id, std::string(preferred_name.data(), preferred_name.size())));
}

FfiJoinSegmentsSummary remux_segments_idr_join(rust::Slice<const rust::String> segment_paths,
                                               rust::Str audio_source_path,
                                               rust::Str final_output_path,
                                               std::uint8_t container,
                                               rust::Str start_timecode) {
    std::vector<std::string> native_segs;
    native_segs.reserve(segment_paths.size());
    for (const auto& s : segment_paths) {
        native_segs.emplace_back(s.data(), s.size());
    }
    auto r = umbra::media::remux_segments_idr_join(
        native_segs, std::string_view(audio_source_path.data(), audio_source_path.size()),
        std::string_view(final_output_path.data(), final_output_path.size()),
        static_cast<umbra::media::ContainerFormat>(container),
        std::string_view(start_timecode.data(), start_timecode.size()));
    return FfiJoinSegmentsSummary{static_cast<std::int32_t>(r.status),
                                  rust::String(r.message),
                                  rust::String(r.value.output_path),
                                  r.value.total_frames,
                                  r.value.segments_joined,
                                  r.value.decode_verified};
}

}  // namespace umbra::ffi
