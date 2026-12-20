// Origin: storytold/filmcraft (commit ec446e4e42a601818c766c46b484a215b1394601),
// `crates/gpu/src/adapter.rs`, MIT OR Apache-2.0 — adapted for `intel_gen9_to_gen11`
// and duplicate-driver tie-breaking in `same_gpu_and_driver` (see THIRD_PARTY_NOTICES.md).

//! wgpu device creation, adapter enumeration, and vendor-neutral selection
//! (`docs/ARCHITECTURE.md` §6.1, §6.1.1 GV-1..GV-6, GV-9; ADR-0006).

use crate::error::GpuError;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// PCI vendor identifiers (ARCHITECTURE §6.1.1 GV-6).
pub const VENDOR_NVIDIA: u32 = 0x10DE;
pub const VENDOR_AMD: u32 = 0x1002;
pub const VENDOR_INTEL: u32 = 0x8086;
pub const VENDOR_MICROSOFT_WARP: u32 = 0x1414;

/// Minimum 2D texture dimension required across all adapters (ARCHITECTURE §6.1).
pub const REQUIRED_MAX_TEXTURE_DIMENSION_2D: u32 = 16_384;

/// Selectable GPU backend (`--gpu-backend`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GpuBackend {
    /// Platform default: DX12 first on Windows (with Vulkan fallback), Metal on macOS, Vulkan on Linux.
    #[default]
    Auto,
    Dx12,
    Vulkan,
    Metal,
}

impl FromStr for GpuBackend {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Ok(Self::Auto),
            "dx12" | "d3d12" => Ok(Self::Dx12),
            "vulkan" | "vk" => Ok(Self::Vulkan),
            "metal" | "mtl" => Ok(Self::Metal),
            other => {
                Err(format!("unknown gpu backend '{other}' (expected auto, dx12, vulkan, metal)"))
            }
        }
    }
}

impl fmt::Display for GpuBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => f.write_str("auto"),
            Self::Dx12 => f.write_str("dx12"),
            Self::Vulkan => f.write_str("vulkan"),
            Self::Metal => f.write_str("metal"),
        }
    }
}

impl GpuBackend {
    /// Map to `wgpu::Backends`. On Windows, GL is excluded because WGL context
    /// threads inside vendor ICDs can deadlock with Vulkan (FilmCraft adapter note).
    #[must_use]
    pub fn to_wgpu_backends(self) -> wgpu::Backends {
        match self {
            Self::Auto => {
                if cfg!(target_os = "windows") {
                    wgpu::Backends::DX12 | wgpu::Backends::VULKAN
                } else {
                    wgpu::Backends::PRIMARY
                }
            }
            Self::Dx12 => wgpu::Backends::DX12,
            Self::Vulkan => wgpu::Backends::VULKAN,
            Self::Metal => wgpu::Backends::METAL,
        }
    }
}

/// How an adapter is chosen (`--gpu-adapter`, GV-6).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AdapterSelector {
    /// Discrete GPU first, then integrated; never CPU/WARP unless explicitly requested.
    #[default]
    Auto,
    /// Microsoft WARP software rasteriser (`0x1414` / `DeviceType::Cpu`).
    Warp,
    /// Explicit index into the enumerated adapter list.
    Index(usize),
    /// Case-insensitive substring match against adapter name or vendor name.
    Name(String),
}

impl AdapterSelector {
    #[must_use]
    pub fn parse(s: &str) -> Self {
        let trimmed = s.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
            Self::Auto
        } else if trimmed.eq_ignore_ascii_case("warp") {
            Self::Warp
        } else if let Ok(idx) = trimmed.parse::<usize>() {
            Self::Index(idx)
        } else {
            Self::Name(trimmed.to_owned())
        }
    }
}

/// Configuration for creating a [`GpuDevice`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GpuConfig {
    pub backend: GpuBackend,
    pub selector: AdapterSelector,
}

impl GpuConfig {
    /// Read overrides from `UMBRA_GPU_BACKEND` and `UMBRA_GPU_ADAPTER` if present.
    pub fn from_env() -> Result<Self, GpuError> {
        let backend = match std::env::var("UMBRA_GPU_BACKEND") {
            Ok(v) if !v.trim().is_empty() => {
                v.parse::<GpuBackend>().map_err(GpuError::NoAdapter)?
            }
            _ => GpuBackend::Auto,
        };
        let selector = match std::env::var("UMBRA_GPU_ADAPTER") {
            Ok(v) if !v.trim().is_empty() => AdapterSelector::parse(&v),
            _ => AdapterSelector::Auto,
        };
        Ok(Self { backend, selector })
    }
}

