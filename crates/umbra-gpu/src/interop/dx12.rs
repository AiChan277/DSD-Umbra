//! Direct3D 12 zero-copy hardware video interop via `wgpu_hal::api::Dx12` (`ARCH §9.1`, `§9.2`).

use std::any::Any;
use std::ffi::c_void;
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_BOX, D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, D3D12_FENCE_FLAG_NONE,
    D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_DESC,
    D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS,
    D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE, D3D12_RESOURCE_FLAG_NONE,
    D3D12_RESOURCE_STATE_COMMON, D3D12_TEXTURE_COPY_LOCATION, D3D12_TEXTURE_COPY_LOCATION_0,
    D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_LAYOUT_UNKNOWN,
    ID3D12CommandAllocator, ID3D12CommandList, ID3D12CommandQueue, ID3D12Device, ID3D12Fence,
    ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_FORMAT_P016, DXGI_SAMPLE_DESC,
};
use windows::core::Interface;

use super::{Dx12SharedEncodeSurface, ImportedYuvFrame, InteropSubmitGuard, SharedDeviceDesc};
use crate::device::{AdapterSummary, GpuDevice};
use crate::error::GpuError;
use crate::memory::{MemPool, texture_desc_bytes};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SlotKey {
    width: u32,
    height: u32,
    dxgi_format: u32,
}

struct PooledDx12Target {
    key: SlotKey,
    resource: ID3D12Resource,
    busy_fence: u64,
}

struct CommandPair {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    busy_fence: u64,
}

struct Dx12CopyInner {
    device: ID3D12Device,
    copy_queue: ID3D12CommandQueue,
    copy_fence: ID3D12Fence,
    next_fence: u64,
    slots: Vec<PooledDx12Target>,
    cmds: Vec<CommandPair>,
}

// SAFETY: COM pointers inside Dx12CopyInner (ID3D12Device, ID3D12CommandQueue, ID3D12Fence,
// ID3D12Resource, ID3D12CommandAllocator, ID3D12GraphicsCommandList) are free-threaded per D3D12
// specification and synchronized via Mutex<Dx12CopyInner>.
unsafe impl Send for Dx12CopyInner {}
// SAFETY: Shared access is guarded strictly by Mutex.
unsafe impl Sync for Dx12CopyInner {}

/// Per-device D3D12 GPU-DMA staging pool (used when `d3d12va` outputs a Texture2DArray or
/// `DENY_SHADER_RESOURCE` surface so `frames_copied_cpu` stays 0).
pub struct Dx12CopyState {
    inner: Mutex<Dx12CopyInner>,
}

impl std::fmt::Debug for Dx12CopyState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dx12CopyState").finish_non_exhaustive()
    }
}

struct Dx12SliceCopyReq<'a> {
    src_resource: &'a ID3D12Resource,
    src_subresource_array_slice: u32,
    src_array_size: u32,
    wait_fence: Option<(&'a ID3D12Fence, u64)>,
    dxgi_format: u32,
    width: u32,
    height: u32,
}

impl Dx12CopyState {
    pub(crate) fn new(gpu: &GpuDevice) -> Result<Self, String> {
        let raw_dev = {
            // SAFETY: Borrowing HAL DX12 device from live `wgpu::Device` and cloning COM ref.
            let guard = unsafe { gpu.device().as_hal::<wgpu_hal::api::Dx12>() }
                .ok_or_else(|| "active device is not DX12".to_owned())?;
            guard.raw_device().clone()
        };

        let q_desc = D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
            Priority: 0,
            Flags: Default::default(),
            NodeMask: 0,
        };
        // SAFETY: Valid COM device creating a free-threaded DIRECT command queue for GPU copies.
        let copy_queue: ID3D12CommandQueue = unsafe { raw_dev.CreateCommandQueue(&q_desc) }
            .map_err(|e| format!("CreateCommandQueue failed: {e}"))?;
        // SAFETY: Valid COM device creating synchronization fence starting at 0.
        let copy_fence: ID3D12Fence = unsafe { raw_dev.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
            .map_err(|e| format!("CreateFence failed: {e}"))?;

        Ok(Self {
            inner: Mutex::new(Dx12CopyInner {
                device: raw_dev,
                copy_queue,
                copy_fence,
                next_fence: 1,
                slots: Vec::new(),
                cmds: Vec::new(),
            }),
        })
    }

