//! Vulkan zero-copy hardware video interop via `wgpu_hal::api::Vulkan` (`ARCH §9.1`, `§9.2`).

use std::collections::HashSet;
use std::ffi::CStr;
use std::sync::{Arc, Mutex};

use ash::vk;
use ash::vk::Handle as _;

use super::{
    ImportedYuvFrame, InteropSubmitGuard, SharedDeviceDesc, VulkanFrameOps, VulkanQueueFamily,
};
use crate::device::{AdapterSummary, GpuDevice};
use crate::error::GpuError;
use crate::memory::{GpuBuffer, MemPool};

static ONE_QUEUE_PRIORITY: [f32; 1] = [1.0];

static VIDEO_AND_INTEROP_EXTENSIONS: &[&CStr] = &[
    vk::KHR_VIDEO_QUEUE_NAME,
    vk::KHR_VIDEO_DECODE_QUEUE_NAME,
    vk::KHR_VIDEO_DECODE_H264_NAME,
    vk::KHR_VIDEO_DECODE_H265_NAME,
    c"VK_KHR_video_decode_av1",
    vk::KHR_VIDEO_ENCODE_QUEUE_NAME,
    vk::KHR_VIDEO_ENCODE_H264_NAME,
    vk::KHR_VIDEO_ENCODE_H265_NAME,
    c"VK_KHR_video_encode_av1",
    c"VK_KHR_video_maintenance1",
    c"VK_KHR_video_maintenance2",
    vk::KHR_SAMPLER_YCBCR_CONVERSION_NAME,
    vk::KHR_EXTERNAL_MEMORY_NAME,
    vk::KHR_EXTERNAL_SEMAPHORE_NAME,
    vk::KHR_EXTERNAL_FENCE_NAME,
    #[cfg(windows)]
    vk::KHR_EXTERNAL_MEMORY_WIN32_NAME,
    #[cfg(windows)]
    vk::KHR_EXTERNAL_SEMAPHORE_WIN32_NAME,
    #[cfg(windows)]
    vk::KHR_EXTERNAL_FENCE_WIN32_NAME,
    #[cfg(unix)]
    vk::KHR_EXTERNAL_MEMORY_FD_NAME,
    #[cfg(unix)]
    vk::KHR_EXTERNAL_SEMAPHORE_FD_NAME,
    #[cfg(unix)]
    vk::EXT_EXTERNAL_MEMORY_DMA_BUF_NAME,
    #[cfg(unix)]
    vk::EXT_IMAGE_DRM_FORMAT_MODIFIER_NAME,
    vk::KHR_SYNCHRONIZATION2_NAME,
    vk::KHR_TIMELINE_SEMAPHORE_NAME,
];

/// Queue-family metadata collected while opening the Vulkan `OpenDevice` via `wgpu-hal`.
#[derive(Debug, Clone, Default)]
pub(crate) struct VulkanExtraDeviceInfo {
    pub(crate) queue_families: Vec<VulkanQueueFamily>,
}

