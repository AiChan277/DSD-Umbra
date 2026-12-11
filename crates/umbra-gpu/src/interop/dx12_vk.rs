//! D3D12VA decode into a Vulkan renderer without a CPU copy (`PAR-MED-HW-VK10`, ARCH 9.1).
//!
//! When the Vulkan driver has no Vulkan Video profile for a stream, FFmpeg decodes on D3D12VA with
//! its own `ID3D12Device` on the renderer's adapter. Each decoded frame is copied GPU to GPU into a
//! shared D3D12 buffer (placed footprints of the two planes), the buffer is imported into the
//! renderer's `VkDevice` (`VK_KHR_external_memory_win32`, `D3D12_RESOURCE` handle), and the copy is
//! ordered by a shared `ID3D12Fence` imported as a Vulkan timeline semaphore
//! (`VK_KHR_external_semaphore_win32`). The renderer then copies the planes into sampled textures,
//! as the Vulkan Video path does. `frames_copied_cpu` stays 0.

use std::ffi::c_void;
use std::sync::{Arc, Mutex};

use ash::vk;
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, D3D12_FENCE_FLAG_SHARED,
    D3D12_HEAP_FLAG_SHARED, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT,
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER,
    D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COMMON, D3D12_TEXTURE_COPY_LOCATION,
    D3D12_TEXTURE_COPY_LOCATION_0, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
    D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
    ID3D12CommandAllocator, ID3D12CommandList, ID3D12CommandQueue, ID3D12Device, ID3D12Fence,
    ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_P010, DXGI_FORMAT_P016, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
};
use windows::core::{Interface, PCWSTR};

use super::{ImportedYuvFrame, InteropSubmitGuard};
use crate::device::GpuDevice;
use crate::error::GpuError;
use crate::memory::{GpuAllocation, MemPool};

/// Shared buffers kept per state; a frame waits for a free one beyond this (frames in flight are
/// bounded by the playback loop, ARCH 9.5).
const MAX_SLOTS: usize = 8;

