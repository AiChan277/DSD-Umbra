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
        codec: String,
        profile: String,
        pixel_format: String,
        bit_depth: u8,
        audio_channels: u16,
        audio_sample_rate: u32,
        audio_duration_samples: u64,
        color_range: String,
        color_primaries: String,
        color_transfer: String,
        color_matrix: String,
        start_timecode: String,
        start_timecode_frame: i64,
    }

    #[derive(Debug, Clone)]
    struct ColorBackendInfo {
        ocio_enabled: bool,
        ocio_version: String,
        message: String,
    }

    #[derive(Debug, Clone, Copy)]
    struct Model3dBackendInfo {
        assimp_enabled: bool,
        ozz_enabled: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    struct Rgb {
        r: f32,
        g: f32,
        b: f32,
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    struct DxgiMemorySegment {
        budget_bytes: u64,
        current_usage_bytes: u64,
        available_for_reservation_bytes: u64,
        current_reservation_bytes: u64,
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

        fn media_backend_info() -> MediaBackendInfo;
        fn probe_media(path: &str) -> ProbeResult;
        fn color_backend_info() -> ColorBackendInfo;
        fn model3d_backend_info() -> Model3dBackendInfo;
        fn parse_cube_lut(text: &str) -> Result<UniquePtr<CubeLutHandle>>;

        fn apply_tetrahedral(self: &CubeLutHandle, input: Rgb) -> Rgb;
        fn apply_trilinear(self: &CubeLutHandle, input: Rgb) -> Rgb;
        fn size_3d(self: &CubeLutHandle) -> u32;
        fn size_1d(self: &CubeLutHandle) -> u32;
        fn title(self: &CubeLutHandle) -> String;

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
    ColorBackendInfo, DxgiAdapterMemoryInfo, DxgiMemorySegment, MediaBackendInfo,
    Model3dBackendInfo, ProbeResult, Rgb,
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