/// Open a `wgpu::Adapter` via `wgpu_hal::vulkan::Adapter::open_with_callback` so the renderer's
/// `VkDevice` includes all supported Vulkan Video queues and extensions on the same device (`ARCH §9.4`).
pub(crate) fn open_vulkan_device_with_video(
    adapter: &wgpu::Adapter,
    desc: &wgpu::DeviceDescriptor<'_>,
) -> Option<(wgpu::Device, wgpu::Queue, VulkanExtraDeviceInfo)> {
    let (supported_ext_names, qf_infos, raw_instance, phys_dev) = {
        // SAFETY: Inspecting HAL Vulkan adapter owned by `adapter` without modifying or dropping it.
        let hal_guard = unsafe { adapter.as_hal::<wgpu_hal::api::Vulkan>() }?;
        let raw_inst = hal_guard.shared_instance().raw_instance().clone();
        let phys = hal_guard.raw_physical_device();
        // SAFETY: Valid `VkInstance` + `VkPhysicalDevice`.
        let ext_props = unsafe { raw_inst.enumerate_device_extension_properties(phys) }.ok()?;
        let mut supported = HashSet::new();
        for prop in &ext_props {
            if let Ok(cstr) = prop.extension_name_as_c_str() {
                supported.insert(cstr.to_owned());
            }
        }
        let has_video_q = supported.contains(vk::KHR_VIDEO_QUEUE_NAME);
        // SAFETY: Querying physical device queue families (2-pass via ash).
        let qf_len = unsafe { raw_inst.get_physical_device_queue_family_properties2_len(phys) };
        let mut video_props = vec![vk::QueueFamilyVideoPropertiesKHR::default(); qf_len];
        let mut qf_vec = vec![vk::QueueFamilyProperties2::default(); qf_len];
        if has_video_q {
            for (qf, vp) in qf_vec.iter_mut().zip(video_props.iter_mut()) {
                *qf = std::mem::take(qf).push_next(vp);
            }
        }
        // SAFETY: Valid `VkPhysicalDevice` and matching slice lengths.
        unsafe { raw_inst.get_physical_device_queue_family_properties2(phys, &mut qf_vec) };
        let base_qfs: Vec<(u32, u32, u32)> = qf_vec
            .iter()
            .enumerate()
            .map(|(i, p)| {
                (
                    i as u32,
                    p.queue_family_properties.queue_count,
                    p.queue_family_properties.queue_flags.as_raw(),
                )
            })
            .collect();
        drop(qf_vec);
        let qfs: Vec<VulkanQueueFamily> = base_qfs
            .into_iter()
            .zip(video_props)
            .map(|((index, queue_count, flags), vp)| VulkanQueueFamily {
                index,
                queue_count,
                flags,
                video_caps: if has_video_q { vp.video_codec_operations.as_raw() } else { 0 },
            })
            .collect();
        (supported, qfs, raw_inst, phys)
    };

    // Probe optional Vulkan feature structs on stack frames that outlive `open_with_callback`.
    let mut query_sync2 = vk::PhysicalDeviceSynchronization2Features::default();
    let mut query_vm1 = vk::PhysicalDeviceVideoMaintenance1FeaturesKHR::default();
    let has_sync2_ext = supported_ext_names.contains(vk::KHR_SYNCHRONIZATION2_NAME);
    let has_vm1_ext = supported_ext_names.contains(c"VK_KHR_video_maintenance1");
    let (enable_sync2, enable_vm1) = {
        let mut feats2 = vk::PhysicalDeviceFeatures2::default();
        if has_sync2_ext {
            feats2 = feats2.push_next(&mut query_sync2);
        }
        if has_vm1_ext {
            feats2 = feats2.push_next(&mut query_vm1);
        }
        if has_sync2_ext || has_vm1_ext {
            // SAFETY: Querying physical device feature support before device creation.
            unsafe { raw_instance.get_physical_device_features2(phys_dev, &mut feats2) };
        }
        (
            has_sync2_ext && query_sync2.synchronization2 == vk::TRUE,
            has_vm1_ext && query_vm1.video_maintenance1 == vk::TRUE,
        )
    };

    let mut sync2_enable =
        vk::PhysicalDeviceSynchronization2Features::default().synchronization2(enable_sync2);
    let mut vm1_enable =
        vk::PhysicalDeviceVideoMaintenance1FeaturesKHR::default().video_maintenance1(enable_vm1);

    let extra_video_exts: Vec<&'static CStr> = VIDEO_AND_INTEROP_EXTENSIONS
        .iter()
        .copied()
        .filter(|ext| supported_ext_names.contains(*ext))
        .collect();

    let extra_qfs: Vec<u32> = qf_infos
        .iter()
        .filter(|q| {
            q.index != 0
                && q.queue_count > 0
                && (q.flags
                    & (vk::QueueFlags::VIDEO_DECODE_KHR.as_raw()
                        | vk::QueueFlags::VIDEO_ENCODE_KHR.as_raw()))
                    != 0
        })
        .map(|q| q.index)
        .collect();

    let open_dev = {
        // SAFETY: Acquiring HAL Vulkan adapter to invoke `open_with_callback`.
        let hal_guard = unsafe { adapter.as_hal::<wgpu_hal::api::Vulkan>() }?;
        let cb: Box<wgpu_hal::vulkan::CreateDeviceCallback<'_>> = Box::new(|args| {
            for ext in &extra_video_exts {
                if !args.extensions.iter().any(|existing| existing == ext) {
                    args.extensions.push(ext);
                }
            }
            for &qf_idx in &extra_qfs {
                if !args.queue_create_infos.iter().any(|ci| ci.queue_family_index == qf_idx) {
                    args.queue_create_infos.push(
                        vk::DeviceQueueCreateInfo::default()
                            .queue_family_index(qf_idx)
                            .queue_priorities(&ONE_QUEUE_PRIORITY),
                    );
                }
            }
            if enable_sync2 {
                *args.create_info = std::mem::take(args.create_info).push_next(&mut sync2_enable);
            }
            if enable_vm1 {
                *args.create_info = std::mem::take(args.create_info).push_next(&mut vm1_enable);
            }
        });
        // SAFETY: Callback only adds supported extensions, supported video queue families, and
        // supported feature structs pointing to stack locals outliving this call.
        unsafe {
            hal_guard.open_with_callback(
                desc.required_features,
                &desc.required_limits,
                &desc.memory_hints,
                Some(cb),
            )
        }
    };

    let open_dev = match open_dev {
        Ok(d) => d,
        Err(err) => {
            eprintln!(
                "[umbra-gpu] Vulkan open_with_callback video setup skipped ({err}); using default device"
            );
            return None;
        }
    };

    // SAFETY: `open_dev` was created directly from `adapter` with `desc.required_features`.
    let (device, queue) =
        match unsafe { adapter.create_device_from_hal::<wgpu_hal::api::Vulkan>(open_dev, desc) } {
            Ok(pair) => pair,
            Err(err) => {
                eprintln!("[umbra-gpu] Vulkan create_device_from_hal failed ({err}); falling back");
                return None;
            }
        };

    // Retain only queue families we actually enabled (index 0 + `extra_qfs`).
    let enabled_qfs: Vec<VulkanQueueFamily> = qf_infos
        .into_iter()
        .filter(|q| q.index == 0 || extra_qfs.contains(&q.index))
        .map(|mut q| {
            q.queue_count = 1;
            q
        })
        .collect();

    Some((device, queue, VulkanExtraDeviceInfo { queue_families: enabled_qfs }))
}

