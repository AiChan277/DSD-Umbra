//! # umbra-ffi
//!
//! The only crate that talks to C++ (HR-03). The bridge is declared with
//! [`cxx`], so every type crossing the boundary is checked at compile time on
//! both sides — no hand-written `extern "C"`, no `bindgen` (ARCHITECTURE §4).
//!
//! Safe wrappers below convert C++ status codes into [`FfiError`].

#[cxx::bridge(namespace = "umbra::ffi")]
mod bridge {
    #[derive(Debug, Clone)]
    struct MediaBackendInfo {
        ffmpeg_enabled: bool,
        ffmpeg_version: String,
        ffmpeg_configure: String,
        hw_decoders: Vec<String>,
        hw_encoders: Vec<String>,
    }

    #[derive(Debug, Clone)]
    struct ProbeResult {
        status: i32,
        message: String,
        width: u32,
        height: u32,
        fps_num: i64,
        fps_den: i64,
        duration_frames: i64,
        vfr: bool,
        codec: String,
        profile: String,
        profile_fourcc: String,
        pixel_format: String,
        bit_depth: u8,
        audio_channels: u16,
        audio_sample_rate: u32,
        audio_duration_samples: u64,
        color_range: String,
        color_primaries: String,
        color_transfer: String,
        color_matrix: String,
        has_mastering_display: bool,
        hdr_max_luminance: f64,
        hdr_min_luminance: f64,
        hdr_max_cll: u32,
        hdr_max_fall: u32,
        start_timecode: String,
        start_timecode_frame: i64,
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    struct FramePlane {
        offset: u32,
        row_bytes: u32,
        width: u32,
        height: u32,
    }

    #[derive(Debug, Clone)]
    struct DecodedVideoFrame {
        status: i32,
        message: String,
        timeline_frame: i64,
        source_pts: i64,
        pts_num: i64,
        pts_den: i64,
        width: u32,
        height: u32,
        bit_depth: u8,
        num_planes: u8,
        is_keyframe: bool,
        pixel_format: String,
        color_range: String,
        color_primaries: String,
        color_transfer: String,
        color_matrix: String,
        chroma_location: String,
        planes: Vec<FramePlane>,
        data: Vec<u8>,
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    struct FfiDecodeOptions {
        target_fps_num: i64,
        target_fps_den: i64,
        preference: u8,
        prefer_vulkan_video: bool,
        force_hw_failure_after_frames: i32,
    }

