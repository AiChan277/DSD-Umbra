//! Zero-copy hardware video interop via `wgpu-hal` (`docs/ARCHITECTURE.md` §9, ADR-0007).
//!
//! Confines all `unsafe` raw graphics API handle extraction, surface wrapping, fence/semaphore
//! coordination, and hardware encode staging strictly to `crates/umbra-gpu/src/interop/` with
//! explicit `SAFETY:` invariants on every `unsafe` block (`R-16`).

use std::any::Any;
use std::fmt;
use std::sync::Arc;

use crate::device::GpuDevice;
use crate::error::GpuError;

#[cfg(windows)]
pub mod dx12;
#[cfg(windows)]
mod dx12_vk;
pub mod vulkan;

/// Active zero-copy graphics API backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InteropBackend {
    None,
    Dx12,
    Vulkan,
}

/// Queue family metadata exported from the renderer's Vulkan device for FFmpeg `hwcontext_vulkan`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VulkanQueueFamily {
    pub index: u32,
    pub queue_count: u32,
    pub flags: u32,
    pub video_caps: u32,
}

/// Raw renderer device/queue handles exported to `cpp/media_io/src/hw_device.cpp` (`ARCH §9.4`).
#[derive(Debug, Clone, Default)]
pub struct SharedDeviceDesc {
    pub backend_kind: u8, // 0 = None, 1 = Dx12, 2 = Vulkan
    pub adapter_vendor_id: u32,
    pub adapter_device_id: u32,
    pub adapter_luid: i64,
    pub d3d12_device: u64,
    pub d3d12_queue: u64,
    pub vk_instance: u64,
    pub vk_physical_device: u64,
    pub vk_device: u64,
    pub vk_get_instance_proc_addr: u64,
    pub vk_graphics_queue_family: u32,
    pub vk_graphics_queue_index: u32,
    pub vk_inst_extensions: Vec<String>,
    pub vk_dev_extensions: Vec<String>,
    pub vk_queue_families: Vec<VulkanQueueFamily>,
}

impl SharedDeviceDesc {
    #[must_use]
    pub fn backend(&self) -> InteropBackend {
        match self.backend_kind {
            1 => InteropBackend::Dx12,
            2 => InteropBackend::Vulkan,
            _ => InteropBackend::None,
        }
    }
}

/// Decoded hardware surface payload ready for zero-copy Path A import (`ARCH §9.1`).
#[derive(Clone)]
pub enum GpuDecodedSurface {
    Dx12 {
        resource_ptr: u64,
        subresource_index: u32,
        fence_ptr: u64,
        fence_value: u64,
        dxgi_format: u32,
        width: u32,
        height: u32,
        sw_pix_fmt: String,
        owner: Arc<dyn Any + Send + Sync>,
    },
    Vulkan {
        frame_ops: Arc<dyn VulkanFrameOps>,
        width: u32,
        height: u32,
        sw_pix_fmt: String,
    },
}

impl fmt::Debug for GpuDecodedSurface {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Dx12 {
                resource_ptr,
                subresource_index,
                fence_value,
                dxgi_format,
                width,
                height,
                sw_pix_fmt,
                ..
            } => f
                .debug_struct("GpuDecodedSurface::Dx12")
                .field("resource_ptr", resource_ptr)
                .field("subresource_index", subresource_index)
                .field("fence_value", fence_value)
                .field("dxgi_format", dxgi_format)
                .field("width", width)
                .field("height", height)
                .field("sw_pix_fmt", sw_pix_fmt)
                .finish_non_exhaustive(),
            Self::Vulkan { width, height, sw_pix_fmt, .. } => f
                .debug_struct("GpuDecodedSurface::Vulkan")
                .field("width", width)
                .field("height", height)
                .field("sw_pix_fmt", sw_pix_fmt)
                .finish_non_exhaustive(),
        }
    }
}