/// Inspect active Vulkan `wgpu::Device` and `wgpu::Queue` for `SharedDeviceDesc`.
pub(crate) fn extract_vulkan_shared_desc(
    info: &AdapterSummary,
    device: &wgpu::Device,
    _queue: &wgpu::Queue,
    vk_extra: Option<VulkanExtraDeviceInfo>,
) -> Option<SharedDeviceDesc> {
    // SAFETY: Reading live HAL Vulkan device handles without dropping or modifying ownership.
    let hal_dev = unsafe { device.as_hal::<wgpu_hal::api::Vulkan>() }?;
    let shared_inst = hal_dev.shared_instance();
    let raw_inst = shared_inst.raw_instance().handle().as_raw();
    let raw_phys = hal_dev.raw_physical_device().as_raw();
    let raw_vk_dev = hal_dev.raw_device().handle().as_raw();
    let gipa_ptr =
        shared_inst.entry().static_fn().get_instance_proc_addr as *const () as usize as u64;
    let graphics_qf = hal_dev.queue_family_index();
    let graphics_qi = hal_dev.queue_index();

    let vk_inst_extensions = shared_inst
        .extensions()
        .iter()
        .filter_map(|c| c.to_str().ok().map(str::to_owned))
        .collect();
    let vk_dev_extensions = hal_dev
        .enabled_device_extensions()
        .iter()
        .filter_map(|c| c.to_str().ok().map(str::to_owned))
        .collect();

    let vk_queue_families = vk_extra.map_or_else(
        || {
            vec![VulkanQueueFamily {
                index: graphics_qf,
                queue_count: 1,
                flags: (vk::QueueFlags::GRAPHICS
                    | vk::QueueFlags::COMPUTE
                    | vk::QueueFlags::TRANSFER)
                    .as_raw(),
                video_caps: 0,
            }]
        },
        |extra| extra.queue_families,
    );

    // The adapter LUID lets the media layer open a D3D12VA decoder on the same adapter when the
    // Vulkan driver has no Vulkan Video profile for a stream (PAR-MED-HW-VK10).
    let mut id_props = vk::PhysicalDeviceIDProperties::default();
    let mut props2 = vk::PhysicalDeviceProperties2::default().push_next(&mut id_props);
    // SAFETY: `raw_physical_device` belongs to this live instance; Vulkan 1.1 core query that only
    // writes into the caller-owned structure chain.
    unsafe {
        shared_inst
            .raw_instance()
            .get_physical_device_properties2(hal_dev.raw_physical_device(), &mut props2);
    }
    let adapter_luid = if id_props.device_luid_valid == vk::TRUE {
        i64::from_le_bytes(id_props.device_luid)
    } else {
        0
    };

    Some(SharedDeviceDesc {
        backend_kind: 2,
        adapter_vendor_id: info.vendor,
        adapter_device_id: info.device,
        adapter_luid,
        d3d12_device: 0,
        d3d12_queue: 0,
        vk_instance: raw_inst,
        vk_physical_device: raw_phys,
        vk_device: raw_vk_dev,
        vk_get_instance_proc_addr: gipa_ptr,
        vk_graphics_queue_family: graphics_qf,
        vk_graphics_queue_index: graphics_qi,
        vk_inst_extensions,
        vk_dev_extensions,
        vk_queue_families,
    })
}

struct VkCmdSlot {
    cmd: vk::CommandBuffer,
    fence: vk::Fence,
    in_flight: bool,
}

struct VkSubmitInner {
    device: ash::Device,
    queue: vk::Queue,
    graphics_qf: u32,
    pool: vk::CommandPool,
    copy_sem: vk::Semaphore,
    copy_seq: u64,
    slots: Vec<VkCmdSlot>,
}

// SAFETY: `VkSubmitInner` owns Vulkan device/queue handle clones and serializes access via Mutex.
unsafe impl Send for VkSubmitInner {}
// SAFETY: Protected strictly by Mutex.
unsafe impl Sync for VkSubmitInner {}

impl Drop for VkSubmitInner {
    fn drop(&mut self) {
        // SAFETY: Valid VkCommandPool, timeline semaphore, and VkFences created by `self.device`.
        unsafe {
            let _ = self.device.queue_wait_idle(self.queue);
            for s in &self.slots {
                if s.in_flight {
                    let _ = self.device.wait_for_fences(&[s.fence], true, 1_000_000_000);
                }
                self.device.destroy_fence(s.fence, None);
            }
            if self.pool != vk::CommandPool::null() {
                self.device.destroy_command_pool(self.pool, None);
            }
            if self.copy_sem != vk::Semaphore::null() {
                self.device.destroy_semaphore(self.copy_sem, None);
            }
        }
    }
}

fn raw_vk_buffer_handle(buf: &wgpu::Buffer, label: &str) -> Result<vk::Buffer, GpuError> {
    // SAFETY: Borrowing Vulkan buffer handle within a short scope so wgpu snatch locks never overlap.
    let h = unsafe { buf.as_hal::<wgpu_hal::api::Vulkan>() }
        .ok_or_else(|| GpuError::Interop(format!("{label} is not Vulkan")))?;
    // SAFETY: Caller keeps `buf` alive while this raw `vk::Buffer` handle is recorded and submitted.
    Ok(unsafe { h.raw_handle() })
}

/// Per-device Vulkan command pool used for GPU-local `AVVkFrame` interop copies (`ARCH §9.1`).
pub struct VkSubmitState {
    inner: Mutex<VkSubmitInner>,
    scratch_bufs: std::sync::Arc<Mutex<Vec<GpuBuffer>>>,
}

impl std::fmt::Debug for VkSubmitState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VkSubmitState").finish_non_exhaustive()
    }
}