    #[derive(Debug, Clone, Default)]
    struct FfiEncodedVideoPacket {
        status: i32,
        message: String,
        frame_index: i64,
        pts: i64,
        is_keyframe: bool,
        eof: bool,
        data: Vec<u8>,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    struct MediaReaderStats {
        cache_hits: u64,
        cache_misses: u64,
        seeks: u64,
        decoded_frames: u64,
        cache_len: u32,
        cache_capacity: u32,
        vfr: bool,
        duration_frames: i64,
        last_frame: i64,
        using_hardware: bool,
        zero_copy: bool,
        decode_backend: String,
        decode_notice: String,
        hw_frames: u64,
        sw_frames: u64,
        hw_fallbacks: u64,
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    struct FfiVulkanQueueFamily {
        index: u32,
        queue_count: u32,
        flags: u32,
        video_caps: u32,
    }

    #[derive(Debug, Clone, Default)]
    struct FfiSharedDeviceDesc {
        backend_kind: u8,
        adapter_vendor_id: u32,
        adapter_device_id: u32,
        adapter_luid: i64,
        d3d12_device: u64,
        d3d12_queue: u64,
        vk_instance: u64,
        vk_physical_device: u64,
        vk_device: u64,
        vk_get_instance_proc_addr: u64,
        vk_graphics_queue_family: u32,
        vk_graphics_queue_index: u32,
        vk_inst_extensions: Vec<String>,
        vk_dev_extensions: Vec<String>,
        vk_queue_families: Vec<FfiVulkanQueueFamily>,
    }

    #[derive(Debug, Clone, Default)]
    struct FfiVulkanFrameSnapshot {
        status: i32,
        message: String,
        vk_images: [u64; 4],
        vk_layouts: [i32; 4],
        vk_sems: [u64; 4],
        vk_sem_values: [u64; 4],
        vk_queue_families: [u32; 4],
        vk_formats: [u32; 4],
        num_images: u32,
    }

    #[derive(Debug, Clone, Default)]
    struct FfiSharedEncodeHandles {
        status: i32,
        message: String,
        resource_nt_handle: u64,
        fence_nt_handle: u64,
        dxgi_format: u32,
    }

    #[derive(Debug, Clone)]
    struct FfiGpuDecodedFrame {
        status: i32,
        message: String,
        is_gpu_surface: bool,
        backend_kind: u8,
        sw_pix_fmt: String,
        dxgi_format: u32,
        d3d12_resource: u64,
        d3d12_subresource: u32,
        d3d12_fence: u64,
        d3d12_fence_value: u64,
        dx12_lease_id: u64,
        vk_token_id: u64,
        cpu_frame: DecodedVideoFrame,
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    struct MediaPoolStats {
        max_per_item: u32,
        max_total_idle: u32,
        active_leases: u32,
        idle_readers: u32,
        total_opens: u64,
        reused_leases: u64,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    struct AudioInfo {
        sample_rate: u32,
        channels: u16,
        duration_samples: u64,
        codec: String,
        sample_format: String,
    }

    #[derive(Debug, Clone, Default)]
    struct DecodedAudioBlock {
        status: i32,
        message: String,
        sample_rate: u32,
        channels: u16,
        start_sample: i64,
        frames: u32,
        planar_data: Vec<f32>,
    }

    #[derive(Debug, Clone, Default)]
    struct ProxyTranscodeOptions {
        source_path: String,
        output_path: String,
        codec: u8,
        target_width: u32,
        target_height: u32,
        allow_sw_fallback: bool,
    }

    #[derive(Debug, Clone, Default)]
    struct ProxyTranscodeResult {
        status: i32,
        message: String,
        width: u32,
        height: u32,
        frames_encoded: i64,
        codec: String,
        profile: String,
        pixel_format: String,
        used_hardware: bool,
        notice: String,
    }

    #[derive(Debug, Clone, Default)]
    struct FfiEncodeJobSpec {
        output_path: String,
        container: u8,
        width: u32,
        height: u32,
        fps_num: i64,
        fps_den: i64,
        video_codec: u8,
        video_profile: String,
        forced_encoder_name: String,
        hw_preference: u8,
        allow_sw_fallback: bool,
        bit_depth: u8,
        bitrate_kbps: u32,
        quality_crf: u32,
        gop_size: u32,
        rate_control: u8,
        preset_step: u8,
        chroma_subsampling: u8,
        b_frames: u8,
        look_ahead_frames: u8,
        video_level: String,
        closed_gop: bool,
        encoder_device_index: u32,
        color_range: String,
        color_primaries: String,
        color_transfer: String,
        color_matrix: String,
        start_timecode: String,
        hdr_has_mastering_display: bool,
        hdr_primaries_xy: [f64; 6],
        hdr_white_point_xy: [f64; 2],
        hdr_max_luminance: f64,
        hdr_min_luminance: f64,
        hdr_max_cll: u32,
        hdr_max_fall: u32,
        audio_codec: u8,
        audio_sample_rate: u32,
        audio_channels: u16,
        audio_bitrate_kbps: u32,
    }

    #[derive(Debug, Clone, Default)]
    struct FfiEncodeStatus {
        status: i32,
        message: String,
    }

    #[derive(Debug, Clone, Default)]
    struct FfiEncodeSummary {
        status: i32,
        message: String,
        output_path: String,
        frames_encoded: i64,
        audio_samples_encoded: u64,
        video_encoder: String,
        audio_encoder: String,
        profile: String,
        profile_fourcc: String,
        pixel_format: String,
        used_hardware: bool,
        notice: String,
    }

    #[derive(Debug, Clone, Default)]
    struct FfiJoinSegmentsSummary {
        status: i32,
        message: String,
        output_path: String,
        total_frames: i64,
        segments_joined: u32,
        decode_verified: bool,
    }

    #[derive(Debug, Clone, Default)]
    struct FfiAdapterProbeTarget {
        vendor_id: u32,
        device_id: u32,
        luid: i64,
        dxgi_adapter_index: u32,
        name: String,
        backend: String,
        driver: String,
        is_warp: bool,
    }

    #[derive(Debug, Clone, Default)]
    struct FfiHardwareCodecEntry {
        codec_key: String,
        label: String,
        codec: String,
        profile: String,
        bit_depth: u8,
        chroma: String,
        decode_supported: bool,
        decode_backend: String,
        decode_max_width: u32,
        decode_max_height: u32,
        encode_supported: bool,
        encode_backend: String,
        encode_max_width: u32,
        encode_max_height: u32,
        session_limit: u32,
        session_limit_open_ended: bool,
        zero_copy_surface_types: Vec<String>,
        notes: String,
    }

    #[derive(Debug, Clone, Default)]
    struct FfiAdapterCodecReport {
        status: i32,
        message: String,
        vendor_id: u32,
        device_id: u32,
        luid: i64,
        name: String,
        backend: String,
        driver: String,
        is_warp: bool,
        entries: Vec<FfiHardwareCodecEntry>,
    }

    #[derive(Debug, Clone)]
    struct ColorBackendInfo {
        ocio_enabled: bool,
        ocio_version: String,
        message: String,
    }

    #[derive(Debug, Clone)]
    struct OcioConfigInfo {
        status: i32,
        message: String,
        enabled: bool,
        version: String,
        config_name: String,
        config_path: String,
        color_spaces: Vec<String>,
        displays: Vec<String>,
    }

    #[derive(Debug, Clone)]
    struct OcioBakedLutData {
        status: i32,
        message: String,
        cache_id: String,
        size_1d: u32,
        size_3d: u32,
        shaper_min: f32,
        shaper_max: f32,
        shaper_mode: u32,
        domain_min: f32,
        domain_max: f32,
        table_1d: Vec<f32>,
        table_3d: Vec<f32>,
    }

    #[derive(Debug, Clone)]
    struct OcioEvalResult {
        status: i32,
        message: String,
        rgb_out: Vec<f32>,
    }

    #[derive(Debug, Clone, Copy)]
    struct Model3dBackendInfo {
        assimp_enabled: bool,
        ozz_enabled: bool,
    }

    #[derive(Debug, Clone, Default)]
    struct FfiModelSummary {
        status: i32,
        message: String,
        mesh_count: u32,
        bone_count: u32,
        material_count: u32,
        vertex_count: u32,
        triangle_count: u32,
        humanoid_count: u32,
        animation_names: Vec<String>,
        expression_names: Vec<String>,
    }

    #[derive(Debug, Clone, Default)]
    struct FfiOzzCheck {
        ok: bool,
        max_error: f32,
        joint_count: u32,
        message: String,
    }

    #[derive(Debug, Clone, Default)]
    struct FfiModelAnimCheck {
        ok: bool,
        max_ref_error: f32,
        pose_motion_delta: f32,
        joint_count: u32,
        anim_count: u32,
        sample_count: u32,
        message: String,
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    struct Rgb {
        r: f32,
        g: f32,
        b: f32,
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    struct DxgiMemorySegment {
        queried: bool,
        budget_bytes: u64,
        current_usage_bytes: u64,
        available_for_reservation_bytes: u64,
        current_reservation_bytes: u64,
    }

    /// Resident and committed memory of this process (`--mem-report`, ME-10).
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    struct ProcessMemoryInfo {
        queried: bool,
        working_set_bytes: u64,
        peak_working_set_bytes: u64,
        private_bytes: u64,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    struct DxgiAdapterMemoryInfo {
        found: bool,
        adapter_index: u32,
        vendor_id: u32,
        device_id: u32,
        subsys_id: u32,
        revision: u32,
        luid: i64,
        description: String,
        dedicated_vram_bytes: u64,
        dedicated_sys_bytes: u64,
        shared_sys_bytes: u64,
        dxgi_flags: u32,
        local: DxgiMemorySegment,
        non_local: DxgiMemorySegment,
    }

    unsafe extern "C++" {
        include!("umbra_bridge.hpp");

        type CubeLutHandle;
        type DxgiBudgetWatcherHandle;
        type MediaReaderHandle;
        type EncodedPacketReaderHandle;
        type PooledMediaReaderHandle;
        type MediaReaderPoolHandle;
        type AudioReaderHandle;
        type MediaWriterHandle;

        fn media_backend_info() -> MediaBackendInfo;
        fn probe_media(path: &str) -> ProbeResult;
        fn create_shared_hw_device(
            desc: &FfiSharedDeviceDesc,
            out_status: &mut i32,
            out_message: &mut String,
        ) -> u64;
        fn create_d3d11_shared_encode_handles(
            shared_device_id: u64,
            width: u32,
            height: u32,
            bit_depth: u8,
        ) -> FfiSharedEncodeHandles;
        fn release_shared_hw_device(id: u64);
        fn release_dx12_frame_lease(id: u64);
        fn release_vulkan_frame_token(id: u64);
        fn vulkan_token_snapshot(token_id: u64) -> FfiVulkanFrameSnapshot;
        fn vulkan_token_lock(token_id: u64) -> FfiVulkanFrameSnapshot;
        fn vulkan_token_unlock(token_id: u64, layouts: [i32; 4], sem_values: [u64; 4]) -> i32;

        fn open_media_reader_with_options(
            path: &str,
            options: &FfiDecodeOptions,
            out_status: &mut i32,
            out_message: &mut String,
        ) -> UniquePtr<MediaReaderHandle>;
        fn open_media_reader_shared(
            path: &str,
            options: &FfiDecodeOptions,
            shared_device_id: u64,
            out_status: &mut i32,
            out_message: &mut String,
        ) -> UniquePtr<MediaReaderHandle>;
        fn open_encoded_packet_reader(
            path: &str,
            out_status: &mut i32,
            out_message: &mut String,
        ) -> UniquePtr<EncodedPacketReaderHandle>;
        fn info(self: &EncodedPacketReaderHandle) -> ProbeResult;
        fn read_next_packet(self: Pin<&mut EncodedPacketReaderHandle>) -> FfiEncodedVideoPacket;
        fn rewind(self: Pin<&mut EncodedPacketReaderHandle>) -> i32;
        fn read_frame(self: Pin<&mut MediaReaderHandle>, timeline_frame: i64) -> DecodedVideoFrame;
        fn read_frame_gpu(
            self: Pin<&mut MediaReaderHandle>,
            timeline_frame: i64,
        ) -> FfiGpuDecodedFrame;
        fn prefetch(
            self: Pin<&mut MediaReaderHandle>,
            start_timeline_frame: i64,
            count: u32,
        ) -> i32;
        fn stats(self: &MediaReaderHandle) -> MediaReaderStats;
        fn info(self: &MediaReaderHandle) -> ProbeResult;

        fn new_media_reader_pool(
            max_per_item: u32,
            max_total_idle: u32,
        ) -> UniquePtr<MediaReaderPoolHandle>;
        fn acquire(
            self: &MediaReaderPoolHandle,
            path: &str,
            target_fps_num: i64,
            target_fps_den: i64,
            hint_frame: i64,
            out_status: &mut i32,
            out_message: &mut String,
        ) -> UniquePtr<PooledMediaReaderHandle>;
        fn stats(self: &MediaReaderPoolHandle) -> MediaPoolStats;

        fn read_frame(
            self: Pin<&mut PooledMediaReaderHandle>,
            timeline_frame: i64,
        ) -> DecodedVideoFrame;
        fn prefetch(
            self: Pin<&mut PooledMediaReaderHandle>,
            start_timeline_frame: i64,
            count: u32,
        ) -> i32;
        fn stats(self: &PooledMediaReaderHandle) -> MediaReaderStats;
        fn info(self: &PooledMediaReaderHandle) -> ProbeResult;
        fn open_audio_reader(
            path: &str,
            out_status: &mut i32,
            out_message: &mut String,
        ) -> UniquePtr<AudioReaderHandle>;
        fn read_frames(
            self: Pin<&mut AudioReaderHandle>,
            start_sample: i64,
            num_frames: u32,
        ) -> DecodedAudioBlock;
        fn info(self: &AudioReaderHandle) -> AudioInfo;
        fn transcode_proxy(options: &ProxyTranscodeOptions) -> ProxyTranscodeResult;
        fn probe_adapter_codecs(target: &FfiAdapterProbeTarget) -> FfiAdapterCodecReport;
        fn open_media_writer(
            spec: &FfiEncodeJobSpec,
            out_status: &mut i32,
            out_message: &mut String,
        ) -> UniquePtr<MediaWriterHandle>;
        fn open_media_writer_shared(
            spec: &FfiEncodeJobSpec,
            shared_device_id: u64,
            out_status: &mut i32,
            out_message: &mut String,
        ) -> UniquePtr<MediaWriterHandle>;
        fn accepts_gpu_encode_surfaces(self: &MediaWriterHandle) -> bool;
        fn write_video_gpu_dx12_shared(
            self: Pin<&mut MediaWriterHandle>,
            res_nt_handle: u64,
            fence_nt_handle: u64,
            fence_wait_value: u64,
            width: u32,
            height: u32,
            dxgi_format: u32,
        ) -> FfiEncodeStatus;
        fn acquire_vulkan_encode_frame(
            self: Pin<&mut MediaWriterHandle>,
            out_token_id: &mut u64,
        ) -> FfiEncodeStatus;
        fn submit_vulkan_encode_frame(
            self: Pin<&mut MediaWriterHandle>,
            token_id: u64,
        ) -> FfiEncodeStatus;
        fn write_video_frame(
            self: Pin<&mut MediaWriterHandle>,
            width: u32,
            height: u32,
            pixel_format: &str,
            planes: &[FramePlane],
            data: &[u8],
        ) -> FfiEncodeStatus;
        fn write_encoded_video_packet(
            self: Pin<&mut MediaWriterHandle>,
            data: &[u8],
            is_keyframe: bool,
        ) -> FfiEncodeStatus;
        fn write_audio_planar_f32(
            self: Pin<&mut MediaWriterHandle>,
            sample_rate: u32,
            channels: u16,
            frames: u32,
            planar_data: &[f32],
        ) -> FfiEncodeStatus;
        fn finish(self: Pin<&mut MediaWriterHandle>) -> FfiEncodeSummary;
        fn remux_segments_idr_join(
            segment_paths: &[String],
            audio_source_path: &str,
            final_output_path: &str,
            container: u8,
            start_timecode: &str,
        ) -> FfiJoinSegmentsSummary;
        fn color_backend_info() -> ColorBackendInfo;
        fn ocio_load_config(config: &str) -> OcioConfigInfo;
        fn ocio_bake_transform(
            config: &str,
            src: &str,
            dst: &str,
            cube_size: u32,
            input_is_linear: bool,
        ) -> OcioBakedLutData;
        fn ocio_eval_cpu(config: &str, src: &str, dst: &str, rgb_in: &[f32]) -> OcioEvalResult;
        fn model3d_backend_info() -> Model3dBackendInfo;
        fn import_model_summary(path: &str) -> FfiModelSummary;
        fn verify_ozz_runtime_ffi() -> FfiOzzCheck;
        fn verify_model_ozz_playback_ffi(path: &str, clip_index: i32) -> FfiModelAnimCheck;
        fn parse_cube_lut(text: &str) -> Result<UniquePtr<CubeLutHandle>>;

        fn apply_tetrahedral(self: &CubeLutHandle, input: Rgb) -> Rgb;
        fn apply_trilinear(self: &CubeLutHandle, input: Rgb) -> Rgb;
        fn size_3d(self: &CubeLutHandle) -> u32;
        fn size_1d(self: &CubeLutHandle) -> u32;
        fn title(self: &CubeLutHandle) -> String;
        fn export_data(self: &CubeLutHandle) -> OcioBakedLutData;

        fn process_memory_info() -> ProcessMemoryInfo;
        fn dxgi_enumerate_adapters() -> Vec<DxgiAdapterMemoryInfo>;
        fn dxgi_query_adapter_memory(
            vendor_id: u32,
            device_id: u32,
            preferred_name: &str,
        ) -> DxgiAdapterMemoryInfo;
        fn dxgi_open_budget_watcher(
            vendor_id: u32,
            device_id: u32,
            preferred_name: &str,
        ) -> UniquePtr<DxgiBudgetWatcherHandle>;

        fn is_registered(self: &DxgiBudgetWatcherHandle) -> bool;
        fn current(self: &DxgiBudgetWatcherHandle) -> DxgiAdapterMemoryInfo;
        fn poll_changed(self: &DxgiBudgetWatcherHandle, out: &mut DxgiAdapterMemoryInfo) -> bool;
    }
}

pub use bridge::{
    AudioInfo, ColorBackendInfo, DecodedAudioBlock, DecodedVideoFrame, DxgiAdapterMemoryInfo,
    DxgiMemorySegment, FfiEncodeSummary, FfiEncodedVideoPacket, FfiJoinSegmentsSummary,
    FfiModelAnimCheck, FfiModelSummary, FfiOzzCheck, FfiSharedDeviceDesc, FfiVulkanFrameSnapshot,
    FfiVulkanQueueFamily, FramePlane, MediaBackendInfo, MediaPoolStats, MediaReaderStats,
    Model3dBackendInfo, ProbeResult, ProcessMemoryInfo, ProxyTranscodeOptions,
    ProxyTranscodeResult, Rgb,
};

/// Mirrors `umbra::Status` in `cpp/common/include/umbra/status.hpp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum Status {
    Ok = 0,
    Unsupported = 1,
    InvalidArgument = 2,
    IoError = 3,
    DecodeError = 4,
    EncodeError = 5,
    OutOfMemory = 6,
    Internal = 7,
}

impl Status {
    #[must_use]
    pub const fn from_i32(v: i32) -> Self {
        match v {
            0 => Self::Ok,
            1 => Self::Unsupported,
            2 => Self::InvalidArgument,
            3 => Self::IoError,
            4 => Self::DecodeError,
            5 => Self::EncodeError,
            6 => Self::OutOfMemory,
            _ => Self::Internal,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FfiError {
    #[error("{status:?}: {message}")]
    Native { status: Status, message: String },
    #[error("native exception: {0}")]
    Exception(String),
}

/// Media backend capabilities (FFmpeg version, hardware decoders/encoders).
#[must_use]
pub fn media_backend_info() -> MediaBackendInfo {
    bridge::media_backend_info()
}

/// Probe a media file.
pub fn probe_media(path: &str) -> Result<ProbeResult, FfiError> {
    let r = bridge::probe_media(path);
    match Status::from_i32(r.status) {
        Status::Ok => Ok(r),
        status => Err(FfiError::Native { status, message: r.message }),
    }
}

#[must_use]
pub fn color_backend_info() -> ColorBackendInfo {
    bridge::color_backend_info()
}

#[must_use]
pub fn model3d_backend_info() -> Model3dBackendInfo {
    bridge::model3d_backend_info()
}

/// Import a 3D model via Assimp (`M7-09`, `M7-10`), returning counts and VRM metadata.
pub fn import_model_summary(path: &str) -> Result<FfiModelSummary, FfiError> {
    let r = bridge::import_model_summary(path);
    match Status::from_i32(r.status) {
        Status::Ok => Ok(r),
        status => Err(FfiError::Native { status, message: r.message }),
    }
}

/// Verify the compiled `ozz-animation` runtime against analytic transforms (`1e-5` tol, `M7-08`).
#[must_use]
pub fn verify_ozz_runtime() -> FfiOzzCheck {
    bridge::verify_ozz_runtime_ffi()
}

/// Import a 3D model, sample its clip across the timeline via `ozz-animation`, and compare skin
/// matrices against analytic channel interpolation (`VG-STG-009`, `A7-18`).
#[must_use]
pub fn verify_model_ozz_playback(path: &str, clip_index: i32) -> FfiModelAnimCheck {
    bridge::verify_model_ozz_playback_ffi(path, clip_index)
}

/// A parsed `.cube` LUT evaluated by the C++ reference implementation.
pub struct CubeLut(cxx::UniquePtr<bridge::CubeLutHandle>);

impl std::fmt::Debug for CubeLut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CubeLut")
            .field("size_1d", &self.size_1d())
            .field("size_3d", &self.size_3d())
            .finish()
    }
}

impl CubeLut {
    pub fn parse(text: &str) -> Result<Self, FfiError> {
        bridge::parse_cube_lut(text).map(Self).map_err(|e| FfiError::Exception(e.what().to_owned()))
    }

    fn handle(&self) -> Option<&bridge::CubeLutHandle> {
        self.0.as_ref()
    }

    #[must_use]
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        self.handle().map_or(rgb, |h| {
            let o = h.apply_tetrahedral(Rgb { r: rgb[0], g: rgb[1], b: rgb[2] });
            [o.r, o.g, o.b]
        })
    }

    #[must_use]
    pub fn apply_trilinear(&self, rgb: [f32; 3]) -> [f32; 3] {
        self.handle().map_or(rgb, |h| {
            let o = h.apply_trilinear(Rgb { r: rgb[0], g: rgb[1], b: rgb[2] });
            [o.r, o.g, o.b]
        })
    }

    #[must_use]
    pub fn size_3d(&self) -> u32 {
        self.handle().map_or(0, bridge::CubeLutHandle::size_3d)
    }

    #[must_use]
    pub fn size_1d(&self) -> u32 {
        self.handle().map_or(0, bridge::CubeLutHandle::size_1d)
    }

    #[must_use]
    pub fn title(&self) -> String {
        self.handle().map_or_else(String::new, bridge::CubeLutHandle::title)
    }

    #[must_use]
    pub fn export_data(&self) -> Option<OcioBakedLut> {
        let d = self.handle()?.export_data();
        Some(OcioBakedLut {
            cache_id: d.cache_id,
            size_1d: d.size_1d,
            size_3d: d.size_3d,
            shaper_min: d.shaper_min,
            shaper_max: d.shaper_max,
            shaper_mode: d.shaper_mode,
            domain_min: d.domain_min,
            domain_max: d.domain_max,
            table_1d: d.table_1d,
            table_3d: d.table_3d,
        })
    }
}

/// Working set, peak working set and private bytes of this process (Windows; zeros elsewhere).
#[must_use]
pub fn process_memory_info() -> ProcessMemoryInfo {
    bridge::process_memory_info()
}

/// Enumerate every Windows DXGI adapter with local/shared memory budgets (empty off Windows).
#[must_use]
pub fn dxgi_enumerate_adapters() -> Vec<DxgiAdapterMemoryInfo> {
    bridge::dxgi_enumerate_adapters()
}

/// Query DXGI `QueryVideoMemoryInfo` for `(vendor_id, device_id)` (ARCHITECTURE GV-8).
#[must_use]
pub fn dxgi_query_adapter_memory(
    vendor_id: u32,
    device_id: u32,
    preferred_name: &str,
) -> DxgiAdapterMemoryInfo {
    bridge::dxgi_query_adapter_memory(vendor_id, device_id, preferred_name)
}

/// RAII watcher for Windows `RegisterVideoMemoryBudgetChangeNotificationEvent` (ARCHITECTURE §9.3).
pub struct DxgiBudgetWatcher(cxx::UniquePtr<bridge::DxgiBudgetWatcherHandle>);

impl std::fmt::Debug for DxgiBudgetWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DxgiBudgetWatcher").field("registered", &self.is_registered()).finish()
    }
}

impl DxgiBudgetWatcher {
    /// Open a budget watcher for the adapter matching `(vendor_id, device_id)`.
    #[must_use]
    pub fn open(vendor_id: u32, device_id: u32, preferred_name: &str) -> Self {
        Self(bridge::dxgi_open_budget_watcher(vendor_id, device_id, preferred_name))
    }

    #[must_use]
    pub fn is_registered(&self) -> bool {
        self.0.as_ref().is_some_and(bridge::DxgiBudgetWatcherHandle::is_registered)
    }

    #[must_use]
    pub fn current(&self) -> DxgiAdapterMemoryInfo {
        self.0.as_ref().map_or_else(DxgiAdapterMemoryInfo::default, |h| h.current())
    }

    #[must_use]
    pub fn poll_changed(&self) -> Option<DxgiAdapterMemoryInfo> {
        let mut out = DxgiAdapterMemoryInfo::default();
        if self.0.as_ref().is_some_and(|h| h.poll_changed(&mut out)) { Some(out) } else { None }
    }
}

impl DecodedVideoFrame {
    /// Tightly packed byte slice for decoded plane `index`.
    #[must_use]
    pub fn plane_bytes(&self, index: usize) -> Option<&[u8]> {
        let pd = self.planes.get(index)?;
        let start = usize::try_from(pd.offset).ok()?;
        let len =
            usize::try_from(pd.row_bytes).ok()?.checked_mul(usize::try_from(pd.height).ok()?)?;
        self.data.get(start..start.checked_add(len)?)
    }

    /// Normalize decoded `(Y, U, V)` planes into per-sample code values for
    /// cross-format hardware vs software parity checks (e.g. `nv12` <-> `yuv420p`,
    /// `p010le` <-> `yuv420p10le`).
    pub fn yuv_plane_codes(&self) -> Result<[Vec<u16>; 3], String> {
        let fmt = self.pixel_format.as_str();
        match fmt {
            "yuv420p" | "yuv422p" | "yuv444p" => {
                let y = self
                    .plane_bytes(0)
                    .ok_or_else(|| "missing Y plane".to_owned())?
                    .iter()
                    .map(|&v| u16::from(v))
                    .collect();
                let u = self
                    .plane_bytes(1)
                    .ok_or_else(|| "missing U plane".to_owned())?
                    .iter()
                    .map(|&v| u16::from(v))
                    .collect();
                let v = self
                    .plane_bytes(2)
                    .ok_or_else(|| "missing V plane".to_owned())?
                    .iter()
                    .map(|&v| u16::from(v))
                    .collect();
                Ok([y, u, v])
            }
            "nv12" => {
                let y = self
                    .plane_bytes(0)
                    .ok_or_else(|| "missing nv12 Y plane".to_owned())?
                    .iter()
                    .map(|&v| u16::from(v))
                    .collect();
                let uv = self.plane_bytes(1).ok_or_else(|| "missing nv12 UV plane".to_owned())?;
                let mut u = Vec::with_capacity(uv.len() / 2);
                let mut v = Vec::with_capacity(uv.len() / 2);
                for pair in uv.as_chunks::<2>().0 {
                    u.push(u16::from(pair[0]));
                    v.push(u16::from(pair[1]));
                }
                Ok([y, u, v])
            }
            "yuv420p10le" | "yuv422p10le" => {
                let unpack = |idx: usize| -> Result<Vec<u16>, String> {
                    let bytes = self
                        .plane_bytes(idx)
                        .ok_or_else(|| format!("missing 10-bit plane {idx}"))?;
                    Ok(bytes
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_le_bytes(*c) & 0x03FF)
                        .collect())
                };
                Ok([unpack(0)?, unpack(1)?, unpack(2)?])
            }
            "p010le" => {
                let y_bytes =
                    self.plane_bytes(0).ok_or_else(|| "missing p010le Y plane".to_owned())?;
                let y = y_bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c) >> 6)
                    .collect();
                let uv_bytes =
                    self.plane_bytes(1).ok_or_else(|| "missing p010le UV plane".to_owned())?;
                let mut u = Vec::with_capacity(uv_bytes.len() / 4);
                let mut v = Vec::with_capacity(uv_bytes.len() / 4);
                for pair in uv_bytes.as_chunks::<4>().0 {
                    u.push(u16::from_le_bytes([pair[0], pair[1]]) >> 6);
                    v.push(u16::from_le_bytes([pair[2], pair[3]]) >> 6);
                }
                Ok([y, u, v])
            }
            _ => Err(format!("unsupported format for yuv_plane_codes: {fmt}")),
        }
    }
}

/// Compute maximum absolute code-value difference per `(Y, U, V)` plane across two decoded frames.
pub fn max_plane_code_delta(
    a: &DecodedVideoFrame,
    b: &DecodedVideoFrame,
) -> Result<[u16; 3], String> {
    if a.width != b.width || a.height != b.height {
        return Err(format!(
            "dimension mismatch: {}x{} vs {}x{}",
            a.width, a.height, b.width, b.height
        ));
    }
    let pa = a.yuv_plane_codes()?;
    let pb = b.yuv_plane_codes()?;
    let mut max_d = [0u16; 3];
    for plane in 0..3 {
        if pa[plane].len() != pb[plane].len() {
            return Err(format!(
                "plane {plane} sample count mismatch ({} vs {}) for {} vs {}",
                pa[plane].len(),
                pb[plane].len(),
                a.pixel_format,
                b.pixel_format
            ));
        }
        max_d[plane] = pa[plane]
            .iter()
            .zip(pb[plane].iter())
            .map(|(&va, &vb)| va.abs_diff(vb))
            .max()
            .unwrap_or(0);
    }
    Ok(max_d)
}

fn check_decoded(mut frame: DecodedVideoFrame) -> Result<DecodedVideoFrame, FfiError> {
    match Status::from_i32(frame.status) {
        Status::Ok => Ok(frame),
        status => Err(FfiError::Native { status, message: std::mem::take(&mut frame.message) }),
    }
}

fn check_status_code(code: i32, op: &str) -> Result<(), FfiError> {
    match Status::from_i32(code) {
        Status::Ok => Ok(()),
        status => Err(FfiError::Native { status, message: format!("{op} failed") }),
    }
}

/// Shared FFmpeg hardware device context attached to the renderer's GPU device (`ARCH §9.4`).
#[derive(Debug)]
struct SharedHwDeviceInner(u64);

impl Drop for SharedHwDeviceInner {
    fn drop(&mut self) {
        if self.0 != 0 {
            bridge::release_shared_hw_device(self.0);
        }
    }
}

/// Thread-safe handle to the C++ `SharedHwDevice` (`ARCH §9.4`, M2-12).
#[derive(Debug, Clone)]
pub struct SharedHwDevice(std::sync::Arc<SharedHwDeviceInner>);

impl SharedHwDevice {
    /// Create a shared FFmpeg hardware device context referencing the renderer's live GPU handles.
    pub fn create(desc: &FfiSharedDeviceDesc) -> Result<Self, FfiError> {
        let mut status = 0i32;
        let mut message = String::new();
        let id = bridge::create_shared_hw_device(desc, &mut status, &mut message);
        if id == 0 {
            return Err(FfiError::Native { status: Status::from_i32(status), message });
        }
        Ok(Self(std::sync::Arc::new(SharedHwDeviceInner(id))))
    }