    fn copy_array_slice_gpu(
        &self,
        req: &Dx12SliceCopyReq<'_>,
    ) -> Result<(ID3D12Resource, ID3D12Fence, u64, u64), GpuError> {
        let mut guard = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let even_w = req.width.max(2).next_multiple_of(2);
        let even_h = req.height.max(2).next_multiple_of(2);

        // SAFETY: Polling completed fence counter on owned ID3D12Fence.
        let completed = unsafe { guard.copy_fence.GetCompletedValue() };

        // Acquire or create a shader-readable single-layer GPU target in COMMON state.
        let slot_key = SlotKey { width: even_w, height: even_h, dxgi_format: req.dxgi_format };
        let slot_idx =
            guard.slots.iter().position(|s| s.key == slot_key && s.busy_fence <= completed);
        let target_res = if let Some(idx) = slot_idx {
            let slot = guard.slots.swap_remove(idx);
            slot.resource
        } else {
            if guard.slots.len() >= 16 {
                guard.slots.retain(|s| s.busy_fence > completed);
                if guard.slots.len() >= 16 {
                    guard.slots.remove(0);
                }
            }
            let heap =
                D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
            let res_desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Alignment: 0,
                Width: u64::from(even_w),
                Height: even_h,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT(req.dxgi_format as i32),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
                Flags: D3D12_RESOURCE_FLAG_NONE,
            };
            let mut created: Option<ID3D12Resource> = None;
            // SAFETY: Standard DEFAULT heap Texture2D NV12/P010 allocation in COMMON state.
            unsafe {
                guard.device.CreateCommittedResource(
                    &heap,
                    D3D12_HEAP_FLAG_NONE,
                    &res_desc,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut created,
                )
            }
            .map_err(|e| {
                GpuError::Interop(format!("CreateCommittedResource(staging) failed: {e}"))
            })?;
            created.ok_or_else(|| {
                GpuError::Interop("CreateCommittedResource returned null".to_owned())
            })?
        };

        // Wait on FFmpeg's decoder fence on the GPU copy queue before touching src_resource.
        if let Some((wf, wv)) = req.wait_fence
            && wv > 0
        {
            // SAFETY: Same-device ID3D12CommandQueue::Wait on decoder's ID3D12Fence.
            unsafe { guard.copy_queue.Wait(wf, wv) }
                .map_err(|e| GpuError::Interop(format!("ID3D12CommandQueue::Wait failed: {e}")))?;
        }