fn interop_err(what: &str, e: impl std::fmt::Display) -> GpuError {
    GpuError::Interop(format!("{what} failed: {e}"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SlotKey {
    width: u64,
    height: u32,
    dxgi_format: i32,
}

/// One shared D3D12 buffer and its Vulkan import, sized for one frame layout.
struct CrossSlot {
    key: SlotKey,
    d3d_buffer: ID3D12Resource,
    buffer: Arc<wgpu::Buffer>,
    footprints: [D3D12_PLACED_SUBRESOURCE_FOOTPRINT; 2],
    _ledger: Arc<GpuAllocation>,
    /// Declared last: a slot can be released from a queue callback after the state itself.
    _pin: Arc<D3d12ModulePin>,
}

// SAFETY: `ID3D12Resource` is free-threaded (D3D12 COM objects may be used from any thread); the
// slot is only moved between the state's free list and one import at a time.
unsafe impl Send for CrossSlot {}

struct CommandPair {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    busy_value: u64,
}

struct CrossInner {
    d3d_device: ID3D12Device,
    queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    next_value: u64,
    cmds: Vec<CommandPair>,
    vk_device: ash::Device,
    vk_semaphore: vk::Semaphore,
    slots_created: usize,
    /// Keeps the renderer's `VkDevice` alive until `Drop` has destroyed `vk_semaphore` (the
    /// interop cache outlives the `GpuDevice` fields that own the device).
    _device_keepalive: wgpu::Device,
}

// SAFETY: D3D12 COM objects are free-threaded and the Vulkan handles are only used under the Mutex.
unsafe impl Send for CrossInner {}

impl Drop for CrossInner {
    fn drop(&mut self) {
        // SAFETY: The semaphore was created on `vk_device`; waiting idle first guarantees no pending
        // submission still references it.
        unsafe {
            let _ = self.vk_device.device_wait_idle();
            self.vk_device.destroy_semaphore(self.vk_semaphore, None);
        }
    }
}

/// Own reference to `d3d12.dll`. FFmpeg loads the library itself and unloads it when its D3D12VA
/// device is freed; the D3D12 objects this module keeps (queue, fence, allocators, shared buffers)
/// outlive that device context, so their `Release` must still find the library mapped.
struct D3d12ModulePin(windows::Win32::Foundation::HMODULE);

// SAFETY: An HMODULE is a process-wide value; LoadLibrary/FreeLibrary are thread-safe.
unsafe impl Send for D3d12ModulePin {}
// SAFETY: As above; the handle is never mutated.
unsafe impl Sync for D3d12ModulePin {}

impl D3d12ModulePin {
    fn new() -> Result<Self, GpuError> {
        // SAFETY: Loading a system library by name adds one reference to an already-mapped module.
        let module = unsafe {
            windows::Win32::System::LibraryLoader::LoadLibraryW(windows::core::w!("d3d12.dll"))
        }
        .map_err(|e| interop_err("LoadLibraryW(d3d12.dll)", e))?;
        Ok(Self(module))
    }
}

impl Drop for D3d12ModulePin {
    fn drop(&mut self) {
        // SAFETY: Releases the reference taken in `new`, after every D3D12 object of this module.
        unsafe {
            let _ = windows::Win32::Foundation::FreeLibrary(self.0);
        }
    }
}

/// Per (renderer, FFmpeg D3D12 device) state of the cross-API copy.
pub struct Dx12VkState {
    inner: Mutex<CrossInner>,
    free: Arc<Mutex<Vec<CrossSlot>>>,
    /// Declared last: dropped after every D3D12 object above.
    pin: Arc<D3d12ModulePin>,
}

impl std::fmt::Debug for Dx12VkState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dx12VkState").finish_non_exhaustive()
    }
}

impl Dx12VkState {
    /// Raw pointer of the FFmpeg D3D12 device this state copies from.
    pub(crate) fn d3d_device_ptr(&self) -> usize {
        let inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.d3d_device.as_raw() as usize
    }

    pub(crate) fn new(gpu: &GpuDevice, d3d_device: &ID3D12Device) -> Result<Self, GpuError> {
        let pin = Arc::new(D3d12ModulePin::new()?);
        let queue_desc =
            D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() };
        // SAFETY: Valid `ID3D12Device` (FFmpeg's decoder device, kept alive by this state).
        let queue: ID3D12CommandQueue = unsafe { d3d_device.CreateCommandQueue(&queue_desc) }
            .map_err(|e| interop_err("CreateCommandQueue(dx12->vk)", e))?;
        // SAFETY: Shared fence on the same device, starting at 0.
        let fence: ID3D12Fence = unsafe { d3d_device.CreateFence(0, D3D12_FENCE_FLAG_SHARED) }
            .map_err(|e| interop_err("CreateFence(shared)", e))?;
        // SAFETY: Exporting an NT handle of a fence created with D3D12_FENCE_FLAG_SHARED.
        let fence_handle =
            unsafe { d3d_device.CreateSharedHandle(&fence, None, GENERIC_ALL.0, PCWSTR::null()) }
                .map_err(|e| interop_err("CreateSharedHandle(fence)", e))?;

        let (vk_device, vk_instance) = {
            // SAFETY: Cloning the renderer's `ash` device and instance tables; ownership stays with wgpu.
            let hal = unsafe { gpu.device().as_hal::<wgpu_hal::api::Vulkan>() }
                .ok_or_else(|| GpuError::Interop("active device is not Vulkan".to_owned()))?;
            (hal.raw_device().clone(), hal.shared_instance().raw_instance().clone())
        };
        let sem_win32 = ash::khr::external_semaphore_win32::Device::new(&vk_instance, &vk_device);
        let mut type_ci = vk::SemaphoreTypeCreateInfo::default()
            .semaphore_type(vk::SemaphoreType::TIMELINE)
            .initial_value(0);
        let sem_ci = vk::SemaphoreCreateInfo::default().push_next(&mut type_ci);
        // SAFETY: Valid `VkDevice` creating a timeline semaphore that receives the D3D12 fence payload.
        let vk_semaphore = unsafe { vk_device.create_semaphore(&sem_ci, None) }
            .map_err(|e| interop_err("vkCreateSemaphore(dx12 fence)", e));
        let vk_semaphore = match vk_semaphore {
            Ok(s) => s,
            Err(e) => {
                // SAFETY: Closing the NT handle created above.
                unsafe {
                    let _ = CloseHandle(fence_handle);
                }
                return Err(e);
            }
        };
        let import = vk::ImportSemaphoreWin32HandleInfoKHR::default()
            .semaphore(vk_semaphore)
            .handle_type(vk::ExternalSemaphoreHandleTypeFlags::D3D12_FENCE)
            .handle(fence_handle.0 as vk::HANDLE);
        // SAFETY: Importing a D3D12 fence NT handle into a timeline semaphore of the same adapter;
        // Vulkan does not take ownership of NT handles, so the handle is closed afterwards.
        let imported = unsafe { sem_win32.import_semaphore_win32_handle(&import) };
        // SAFETY: Closing our NT handle; the imported payload keeps its own reference.
        unsafe {
            let _ = CloseHandle(fence_handle);
        }
        if let Err(e) = imported {
            // SAFETY: Semaphore created above and never submitted.
            unsafe { vk_device.destroy_semaphore(vk_semaphore, None) };
            return Err(interop_err("vkImportSemaphoreWin32HandleKHR(D3D12_FENCE)", e));
        }

        Ok(Self {
            inner: Mutex::new(CrossInner {
                d3d_device: d3d_device.clone(),
                queue,
                fence,
                next_value: 1,
                cmds: Vec::new(),
                vk_device,
                vk_semaphore,
                slots_created: 0,
                _device_keepalive: gpu.device().clone(),
            }),
            free: Arc::new(Mutex::new(Vec::new())),
            pin,
        })
    }

    /// Shared D3D12 buffer of `total` bytes imported as a `wgpu::Buffer` (`COPY_SRC`).
    fn create_slot(
        gpu: &GpuDevice,
        inner: &CrossInner,
        pin: &Arc<D3d12ModulePin>,
        key: SlotKey,
        footprints: [D3D12_PLACED_SUBRESOURCE_FOOTPRINT; 2],
        total: u64,
    ) -> Result<CrossSlot, GpuError> {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Alignment: 0,
            Width: total,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_UNKNOWN,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_NONE,
        };
        let mut created: Option<ID3D12Resource> = None;
        // SAFETY: Shared committed buffer in COMMON state (buffers promote to COPY_DEST implicitly).
        unsafe {
            inner.d3d_device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_SHARED,
                &desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut created,
            )
        }
        .map_err(|e| interop_err("CreateCommittedResource(shared buffer)", e))?;
        let d3d_buffer =
            created.ok_or_else(|| GpuError::Interop("shared buffer is null".to_owned()))?;
        // SAFETY: Exporting an NT handle of a resource created with D3D12_HEAP_FLAG_SHARED.
        let handle: HANDLE = unsafe {
            inner.d3d_device.CreateSharedHandle(&d3d_buffer, None, GENERIC_ALL.0, PCWSTR::null())
        }
        .map_err(|e| interop_err("CreateSharedHandle(buffer)", e))?;
        let imported = import_buffer(gpu, &inner.vk_device, handle, total);
        // SAFETY: Closing our NT handle; the imported memory keeps its own reference.
        unsafe {
            let _ = CloseHandle(handle);
        }
        let (vk_buffer, memory, alloc_size) = imported?;

        // SAFETY: `vk_buffer` is bound to `memory` (dedicated import); wgpu destroys both when the
        // buffer is dropped, after its last submission.
        let hal =
            unsafe { wgpu_hal::vulkan::Buffer::from_raw_managed(vk_buffer, memory, 0, alloc_size) };
        let wgpu_desc = wgpu::BufferDescriptor {
            label: Some("umbra-dx12vk-shared"),
            size: total,
            usage: wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        };
        // SAFETY: `hal` was created on this device's `VkDevice` with TRANSFER_SRC usage and is fully
        // owned by the returned wgpu buffer.
        let buffer = Arc::new(unsafe {
            gpu.device().create_buffer_from_hal::<wgpu_hal::api::Vulkan>(hal, &wgpu_desc)
        });
        let ledger =
            Arc::new(gpu.ledger().register(MemPool::VideoSurfaces, "umbra-dx12vk-shared", total));
        Ok(CrossSlot {
            key,
            d3d_buffer,
            buffer,
            footprints,
            _ledger: ledger,
            _pin: Arc::clone(pin),
        })
    }
}