    #[must_use]
    pub fn raw_id(&self) -> u64 {
        self.0.0
    }

    /// Allocate a shared D3D11 `NV12`/`P010` surface + fence on the matching-LUID device and
    /// return NT handles for D3D12 `OpenSharedHandle` (`ARCH §9.2`).
    pub fn create_d3d11_shared_encode_handles(
        &self,
        width: u32,
        height: u32,
        bit_depth: u8,
    ) -> Result<(u64, u64, u32), FfiError> {
        let r = bridge::create_d3d11_shared_encode_handles(self.raw_id(), width, height, bit_depth);
        match Status::from_i32(r.status) {
            Status::Ok => Ok((r.resource_nt_handle, r.fence_nt_handle, r.dxgi_format)),
            status => Err(FfiError::Native { status, message: r.message }),
        }
    }
}

/// Pinned ref-counted lease keeping a D3D12 decoded `AVFrame` alive until GPU completion signals.
#[derive(Debug)]
pub struct Dx12FrameLease(u64);

impl Drop for Dx12FrameLease {
    fn drop(&mut self) {
        if self.0 != 0 {
            bridge::release_dx12_frame_lease(self.0);
        }
    }
}

/// Thread-safe ref-counted handle to an FFmpeg `AVVkFrame` exposing lock/unlock around `vkQueueSubmit`.
#[derive(Debug)]
pub struct VulkanFrameLease(u64);

impl VulkanFrameLease {
    #[must_use]
    pub fn raw_id(&self) -> u64 {
        self.0
    }