/// Live `AVVkFrame` snapshot retrieved under `AVVulkanFramesContext::lock_frame`.
#[derive(Debug, Clone, Default)]
pub struct VulkanFrameSnapshot {
    pub vk_images: [u64; 4],
    pub vk_layouts: [i32; 4],
    pub vk_sems: [u64; 4],
    pub vk_sem_values: [u64; 4],
    pub vk_queue_families: [u32; 4],
    pub vk_formats: [u32; 4],
    pub num_images: u32,
}

/// Callback interface to lock/unlock an FFmpeg `AVVkFrame` cleanly around `vkQueueSubmit`.
pub trait VulkanFrameOps: Send + Sync + fmt::Debug {
    fn snapshot_unlocked(&self) -> Result<VulkanFrameSnapshot, GpuError>;
    fn lock_frame(&self) -> Result<VulkanFrameSnapshot, GpuError>;
    fn unlock_frame(&self, layouts: &[i32; 4], sem_values: &[u64; 4]) -> Result<(), GpuError>;
}

/// Synchronization and lifetime guard attached to a [`crate::graph::RenderGraph`] submission.
pub trait InteropSubmitGuard: Send + Sync + fmt::Debug {
    fn prepare_submit(&self, gpu: &GpuDevice) -> Result<(), GpuError>;
}

/// Wrapped GPU-resident YUV plane views consumed directly by `shaders/color/yuv_to_rgb.wgsl`.
#[derive(Debug, Clone)]
pub struct ImportedYuvFrame {
    pub plane0: Arc<wgpu::TextureView>,
    pub plane1: Arc<wgpu::TextureView>,
    pub plane2: Option<Arc<wgpu::TextureView>>,
    pub submit_guard: Arc<dyn InteropSubmitGuard>,
    pub _keep_alive_textures: Vec<Arc<wgpu::Texture>>,
    /// Ledger entries of the imported or copied planes (`MemPool::VideoSurfaces`, ME-10).
    pub _ledger: Vec<Arc<crate::memory::GpuAllocation>>,
}

/// Shared D3D12 texture + NT shared handles opened as `ID3D11Texture2D` for NVENC/QSV/AMF (`ARCH §9.2`).
#[cfg(windows)]
#[derive(Debug)]
pub struct Dx12SharedEncodeSurface {
    pub dxgi_format: u32,
    pub width: u32,
    pub height: u32,
    pub resource_nt_handle: u64,
    pub fence_nt_handle: u64,
    pub y_texture: wgpu::Texture,
    pub uv_texture: wgpu::Texture,
    pub signal_fence_value: u64,
    pub raw_fence_ptr: u64,
    _keep_alive_com: Arc<dyn Any + Send + Sync>,
    _ledger: Vec<crate::memory::GpuAllocation>,
}

/// Internal per-device interop state (DX12 copy queue pool + Vulkan transition cmd pool).
#[derive(Debug, Default)]
pub struct InteropDeviceCache {
    #[cfg(windows)]
    dx12: std::sync::OnceLock<Result<Arc<dx12::Dx12CopyState>, String>>,
    vk: std::sync::OnceLock<Result<Arc<vulkan::VkSubmitState>, String>>,
    #[cfg(windows)]
    dx12_vk: std::sync::Mutex<Option<Arc<dx12_vk::Dx12VkState>>>,
}

impl InteropDeviceCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(windows)]
    pub(crate) fn dx12_state(
        &self,
        gpu: &GpuDevice,
    ) -> Result<&Arc<dx12::Dx12CopyState>, GpuError> {
        let res = self.dx12.get_or_init(|| dx12::Dx12CopyState::new(gpu).map(Arc::new));
        res.as_ref().map_err(|e| GpuError::Interop(e.clone()))
    }

    /// Cross-API copy state for frames decoded on `d3d_device` (FFmpeg's D3D12VA device) into this
    /// Vulkan renderer; rebuilt when the decoder device changes.
    #[cfg(windows)]
    pub(crate) fn dx12_vk_state(
        &self,
        gpu: &GpuDevice,
        d3d_device: &windows::Win32::Graphics::Direct3D12::ID3D12Device,
    ) -> Result<Arc<dx12_vk::Dx12VkState>, GpuError> {
        use windows::core::Interface;
        let mut slot = self.dx12_vk.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(s) = slot.as_ref()
            && s.d3d_device_ptr() == d3d_device.as_raw() as usize
        {
            return Ok(Arc::clone(s));
        }
        let state = Arc::new(dx12_vk::Dx12VkState::new(gpu, d3d_device)?);
        *slot = Some(Arc::clone(&state));
        Ok(state)
    }

    pub(crate) fn vk_state(
        &self,
        gpu: &GpuDevice,
    ) -> Result<&Arc<vulkan::VkSubmitState>, GpuError> {
        let res = self.vk.get_or_init(|| vulkan::VkSubmitState::new(gpu).map(Arc::new));
        res.as_ref().map_err(|e| GpuError::Interop(e.clone()))
    }
}