/// Key adapter limits reported by `--info` and Preferences > Hardware (`GV-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterLimitsSummary {
    pub max_texture_dimension_2d: u32,
    pub max_texture_dimension_3d: u32,
    pub max_texture_array_layers: u32,
    pub max_buffer_size: u64,
    pub max_storage_buffer_binding_size: u64,
    pub max_compute_workgroup_storage_size: u32,
    pub max_compute_invocations_per_workgroup: u32,
    pub max_bind_groups: u32,
    pub max_sampled_textures_per_shader_stage: u32,
    pub max_storage_textures_per_shader_stage: u32,
}

impl AdapterLimitsSummary {
    fn from_limits(l: &wgpu::Limits) -> Self {
        Self {
            max_texture_dimension_2d: l.max_texture_dimension_2d,
            max_texture_dimension_3d: l.max_texture_dimension_3d,
            max_texture_array_layers: l.max_texture_array_layers,
            max_buffer_size: l.max_buffer_size,
            max_storage_buffer_binding_size: l.max_storage_buffer_binding_size,
            max_compute_workgroup_storage_size: l.max_compute_workgroup_storage_size,
            max_compute_invocations_per_workgroup: l.max_compute_invocations_per_workgroup,
            max_bind_groups: l.max_bind_groups,
            max_sampled_textures_per_shader_stage: l.max_sampled_textures_per_shader_stage,
            max_storage_textures_per_shader_stage: l.max_storage_textures_per_shader_stage,
        }
    }

    /// Reference limits for unit tests without live hardware.
    #[must_use]
    pub const fn default_test() -> Self {
        Self {
            max_texture_dimension_2d: 16_384,
            max_texture_dimension_3d: 2_048,
            max_texture_array_layers: 256,
            max_buffer_size: 256 << 20,
            max_storage_buffer_binding_size: 128 << 20,
            max_compute_workgroup_storage_size: 16_384,
            max_compute_invocations_per_workgroup: 256,
            max_bind_groups: 4,
            max_sampled_textures_per_shader_stage: 16,
            max_storage_textures_per_shader_stage: 4,
        }
    }
}

/// Plain summary of an enumerated GPU adapter (`--info`, GV-6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterSummary {
    pub index: usize,
    pub name: String,
    pub vendor: u32,
    pub vendor_name: &'static str,
    pub device: u32,
    pub pci_bus_id: String,
    pub device_type: wgpu::DeviceType,
    pub backend: wgpu::Backend,
    pub driver: String,
    pub driver_info: String,
    pub feature_count: u32,
    pub is_warp: bool,
    pub max_texture_dimension_2d: u32,
    pub supports_timestamp_query: bool,
    pub supports_float32_filterable: bool,
    pub supports_16bit_norm: bool,
    pub limits: AdapterLimitsSummary,
}

impl AdapterSummary {
    fn from_adapter(index: usize, adapter: &wgpu::Adapter) -> Self {
        let info = adapter.get_info();
        let features = adapter.features();
        let limits = AdapterLimitsSummary::from_limits(&adapter.limits());
        let feature_count = features.bits().0.iter().map(|word| word.count_ones()).sum();
        let is_warp =
            info.device_type == wgpu::DeviceType::Cpu || info.vendor == VENDOR_MICROSOFT_WARP;
        Self {
            index,
            name: info.name,
            vendor: info.vendor,
            vendor_name: vendor_display_name(info.vendor),
            device: info.device,
            pci_bus_id: info.device_pci_bus_id,
            device_type: info.device_type,
            backend: info.backend,
            driver: info.driver,
            driver_info: info.driver_info,
            feature_count,
            is_warp,
            max_texture_dimension_2d: limits.max_texture_dimension_2d,
            supports_timestamp_query: features.contains(wgpu::Features::TIMESTAMP_QUERY),
            supports_float32_filterable: features.contains(wgpu::Features::FLOAT32_FILTERABLE),
            supports_16bit_norm: features.contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM),
            limits,
        }
    }
}