    pub fn snapshot(&self) -> Result<FfiVulkanFrameSnapshot, FfiError> {
        let r = bridge::vulkan_token_snapshot(self.0);
        match Status::from_i32(r.status) {
            Status::Ok => Ok(r),
            status => Err(FfiError::Native { status, message: r.message }),
        }
    }

    pub fn lock(&self) -> Result<FfiVulkanFrameSnapshot, FfiError> {
        let r = bridge::vulkan_token_lock(self.0);
        match Status::from_i32(r.status) {
            Status::Ok => Ok(r),
            status => Err(FfiError::Native { status, message: r.message }),
        }
    }

    pub fn unlock(&self, layouts: [i32; 4], sem_values: [u64; 4]) -> Result<(), FfiError> {
        check_status_code(
            bridge::vulkan_token_unlock(self.0, layouts, sem_values),
            "vulkan_token_unlock",
        )
    }
}

impl Drop for VulkanFrameLease {
    fn drop(&mut self) {
        if self.0 != 0 {
            bridge::release_vulkan_frame_token(self.0);
        }
    }
}

/// Zero-copy GPU surface or CPU fallback decoded frame returned by [`MediaReader::read_frame_gpu`].
#[derive(Debug)]
pub struct GpuDecodedVideoFrame {
    pub is_gpu_surface: bool,
    pub backend_kind: u8,
    pub sw_pix_fmt: String,
    pub dxgi_format: u32,
    pub d3d12_resource: u64,
    pub d3d12_subresource: u32,
    pub d3d12_fence: u64,
    pub d3d12_fence_value: u64,
    pub dx12_lease: Option<std::sync::Arc<Dx12FrameLease>>,
    pub vk_lease: Option<std::sync::Arc<VulkanFrameLease>>,
    pub cpu_frame: DecodedVideoFrame,
}

/// Stateful FFmpeg video decoder with 8-frame look-ahead and frame-accurate seeking (EMAD §7.1).
pub struct MediaReader(cxx::UniquePtr<bridge::MediaReaderHandle>);

impl std::fmt::Debug for MediaReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaReader").field("stats", &self.stats()).finish()
    }
}

fn empty_probe_result() -> ProbeResult {
    ProbeResult {
        status: Status::Internal as i32,
        message: "null MediaReader".to_owned(),
        width: 0,
        height: 0,
        fps_num: 0,
        fps_den: 1,
        duration_frames: 0,
        vfr: false,
        codec: String::new(),
        profile: String::new(),
        profile_fourcc: String::new(),
        pixel_format: String::new(),
        bit_depth: 0,
        audio_channels: 0,
        audio_sample_rate: 0,
        audio_duration_samples: 0,
        color_range: String::new(),
        color_primaries: String::new(),
        color_transfer: String::new(),
        color_matrix: String::new(),
        has_mastering_display: false,
        hdr_max_luminance: 0.0,
        hdr_min_luminance: 0.0,
        hdr_max_cll: 0,
        hdr_max_fall: 0,
        start_timecode: String::new(),
        start_timecode_frame: 0,
    }
}

/// Decode preference for [`MediaReader::open_with_options`] (EMAD §7.2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum DecodePreference {
    #[default]
    HardwareAuto = 0,
    SoftwareOnly = 1,
    PreferD3D12VA = 2,
    PreferD3D11VA = 3,
    PreferVulkan = 4,
    PreferCuda = 5,
    PreferQsv = 6,
}