        // Acquire a reusable allocator + command list whose prior copy has already finished.
        let cmd_idx = guard.cmds.iter().position(|c| c.busy_fence <= completed);
        let (allocator, list) = if let Some(idx) = cmd_idx {
            let pair = guard.cmds.swap_remove(idx);
            // SAFETY: Allocator is no longer in flight (`busy_fence <= completed`).
            unsafe {
                pair.allocator.Reset().map_err(|e| {
                    GpuError::Interop(format!("CommandAllocator::Reset failed: {e}"))
                })?;
                pair.list
                    .Reset(&pair.allocator, None)
                    .map_err(|e| GpuError::Interop(format!("CommandList::Reset failed: {e}")))?;
            }
            (pair.allocator, pair.list)
        } else {
            // SAFETY: Creating command allocator + list on owned ID3D12Device.
            let allocator: ID3D12CommandAllocator =
                unsafe { guard.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }
                    .map_err(|e| {
                        GpuError::Interop(format!("CreateCommandAllocator failed: {e}"))
                    })?;
            // SAFETY: Creating initial closed-after-record graphics command list.
            let list: ID3D12GraphicsCommandList = unsafe {
                guard.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)
            }
            .map_err(|e| GpuError::Interop(format!("CreateCommandList failed: {e}")))?;
            (allocator, list)
        };

        let copy_ready_val = guard.next_fence;
        let wgpu_done_val = copy_ready_val + 1;
        guard.next_fence += 2;

        // D3D12 planar subresource layout: `mip + (array_slice + plane * array_size) * mip_levels`.
        let src_plane0 = req.src_subresource_array_slice;
        let src_plane1 = req.src_subresource_array_slice + req.src_array_size;
        let luma_box =
            D3D12_BOX { left: 0, top: 0, front: 0, right: even_w, bottom: even_h, back: 1 };
        let chroma_box =
            D3D12_BOX { left: 0, top: 0, front: 0, right: even_w / 2, bottom: even_h / 2, back: 1 };

        // SAFETY: Both resources are on the same ID3D12Device in COMMON state; subresource bounds
        // are clamped to even_w x even_h, which fits inside both decoder output and target.
        unsafe {
            let dst_y = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::ManuallyDrop::new(Some(target_res.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            let src_y = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::ManuallyDrop::new(Some(req.src_resource.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: src_plane0 },
            };
            list.CopyTextureRegion(&dst_y, 0, 0, 0, &src_y, Some(&luma_box));
            std::mem::ManuallyDrop::into_inner(dst_y.pResource);
            std::mem::ManuallyDrop::into_inner(src_y.pResource);

            let dst_uv = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::ManuallyDrop::new(Some(target_res.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 1 },
            };
            let src_uv = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::ManuallyDrop::new(Some(req.src_resource.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: src_plane1 },
            };
            list.CopyTextureRegion(&dst_uv, 0, 0, 0, &src_uv, Some(&chroma_box));
            std::mem::ManuallyDrop::into_inner(dst_uv.pResource);
            std::mem::ManuallyDrop::into_inner(src_uv.pResource);

            list.Close()
                .map_err(|e| GpuError::Interop(format!("CommandList::Close failed: {e}")))?;
            let raw_cmd: Option<ID3D12CommandList> = list.cast().ok();
            guard.copy_queue.ExecuteCommandLists(&[raw_cmd]);
            guard
                .copy_queue
                .Signal(&guard.copy_fence, copy_ready_val)
                .map_err(|e| GpuError::Interop(format!("CommandQueue::Signal failed: {e}")))?;
        }

        guard.cmds.push(CommandPair { allocator, list, busy_fence: wgpu_done_val });
        guard.slots.push(PooledDx12Target {
            key: slot_key,
            resource: target_res.clone(),
            busy_fence: wgpu_done_val,
        });

        Ok((target_res, guard.copy_fence.clone(), copy_ready_val, wgpu_done_val))
    }
}