/// Import an NT handle of a shared D3D12 buffer as a `VkBuffer` with dedicated memory.
fn import_buffer(
    gpu: &GpuDevice,
    device: &ash::Device,
    handle: HANDLE,
    size: u64,
) -> Result<(vk::Buffer, vk::DeviceMemory, u64), GpuError> {
    let (instance, phys) = {
        // SAFETY: Cloning instance tables of the live renderer device; ownership stays with wgpu.
        let hal = unsafe { gpu.device().as_hal::<wgpu_hal::api::Vulkan>() }
            .ok_or_else(|| GpuError::Interop("active device is not Vulkan".to_owned()))?;
        (hal.shared_instance().raw_instance().clone(), hal.raw_physical_device())
    };
    let mem_win32 = ash::khr::external_memory_win32::Device::new(&instance, device);
    let handle_type = vk::ExternalMemoryHandleTypeFlags::D3D12_RESOURCE_KHR;
    let mut ext_ci = vk::ExternalMemoryBufferCreateInfo::default().handle_types(handle_type);
    let buf_ci = vk::BufferCreateInfo::default()
        .size(size)
        .usage(vk::BufferUsageFlags::TRANSFER_SRC)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .push_next(&mut ext_ci);
    // SAFETY: Valid device creating an external-memory buffer.
    let buffer = unsafe { device.create_buffer(&buf_ci, None) }
        .map_err(|e| interop_err("vkCreateBuffer(external)", e))?;
    let cleanup_buffer = |e: GpuError| {
        // SAFETY: Buffer created above, never bound or used.
        unsafe { device.destroy_buffer(buffer, None) };
        e
    };
    // SAFETY: Valid buffer of this device.
    let reqs = unsafe { device.get_buffer_memory_requirements(buffer) };
    let mut handle_props = vk::MemoryWin32HandlePropertiesKHR::default();
    // SAFETY: Valid NT handle of a D3D12 resource on the same adapter.
    unsafe {
        mem_win32.get_memory_win32_handle_properties(
            handle_type,
            handle.0 as vk::HANDLE,
            &mut handle_props,
        )
    }
    .map_err(|e| cleanup_buffer(interop_err("vkGetMemoryWin32HandlePropertiesKHR", e)))?;
    // SAFETY: Querying memory properties of the renderer's physical device.
    let mem_props = unsafe { instance.get_physical_device_memory_properties(phys) };
    let allowed = reqs.memory_type_bits & handle_props.memory_type_bits;
    let pick = |want: vk::MemoryPropertyFlags| {
        (0..mem_props.memory_type_count).find(|&i| {
            allowed & (1 << i) != 0
                && mem_props.memory_types[i as usize].property_flags.contains(want)
        })
    };
    let type_index = pick(vk::MemoryPropertyFlags::DEVICE_LOCAL)
        .or_else(|| pick(vk::MemoryPropertyFlags::empty()))
        .ok_or_else(|| {
            cleanup_buffer(GpuError::Interop(format!(
                "no memory type for D3D12 buffer import (buffer bits {:#x}, handle bits {:#x})",
                reqs.memory_type_bits, handle_props.memory_type_bits
            )))
        })?;
    let mut import_info = vk::ImportMemoryWin32HandleInfoKHR::default()
        .handle_type(handle_type)
        .handle(handle.0 as vk::HANDLE);
    let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().buffer(buffer);
    let alloc_info = vk::MemoryAllocateInfo::default()
        .allocation_size(reqs.size)
        .memory_type_index(type_index)
        .push_next(&mut import_info)
        .push_next(&mut dedicated);
    // SAFETY: Importing the D3D12 resource payload as dedicated memory of `buffer`.
    let memory = unsafe { device.allocate_memory(&alloc_info, None) }
        .map_err(|e| cleanup_buffer(interop_err("vkAllocateMemory(import D3D12_RESOURCE)", e)))?;
    // SAFETY: Binding freshly imported dedicated memory at offset 0.
    if let Err(e) = unsafe { device.bind_buffer_memory(buffer, memory, 0) } {
        // SAFETY: Releasing objects created above that were never used.
        unsafe { device.free_memory(memory, None) };
        return Err(cleanup_buffer(interop_err("vkBindBufferMemory(import)", e)));
    }
    Ok((buffer, memory, reqs.size))
}