/// Options controlling timeline rate conform and hardware decode preference (EMAD §7.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeOptions {
    pub target_fps_num: i64,
    pub target_fps_den: i64,
    pub preference: DecodePreference,
    pub prefer_vulkan_video: bool,
    pub force_hw_failure_after_frames: i32,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        Self {
            target_fps_num: 0,
            target_fps_den: 1,
            preference: DecodePreference::HardwareAuto,
            prefer_vulkan_video: false,
            force_hw_failure_after_frames: -1,
        }
    }
}

impl MediaReader {
    /// Open `path` at native rate (`target_fps_num <= 0`) or conformed to `target_fps`.
    pub fn open(path: &str, target_fps_num: i64, target_fps_den: i64) -> Result<Self, FfiError> {
        Self::open_with_options(
            path,
            DecodeOptions { target_fps_num, target_fps_den, ..DecodeOptions::default() },
        )
    }

    /// Open `path` with explicit hardware/software decode options (EMAD §7.2).
    pub fn open_with_options(path: &str, opts: DecodeOptions) -> Result<Self, FfiError> {
        let mut status = 0i32;
        let mut message = String::new();
        let ffi_opts = bridge::FfiDecodeOptions {
            target_fps_num: opts.target_fps_num,
            target_fps_den: opts.target_fps_den,
            preference: opts.preference as u8,
            prefer_vulkan_video: opts.prefer_vulkan_video,
            force_hw_failure_after_frames: opts.force_hw_failure_after_frames,
        };
        let ptr =
            bridge::open_media_reader_with_options(path, &ffi_opts, &mut status, &mut message);
        if ptr.is_null() {
            return Err(FfiError::Native { status: Status::from_i32(status), message });
        }
        Ok(Self(ptr))
    }

    /// Open `path` sharing the renderer's hardware GPU device for Path A zero-copy (`ARCH §9.1`).
    pub fn open_with_shared_device(
        path: &str,
        opts: DecodeOptions,
        shared_device: &SharedHwDevice,
    ) -> Result<Self, FfiError> {
        let mut status = 0i32;
        let mut message = String::new();
        let ffi_opts = bridge::FfiDecodeOptions {
            target_fps_num: opts.target_fps_num,
            target_fps_den: opts.target_fps_den,
            preference: opts.preference as u8,
            prefer_vulkan_video: opts.prefer_vulkan_video,
            force_hw_failure_after_frames: opts.force_hw_failure_after_frames,
        };
        let ptr = bridge::open_media_reader_shared(
            path,
            &ffi_opts,
            shared_device.raw_id(),
            &mut status,
            &mut message,
        );
        if ptr.is_null() {
            return Err(FfiError::Native { status: Status::from_i32(status), message });
        }
        Ok(Self(ptr))
    }

    pub fn read_frame(&mut self, timeline_frame: i64) -> Result<DecodedVideoFrame, FfiError> {
        let Some(pin) = self.0.as_mut() else {
            return Err(FfiError::Native {
                status: Status::Internal,
                message: "null MediaReader".to_owned(),
            });
        };
        check_decoded(pin.read_frame(timeline_frame))
    }

    /// Decode `timeline_frame` via zero-copy Path A when supported, or CPU fallback Path B (`M2-12`).
    pub fn read_frame_gpu(
        &mut self,
        timeline_frame: i64,
    ) -> Result<GpuDecodedVideoFrame, FfiError> {
        let Some(pin) = self.0.as_mut() else {
            return Err(FfiError::Native {
                status: Status::Internal,
                message: "null MediaReader".to_owned(),
            });
        };
        let mut g = pin.read_frame_gpu(timeline_frame);
        match Status::from_i32(g.status) {
            Status::Ok => Ok(GpuDecodedVideoFrame {
                is_gpu_surface: g.is_gpu_surface,
                backend_kind: g.backend_kind,
                sw_pix_fmt: g.sw_pix_fmt,
                dxgi_format: g.dxgi_format,
                d3d12_resource: g.d3d12_resource,
                d3d12_subresource: g.d3d12_subresource,
                d3d12_fence: g.d3d12_fence,
                d3d12_fence_value: g.d3d12_fence_value,
                dx12_lease: (g.dx12_lease_id != 0)
                    .then(|| std::sync::Arc::new(Dx12FrameLease(g.dx12_lease_id))),
                vk_lease: (g.vk_token_id != 0)
                    .then(|| std::sync::Arc::new(VulkanFrameLease(g.vk_token_id))),
                cpu_frame: g.cpu_frame,
            }),
            status => Err(FfiError::Native { status, message: std::mem::take(&mut g.message) }),
        }
    }

    pub fn prefetch(&mut self, start_timeline_frame: i64, count: u32) -> Result<(), FfiError> {
        let Some(pin) = self.0.as_mut() else {
            return Err(FfiError::Native {
                status: Status::Internal,
                message: "null MediaReader".to_owned(),
            });
        };
        check_status_code(pin.prefetch(start_timeline_frame, count), "prefetch")
    }

    #[must_use]
    pub fn stats(&self) -> MediaReaderStats {
        self.0.as_ref().map_or_else(MediaReaderStats::default, bridge::MediaReaderHandle::stats)
    }

    #[must_use]
    pub fn info(&self) -> ProbeResult {
        self.0.as_ref().map_or_else(empty_probe_result, bridge::MediaReaderHandle::info)
    }
}

/// Checked-out reader lease returned to [`MediaReaderPool`] on drop.
pub struct PooledMediaReader(cxx::UniquePtr<bridge::PooledMediaReaderHandle>);

impl std::fmt::Debug for PooledMediaReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PooledMediaReader").field("stats", &self.stats()).finish()
    }
}

impl PooledMediaReader {
    pub fn read_frame(&mut self, timeline_frame: i64) -> Result<DecodedVideoFrame, FfiError> {
        let Some(pin) = self.0.as_mut() else {
            return Err(FfiError::Native {
                status: Status::Internal,
                message: "null PooledMediaReader".to_owned(),
            });
        };
        check_decoded(pin.read_frame(timeline_frame))
    }

    pub fn prefetch(&mut self, start_timeline_frame: i64, count: u32) -> Result<(), FfiError> {
        let Some(pin) = self.0.as_mut() else {
            return Err(FfiError::Native {
                status: Status::Internal,
                message: "null PooledMediaReader".to_owned(),
            });
        };
        check_status_code(pin.prefetch(start_timeline_frame, count), "prefetch")
    }

    #[must_use]
    pub fn stats(&self) -> MediaReaderStats {
        self.0
            .as_ref()
            .map_or_else(MediaReaderStats::default, bridge::PooledMediaReaderHandle::stats)
    }

    #[must_use]
    pub fn info(&self) -> ProbeResult {
        self.0.as_ref().map_or_else(empty_probe_result, bridge::PooledMediaReaderHandle::info)
    }
}