impl fmt::Display for AdapterSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] \"{}\" ({}, vendor 0x{:04X}, device 0x{:04X}, {:?}, {:?}, driver {} {}, max_tex_2d={})",
            self.index,
            self.name,
            self.vendor_name,
            self.vendor,
            self.device,
            self.device_type,
            self.backend,
            self.driver,
            self.driver_info,
            self.max_texture_dimension_2d,
        )
    }
}

/// Human-readable vendor name per GV-6.
#[must_use]
pub const fn vendor_display_name(vendor: u32) -> &'static str {
    match vendor {
        VENDOR_NVIDIA => "NVIDIA",
        VENDOR_AMD => "AMD",
        VENDOR_INTEL => "Intel",
        VENDOR_MICROSOFT_WARP => "Microsoft WARP",
        _ => "Other",
    }
}

/// Whether `device` is an Intel Gen 9 to Gen 11 integrated GPU whose Windows
/// Vulkan driver (`igvk64.dll`) is known to crash on device creation.
#[must_use]
pub const fn intel_gen9_to_gen11(device: u32) -> bool {
    matches!(
        device >> 8,
        0x19 | 0x1a | 0x31 | 0x3e | 0x45 | 0x4e | 0x59 | 0x5a | 0x87 | 0x8a | 0x9b
    ) || device == 0x0a84
}

fn same_gpu_and_driver(a: &AdapterSummary, b: &AdapterSummary) -> bool {
    let identified = a.vendor != 0 || a.device != 0;
    let same_bus =
        a.pci_bus_id.is_empty() || b.pci_bus_id.is_empty() || a.pci_bus_id == b.pci_bus_id;
    identified
        && a.backend == b.backend
        && a.device_type == b.device_type
        && a.vendor == b.vendor
        && a.device == b.device
        && a.driver == b.driver
        && same_bus
}

fn device_type_rank(ty: wgpu::DeviceType) -> u8 {
    match ty {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Other => 3,
        wgpu::DeviceType::Cpu => 4,
    }
}

fn backend_rank(backend: wgpu::Backend, prefer_dx12: bool) -> u8 {
    if prefer_dx12 {
        match backend {
            wgpu::Backend::Dx12 => 0,
            wgpu::Backend::Vulkan => 1,
            wgpu::Backend::Metal => 2,
            _ => 3,
        }
    } else {
        match backend {
            wgpu::Backend::Metal => 0,
            wgpu::Backend::Vulkan => 1,
            wgpu::Backend::Dx12 => 2,
            _ => 3,
        }
    }
}

fn resolve_driver_and_intel_exceptions(candidates: &[AdapterSummary], chosen_idx: usize) -> usize {
    let Some(chosen) = candidates.get(chosen_idx) else {
        return chosen_idx;
    };
    if chosen.backend == wgpu::Backend::Vulkan
        && chosen.device_type == wgpu::DeviceType::IntegratedGpu
        && chosen.vendor == VENDOR_INTEL
        && intel_gen9_to_gen11(chosen.device)
        && let Some(dx12_idx) = candidates.iter().position(|c| {
            !c.is_warp
                && c.backend == wgpu::Backend::Dx12
                && c.vendor == VENDOR_INTEL
                && c.device == chosen.device
        })
    {
        return dx12_idx;
    }
    candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| same_gpu_and_driver(chosen, c))
        .max_by_key(|(idx, c)| (c.feature_count, Reverse(*idx)))
        .map_or(chosen_idx, |(idx, _)| idx)
}