/// A D3D12VA frame to bring into the Vulkan renderer.
pub(crate) struct Dx12ToVkFrame {
    pub(crate) resource: ID3D12Resource,
    pub(crate) subresource_index: u32,
    pub(crate) wait_fence: Option<(ID3D12Fence, u64)>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) owner: Arc<dyn std::any::Any + Send + Sync>,
}

#[derive(Debug)]
struct NoopSync;

impl InteropSubmitGuard for NoopSync {
    fn prepare_submit(&self, _gpu: &GpuDevice) -> Result<(), GpuError> {
        Ok(())
    }
}

struct SendOwner(Arc<dyn std::any::Any + Send + Sync>);

/// Copy a D3D12VA frame GPU to GPU into sampled plane textures of the Vulkan renderer.
pub(crate) fn import_dx12_frame_into_vulkan(
    gpu: &GpuDevice,
    state: &Arc<Dx12VkState>,
    frame: Dx12ToVkFrame,
) -> Result<ImportedYuvFrame, GpuError> {
    let Dx12ToVkFrame { resource, subresource_index, wait_fence, width, height, owner } = frame;
    // SAFETY: Valid COM call on a live decoder texture.
    let src_desc = unsafe { resource.GetDesc() };
    let array_size = u32::from(src_desc.DepthOrArraySize.max(1));
    let is_16 = src_desc.Format == DXGI_FORMAT_P010 || src_desc.Format == DXGI_FORMAT_P016;
    if is_16 && !gpu.enabled_features().contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM) {
        return Err(GpuError::Interop(
            "Vulkan adapter lacks TEXTURE_FORMAT_16BIT_NORM for 10-bit decode".to_owned(),
        ));
    }
    let (luma_fmt, chroma_fmt) = if is_16 {
        (wgpu::TextureFormat::R16Unorm, wgpu::TextureFormat::Rg16Unorm)
    } else {
        (wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rg8Unorm)
    };
    let even_w = width.max(2).next_multiple_of(2);
    let even_h = height.max(2).next_multiple_of(2);

    // Layout of one array slice: plane 0 and plane 1 footprints in one buffer.
    let mut slice_desc = src_desc;
    slice_desc.DepthOrArraySize = 1;
    let key = SlotKey {
        width: slice_desc.Width,
        height: slice_desc.Height,
        dxgi_format: slice_desc.Format.0,
    };

    let mut inner = state.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut footprints = [D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); 2];
    let mut total = 0u64;
    // SAFETY: Querying copyable footprints of a two-plane texture description; output arrays sized 2.
    unsafe {
        inner.d3d_device.GetCopyableFootprints(
            &slice_desc,
            0,
            2,
            0,
            Some(footprints.as_mut_ptr()),
            None,
            None,
            Some(&mut total),
        );
    }
    if total == 0 {
        return Err(GpuError::Interop("GetCopyableFootprints returned 0 bytes".to_owned()));
    }

    // Take a free slot of this layout, or create one, or wait for the renderer to return one.
    let slot = loop {
        let taken = {
            let mut free = state.free.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            free.iter().position(|s| s.key == key).map(|i| free.swap_remove(i))
        };
        if let Some(s) = taken {
            break s;
        }
        if inner.slots_created < MAX_SLOTS {
            let s = Dx12VkState::create_slot(gpu, &inner, &state.pin, key, footprints, total)?;
            inner.slots_created += 1;
            break s;
        }
        let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
    };

    // Record the D3D12 copy of both planes into the shared buffer.
    // SAFETY: Reading the completed value of our own fence.
    let completed = unsafe { inner.fence.GetCompletedValue() };
    let pair = match inner.cmds.iter().position(|c| c.busy_value <= completed) {
        Some(i) => {
            let pair = inner.cmds.swap_remove(i);
            // SAFETY: The allocator's last list finished (fence value reached).
            unsafe {
                pair.allocator.Reset().map_err(|e| interop_err("CommandAllocator::Reset", e))?;
                pair.list
                    .Reset(&pair.allocator, None)
                    .map_err(|e| interop_err("CommandList::Reset", e))?;
            }
            pair
        }
        None => {
            // SAFETY: Creating a direct allocator and list on FFmpeg's device.
            let allocator: ID3D12CommandAllocator =
                unsafe { inner.d3d_device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }
                    .map_err(|e| interop_err("CreateCommandAllocator(dx12->vk)", e))?;
            // SAFETY: New list recording on the allocator above.
            let list: ID3D12GraphicsCommandList = unsafe {
                inner.d3d_device.CreateCommandList(
                    0,
                    D3D12_COMMAND_LIST_TYPE_DIRECT,
                    &allocator,
                    None,
                )
            }
            .map_err(|e| interop_err("CreateCommandList(dx12->vk)", e))?;
            CommandPair { allocator, list, busy_value: 0 }
        }
    };

    let signal_value = inner.next_value;
    inner.next_value += 1;
    // SAFETY: Source texture and shared buffer live on FFmpeg's device; plane subresources follow the
    // D3D12 planar layout `slice + plane * array_size`; footprints come from GetCopyableFootprints.
    unsafe {
        for (plane, fp) in slot.footprints.iter().enumerate() {
            let dst = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::ManuallyDrop::new(Some(slot.d3d_buffer.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *fp },
            };
            let src = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::ManuallyDrop::new(Some(resource.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: subresource_index + plane as u32 * array_size,
                },
            };
            pair.list.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
            std::mem::ManuallyDrop::into_inner(dst.pResource);
            std::mem::ManuallyDrop::into_inner(src.pResource);
        }
        pair.list.Close().map_err(|e| interop_err("CommandList::Close", e))?;
        if let Some((f, v)) = &wait_fence
            && *v > 0
        {
            inner.queue.Wait(f, *v).map_err(|e| interop_err("CommandQueue::Wait(decoder)", e))?;
        }
        let raw: Option<ID3D12CommandList> = pair.list.cast().ok();
        inner.queue.ExecuteCommandLists(&[raw]);
        inner
            .queue
            .Signal(&inner.fence, signal_value)
            .map_err(|e| interop_err("CommandQueue::Signal(shared)", e))?;
    }
    inner.cmds.push(CommandPair { busy_value: signal_value, ..pair });
    let vk_semaphore = inner.vk_semaphore;
    drop(inner);

    // Renderer side: copy the planes from the imported buffer into sampled textures.
    let planes = [
        (luma_fmt, even_w, even_h, "umbra-dx12vk-plane0"),
        (chroma_fmt, even_w / 2, even_h / 2, "umbra-dx12vk-plane1"),
    ];
    let mut encoder = gpu.device().create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("umbra-dx12vk-b2t"),
    });
    let mut textures = Vec::with_capacity(2);
    let mut ledger = Vec::with_capacity(2);
    for ((fmt, w, h, label), fp) in planes.into_iter().zip(slot.footprints.iter()) {
        let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let (tex, entry) = gpu
            .alloc_texture(
                MemPool::VideoSurfaces,
                &wgpu::TextureDescriptor {
                    label: Some(label),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: fmt,
                    usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
            )
            .into_parts();
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &slot.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: fp.Offset,
                    bytes_per_row: Some(fp.Footprint.RowPitch),
                    rows_per_image: Some(fp.Footprint.Height),
                },
            },
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            size,
        );
        textures.push(Arc::new(tex));
        ledger.push(Arc::new(entry));
    }
    {
        // SAFETY: Stage a wait on the imported D3D12 fence so the buffer-to-texture copies run only
        // after the D3D12 copy of this frame signalled `signal_value`.
        let q = unsafe { gpu.queue().as_hal::<wgpu_hal::api::Vulkan>() }
            .ok_or_else(|| GpuError::Interop("active queue is not Vulkan".to_owned()))?;
        q.add_wait_semaphore(vk_semaphore, Some(signal_value), vk::PipelineStageFlags::TRANSFER);
    }
    gpu.queue().submit(std::iter::once(encoder.finish()));

    // Return the slot (and release FFmpeg's frame) once the renderer finished reading it; the D3D12
    // copy finished before that, since the renderer waited on it.
    let free = Arc::downgrade(&state.free);
    let keep = SendOwner(owner);
    gpu.queue().on_submitted_work_done(move || {
        let keep = keep;
        if let Some(list) = free.upgrade() {
            list.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(slot);
        }
        drop(keep.0);
    });

    let view0 = Arc::new(textures[0].create_view(&wgpu::TextureViewDescriptor::default()));
    let view1 = Arc::new(textures[1].create_view(&wgpu::TextureViewDescriptor::default()));
    Ok(ImportedYuvFrame {
        plane0: view0,
        plane1: view1,
        plane2: None,
        submit_guard: Arc::new(NoopSync),
        _keep_alive_textures: textures,
        _ledger: ledger,
    })
}