/// Thread-safe reader pool bounded to `max_per_item` concurrent readers (EMAD §7.1: max 4).
pub struct MediaReaderPool(cxx::UniquePtr<bridge::MediaReaderPoolHandle>);

impl std::fmt::Debug for MediaReaderPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaReaderPool").field("stats", &self.stats()).finish()
    }
}

impl MediaReaderPool {
    #[must_use]
    pub fn new(max_per_item: u32, max_total_idle: u32) -> Self {
        Self(bridge::new_media_reader_pool(max_per_item, max_total_idle))
    }

    pub fn try_acquire(
        &self,
        path: &str,
        target_fps_num: i64,
        target_fps_den: i64,
        hint_frame: i64,
    ) -> Result<PooledMediaReader, FfiError> {
        let Some(pool) = self.0.as_ref() else {
            return Err(FfiError::Native {
                status: Status::Internal,
                message: "null MediaReaderPool".to_owned(),
            });
        };
        let mut status = 0i32;
        let mut message = String::new();
        let ptr = pool.acquire(
            path,
            target_fps_num,
            target_fps_den,
            hint_frame,
            &mut status,
            &mut message,
        );
        if ptr.is_null() {
            return Err(FfiError::Native { status: Status::from_i32(status), message });
        }
        Ok(PooledMediaReader(ptr))
    }

    #[must_use]
    pub fn stats(&self) -> MediaPoolStats {
        self.0.as_ref().map_or_else(MediaPoolStats::default, bridge::MediaReaderPoolHandle::stats)
    }
}

/// Safe planar-`f32` audio decoder handle (EMAD §7.4, M2-05).
pub struct AudioReader(cxx::UniquePtr<bridge::AudioReaderHandle>);

impl std::fmt::Debug for AudioReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioReader").field("info", &self.info()).finish()
    }
}

impl AudioReader {
    /// Open first audio stream at native sample rate, normalized to planar `f32`.
    pub fn open(path: &str) -> Result<Self, FfiError> {
        let mut status = 0i32;
        let mut message = String::new();
        let ptr = bridge::open_audio_reader(path, &mut status, &mut message);
        if ptr.is_null() {
            return Err(FfiError::Native { status: Status::from_i32(status), message });
        }
        Ok(Self(ptr))
    }

    /// Decode up to `num_frames` contiguous frames starting at native `start_sample`.
    pub fn read_frames(
        &mut self,
        start_sample: i64,
        num_frames: u32,
    ) -> Result<DecodedAudioBlock, FfiError> {
        let Some(pin) = self.0.as_mut() else {
            return Err(FfiError::Native {
                status: Status::Internal,
                message: "null AudioReader".to_owned(),
            });
        };
        let block = pin.read_frames(start_sample, num_frames);
        if block.status != 0 {
            return Err(FfiError::Native {
                status: Status::from_i32(block.status),
                message: block.message,
            });
        }
        Ok(block)
    }

    #[must_use]
    pub fn info(&self) -> AudioInfo {
        self.0.as_ref().map_or_else(AudioInfo::default, bridge::AudioReaderHandle::info)
    }
}

/// Proxy encoder selection (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §8, M2-06).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum ProxyCodec {
    #[default]
    ProResProxy = 0,
    H264Hw = 1,
}

/// Transcode `source_path` to a `.mov` proxy cleanly on the calling thread (normally T6).
pub fn transcode_proxy(
    source_path: &str,
    output_path: &str,
    codec: ProxyCodec,
    target_width: u32,
    target_height: u32,
    allow_sw_fallback: bool,
) -> Result<ProxyTranscodeResult, FfiError> {
    let opts = ProxyTranscodeOptions {
        source_path: source_path.to_owned(),
        output_path: output_path.to_owned(),
        codec: codec as u8,
        target_width,
        target_height,
        allow_sw_fallback,
    };
    let res = bridge::transcode_proxy(&opts);
    match Status::from_i32(res.status) {
        Status::Ok => Ok(res),
        status => Err(FfiError::Native { status, message: res.message }),
    }
}

/// Output container format (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §6.3, M2-07).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum ContainerFormat {
    Mp4 = 0,
    #[default]
    Mov = 1,
    Mkv = 2,
    Mxf = 3,
}

/// Output video codec selector (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §6.3, M2-07).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum VideoEncodeCodec {
    H264 = 0,
    Hevc = 1,
    Av1 = 2,
    #[default]
    ProRes = 3,
    Dnxhr = 4,
    Ffv1 = 5,
    Vp9 = 6,
}

/// Hardware encoder rate control selector (`EMAD` §7.5, M2-11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum RateControlMode {
    #[default]
    Auto = 0,
    ConstantQuality = 1,
    Vbr = 2,
    Cbr = 3,
}

/// Video chroma subsampling selector (`EMAD` §7.5, M2-11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum EncodeChromaSubsampling {
    #[default]
    Chroma420 = 0,
    Chroma422 = 1,
    Chroma444 = 2,
}

/// Output audio codec selector (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §6.3, M2-07).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum AudioEncodeCodec {
    #[default]
    None = 0,
    Aac = 1,
    Pcm16 = 2,
    Pcm24 = 3,
    Flac = 4,
    Opus = 5,
}

/// Encoder hardware vs software fallback preference (`HR-13`, `EMAD` §6.3/§7.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum EncoderHwPreference {
    #[default]
    AutoHardwareFirst = 0,
    RequireHardware = 1,
    SoftwareOnly = 2,
}

/// SMPTE ST 2086 mastering display + CTA-861.3 MaxCLL/MaxFALL HDR metadata (`EMAD` §6.3).
#[derive(Debug, Clone, PartialEq)]
pub struct HdrMetadataSpec {
    pub has_mastering_display: bool,
    pub display_primaries_xy: [f64; 6],
    pub white_point_xy: [f64; 2],
    pub max_luminance: f64,
    pub min_luminance: f64,
    pub max_cll: u32,
    pub max_fall: u32,
}

impl Default for HdrMetadataSpec {
    fn default() -> Self {
        Self {
            has_mastering_display: false,
            display_primaries_xy: [0.708, 0.292, 0.170, 0.797, 0.131, 0.046],
            white_point_xy: [0.3127, 0.3290],
            max_luminance: 1000.0,
            min_luminance: 0.0001,
            max_cll: 0,
            max_fall: 0,
        }
    }
}

/// Specification passed to [`MediaWriter::open`].
#[derive(Debug, Clone, PartialEq)]
pub struct EncodeJobSpec {
    pub output_path: String,
    pub container: ContainerFormat,
    pub width: u32,
    pub height: u32,
    pub fps_num: i64,
    pub fps_den: i64,
    pub video_codec: VideoEncodeCodec,
    pub video_profile: String,
    pub forced_encoder_name: String,
    pub hw_preference: EncoderHwPreference,
    pub allow_sw_fallback: bool,
    pub bit_depth: u8,
    pub bitrate_kbps: u32,
    pub quality_crf: u32,
    pub gop_size: u32,
    pub rate_control: RateControlMode,
    pub preset_step: u8,
    pub chroma_subsampling: EncodeChromaSubsampling,
    pub b_frames: u8,
    pub look_ahead_frames: u8,
    pub video_level: String,
    pub closed_gop: bool,
    pub encoder_device_index: u32,
    pub color_range: String,
    pub color_primaries: String,
    pub color_transfer: String,
    pub color_matrix: String,
    pub start_timecode: String,
    pub hdr: HdrMetadataSpec,
    pub audio_codec: AudioEncodeCodec,
    pub audio_sample_rate: u32,
    pub audio_channels: u16,
    pub audio_bitrate_kbps: u32,
}

impl Default for EncodeJobSpec {
    fn default() -> Self {
        Self {
            output_path: String::new(),
            container: ContainerFormat::Mov,
            width: 1920,
            height: 1080,
            fps_num: 24,
            fps_den: 1,
            video_codec: VideoEncodeCodec::ProRes,
            video_profile: String::new(),
            forced_encoder_name: String::new(),
            hw_preference: EncoderHwPreference::AutoHardwareFirst,
            allow_sw_fallback: true,
            bit_depth: 10,
            bitrate_kbps: 0,
            quality_crf: 0,
            gop_size: 24,
            rate_control: RateControlMode::Auto,
            preset_step: 0,
            chroma_subsampling: EncodeChromaSubsampling::Chroma420,
            b_frames: 0,
            look_ahead_frames: 0,
            video_level: String::new(),
            closed_gop: true,
            encoder_device_index: 0,
            color_range: "tv".to_owned(),
            color_primaries: "bt709".to_owned(),
            color_transfer: "bt709".to_owned(),
            color_matrix: "bt709".to_owned(),
            start_timecode: String::new(),
            hdr: HdrMetadataSpec::default(),
            audio_codec: AudioEncodeCodec::None,
            audio_sample_rate: 48_000,
            audio_channels: 2,
            audio_bitrate_kbps: 0,
        }
    }
}

/// Safe streaming encoder + muxer handle (`cpp/media_io/src/media_writer.cpp`, M2-07).
pub struct MediaWriter(cxx::UniquePtr<bridge::MediaWriterHandle>);

impl std::fmt::Debug for MediaWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaWriter").finish_non_exhaustive()
    }
}