impl VkSubmitState {
    pub(crate) fn new(gpu: &GpuDevice) -> Result<Self, String> {
        // SAFETY: Cloning `ash::Device` & raw queue handles from live `wgpu::Device`.
        let (device, queue, qf) = unsafe {
            let hal_dev = gpu
                .device()
                .as_hal::<wgpu_hal::api::Vulkan>()
                .ok_or_else(|| "active device is not Vulkan".to_owned())?;
            (hal_dev.raw_device().clone(), hal_dev.raw_queue(), hal_dev.queue_family_index())
        };
        let pool_ci = vk::CommandPoolCreateInfo::default()
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER)
            .queue_family_index(qf);
        // SAFETY: Valid logical `VkDevice` creating command pool and timeline semaphore for `graphics_qf`.
        let pool = unsafe { device.create_command_pool(&pool_ci, None) }
            .map_err(|e| format!("vkCreateCommandPool failed: {e}"))?;
        let mut type_ci = vk::SemaphoreTypeCreateInfo::default()
            .semaphore_type(vk::SemaphoreType::TIMELINE)
            .initial_value(0);
        let sem_ci = vk::SemaphoreCreateInfo::default().push_next(&mut type_ci);
        // SAFETY: Valid logical `VkDevice` creating internal timeline semaphore.
        let copy_sem = match unsafe { device.create_semaphore(&sem_ci, None) } {
            Ok(s) => s,
            Err(e) => {
                // SAFETY: Cleaning up freshly created command pool on semaphore creation error.
                unsafe { device.destroy_command_pool(pool, None) };
                return Err(format!("vkCreateSemaphore(copy_sem) failed: {e}"));
            }
        };
        Ok(Self {
            inner: Mutex::new(VkSubmitInner {
                device,
                queue,
                graphics_qf: qf,
                pool,
                copy_sem,
                copy_seq: 0,
                slots: Vec::new(),
            }),
            scratch_bufs: std::sync::Arc::new(Mutex::new(Vec::new())),
        })
    }

    fn acquire_scratch_buffer(&self, gpu: &GpuDevice, size: u64, label: &str) -> GpuBuffer {
        {
            let mut bufs =
                self.scratch_bufs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(pos) = bufs.iter().position(|b| b.size() >= size) {
                return bufs.swap_remove(pos);
            }
        }
        let buf = gpu.alloc_buffer(
            MemPool::VideoSurfaces,
            &wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        );
        // Mark the full buffer initialized in wgpu-core's tracker once on allocation so subsequent
        // `copy_buffer_to_texture` calls will not insert `vkCmdFillBuffer(0)` over VRAM DMA writes.
        let mut init_enc = gpu.device().create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("umbra-vk-buf-init"),
        });
        init_enc.clear_buffer(&buf, 0, None);
        gpu.queue().submit(std::iter::once(init_enc.finish()));
        let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
        buf
    }

    fn acquire_cmd_slot<'a>(
        &self,
        inner: &'a mut VkSubmitInner,
    ) -> Result<&'a mut VkCmdSlot, GpuError> {
        let ready_idx = inner.slots.iter().position(|s| {
            if !s.in_flight {
                return true;
            }
            // SAFETY: Valid `VkFence` owned by `inner.device`.
            unsafe { inner.device.get_fence_status(s.fence) }.unwrap_or(false)
        });
        if let Some(idx) = ready_idx {
            let slot = &mut inner.slots[idx];
            if slot.in_flight {
                // SAFETY: `get_fence_status` confirmed signaled.
                unsafe {
                    inner
                        .device
                        .reset_fences(&[slot.fence])
                        .map_err(|e| GpuError::Interop(format!("vkResetFences failed: {e}")))?;
                }
                slot.in_flight = false;
            }
            return Ok(slot);
        }

        let alloc_ci = vk::CommandBufferAllocateInfo::default()
            .command_pool(inner.pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        // SAFETY: Valid command pool allocating 1 primary command buffer.
        let cmd = unsafe { inner.device.allocate_command_buffers(&alloc_ci) }
            .map_err(|e| GpuError::Interop(format!("vkAllocateCommandBuffers failed: {e}")))?[0];
        let fence_ci = vk::FenceCreateInfo::default();
        // SAFETY: Valid logical device creating unsignaled fence.
        let fence = unsafe { inner.device.create_fence(&fence_ci, None) }
            .map_err(|e| GpuError::Interop(format!("vkCreateFence failed: {e}")))?;
        inner.slots.push(VkCmdSlot { cmd, fence, in_flight: false });
        let last = inner.slots.len() - 1;
        Ok(&mut inner.slots[last])
    }

    fn copy_vk_planes_to_buffers(
        &self,
        planes: &[VkPlaneCopySpec],
        raw_bufs: &[vk::Buffer],
        frame_ops: &Arc<dyn VulkanFrameOps>,
    ) -> Result<(vk::Semaphore, u64), GpuError> {
        let mut snap = frame_ops.lock_frame()?;
        let res = (|| -> Result<(vk::Semaphore, u64), GpuError> {
            let mut inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let n = (snap.num_images as usize).clamp(1, 4);
            let mut img_indices = Vec::<usize>::with_capacity(n);
            for p in planes {
                if !img_indices.contains(&p.src_img_idx) {
                    img_indices.push(p.src_img_idx);
                }
            }

            let mut barriers = Vec::with_capacity(img_indices.len());
            let mut restore_barriers = Vec::with_capacity(img_indices.len());
            let mut waits = Vec::with_capacity(img_indices.len());
            let mut signals = Vec::with_capacity(img_indices.len() + 1);
            let mut used_sems = Vec::<vk::Semaphore>::new();

            for &img_idx in &img_indices {
                let img = vk::Image::from_raw(snap.vk_images[img_idx]);
                if img == vk::Image::null() {
                    return Err(GpuError::Interop(format!("null AVVkFrame image[{img_idx}]")));
                }
                let old_layout = vk::ImageLayout::from_raw(snap.vk_layouts[img_idx]);
                let need_qf = snap.vk_queue_families[img_idx] != vk::QUEUE_FAMILY_IGNORED
                    && snap.vk_queue_families[img_idx] != inner.graphics_qf;
                let aspect = if n == 1 {
                    vk::ImageAspectFlags::PLANE_0 | vk::ImageAspectFlags::PLANE_1
                } else {
                    vk::ImageAspectFlags::COLOR
                };
                let src_qf = if need_qf {
                    snap.vk_queue_families[img_idx]
                } else {
                    vk::QUEUE_FAMILY_IGNORED
                };
                let dst_qf = if need_qf { inner.graphics_qf } else { vk::QUEUE_FAMILY_IGNORED };
                barriers.push(
                    vk::ImageMemoryBarrier2::default()
                        .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                        .src_access_mask(
                            vk::AccessFlags2::MEMORY_WRITE | vk::AccessFlags2::MEMORY_READ,
                        )
                        .dst_stage_mask(vk::PipelineStageFlags2::TRANSFER)
                        .dst_access_mask(vk::AccessFlags2::TRANSFER_READ)
                        .old_layout(old_layout)
                        .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                        .src_queue_family_index(src_qf)
                        .dst_queue_family_index(dst_qf)
                        .image(img)
                        .subresource_range(vk::ImageSubresourceRange {
                            aspect_mask: aspect,
                            base_mip_level: 0,
                            level_count: 1,
                            base_array_layer: 0,
                            layer_count: 1,
                        }),
                );
                if old_layout != vk::ImageLayout::UNDEFINED
                    && old_layout != vk::ImageLayout::PREINITIALIZED
                {
                    restore_barriers.push(
                        vk::ImageMemoryBarrier2::default()
                            .src_stage_mask(vk::PipelineStageFlags2::TRANSFER)
                            .src_access_mask(vk::AccessFlags2::TRANSFER_READ)
                            .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                            .dst_access_mask(
                                vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE,
                            )
                            .old_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                            .new_layout(old_layout)
                            .src_queue_family_index(dst_qf)
                            .dst_queue_family_index(src_qf)
                            .image(img)
                            .subresource_range(vk::ImageSubresourceRange {
                                aspect_mask: aspect,
                                base_mip_level: 0,
                                level_count: 1,
                                base_array_layer: 0,
                                layer_count: 1,
                            }),
                    );
                } else {
                    snap.vk_layouts[img_idx] = vk::ImageLayout::TRANSFER_SRC_OPTIMAL.as_raw();
                    if need_qf {
                        snap.vk_queue_families[img_idx] = inner.graphics_qf;
                    }
                }
                let sem = vk::Semaphore::from_raw(snap.vk_sems[img_idx]);
                if sem != vk::Semaphore::null() && !used_sems.contains(&sem) {
                    used_sems.push(sem);
                    let w_val = snap.vk_sem_values[img_idx];
                    let s_val = w_val + 1;
                    waits.push(
                        vk::SemaphoreSubmitInfo::default()
                            .semaphore(sem)
                            .value(w_val)
                            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS),
                    );
                    signals.push(
                        vk::SemaphoreSubmitInfo::default()
                            .semaphore(sem)
                            .value(s_val)
                            .stage_mask(vk::PipelineStageFlags2::TRANSFER),
                    );
                    snap.vk_sem_values[img_idx] = s_val;
                }
            }

            let copy_sem = inner.copy_sem;
            inner.copy_seq = inner.copy_seq.saturating_add(1);
            let copy_val = inner.copy_seq;
            signals.push(
                vk::SemaphoreSubmitInfo::default()
                    .semaphore(copy_sem)
                    .value(copy_val)
                    .stage_mask(vk::PipelineStageFlags2::TRANSFER),
            );

            let graphics_queue = inner.queue;
            let device = inner.device.clone();
            let slot = self.acquire_cmd_slot(&mut inner)?;
            let cmd = slot.cmd;
            let fence = slot.fence;

            let begin_info = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            let dep_info = vk::DependencyInfo::default().image_memory_barriers(&barriers);
            let post_barrier = vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::TRANSFER)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE);
            let post_dep = vk::DependencyInfo::default()
                .memory_barriers(std::slice::from_ref(&post_barrier))
                .image_memory_barriers(&restore_barriers);
            let cmd_submit = vk::CommandBufferSubmitInfo::default().command_buffer(cmd);
            let submit_info = vk::SubmitInfo2::default()
                .wait_semaphore_infos(&waits)
                .command_buffer_infos(std::slice::from_ref(&cmd_submit))
                .signal_semaphore_infos(&signals);

            // SAFETY: Valid command buffer, barriers, AVVkFrame images/semaphores, and VRAM buffers.
            unsafe {
                device
                    .reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())
                    .map_err(|e| GpuError::Interop(format!("vkResetCommandBuffer failed: {e}")))?;
                device
                    .begin_command_buffer(cmd, &begin_info)
                    .map_err(|e| GpuError::Interop(format!("vkBeginCommandBuffer failed: {e}")))?;
                device.cmd_pipeline_barrier2(cmd, &dep_info);
                for (plane, &raw_buf) in planes.iter().zip(raw_bufs.iter()) {
                    let img = vk::Image::from_raw(snap.vk_images[plane.src_img_idx]);
                    let region = vk::BufferImageCopy::default()
                        .buffer_offset(0)
                        .buffer_row_length(plane.bytes_per_row / plane.bpp)
                        .buffer_image_height(plane.height)
                        .image_subresource(vk::ImageSubresourceLayers {
                            aspect_mask: plane.aspect,
                            mip_level: 0,
                            base_array_layer: 0,
                            layer_count: 1,
                        })
                        .image_offset(vk::Offset3D::default())
                        .image_extent(vk::Extent3D {
                            width: plane.width,
                            height: plane.height,
                            depth: 1,
                        });
                    device.cmd_copy_image_to_buffer(
                        cmd,
                        img,
                        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                        raw_buf,
                        std::slice::from_ref(&region),
                    );
                }
                device.cmd_pipeline_barrier2(cmd, &post_dep);
                device
                    .end_command_buffer(cmd)
                    .map_err(|e| GpuError::Interop(format!("vkEndCommandBuffer failed: {e}")))?;
                device
                    .queue_submit2(graphics_queue, std::slice::from_ref(&submit_info), fence)
                    .map_err(|e| {
                        GpuError::Interop(format!("vkQueueSubmit2(dec_copy) failed: {e}"))
                    })?;
            }
            slot.in_flight = true;
            Ok((copy_sem, copy_val))
        })();

        // Always unlock AVVkFrame after signaling/recording so FFmpeg never holds a locked frame.
        let unlock_res = frame_ops.unlock_frame(&snap.vk_layouts, &snap.vk_sem_values);
        let out = res?;
        unlock_res?;
        Ok(out)
    }
}