/// Decoder texture, its device, and the decoder fence to wait on.
pub(crate) type BorrowedFrame = (ID3D12Resource, ID3D12Device, Option<(ID3D12Fence, u64)>);

/// Raw `ID3D12Resource*` and fence pointers of a decoded frame, borrowed then cloned.
pub(crate) fn borrow_frame(
    resource_ptr: u64,
    fence_ptr: u64,
    fence_value: u64,
) -> Result<BorrowedFrame, GpuError> {
    let raw_res = resource_ptr as usize as *mut c_void;
    // SAFETY: The caller pins the decoded frame (and with it this texture) through `owner`.
    let resource = unsafe { ID3D12Resource::from_raw_borrowed(&raw_res) }
        .ok_or_else(|| GpuError::Interop("null ID3D12Resource pointer".to_owned()))?
        .clone();
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: Valid COM call writing the creating device (FFmpeg's) into a local out-parameter.
    unsafe { resource.GetDevice(&mut device) }
        .map_err(|e| interop_err("ID3D12Resource::GetDevice", e))?;
    let device =
        device.ok_or_else(|| GpuError::Interop("ID3D12Resource::GetDevice is null".to_owned()))?;
    let fence = if fence_ptr != 0 && fence_value > 0 {
        let raw_f = fence_ptr as usize as *mut c_void;
        // SAFETY: The decoder fence is pinned by the same frame owner.
        let f = unsafe { ID3D12Fence::from_raw_borrowed(&raw_f) }
            .ok_or_else(|| GpuError::Interop("null ID3D12Fence pointer".to_owned()))?
            .clone();
        Some((f, fence_value))
    } else {
        None
    };
    Ok((resource, device, fence))
}