fn to_ffi_encode_spec(spec: &EncodeJobSpec) -> bridge::FfiEncodeJobSpec {
    bridge::FfiEncodeJobSpec {
        output_path: spec.output_path.clone(),
        container: spec.container as u8,
        width: spec.width,
        height: spec.height,
        fps_num: spec.fps_num,
        fps_den: spec.fps_den,
        video_codec: spec.video_codec as u8,
        video_profile: spec.video_profile.clone(),
        forced_encoder_name: spec.forced_encoder_name.clone(),
        hw_preference: spec.hw_preference as u8,
        allow_sw_fallback: spec.allow_sw_fallback,
        bit_depth: spec.bit_depth,
        bitrate_kbps: spec.bitrate_kbps,
        quality_crf: spec.quality_crf,
        gop_size: spec.gop_size,
        rate_control: spec.rate_control as u8,
        preset_step: spec.preset_step,
        chroma_subsampling: spec.chroma_subsampling as u8,
        b_frames: spec.b_frames,
        look_ahead_frames: spec.look_ahead_frames,
        video_level: spec.video_level.clone(),
        closed_gop: spec.closed_gop,
        encoder_device_index: spec.encoder_device_index,
        color_range: spec.color_range.clone(),
        color_primaries: spec.color_primaries.clone(),
        color_transfer: spec.color_transfer.clone(),
        color_matrix: spec.color_matrix.clone(),
        start_timecode: spec.start_timecode.clone(),
        hdr_has_mastering_display: spec.hdr.has_mastering_display,
        hdr_primaries_xy: spec.hdr.display_primaries_xy,
        hdr_white_point_xy: spec.hdr.white_point_xy,
        hdr_max_luminance: spec.hdr.max_luminance,
        hdr_min_luminance: spec.hdr.min_luminance,
        hdr_max_cll: spec.hdr.max_cll,
        hdr_max_fall: spec.hdr.max_fall,
        audio_codec: spec.audio_codec as u8,
        audio_sample_rate: spec.audio_sample_rate,
        audio_channels: spec.audio_channels,
        audio_bitrate_kbps: spec.audio_bitrate_kbps,
    }
}

impl MediaWriter {
    /// Open an encode & mux session staging writes to `<output>.part`.
    pub fn open(spec: &EncodeJobSpec) -> Result<Self, FfiError> {
        let ffi_spec = to_ffi_encode_spec(spec);
        let mut status = 0i32;
        let mut message = String::new();
        let ptr = bridge::open_media_writer(&ffi_spec, &mut status, &mut message);
        if ptr.is_null() {
            return Err(FfiError::Native { status: Status::from_i32(status), message });
        }
        Ok(Self(ptr))
    }

    /// Open an encode & mux session attached to the renderer's shared GPU device (`ARCH §9.2`).
    pub fn open_with_shared_device(
        spec: &EncodeJobSpec,
        shared_device: &SharedHwDevice,
    ) -> Result<Self, FfiError> {
        let ffi_spec = to_ffi_encode_spec(spec);
        let mut status = 0i32;
        let mut message = String::new();
        let ptr = bridge::open_media_writer_shared(
            &ffi_spec,
            shared_device.raw_id(),
            &mut status,
            &mut message,
        );
        if ptr.is_null() {
            return Err(FfiError::Native { status: Status::from_i32(status), message });
        }
        Ok(Self(ptr))
    }

    #[must_use]
    pub fn accepts_gpu_encode_surfaces(&self) -> bool {
        self.0.as_ref().is_some_and(bridge::MediaWriterHandle::accepts_gpu_encode_surfaces)
    }

    /// Encode one frame from a D3D12 shared resource + shared fence NT handle (`ARCH §9.2`).
    pub fn write_video_gpu_dx12_shared(
        &mut self,
        res_nt_handle: u64,
        fence_nt_handle: u64,
        fence_wait_value: u64,
        width: u32,
        height: u32,
        dxgi_format: u32,
    ) -> Result<(), FfiError> {
        let Some(pin) = self.0.as_mut() else {
            return Err(FfiError::Native {
                status: Status::Internal,
                message: "null MediaWriter".to_owned(),
            });
        };
        let r = pin.write_video_gpu_dx12_shared(
            res_nt_handle,
            fence_nt_handle,
            fence_wait_value,
            width,
            height,
            dxgi_format,
        );
        match Status::from_i32(r.status) {
            Status::Ok => Ok(()),
            status => Err(FfiError::Native { status, message: r.message }),
        }
    }

    /// Acquire a pooled `AVVkFrame` encode surface on the renderer's `VkDevice` (`ARCH §9.2`).
    pub fn acquire_vulkan_encode_frame(
        &mut self,
    ) -> Result<std::sync::Arc<VulkanFrameLease>, FfiError> {
        let Some(pin) = self.0.as_mut() else {
            return Err(FfiError::Native {
                status: Status::Internal,
                message: "null MediaWriter".to_owned(),
            });
        };
        let mut tok_id = 0u64;
        let r = pin.acquire_vulkan_encode_frame(&mut tok_id);
        match Status::from_i32(r.status) {
            Status::Ok if tok_id != 0 => Ok(std::sync::Arc::new(VulkanFrameLease(tok_id))),
            Status::Ok => Err(FfiError::Native {
                status: Status::Internal,
                message: "acquire_vulkan_encode_frame returned 0".to_owned(),
            }),
            status => Err(FfiError::Native { status, message: r.message }),
        }
    }

    /// Submit a populated `AVVkFrame` encode surface to the Vulkan Video encoder.
    pub fn submit_vulkan_encode_frame(&mut self, lease: &VulkanFrameLease) -> Result<(), FfiError> {
        let Some(pin) = self.0.as_mut() else {
            return Err(FfiError::Native {
                status: Status::Internal,
                message: "null MediaWriter".to_owned(),
            });
        };
        let r = pin.submit_vulkan_encode_frame(lease.raw_id());
        match Status::from_i32(r.status) {
            Status::Ok => Ok(()),
            status => Err(FfiError::Native { status, message: r.message }),
        }
    }

    /// Encode one video frame from planar buffers (compatible with [`DecodedVideoFrame`]).
    pub fn write_video_frame(
        &mut self,
        width: u32,
        height: u32,
        pixel_format: &str,
        planes: &[FramePlane],
        data: &[u8],
    ) -> Result<(), FfiError> {
        let Some(pin) = self.0.as_mut() else {
            return Err(FfiError::Native {
                status: Status::Internal,
                message: "null MediaWriter".to_owned(),
            });
        };
        let r = pin.write_video_frame(width, height, pixel_format, planes, data);
        match Status::from_i32(r.status) {
            Status::Ok => Ok(()),
            status => Err(FfiError::Native { status, message: r.message }),
        }
    }

    /// Write an already-compressed video packet directly into the container (`M2-13` GPU/T4
    /// ProRes & DNxHR encoders).
    pub fn write_encoded_video_packet(
        &mut self,
        data: &[u8],
        is_keyframe: bool,
    ) -> Result<(), FfiError> {
        let Some(pin) = self.0.as_mut() else {
            return Err(FfiError::Native {
                status: Status::Internal,
                message: "null MediaWriter".to_owned(),
            });
        };
        let r = pin.write_encoded_video_packet(data, is_keyframe);
        match Status::from_i32(r.status) {
            Status::Ok => Ok(()),
            status => Err(FfiError::Native { status, message: r.message }),
        }
    }

    /// Push planar `f32` audio samples (`ch * frames + sample`) into the muxer.
    pub fn write_audio_planar_f32(
        &mut self,
        sample_rate: u32,
        channels: u16,
        frames: u32,
        planar_data: &[f32],
    ) -> Result<(), FfiError> {
        let Some(pin) = self.0.as_mut() else {
            return Err(FfiError::Native {
                status: Status::Internal,
                message: "null MediaWriter".to_owned(),
            });
        };
        let r = pin.write_audio_planar_f32(sample_rate, channels, frames, planar_data);
        match Status::from_i32(r.status) {
            Status::Ok => Ok(()),
            status => Err(FfiError::Native { status, message: r.message }),
        }
    }

    /// Flush encoders, write container trailer, and rename `.part` -> final destination.
    pub fn finish(mut self) -> Result<FfiEncodeSummary, FfiError> {
        let Some(pin) = self.0.as_mut() else {
            return Err(FfiError::Native {
                status: Status::Internal,
                message: "null MediaWriter".to_owned(),
            });
        };
        let summary = pin.finish();
        match Status::from_i32(summary.status) {
            Status::Ok => Ok(summary),
            status => Err(FfiError::Native { status, message: summary.message }),
        }
    }
}

/// Safe wrapper around C++ `EncodedPacketReader` for demuxing ProRes/DNxHR bitstreams (`M2-13`).
pub struct EncodedPacketReader(cxx::UniquePtr<bridge::EncodedPacketReaderHandle>);

impl std::fmt::Debug for EncodedPacketReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EncodedPacketReader").finish()
    }
}

impl EncodedPacketReader {
    pub fn open(path: &str) -> Result<Self, FfiError> {
        let mut status = 0i32;
        let mut message = String::new();
        let ptr = bridge::open_encoded_packet_reader(path, &mut status, &mut message);
        if ptr.is_null() {
            return Err(FfiError::Native { status: Status::from_i32(status), message });
        }
        Ok(Self(ptr))
    }