struct VkPlaneCopySpec {
    src_img_idx: usize,
    aspect: vk::ImageAspectFlags,
    width: u32,
    height: u32,
    bpp: u32,
    bytes_per_row: u32,
    tex_fmt: wgpu::TextureFormat,
    label: &'static str,
}

#[derive(Debug)]
struct NoopVkSubmitSync;

impl InteropSubmitGuard for NoopVkSubmitSync {
    fn prepare_submit(&self, _gpu: &GpuDevice) -> Result<(), GpuError> {
        Ok(())
    }
}

pub(crate) fn import_vulkan_yuv_frame(
    gpu: &GpuDevice,
    frame_ops: Arc<dyn VulkanFrameOps>,
    width: u32,
    height: u32,
    sw_pix_fmt: &str,
) -> Result<ImportedYuvFrame, GpuError> {
    if width < 2 || height < 2 {
        return Err(GpuError::Interop("invalid Vulkan decoded frame dimensions".to_owned()));
    }
    let snap = frame_ops.snapshot_unlocked()?;
    let n = (snap.num_images as usize).clamp(1, 4);
    let is_16 = sw_pix_fmt.contains("p010") || sw_pix_fmt.contains("p016");
    if is_16 && !gpu.enabled_features().contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM) {
        return Err(GpuError::Interop(
            "Vulkan adapter lacks TEXTURE_FORMAT_16BIT_NORM for 10-bit decode copy".to_owned(),
        ));
    }
    let (luma_fmt, chroma_fmt, luma_bpp, chroma_bpp) = if is_16 {
        (wgpu::TextureFormat::R16Unorm, wgpu::TextureFormat::Rg16Unorm, 2u32, 4u32)
    } else {
        (wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rg8Unorm, 1u32, 2u32)
    };
    let even_w = width.max(2).next_multiple_of(2);
    let even_h = height.max(2).next_multiple_of(2);
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let bpr_for = |pw: u32, bpp: u32| -> u32 { (pw * bpp).div_ceil(align) * align };

    let plane_specs: Vec<VkPlaneCopySpec> = if n >= 3 {
        let cw = if sw_pix_fmt.contains("444") { even_w } else { (even_w / 2).max(1) };
        let ch = if sw_pix_fmt.contains("420") { (even_h / 2).max(1) } else { even_h };
        vec![
            VkPlaneCopySpec {
                src_img_idx: 0,
                aspect: vk::ImageAspectFlags::COLOR,
                width: even_w,
                height: even_h,
                bpp: luma_bpp,
                bytes_per_row: bpr_for(even_w, luma_bpp),
                tex_fmt: luma_fmt,
                label: "umbra-vk-plane0",
            },
            VkPlaneCopySpec {
                src_img_idx: 1,
                aspect: vk::ImageAspectFlags::COLOR,
                width: cw,
                height: ch,
                bpp: luma_bpp,
                bytes_per_row: bpr_for(cw, luma_bpp),
                tex_fmt: luma_fmt,
                label: "umbra-vk-plane1",
            },
            VkPlaneCopySpec {
                src_img_idx: 2,
                aspect: vk::ImageAspectFlags::COLOR,
                width: cw,
                height: ch,
                bpp: luma_bpp,
                bytes_per_row: bpr_for(cw, luma_bpp),
                tex_fmt: luma_fmt,
                label: "umbra-vk-plane2",
            },
        ]
    } else {
        let (a0, a1, i1) = if n == 1 {
            (vk::ImageAspectFlags::PLANE_0, vk::ImageAspectFlags::PLANE_1, 0usize)
        } else {
            (vk::ImageAspectFlags::COLOR, vk::ImageAspectFlags::COLOR, 1usize)
        };
        let cw = (even_w / 2).max(1);
        let ch = (even_h / 2).max(1);
        vec![
            VkPlaneCopySpec {
                src_img_idx: 0,
                aspect: a0,
                width: even_w,
                height: even_h,
                bpp: luma_bpp,
                bytes_per_row: bpr_for(even_w, luma_bpp),
                tex_fmt: luma_fmt,
                label: "umbra-vk-plane0",
            },
            VkPlaneCopySpec {
                src_img_idx: i1,
                aspect: a1,
                width: cw,
                height: ch,
                bpp: chroma_bpp,
                bytes_per_row: bpr_for(cw, chroma_bpp),
                tex_fmt: chroma_fmt,
                label: "umbra-vk-plane1",
            },
        ]
    };

    let vk_state = gpu.interop_cache().vk_state(gpu)?;
    let mut bufs = Vec::with_capacity(plane_specs.len());
    let mut raw_bufs = Vec::with_capacity(plane_specs.len());
    for p in &plane_specs {
        let bytes = u64::from(p.bytes_per_row) * u64::from(p.height);
        let buf = vk_state.acquire_scratch_buffer(gpu, bytes, p.label);
        raw_bufs.push(raw_vk_buffer_handle(&buf, p.label)?);
        bufs.push(buf);
    }

    let (copy_sem, copy_val) =
        vk_state.copy_vk_planes_to_buffers(&plane_specs, &raw_bufs, &frame_ops)?;

    let mut textures = Vec::with_capacity(plane_specs.len());
    let mut ledger = Vec::with_capacity(plane_specs.len());
    let mut encoder = gpu.device().create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("umbra-vk-dec-b2t"),
    });
    for (p, buf) in plane_specs.iter().zip(bufs.iter()) {
        let size = wgpu::Extent3d { width: p.width, height: p.height, depth_or_array_layers: 1 };
        let (tex, entry) = gpu
            .alloc_texture(
                MemPool::VideoSurfaces,
                &wgpu::TextureDescriptor {
                    label: Some(p.label),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: p.tex_fmt,
                    usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
            )
            .into_parts();
        let tex = Arc::new(tex);
        ledger.push(Arc::new(entry));
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(p.bytes_per_row),
                    rows_per_image: Some(p.height),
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
        textures.push(tex);
    }
    {
        // SAFETY: Stage timeline wait on renderer's Vulkan queue so copy_buffer_to_texture runs strictly
        // after `vkCmdCopyImageToBuffer` finishes copying from FFmpeg's `AVVkFrame`.
        let q_guard = unsafe { gpu.queue().as_hal::<wgpu_hal::api::Vulkan>() }
            .ok_or_else(|| GpuError::Interop("active queue is not Vulkan".to_owned()))?;
        q_guard.add_wait_semaphore(copy_sem, Some(copy_val), vk::PipelineStageFlags::TRANSFER);
    }
    gpu.queue().submit(std::iter::once(encoder.finish()));

    let recycle = Arc::downgrade(&vk_state.scratch_bufs);
    gpu.queue().on_submitted_work_done(move || {
        if let Some(pool) = recycle.upgrade() {
            let mut list = pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            for b in bufs {
                if list.len() < 8 {
                    list.push(b);
                }
            }
        }
    });

    let view0 = Arc::new(textures[0].create_view(&wgpu::TextureViewDescriptor::default()));
    let view1 = Arc::new(textures[1].create_view(&wgpu::TextureViewDescriptor::default()));
    let view2 =
        textures.get(2).map(|t| Arc::new(t.create_view(&wgpu::TextureViewDescriptor::default())));

    Ok(ImportedYuvFrame {
        plane0: view0,
        plane1: view1,
        plane2: view2,
        submit_guard: Arc::new(NoopVkSubmitSync),
        _keep_alive_textures: textures,
        _ledger: ledger,
    })
}