/// Pure adapter selection over enumerated candidates (testable without hardware).
pub fn select_adapter_index(
    candidates: &[AdapterSummary],
    selector: &AdapterSelector,
    prefer_dx12: bool,
) -> Result<usize, GpuError> {
    if candidates.is_empty() {
        return Err(GpuError::NoAdapter("wgpu enumerated zero adapters".to_owned()));
    }

    match selector {
        AdapterSelector::Warp => candidates
            .iter()
            .enumerate()
            .filter(|(_, c)| c.is_warp)
            .min_by_key(|(idx, c)| (backend_rank(c.backend, prefer_dx12), *idx))
            .map(|(idx, _)| idx)
            .ok_or_else(|| {
                GpuError::NoAdapter(format!(
                    "no WARP/CPU adapter among: {}",
                    format_list(candidates)
                ))
            }),
        AdapterSelector::Index(idx) => {
            if *idx < candidates.len() {
                Ok(*idx)
            } else {
                Err(GpuError::NoAdapter(format!(
                    "adapter index {idx} out of range (found {}): {}",
                    candidates.len(),
                    format_list(candidates)
                )))
            }
        }
        AdapterSelector::Name(substr) => {
            let needle = substr.to_ascii_lowercase();
            let allow_warp = needle.contains("warp") || needle.contains("basic render");
            let best = candidates
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    allow_warp || (!c.is_warp && c.device_type != wgpu::DeviceType::Cpu)
                })
                .filter(|(_, c)| {
                    c.name.to_ascii_lowercase().contains(&needle)
                        || c.vendor_name.to_ascii_lowercase().contains(&needle)
                })
                .min_by_key(|(idx, c)| {
                    (
                        device_type_rank(c.device_type),
                        backend_rank(c.backend, prefer_dx12),
                        Reverse(c.feature_count),
                        *idx,
                    )
                })
                .map(|(idx, _)| idx)
                .ok_or_else(|| {
                    GpuError::NoAdapter(format!(
                        "no adapter matching '{substr}' among: {}",
                        format_list(candidates)
                    ))
                })?;
            Ok(resolve_driver_and_intel_exceptions(candidates, best))
        }
        AdapterSelector::Auto => {
            let best = candidates
                .iter()
                .enumerate()
                .filter(|(_, c)| !c.is_warp && c.device_type != wgpu::DeviceType::Cpu)
                .min_by_key(|(idx, c)| {
                    (
                        device_type_rank(c.device_type),
                        backend_rank(c.backend, prefer_dx12),
                        *idx,
                    )
                })
                .map(|(idx, _)| idx)
                .ok_or_else(|| {
                    GpuError::NoAdapter(format!(
                        "no hardware GPU adapter found (CPU/WARP requires --gpu-adapter warp); saw: {}",
                        format_list(candidates)
                    ))
                })?;
            Ok(resolve_driver_and_intel_exceptions(candidates, best))
        }
    }
}

fn format_list(candidates: &[AdapterSummary]) -> String {
    candidates.iter().map(ToString::to_string).collect::<Vec<_>>().join("; ")
}

fn create_instance(backend: GpuBackend) -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backend.to_wgpu_backends();
    desc.flags = desc.flags.with_env();
    desc.backend_options = desc.backend_options.with_env();
    wgpu::Instance::new(desc)
}

/// Enumerate all adapters visible to the given backend filter.
#[must_use]
pub fn enumerate_adapters(backend: GpuBackend) -> Vec<AdapterSummary> {
    let instance = create_instance(backend);
    let adapters = pollster::block_on(instance.enumerate_adapters(backend.to_wgpu_backends()));
    adapters.iter().enumerate().map(|(idx, a)| AdapterSummary::from_adapter(idx, a)).collect()
}

/// Active GPU device, queue, and device-loss / uncaptured-error state.
///
/// Field declaration order defines `Drop` order: `interop_cache` MUST drop before
/// `queue`/`device`/`adapter`/`instance` so Vulkan/DX12 pools/fences destroy while `VkDevice`
/// and `ID3D12Device` are still alive.
type StaticViewCache = Mutex<HashMap<(String, bool, u32, u32), Arc<wgpu::TextureView>>>;

pub struct GpuDevice {
    static_views: StaticViewCache,
    interop_cache: Arc<crate::interop::InteropDeviceCache>,
    queue: wgpu::Queue,
    device: wgpu::Device,
    adapter: wgpu::Adapter,
    instance: wgpu::Instance,
    info: AdapterSummary,
    enabled_features: wgpu::Features,
    shared_device: crate::interop::SharedDeviceDesc,
    device_lost: Arc<AtomicBool>,
    lost_reason: Arc<Mutex<Option<String>>>,
    uncaptured_error: Arc<Mutex<Option<String>>>,
    ledger: crate::memory::MemoryLedger,
}