    #[must_use]
    pub fn info(&self) -> ProbeResult {
        self.0.as_ref().map(bridge::EncodedPacketReaderHandle::info).unwrap_or_else(|| {
            ProbeResult {
                status: Status::Internal as i32,
                message: "null EncodedPacketReader".to_owned(),
                width: 0,
                height: 0,
                fps_num: 0,
                fps_den: 1,
                duration_frames: 0,
                vfr: false,
                codec: String::new(),
                profile: String::new(),
                profile_fourcc: String::new(),
                pixel_format: String::new(),
                bit_depth: 0,
                audio_channels: 0,
                audio_sample_rate: 0,
                audio_duration_samples: 0,
                color_range: String::new(),
                color_primaries: String::new(),
                color_transfer: String::new(),
                color_matrix: String::new(),
                has_mastering_display: false,
                hdr_max_luminance: 0.0,
                hdr_min_luminance: 0.0,
                hdr_max_cll: 0,
                hdr_max_fall: 0,
                start_timecode: String::new(),
                start_timecode_frame: 0,
            }
        })
    }

    pub fn read_next_packet(&mut self) -> Result<FfiEncodedVideoPacket, FfiError> {
        let Some(pin) = self.0.as_mut() else {
            return Err(FfiError::Native {
                status: Status::Internal,
                message: "null EncodedPacketReader".to_owned(),
            });
        };
        let pkt = pin.read_next_packet();
        match Status::from_i32(pkt.status) {
            Status::Ok => Ok(pkt),
            status => Err(FfiError::Native { status, message: pkt.message }),
        }
    }

    pub fn rewind(&mut self) -> Result<(), FfiError> {
        let Some(pin) = self.0.as_mut() else {
            return Err(FfiError::Native {
                status: Status::Internal,
                message: "null EncodedPacketReader".to_owned(),
            });
        };
        match Status::from_i32(pin.rewind()) {
            Status::Ok => Ok(()),
            status => Err(FfiError::Native {
                status,
                message: "EncodedPacketReader::rewind failed".to_owned(),
            }),
        }
    }
}

/// Remux closed-GOP IDR-aligned video segments sequentially at IDR boundaries into
/// `final_output_path` and verify all frames decode cleanly (`EMAD` §7.5, M2-11).
pub fn remux_segments_idr_join(
    segment_paths: &[String],
    audio_source_path: &str,
    final_output_path: &str,
    container: ContainerFormat,
    start_timecode: &str,
) -> Result<FfiJoinSegmentsSummary, FfiError> {
    let r = bridge::remux_segments_idr_join(
        segment_paths,
        audio_source_path,
        final_output_path,
        container as u8,
        start_timecode,
    );
    match Status::from_i32(r.status) {
        Status::Ok => Ok(r),
        status => Err(FfiError::Native { status, message: r.message }),
    }
}

/// Parameters identifying a physical/API adapter for M2-10 hardware codec probing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AdapterProbeTarget {
    pub vendor_id: u32,
    pub device_id: u32,
    pub luid: i64,
    pub dxgi_adapter_index: u32,
    pub name: String,
    pub backend: String,
    pub driver: String,
    pub is_warp: bool,
}

/// Safe 64x64 hardware decode/encode probe result for one `(codec, profile, depth, chroma)` entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HardwareCodecEntry {
    pub codec_key: String,
    pub label: String,
    pub codec: String,
    pub profile: String,
    pub bit_depth: u8,
    pub chroma: String,
    pub decode_supported: bool,
    pub decode_backend: String,
    pub decode_max_width: u32,
    pub decode_max_height: u32,
    pub encode_supported: bool,
    pub encode_backend: String,
    pub encode_max_width: u32,
    pub encode_max_height: u32,
    pub session_limit: u32,
    pub session_limit_open_ended: bool,
    pub zero_copy_surface_types: Vec<String>,
    pub notes: String,
}

/// Per-adapter hardware codec probe report returned by [`probe_adapter_codecs`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AdapterCodecReport {
    pub vendor_id: u32,
    pub device_id: u32,
    pub luid: i64,
    pub name: String,
    pub backend: String,
    pub driver: String,
    pub is_warp: bool,
    pub entries: Vec<HardwareCodecEntry>,
}

/// Loaded OpenColorIO configuration metadata (`M4-01`).
#[derive(Debug, Clone)]
pub struct OcioInfo {
    pub enabled: bool,
    pub version: String,
    pub config_name: String,
    pub config_path: String,
    pub color_spaces: Vec<String>,
    pub displays: Vec<String>,
}

/// Baked 1D shaper + 3D LUT produced by OpenColorIO (`M4-01`).
#[derive(Debug, Clone)]
pub struct OcioBakedLut {
    pub cache_id: String,
    pub size_1d: u32,
    pub size_3d: u32,
    pub shaper_min: f32,
    pub shaper_max: f32,
    pub shaper_mode: u32,
    pub domain_min: f32,
    pub domain_max: f32,
    pub table_1d: Vec<f32>,
    pub table_3d: Vec<f32>,
}

/// Load an OpenColorIO config (`"builtin://umbra-studio-v1"` or a path to `config.ocio`).
pub fn ocio_load_config(config: &str) -> Result<OcioInfo, FfiError> {
    let r = bridge::ocio_load_config(config);
    match Status::from_i32(r.status) {
        Status::Ok => Ok(OcioInfo {
            enabled: r.enabled,
            version: r.version,
            config_name: r.config_name,
            config_path: r.config_path,
            color_spaces: r.color_spaces,
            displays: r.displays,
        }),
        status => Err(FfiError::Native { status, message: r.message }),
    }
}

/// Bake an OpenColorIO color transform into a 1D shaper + `cube_size`^3 LUT for GPU execution.
pub fn ocio_bake_transform(
    config: &str,
    src: &str,
    dst: &str,
    cube_size: u32,
    input_is_linear: bool,
) -> Result<OcioBakedLut, FfiError> {
    let r = bridge::ocio_bake_transform(config, src, dst, cube_size, input_is_linear);
    match Status::from_i32(r.status) {
        Status::Ok => Ok(OcioBakedLut {
            cache_id: r.cache_id,
            size_1d: r.size_1d,
            size_3d: r.size_3d,
            shaper_min: r.shaper_min,
            shaper_max: r.shaper_max,
            shaper_mode: r.shaper_mode,
            domain_min: r.domain_min,
            domain_max: r.domain_max,
            table_1d: r.table_1d,
            table_3d: r.table_3d,
        }),
        status => Err(FfiError::Native { status, message: r.message }),
    }
}

/// Evaluate an OpenColorIO transform on the CPU processor (reference / parity tests).
pub fn ocio_eval_cpu(
    config: &str,
    src: &str,
    dst: &str,
    rgb_in: &[f32],
) -> Result<Vec<f32>, FfiError> {
    let r = bridge::ocio_eval_cpu(config, src, dst, rgb_in);
    match Status::from_i32(r.status) {
        Status::Ok => Ok(r.rgb_out),
        status => Err(FfiError::Native { status, message: r.message }),
    }
}

/// Probe hardware video codecs, max sizes, session limits, and zero-copy surfaces for an adapter.
pub fn probe_adapter_codecs(target: &AdapterProbeTarget) -> Result<AdapterCodecReport, FfiError> {
    let ffi_target = bridge::FfiAdapterProbeTarget {
        vendor_id: target.vendor_id,
        device_id: target.device_id,
        luid: target.luid,
        dxgi_adapter_index: target.dxgi_adapter_index,
        name: target.name.clone(),
        backend: target.backend.clone(),
        driver: target.driver.clone(),
        is_warp: target.is_warp,
    };
    let r = bridge::probe_adapter_codecs(&ffi_target);
    match Status::from_i32(r.status) {
        Status::Ok => Ok(AdapterCodecReport {
            vendor_id: r.vendor_id,
            device_id: r.device_id,
            luid: r.luid,
            name: r.name,
            backend: r.backend,
            driver: r.driver,
            is_warp: r.is_warp,
            entries: r
                .entries
                .into_iter()
                .map(|e| HardwareCodecEntry {
                    codec_key: e.codec_key,
                    label: e.label,
                    codec: e.codec,
                    profile: e.profile,
                    bit_depth: e.bit_depth,
                    chroma: e.chroma,
                    decode_supported: e.decode_supported,
                    decode_backend: e.decode_backend,
                    decode_max_width: e.decode_max_width,
                    decode_max_height: e.decode_max_height,
                    encode_supported: e.encode_supported,
                    encode_backend: e.encode_backend,
                    encode_max_width: e.encode_max_width,
                    encode_max_height: e.encode_max_height,
                    session_limit: e.session_limit,
                    session_limit_open_ended: e.session_limit_open_ended,
                    zero_copy_surface_types: e.zero_copy_surface_types,
                    notes: e.notes,
                })
                .collect(),
        }),
        status => Err(FfiError::Native { status, message: r.message }),
    }
}

/// Returns true when `UMBRA_REQUIRE_FULL_BACKENDS=1` forbids skipping backend-gated tests.
#[must_use]
pub fn require_full_backends() -> bool {
    std::env::var_os("UMBRA_REQUIRE_FULL_BACKENDS").as_deref() == Some(std::ffi::OsStr::new("1"))
}

/// Assert `UMBRA_REQUIRE_FULL_BACKENDS` is not set before logging a test `SKIPPED` line.
pub fn skip_unless_full_backends(reason: &str) {
    assert!(!require_full_backends(), "UMBRA_REQUIRE_FULL_BACKENDS=1 forbids skipping: {reason}");
    eprintln!("SKIPPED {reason}");
}