/// Inspect active DX12 `wgpu::Device` and `wgpu::Queue` for `SharedDeviceDesc`.
pub(crate) fn extract_dx12_shared_desc(
    info: &AdapterSummary,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> Option<SharedDeviceDesc> {
    // SAFETY: Reading live HAL DX12 COM pointers without transferring ownership.
    let dev_ptr = unsafe {
        let dev_guard = device.as_hal::<wgpu_hal::api::Dx12>()?;
        dev_guard.raw_device().as_raw() as usize as u64
    };
    // SAFETY: Reading live HAL DX12 queue COM pointer without transferring ownership.
    let queue_ptr = unsafe {
        let q_guard = queue.as_hal::<wgpu_hal::api::Dx12>()?;
        q_guard.as_raw().as_raw() as usize as u64
    };
    // SAFETY: Querying adapter LUID on live `ID3D12Device`.
    let luid_i64 = unsafe {
        let dev_guard = device.as_hal::<wgpu_hal::api::Dx12>()?;
        let luid = dev_guard.raw_device().GetAdapterLuid();
        (i64::from(luid.HighPart) << 32) | i64::from(luid.LowPart)
    };

    Some(SharedDeviceDesc {
        backend_kind: 1,
        adapter_vendor_id: info.vendor,
        adapter_device_id: info.device,
        adapter_luid: luid_i64,
        d3d12_device: dev_ptr,
        d3d12_queue: queue_ptr,
        ..SharedDeviceDesc::default()
    })
}

struct Dx12SubmitSync {
    wait_fence: Option<(ID3D12Fence, u64)>,
    signal_fence: Option<(ID3D12Fence, u64)>,
    _keep_alive: Vec<Arc<dyn Any + Send + Sync>>,
}

// SAFETY: ID3D12Fence COM interface is thread-safe (`Send + Sync`) in Direct3D 12.
unsafe impl Send for Dx12SubmitSync {}
// SAFETY: ID3D12Fence COM interface is thread-safe (`Send + Sync`) in Direct3D 12.
unsafe impl Sync for Dx12SubmitSync {}

impl std::fmt::Debug for Dx12SubmitSync {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dx12SubmitSync")
            .field("has_wait", &self.wait_fence.is_some())
            .field("has_signal", &self.signal_fence.is_some())
            .finish_non_exhaustive()
    }
}

impl InteropSubmitGuard for Dx12SubmitSync {
    fn prepare_submit(&self, gpu: &GpuDevice) -> Result<(), GpuError> {
        // SAFETY: Staging wait/signal fences on the renderer's active DX12 queue.
        let q_guard = unsafe { gpu.queue().as_hal::<wgpu_hal::api::Dx12>() }
            .ok_or_else(|| GpuError::Interop("expected DX12 queue for fence sync".to_owned()))?;
        if let Some((fence, value)) = &self.wait_fence
            && *value > 0
        {
            q_guard.add_wait_fence(fence.clone(), *value);
        }
        if let Some((fence, value)) = &self.signal_fence
            && *value > 0
        {
            q_guard.add_signal_fence(fence.clone(), *value);
        }
        Ok(())
    }
}

pub(crate) struct Dx12DecodedImport<'a> {
    pub(crate) resource_ptr: u64,
    pub(crate) subresource_index: u32,
    pub(crate) fence_ptr: u64,
    pub(crate) fence_value: u64,
    pub(crate) dxgi_format: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) sw_pix_fmt: &'a str,
    pub(crate) owner: Arc<dyn Any + Send + Sync>,
}