impl fmt::Debug for GpuDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GpuDevice")
            .field("info", &self.info)
            .field("enabled_features", &self.enabled_features)
            .field("shared_backend", &self.shared_device.backend())
            .field("device_lost", &self.device_lost.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl GpuDevice {
    /// Initialise a wgpu device following GV-1..GV-6 and ARCH §6.1.
    pub fn new(config: &GpuConfig) -> Result<Self, GpuError> {
        let instance = create_instance(config.backend);
        let backends = config.backend.to_wgpu_backends();
        let adapters = pollster::block_on(instance.enumerate_adapters(backends));
        let summaries: Vec<AdapterSummary> = adapters
            .iter()
            .enumerate()
            .map(|(idx, a)| AdapterSummary::from_adapter(idx, a))
            .collect();

        let prefer_dx12 = cfg!(target_os = "windows");
        let chosen_idx = select_adapter_index(&summaries, &config.selector, prefer_dx12)?;
        let adapter = adapters
            .into_iter()
            .nth(chosen_idx)
            .ok_or_else(|| GpuError::NoAdapter("selected adapter missing".to_owned()))?;
        let info = summaries
            .into_iter()
            .nth(chosen_idx)
            .ok_or_else(|| GpuError::NoAdapter("selected adapter summary missing".to_owned()))?;

        let adapter_limits = adapter.limits();
        if adapter_limits.max_texture_dimension_2d < REQUIRED_MAX_TEXTURE_DIMENSION_2D {
            return Err(GpuError::RequestDevice(format!(
                "adapter '{}' max_texture_dimension_2d={} is below required {}",
                info.name,
                adapter_limits.max_texture_dimension_2d,
                REQUIRED_MAX_TEXTURE_DIMENSION_2D
            )));
        }
        let required_limits = wgpu::Limits {
            max_texture_dimension_2d: REQUIRED_MAX_TEXTURE_DIMENSION_2D,
            ..wgpu::Limits::default()
        };

        // GV-5: optional features never change pixels; request only what the adapter supports.
        let adapter_features = adapter.features();
        let optional = [
            wgpu::Features::TIMESTAMP_QUERY,
            wgpu::Features::TEXTURE_FORMAT_16BIT_NORM,
            wgpu::Features::FLOAT32_FILTERABLE,
            wgpu::Features::TEXTURE_FORMAT_NV12,
            wgpu::Features::TEXTURE_FORMAT_P010,
        ];
        let mut required_features = wgpu::Features::empty();
        for f in optional {
            if adapter_features.contains(f) {
                required_features |= f;
            }
        }

        let desc = wgpu::DeviceDescriptor {
            label: Some("umbra-gpu-device"),
            required_features,
            required_limits,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            // Size device-memory blocks to need: frame-sized textures are pooled by the graph, so large
            // blocks only add reserved slack to the VRAM footprint (ARCH 9.5 targets, ME-10).
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            trace: wgpu::Trace::Off,
        };

        let (device, queue, vk_extra) = if info.backend == wgpu::Backend::Vulkan
            && let Some((d, q, extra)) =
                crate::interop::vulkan::open_vulkan_device_with_video(&adapter, &desc)
        {
            (d, q, Some(extra))
        } else {
            let (d, q) = pollster::block_on(adapter.request_device(&desc))
                .map_err(|e| GpuError::RequestDevice(format!("{}: {e}", info.name)))?;
            (d, q, None)
        };
        let shared_device =
            crate::interop::build_shared_device_desc(&info, &device, &queue, vk_extra);
        let interop_cache = Arc::new(crate::interop::InteropDeviceCache::new());

        let device_lost = Arc::new(AtomicBool::new(false));
        let lost_reason: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let uncaptured_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        {
            let lost_flag = Arc::clone(&device_lost);
            let reason_slot = Arc::clone(&lost_reason);
            device.set_device_lost_callback(move |reason, message| {
                lost_flag.store(true, Ordering::Release);
                let mut guard =
                    reason_slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                *guard = Some(format!("{reason:?}: {message}"));
            });
        }

        {
            let err_slot = Arc::clone(&uncaptured_error);
            device.on_uncaptured_error(Arc::new(move |err| {
                let mut guard = err_slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if guard.is_none() {
                    *guard = Some(err.to_string());
                }
            }));
        }

        Ok(Self {
            instance,
            adapter,
            info,
            device,
            queue,
            enabled_features: required_features,
            shared_device,
            static_views: Mutex::new(HashMap::new()),
            interop_cache,
            device_lost,
            lost_reason,
            uncaptured_error,
            ledger: crate::memory::MemoryLedger::new(),
        })
    }

    /// Memory ledger of this device: every GPU allocation, per pool (ME-10).
    #[must_use]
    pub const fn ledger(&self) -> &crate::memory::MemoryLedger {
        &self.ledger
    }

    /// Create a buffer accounted in `pool` under the descriptor's label (HR-14).
    #[must_use]
    pub fn alloc_buffer(
        &self,
        pool: crate::memory::MemPool,
        desc: &wgpu::BufferDescriptor<'_>,
    ) -> crate::memory::GpuBuffer {
        let buffer = self.device.create_buffer(desc);
        let alloc = self.ledger.register(pool, desc.label.unwrap_or("umbra-unlabelled"), desc.size);
        crate::memory::GpuBuffer::new(buffer, alloc)
    }

    /// Create a texture accounted in `pool` under the descriptor's label (HR-14).
    #[must_use]
    pub fn alloc_texture(
        &self,
        pool: crate::memory::MemPool,
        desc: &wgpu::TextureDescriptor<'_>,
    ) -> crate::memory::GpuTexture {
        let texture = self.device.create_texture(desc);
        let alloc = self.ledger.register(
            pool,
            desc.label.unwrap_or("umbra-unlabelled"),
            crate::memory::texture_desc_bytes(desc),
        );
        crate::memory::GpuTexture::new(texture, alloc)
    }

    /// Upload once and cache a deterministic fallback `Rgba32Float` view per device (`ME-8`).
    pub fn get_or_upload_static_rgba32f_view(
        &self,
        key: (&str, bool, u32, u32),
        build: impl FnOnce() -> Vec<[f32; 4]>,
    ) -> Arc<wgpu::TextureView> {
        let lookup = (key.0.to_owned(), key.1, key.2, key.3);
        {
            let guard = self.static_views.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(v) = guard.get(&lookup) {
                return Arc::clone(v);
            }
        }
        let pixels = build();
        let w = key.2.max(1);
        let h = key.3.max(1);
        let tex = self.alloc_texture(
            crate::memory::MemPool::RenderGraph,
            &wgpu::TextureDescriptor {
                label: Some(key.0),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
        );
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&pixels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 16),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        let view = Arc::new(tex.create_view(&wgpu::TextureViewDescriptor::default()));
        let mut guard = self.static_views.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(guard.entry(lookup).or_insert(view))
    }

    /// Raw backend device/queue handles exported for zero-copy hardware video interop (`ARCH §9.4`).
    #[must_use]
    pub fn shared_device_desc(&self) -> &crate::interop::SharedDeviceDesc {
        &self.shared_device
    }

    pub(crate) fn interop_cache(&self) -> &crate::interop::InteropDeviceCache {
        &self.interop_cache
    }

    /// Wrap a decoded hardware video surface into shader-readable YUV plane views (`ARCH §9.1`).
    pub fn import_decoded_gpu_frame(
        &self,
        surface: &crate::interop::GpuDecodedSurface,
    ) -> Result<crate::interop::ImportedYuvFrame, GpuError> {
        crate::interop::import_decoded_yuv_frame(self, surface)
    }

    #[must_use]
    pub fn instance(&self) -> &wgpu::Instance {
        &self.instance
    }

    #[must_use]
    pub fn adapter(&self) -> &wgpu::Adapter {
        &self.adapter
    }

    #[must_use]
    pub fn info(&self) -> &AdapterSummary {
        &self.info
    }

    #[must_use]
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    #[must_use]
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    #[must_use]
    pub fn enabled_features(&self) -> wgpu::Features {
        self.enabled_features
    }

    #[must_use]
    pub fn is_lost(&self) -> bool {
        self.device_lost.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn lost_reason(&self) -> Option<String> {
        self.lost_reason.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// Take and clear the first uncaptured device error, if any occurred.
    #[must_use]
    pub fn take_uncaptured_error(&self) -> Option<String> {
        self.uncaptured_error.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
    }

    /// Mark the device lost (used by device-loss recovery tests in M1-13 and error paths).
    pub fn mark_lost(&self, reason: impl Into<String>) {
        self.device_lost.store(true, Ordering::Release);
        let mut guard = self.lost_reason.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some(reason.into());
    }

    /// Check device health and return an error if lost or an uncaptured validation error occurred.
    pub fn check_health(&self) -> Result<(), GpuError> {
        if self.is_lost() {
            return Err(GpuError::DeviceLost(
                self.lost_reason().unwrap_or_else(|| "unknown reason".to_owned()),
            ));
        }
        if let Some(msg) = self.take_uncaptured_error() {
            return Err(GpuError::Validation(msg));
        }
        Ok(())
    }

    /// Default pool budget in bytes computed without an OS DXGI snapshot.
    #[must_use]
    pub fn default_pool_budget(&self) -> u64 {
        self.budgets_with_os(crate::budget::OsMemorySnapshot::default()).render_graph_bytes
    }

    /// Derive full pool budgets from an OS memory snapshot (`GV-8`, `ARCH §9.3`).
    #[must_use]
    pub fn budgets_with_os(
        &self,
        os: crate::budget::OsMemorySnapshot,
    ) -> crate::budget::AdapterMemoryBudgets {
        crate::budget::compute_adapter_budgets(self.info.device_type, os)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(
        index: usize,
        name: &str,
        backend: wgpu::Backend,
        device_type: wgpu::DeviceType,
        vendor: u32,
        device: u32,
        feature_count: u32,
    ) -> AdapterSummary {
        AdapterSummary {
            index,
            name: name.to_owned(),
            vendor,
            vendor_name: vendor_display_name(vendor),
            device,
            pci_bus_id: String::new(),
            device_type,
            backend,
            driver: "drv".to_owned(),
            driver_info: String::new(),
            feature_count,
            is_warp: device_type == wgpu::DeviceType::Cpu || vendor == VENDOR_MICROSOFT_WARP,
            max_texture_dimension_2d: 16_384,
            supports_timestamp_query: false,
            supports_float32_filterable: false,
            supports_16bit_norm: false,
            limits: AdapterLimitsSummary::default_test(),
        }
    }

    #[test]
    fn auto_prefers_discrete_and_dx12_and_never_picks_warp() -> Result<(), GpuError> {
        let candidates = vec![
            summary(
                0,
                "Microsoft Basic Render Driver",
                wgpu::Backend::Dx12,
                wgpu::DeviceType::Cpu,
                VENDOR_MICROSOFT_WARP,
                0x008C,
                10,
            ),
            summary(
                1,
                "Intel(R) Graphics",
                wgpu::Backend::Dx12,
                wgpu::DeviceType::IntegratedGpu,
                VENDOR_INTEL,
                0x7D67,
                20,
            ),
            summary(
                2,
                "RTX 5060",
                wgpu::Backend::Vulkan,
                wgpu::DeviceType::DiscreteGpu,
                VENDOR_NVIDIA,
                0x2D19,
                25,
            ),
            summary(
                3,
                "RTX 5060",
                wgpu::Backend::Dx12,
                wgpu::DeviceType::DiscreteGpu,
                VENDOR_NVIDIA,
                0x2D19,
                25,
            ),
        ];
        assert_eq!(select_adapter_index(&candidates, &AdapterSelector::Auto, true)?, 3);
        assert_eq!(
            select_adapter_index(&candidates, &AdapterSelector::Name("intel".into()), true)?,
            1
        );
        assert_eq!(select_adapter_index(&candidates, &AdapterSelector::Warp, true)?, 0);

        let warp_only = vec![candidates[0].clone()];
        assert!(select_adapter_index(&warp_only, &AdapterSelector::Auto, true).is_err());
        Ok(())
    }

    #[test]
    fn intel_gen9_to_gen11_falls_back_to_dx12() -> Result<(), GpuError> {
        let candidates = vec![
            summary(
                0,
                "Intel UHD 630",
                wgpu::Backend::Vulkan,
                wgpu::DeviceType::IntegratedGpu,
                VENDOR_INTEL,
                0x3E92,
                15,
            ),
            summary(
                1,
                "Intel UHD 630",
                wgpu::Backend::Dx12,
                wgpu::DeviceType::IntegratedGpu,
                VENDOR_INTEL,
                0x3E92,
                15,
            ),
        ];
        // Even with prefer_dx12=false, Gen 9-11 Vulkan picks the DX12 entry.
        assert_eq!(select_adapter_index(&candidates, &AdapterSelector::Auto, false)?, 1);
        Ok(())
    }

    #[test]
    fn duplicate_driver_picks_more_features() -> Result<(), GpuError> {
        let candidates = vec![
            summary(
                0,
                "Radeon RX",
                wgpu::Backend::Vulkan,
                wgpu::DeviceType::DiscreteGpu,
                VENDOR_AMD,
                0x73DF,
                12,
            ),
            summary(
                1,
                "Radeon RX",
                wgpu::Backend::Vulkan,
                wgpu::DeviceType::DiscreteGpu,
                VENDOR_AMD,
                0x73DF,
                28,
            ),
        ];
        assert_eq!(select_adapter_index(&candidates, &AdapterSelector::Auto, false)?, 1);
        Ok(())
    }
}