/// Arguments for [`copy_buffers_to_vk_encode_frame`].
#[derive(Debug, Clone, Copy)]
pub struct VulkanEncodeCopyDesc<'a> {
    pub y_buffer: &'a wgpu::Buffer,
    pub y_bytes_per_row: u32,
    pub uv_buffer: Option<(&'a wgpu::Buffer, u32)>,
    pub width: u32,
    pub height: u32,
    pub bit_depth: u8,
}

/// Copy GPU Y/UV staging buffers directly into an FFmpeg Vulkan Video encoder's `AVVkFrame`
/// (`ARCH §9.2`: 0 CPU readback bytes) and update `layouts` / `sem_values`.
pub fn copy_buffers_to_vk_encode_frame(
    gpu: &GpuDevice,
    desc: VulkanEncodeCopyDesc<'_>,
    frame_ops: &Arc<dyn VulkanFrameOps>,
) -> Result<(), GpuError> {
    let VulkanEncodeCopyDesc { y_buffer, y_bytes_per_row, uv_buffer, width, height, bit_depth } =
        desc;
    let vk_state = gpu.interop_cache().vk_state(gpu)?;
    let raw_y_buf = raw_vk_buffer_handle(y_buffer, "y_buffer")?;
    let raw_uv_buf = match uv_buffer {
        Some((b, _)) => Some(raw_vk_buffer_handle(b, "uv_buffer")?),
        None => None,
    };

    // Wait for `rgb_to_yuv.wgsl` buffer writes queued on the renderer's `wgpu::Queue` before reading.
    let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());

    let mut snap = frame_ops.lock_frame()?;
    let res = (|| -> Result<(), GpuError> {
        let mut inner = vk_state.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let n = (snap.num_images as usize).clamp(1, 4);
        let multiplanar = n == 1;
        let graphics_queue = inner.queue;
        let device = inner.device.clone();
        let slot = vk_state.acquire_cmd_slot(&mut inner)?;
        let cmd = slot.cmd;
        let fence = slot.fence;

        let mut pre_barriers = Vec::with_capacity(n);
        let mut post_barriers = Vec::with_capacity(n);
        let mut waits = Vec::with_capacity(n);
        let mut signals = Vec::with_capacity(n);
        let mut used_sems = Vec::<vk::Semaphore>::new();

        for i in 0..n {
            let img = vk::Image::from_raw(snap.vk_images[i]);
            if img == vk::Image::null() {
                continue;
            }
            let aspect = if multiplanar {
                vk::ImageAspectFlags::PLANE_0 | vk::ImageAspectFlags::PLANE_1
            } else {
                vk::ImageAspectFlags::COLOR
            };
            pre_barriers.push(
                vk::ImageMemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                    .src_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)
                    .dst_stage_mask(vk::PipelineStageFlags2::COPY)
                    .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                    .old_layout(vk::ImageLayout::from_raw(snap.vk_layouts[i]))
                    .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                    .image(img)
                    .subresource_range(vk::ImageSubresourceRange {
                        aspect_mask: aspect,
                        base_mip_level: 0,
                        level_count: 1,
                        base_array_layer: 0,
                        layer_count: 1,
                    }),
            );
            post_barriers.push(
                vk::ImageMemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::COPY)
                    .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                    .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                    .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)
                    .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                    .new_layout(vk::ImageLayout::VIDEO_ENCODE_SRC_KHR)
                    .image(img)
                    .subresource_range(vk::ImageSubresourceRange {
                        aspect_mask: aspect,
                        base_mip_level: 0,
                        level_count: 1,
                        base_array_layer: 0,
                        layer_count: 1,
                    }),
            );
            snap.vk_layouts[i] = vk::ImageLayout::VIDEO_ENCODE_SRC_KHR.as_raw();
            let sem = vk::Semaphore::from_raw(snap.vk_sems[i]);
            if sem != vk::Semaphore::null() && !used_sems.contains(&sem) {
                used_sems.push(sem);
                let w = snap.vk_sem_values[i];
                let s = w + 1;
                waits.push(
                    vk::SemaphoreSubmitInfo::default()
                        .semaphore(sem)
                        .value(w)
                        .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS),
                );
                signals.push(
                    vk::SemaphoreSubmitInfo::default()
                        .semaphore(sem)
                        .value(s)
                        .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS),
                );
                snap.vk_sem_values[i] = s;
            }
        }

        let is_16 = bit_depth > 8;
        let bpp_y = if is_16 { 2 } else { 1 };
        let y_region = vk::BufferImageCopy::default()
            .buffer_offset(0)
            .buffer_row_length(y_bytes_per_row / bpp_y)
            .buffer_image_height(height)
            .image_subresource(vk::ImageSubresourceLayers {
                aspect_mask: if multiplanar {
                    vk::ImageAspectFlags::PLANE_0
                } else {
                    vk::ImageAspectFlags::COLOR
                },
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            })
            .image_extent(vk::Extent3D { width, height, depth: 1 });

        let uv_img = vk::Image::from_raw(snap.vk_images[if multiplanar { 0 } else { 1 }]);
        let uv_region = uv_buffer.map(|(_, uv_bpr)| {
            let cw = (width / 2).max(1);
            let ch = (height / 2).max(1);
            let bpp_uv = if is_16 { 4 } else { 2 };
            vk::BufferImageCopy::default()
                .buffer_offset(0)
                .buffer_row_length(uv_bpr / bpp_uv)
                .buffer_image_height(ch)
                .image_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: if multiplanar {
                        vk::ImageAspectFlags::PLANE_1
                    } else {
                        vk::ImageAspectFlags::COLOR
                    },
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .image_extent(vk::Extent3D { width: cw, height: ch, depth: 1 })
        });

        let begin_info = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        let pre_dep = vk::DependencyInfo::default().image_memory_barriers(&pre_barriers);
        let post_dep = vk::DependencyInfo::default().image_memory_barriers(&post_barriers);
        let cmd_submit = vk::CommandBufferSubmitInfo::default().command_buffer(cmd);
        let submit_info = vk::SubmitInfo2::default()
            .wait_semaphore_infos(&waits)
            .command_buffer_infos(std::slice::from_ref(&cmd_submit))
            .signal_semaphore_infos(&signals);

        // SAFETY: Buffers and images are live on `device`; barriers preserve layout invariants.
        unsafe {
            device
                .reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())
                .map_err(|e| GpuError::Interop(format!("vkResetCommandBuffer failed: {e}")))?;
            device
                .begin_command_buffer(cmd, &begin_info)
                .map_err(|e| GpuError::Interop(format!("vkBeginCommandBuffer failed: {e}")))?;
            device.cmd_pipeline_barrier2(cmd, &pre_dep);
            device.cmd_copy_buffer_to_image(
                cmd,
                raw_y_buf,
                vk::Image::from_raw(snap.vk_images[0]),
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                std::slice::from_ref(&y_region),
            );
            if let (Some(ub), Some(ur)) = (raw_uv_buf, uv_region)
                && uv_img != vk::Image::null()
            {
                device.cmd_copy_buffer_to_image(
                    cmd,
                    ub,
                    uv_img,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    std::slice::from_ref(&ur),
                );
            }
            device.cmd_pipeline_barrier2(cmd, &post_dep);
            device
                .end_command_buffer(cmd)
                .map_err(|e| GpuError::Interop(format!("vkEndCommandBuffer failed: {e}")))?;
            device
                .queue_submit2(graphics_queue, std::slice::from_ref(&submit_info), fence)
                .map_err(|e| GpuError::Interop(format!("vkQueueSubmit2(encode) failed: {e}")))?;
        }
        slot.in_flight = true;
        Ok(())
    })();

    let unlock_res = frame_ops.unlock_frame(&snap.vk_layouts, &snap.vk_sem_values);
    res?;
    unlock_res?;
    Ok(())
}