pub(crate) fn import_dx12_yuv_frame(
    gpu: &GpuDevice,
    frame: Dx12DecodedImport<'_>,
) -> Result<ImportedYuvFrame, GpuError> {
    let Dx12DecodedImport {
        resource_ptr,
        subresource_index,
        fence_ptr,
        fence_value,
        dxgi_format,
        width,
        height,
        sw_pix_fmt,
        owner,
    } = frame;
    if resource_ptr == 0 || width < 2 || height < 2 {
        return Err(GpuError::Interop("invalid DX12 frame pointer or dimensions".to_owned()));
    }

    let raw_res_void = resource_ptr as usize as *mut c_void;
    // SAFETY: Caller guarantees `resource_ptr` is a live `ID3D12Resource*` pinned by `owner`.
    let src_res = unsafe { ID3D12Resource::from_raw_borrowed(&raw_res_void) }
        .ok_or_else(|| GpuError::Interop("null ID3D12Resource pointer".to_owned()))?
        .clone();

    let wait_fence = if fence_ptr != 0 && fence_value > 0 {
        let raw_fence_void = fence_ptr as usize as *mut c_void;
        // SAFETY: Caller guarantees `fence_ptr` is a live `ID3D12Fence*` pinned by `owner`.
        let borrowed = unsafe { ID3D12Fence::from_raw_borrowed(&raw_fence_void) }
            .ok_or_else(|| GpuError::Interop("null ID3D12Fence pointer".to_owned()))?;
        Some((borrowed.clone(), fence_value))
    } else {
        None
    };

    // SAFETY: Valid COM call on borrowed ID3D12Resource.
    let res_desc = unsafe { src_res.GetDesc() };
    let effective_fmt = if dxgi_format != 0 { dxgi_format } else { res_desc.Format.0 as u32 };
    let (wgpu_fmt, luma_fmt, chroma_fmt) = if effective_fmt == DXGI_FORMAT_P010.0 as u32
        || effective_fmt == DXGI_FORMAT_P016.0 as u32
        || sw_pix_fmt.contains("p010")
        || sw_pix_fmt.contains("p016")
    {
        (wgpu::TextureFormat::P010, wgpu::TextureFormat::R16Unorm, wgpu::TextureFormat::Rg16Unorm)
    } else {
        (wgpu::TextureFormat::NV12, wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rg8Unorm)
    };

    let needs_slice_copy = res_desc.DepthOrArraySize > 1
        || subresource_index != 0
        || res_desc.Flags.contains(D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)
        || !res_desc.Flags.contains(D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS);
    let supports_multiplanar = gpu.enabled_features().contains(wgpu_fmt.required_features());

    let (sample_res, tex_w, tex_h, submit_wait, submit_signal) = if needs_slice_copy {
        let copy_state = gpu.interop_cache().dx12_state(gpu)?;
        let wait_pair = wait_fence.as_ref().map(|(f, v)| (f, *v));
        let (target_res, copy_fence, ready_val, done_val) =
            copy_state.copy_array_slice_gpu(&Dx12SliceCopyReq {
                src_resource: &src_res,
                src_subresource_array_slice: subresource_index,
                src_array_size: u32::from(res_desc.DepthOrArraySize.max(1)),
                wait_fence: wait_pair,
                dxgi_format: effective_fmt,
                width,
                height,
            })?;
        let ew = width.max(2).next_multiple_of(2);
        let eh = height.max(2).next_multiple_of(2);
        (target_res, ew, eh, Some((copy_fence.clone(), ready_val)), Some((copy_fence, done_val)))
    } else {
        (src_res, (res_desc.Width as u32).max(width), res_desc.Height.max(height), wait_fence, None)
    };

    // Prefer native multi-planar NV12/P010 wrapping when the adapter enabled it so `wgpu`
    // tracks a single texture object; otherwise wrap Plane 0 and Plane 1 explicitly with `with_plane_slice`.
    if supports_multiplanar {
        let size = wgpu::Extent3d { width: tex_w, height: tex_h, depth_or_array_layers: 1 };
        // SAFETY: `sample_res` lives on `gpu.device()`, in D3D12_RESOURCE_STATE_COMMON (`PRESENT`).
        let hal_tex = unsafe {
            wgpu_hal::dx12::Device::texture_from_raw(
                sample_res,
                wgpu_fmt,
                wgpu::TextureDimension::D2,
                size,
                1,
                1,
            )
        };
        let desc = wgpu::TextureDescriptor {
            label: Some("umbra-dx12-decoded-yuv"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu_fmt,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        };
        // SAFETY: `sample_res` is in D3D12_RESOURCE_STATE_COMMON (`PRESENT` in wgpu DX12 HAL).
        let tex = Arc::new(unsafe {
            gpu.device().create_texture_from_hal::<wgpu_hal::api::Dx12>(
                hal_tex,
                &desc,
                wgpu::TextureUses::PRESENT,
            )
        });
        let view0 = Arc::new(tex.create_view(&wgpu::TextureViewDescriptor {
            label: Some("umbra-dx12-yuv-plane0"),
            format: Some(luma_fmt),
            dimension: Some(wgpu::TextureViewDimension::D2),
            aspect: wgpu::TextureAspect::Plane0,
            ..Default::default()
        }));
        let view1 = Arc::new(tex.create_view(&wgpu::TextureViewDescriptor {
            label: Some("umbra-dx12-yuv-plane1"),
            format: Some(chroma_fmt),
            dimension: Some(wgpu::TextureViewDimension::D2),
            aspect: wgpu::TextureAspect::Plane1,
            ..Default::default()
        }));
        let guard: Arc<dyn InteropSubmitGuard> = Arc::new(Dx12SubmitSync {
            wait_fence: submit_wait,
            signal_fence: submit_signal,
            _keep_alive: vec![owner],
        });
        return Ok(ImportedYuvFrame {
            plane0: view0,
            plane1: view1,
            plane2: None,
            submit_guard: guard,
            _keep_alive_textures: vec![tex],
            _ledger: vec![Arc::new(gpu.ledger().register(
                MemPool::VideoSurfaces,
                "umbra-dx12-decoded-yuv",
                texture_desc_bytes(&desc),
            ))],
        });
    }

    // Fallback when TEXTURE_FORMAT_NV12 / P010 wasn't enabled: wrap Y and UV slices cleanly.
    let size0 = wgpu::Extent3d { width: tex_w, height: tex_h, depth_or_array_layers: 1 };
    let size1 = wgpu::Extent3d {
        width: (tex_w / 2).max(1),
        height: (tex_h / 2).max(1),
        depth_or_array_layers: 1,
    };
    // SAFETY: `sample_res` owns separate Plane 0 / Plane 1 subresources on `gpu.device()`.
    let hal_y = unsafe {
        wgpu_hal::dx12::Device::texture_from_raw(
            sample_res.clone(),
            luma_fmt,
            wgpu::TextureDimension::D2,
            size0,
            1,
            1,
        )
        .with_plane_slice(0)
    };
    // SAFETY: Plane 1 subresource of the same `ID3D12Resource`.
    let hal_uv = unsafe {
        wgpu_hal::dx12::Device::texture_from_raw(
            sample_res,
            chroma_fmt,
            wgpu::TextureDimension::D2,
            size1,
            1,
            1,
        )
        .with_plane_slice(1)
    };
    let desc0 = wgpu::TextureDescriptor {
        label: Some("umbra-dx12-plane0"),
        size: size0,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: luma_fmt,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    };
    let desc1 = wgpu::TextureDescriptor {
        label: Some("umbra-dx12-plane1"),
        size: size1,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: chroma_fmt,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    };
    // SAFETY: Initial state is D3D12_RESOURCE_STATE_COMMON (`PRESENT`).
    let tex0 = Arc::new(unsafe {
        gpu.device().create_texture_from_hal::<wgpu_hal::api::Dx12>(
            hal_y,
            &desc0,
            wgpu::TextureUses::PRESENT,
        )
    });
    // SAFETY: Initial state is D3D12_RESOURCE_STATE_COMMON (`PRESENT`).
    let tex1 = Arc::new(unsafe {
        gpu.device().create_texture_from_hal::<wgpu_hal::api::Dx12>(
            hal_uv,
            &desc1,
            wgpu::TextureUses::PRESENT,
        )
    });
    let view0 = Arc::new(tex0.create_view(&wgpu::TextureViewDescriptor::default()));
    let view1 = Arc::new(tex1.create_view(&wgpu::TextureViewDescriptor::default()));
    let guard: Arc<dyn InteropSubmitGuard> = Arc::new(Dx12SubmitSync {
        wait_fence: submit_wait,
        signal_fence: submit_signal,
        _keep_alive: vec![owner],
    });
    Ok(ImportedYuvFrame {
        plane0: view0,
        plane1: view1,
        plane2: None,
        submit_guard: guard,
        _keep_alive_textures: vec![tex0, tex1],
        _ledger: vec![
            Arc::new(gpu.ledger().register(
                MemPool::VideoSurfaces,
                "umbra-dx12-plane0",
                texture_desc_bytes(&desc0),
            )),
            Arc::new(gpu.ledger().register(
                MemPool::VideoSurfaces,
                "umbra-dx12-plane1",
                texture_desc_bytes(&desc1),
            )),
        ],
    })
}

struct OwnedEncodeCom {
    _fence: ID3D12Fence,
    _resource: ID3D12Resource,
}

// SAFETY: D3D12 COM pointers have thread-safe release semantics.
unsafe impl Send for OwnedEncodeCom {}
// SAFETY: OwnedEncodeCom is immutable once constructed and dropped once.
unsafe impl Sync for OwnedEncodeCom {}

/// NT handles created on D3D11 companion device for D3D12 -> D3D11 zero-copy encode (`ARCH §9.2`).
#[derive(Debug, Clone, Copy)]
pub struct Dx12SharedEncodeHandles {
    pub res_nt_handle: u64,
    pub fence_nt_handle: u64,
    pub width: u32,
    pub height: u32,
    pub bit_depth: u8,
}

/// Open a shared `ID3D12Resource` + `ID3D12Fence` from D3D11 NT handles (`D3D11 -> D3D12 OpenSharedHandle`)
/// wrapped as Plane 0 and Plane 1 `COPY_DST` textures on the renderer's `wgpu::Device` (`ARCH §9.2`).
pub fn open_shared_encode_surface(
    gpu: &GpuDevice,
    handles: Dx12SharedEncodeHandles,
) -> Result<Dx12SharedEncodeSurface, GpuError> {
    let raw_dev = {
        // SAFETY: Borrowing active DX12 device from live `wgpu::Device`.
        let guard = unsafe { gpu.device().as_hal::<wgpu_hal::api::Dx12>() }
            .ok_or_else(|| GpuError::Interop("active device is not DX12".to_owned()))?;
        guard.raw_device().clone()
    };

    let even_w = handles.width.max(2).next_multiple_of(2);
    let even_h = handles.height.max(2).next_multiple_of(2);
    let (dxgi_fmt, luma_fmt, chroma_fmt) = if handles.bit_depth > 8 {
        (DXGI_FORMAT_P010, wgpu::TextureFormat::R16Unorm, wgpu::TextureFormat::Rg16Unorm)
    } else {
        (DXGI_FORMAT_NV12, wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rg8Unorm)
    };

    let mut opened_res: Option<ID3D12Resource> = None;
    // SAFETY: Opening valid NT handle created by D3D11 IDXGIResource1::CreateSharedHandle.
    unsafe {
        raw_dev.OpenSharedHandle(
            HANDLE(handles.res_nt_handle as usize as *mut c_void),
            &mut opened_res,
        )
    }
    .map_err(|e| GpuError::Interop(format!("ID3D12Device::OpenSharedHandle(res) failed: {e}")))?;
    let resource = opened_res
        .ok_or_else(|| GpuError::Interop("OpenSharedHandle(res) returned null".to_owned()))?;

    let mut opened_fence: Option<ID3D12Fence> = None;
    // SAFETY: Opening valid NT fence handle created by ID3D11Fence::CreateSharedHandle.
    unsafe {
        raw_dev.OpenSharedHandle(
            HANDLE(handles.fence_nt_handle as usize as *mut c_void),
            &mut opened_fence,
        )
    }
    .map_err(|e| GpuError::Interop(format!("ID3D12Device::OpenSharedHandle(fence) failed: {e}")))?;
    let fence = opened_fence
        .ok_or_else(|| GpuError::Interop("OpenSharedHandle(fence) returned null".to_owned()))?;

    let raw_fence_ptr = fence.as_raw() as usize as u64;
    let size0 = wgpu::Extent3d { width: even_w, height: even_h, depth_or_array_layers: 1 };
    let size1 = wgpu::Extent3d { width: even_w / 2, height: even_h / 2, depth_or_array_layers: 1 };
    // SAFETY: Wrapping separate Plane 0 / Plane 1 subresources for `COPY_DST` (`dx12/mod.rs:1105`).
    let hal_y = unsafe {
        wgpu_hal::dx12::Device::texture_from_raw(
            resource.clone(),
            luma_fmt,
            wgpu::TextureDimension::D2,
            size0,
            1,
            1,
        )
        .with_plane_slice(0)
    };
    // SAFETY: Wrapping Plane 1 subresource for `COPY_DST`.
    let hal_uv = unsafe {
        wgpu_hal::dx12::Device::texture_from_raw(
            resource.clone(),
            chroma_fmt,
            wgpu::TextureDimension::D2,
            size1,
            1,
            1,
        )
        .with_plane_slice(1)
    };
    let y_desc = wgpu::TextureDescriptor {
        label: Some("umbra-dx12-enc-y"),
        size: size0,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: luma_fmt,
        usage: wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    };
    let uv_desc = wgpu::TextureDescriptor {
        label: Some("umbra-dx12-enc-uv"),
        size: size1,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: chroma_fmt,
        usage: wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    };
    // SAFETY: Shared resource starts in D3D12_RESOURCE_STATE_COMMON (`PRESENT`).
    let y_texture = unsafe {
        gpu.device().create_texture_from_hal::<wgpu_hal::api::Dx12>(
            hal_y,
            &y_desc,
            wgpu::TextureUses::PRESENT,
        )
    };
    // SAFETY: Shared resource starts in D3D12_RESOURCE_STATE_COMMON (`PRESENT`).
    let uv_texture = unsafe {
        gpu.device().create_texture_from_hal::<wgpu_hal::api::Dx12>(
            hal_uv,
            &uv_desc,
            wgpu::TextureUses::PRESENT,
        )
    };

    let com_keep_alive = Arc::new(OwnedEncodeCom { _fence: fence, _resource: resource });

    Ok(Dx12SharedEncodeSurface {
        dxgi_format: dxgi_fmt.0 as u32,
        width: even_w,
        height: even_h,
        resource_nt_handle: handles.res_nt_handle,
        fence_nt_handle: handles.fence_nt_handle,
        y_texture,
        uv_texture,
        signal_fence_value: 0,
        raw_fence_ptr,
        _keep_alive_com: com_keep_alive,
        _ledger: vec![
            gpu.ledger().register(
                MemPool::VideoSurfaces,
                "umbra-dx12-enc-y",
                texture_desc_bytes(&y_desc),
            ),
            gpu.ledger().register(
                MemPool::VideoSurfaces,
                "umbra-dx12-enc-uv",
                texture_desc_bytes(&uv_desc),
            ),
        ],
    })
}

/// Stage `ID3D12CommandQueue::Signal(fence, value)` on the renderer's DX12 queue for the next submit.
pub fn stage_signal_shared_fence(
    gpu: &GpuDevice,
    raw_fence_ptr: u64,
    value: u64,
) -> Result<(), GpuError> {
    if raw_fence_ptr == 0 || value == 0 {
        return Ok(());
    }
    let raw_void = raw_fence_ptr as usize as *mut c_void;
    // SAFETY: Caller guarantees `raw_fence_ptr` is alive until after queue completion.
    let fence = unsafe { ID3D12Fence::from_raw_borrowed(&raw_void) }
        .ok_or_else(|| GpuError::Interop("null encode fence".to_owned()))?
        .clone();
    // SAFETY: Staging signal fence onto active DX12 `wgpu::Queue`.
    let q_guard = unsafe { gpu.queue().as_hal::<wgpu_hal::api::Dx12>() }
        .ok_or_else(|| GpuError::Interop("active queue is not DX12".to_owned()))?;
    q_guard.add_signal_fence(fence, value);
    Ok(())
}