/// Inspect active `wgpu::Device` / `wgpu::Queue` HAL handles for `SharedDeviceDesc`.
pub(crate) fn build_shared_device_desc(
    info: &crate::device::AdapterSummary,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    vk_extra: Option<vulkan::VulkanExtraDeviceInfo>,
) -> SharedDeviceDesc {
    #[cfg(windows)]
    if info.backend == wgpu::Backend::Dx12
        && let Some(desc) = dx12::extract_dx12_shared_desc(info, device, queue)
    {
        return desc;
    }

    if info.backend == wgpu::Backend::Vulkan
        && let Some(desc) = vulkan::extract_vulkan_shared_desc(info, device, queue, vk_extra)
    {
        return desc;
    }

    SharedDeviceDesc {
        backend_kind: 0,
        adapter_vendor_id: info.vendor,
        adapter_device_id: info.device,
        ..SharedDeviceDesc::default()
    }
}

/// Import a hardware-decoded frame into shader-readable `wgpu::TextureView`s with zero CPU copies.
pub fn import_decoded_yuv_frame(
    gpu: &GpuDevice,
    surface: &GpuDecodedSurface,
) -> Result<ImportedYuvFrame, GpuError> {
    match surface {
        GpuDecodedSurface::Dx12 {
            resource_ptr,
            subresource_index,
            fence_ptr,
            fence_value,
            dxgi_format,
            width,
            height,
            sw_pix_fmt,
            owner,
        } => {
            #[cfg(windows)]
            {
                if gpu.info().backend == wgpu::Backend::Vulkan {
                    // D3D12VA frames on a Vulkan renderer (PAR-MED-HW-VK10).
                    let (resource, d3d_device, wait_fence) =
                        dx12_vk::borrow_frame(*resource_ptr, *fence_ptr, *fence_value)?;
                    let state = gpu.interop_cache().dx12_vk_state(gpu, &d3d_device)?;
                    return dx12_vk::import_dx12_frame_into_vulkan(
                        gpu,
                        &state,
                        dx12_vk::Dx12ToVkFrame {
                            resource,
                            subresource_index: *subresource_index,
                            wait_fence,
                            width: *width,
                            height: *height,
                            owner: Arc::clone(owner),
                        },
                    );
                }
                dx12::import_dx12_yuv_frame(
                    gpu,
                    dx12::Dx12DecodedImport {
                        resource_ptr: *resource_ptr,
                        subresource_index: *subresource_index,
                        fence_ptr: *fence_ptr,
                        fence_value: *fence_value,
                        dxgi_format: *dxgi_format,
                        width: *width,
                        height: *height,
                        sw_pix_fmt,
                        owner: Arc::clone(owner),
                    },
                )
            }
            #[cfg(not(windows))]
            {
                let _ = (
                    gpu,
                    resource_ptr,
                    subresource_index,
                    fence_ptr,
                    fence_value,
                    dxgi_format,
                    width,
                    height,
                    sw_pix_fmt,
                    owner,
                );
                Err(GpuError::Interop("DX12 interop is Windows-only".to_owned()))
            }
        }
        GpuDecodedSurface::Vulkan { frame_ops, width, height, sw_pix_fmt } => {
            vulkan::import_vulkan_yuv_frame(gpu, Arc::clone(frame_ops), *width, *height, sw_pix_fmt)
        }
    }
}
