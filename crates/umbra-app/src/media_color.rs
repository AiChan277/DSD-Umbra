//! GPU + CPU media plane-to-RGBA32F upload, zero-copy HW interop, GPU YUV encode,
//! and analytic input CSC (`EMAD §7.3`, `ARCH §9.1–9.4`, M2-03, M2-12).
//!
//! Supports both Path A (zero-copy D3D12VA/Vulkan hardware surfaces -> `yuv_to_rgb.wgsl` ->
//! `Rgba32Float`, `frames_copied_cpu == 0`) and Path B (256-byte row-pitched staging uploads),
//! plus zero-copy GPU encode (`rgb_to_yuv.wgsl` -> D3D12 shared surface or `AVVkFrame`).

use std::sync::{Arc, mpsc};

use crate::codec::gpu_codec::DecodedCodecGpuPlanes;
use bytemuck::{Pod, Zeroable};
use image::{ImageBuffer, Rgba};
use umbra_color::gamut::{self, DMat3, DVec3, Primaries};
use umbra_color::transfer::bt1886;
use umbra_color::ycbcr::{
    ColorRange, InputTransfer, PlaneDataRef, PlaneLayoutKind, StreamColorTags, YuvFrameDesc,
    YuvMatrix, cpu_yuv_to_working_rgba32f,
};
use umbra_ffi::{
    DecodedVideoFrame, FfiSharedDeviceDesc, FfiVulkanFrameSnapshot, FfiVulkanQueueFamily,
    FramePlane, GpuDecodedVideoFrame, MediaWriter, ProbeResult, SharedHwDevice, VulkanFrameLease,
};
use umbra_gpu::device::GpuDevice;
use umbra_gpu::error::GpuError;
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph, VirtualImageId,
};
use umbra_gpu::interop::vulkan;
#[cfg(windows)]
use umbra_gpu::interop::{Dx12SharedEncodeSurface, dx12};
use umbra_gpu::interop::{GpuDecodedSurface, InteropBackend, VulkanFrameOps, VulkanFrameSnapshot};
use umbra_gpu::memory::{GpuBuffer, GpuTexture, MemPool};
use umbra_gpu::pool::{TextureKey, TexturePool};
use umbra_gpu::shader_cache::ShaderCache;
use umbra_gpu::upload::{PlanePacking, PlaneUploadSpec, stage_plane_upload};
use umbra_gpu::wgpu;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct YuvToRgbUniformGpu {
    dims: [f32; 4],
    chroma: [f32; 4],
    range_y: [f32; 4],
    mode: [f32; 4],
    luma_k: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct InputCscUniformGpu {
    m0: [f32; 4],
    m1: [f32; 4],
    m2: [f32; 4],
    tf: [f32; 4],
    mode: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct RgbToYuvUniformGpu {
    dims: [u32; 4],
    layout_stride: [u32; 4],
    mode: [u32; 4],
    quant: [f32; 4],
    luma_k: [f32; 4],
}

/// Target working colour space for analytic input CSC (`SPEC_COLOR_PAGE` §4.1).
#[derive(Debug, Clone, Copy)]
pub struct WorkingColorTarget<'a> {
    pub dst_primaries: Option<&'a Primaries>,
    pub out_transfer: InputTransfer,
    pub ref_white_nits: f64,
}

/// Describe a decoded FFmpeg frame (with optional clip `input_color_space` override) for GPU/CPU conversion.
pub fn describe_decoded_frame(
    frame: &DecodedVideoFrame,
    input_color_space: &str,
) -> Result<YuvFrameDesc, String> {
    YuvFrameDesc::from_stream_tags(StreamColorTags {
        width: frame.width,
        height: frame.height,
        pixel_format: &frame.pixel_format,
        bit_depth: frame.bit_depth,
        color_matrix: &frame.color_matrix,
        color_range: &frame.color_range,
        color_primaries: &frame.color_primaries,
        color_transfer: &frame.color_transfer,
        chroma_location: &frame.chroma_location,
        input_color_space,
    })
}

/// Extract typed plane slices from an FFI [`DecodedVideoFrame`].
pub fn extract_decoded_planes(frame: &DecodedVideoFrame) -> Result<Vec<PlaneDataRef<'_>>, String> {
    let count = usize::from(frame.num_planes).min(frame.planes.len());
    let mut out = Vec::with_capacity(count);
    for (idx, p) in frame.planes.iter().take(count).enumerate() {
        let off = p.offset as usize;
        let row = p.row_bytes as usize;
        let h = p.height as usize;
        let needed = row.saturating_mul(h);
        if off + needed > frame.data.len() {
            return Err(format!(
                "plane {idx} out of bounds: offset={off}, row_bytes={row}, height={h}, data_len={}",
                frame.data.len()
            ));
        }
        out.push(PlaneDataRef {
            width: p.width,
            height: p.height,
            row_bytes: row,
            data: &frame.data[off..off + needed],
        });
    }
    Ok(out)
}

/// Stage decoded planes (row pitch 256) and enqueue `yuv_to_rgb.wgsl` + analytic `csc.wgsl` on `graph`.
pub fn enqueue_planes_to_working_rgb(
    gpu: &GpuDevice,
    pool: &mut TexturePool,
    graph: &mut RenderGraph,
    desc: &YuvFrameDesc,
    planes: &[PlaneDataRef<'_>],
    target: &WorkingColorTarget<'_>,
    frames_copied_cpu: &mut u64,
) -> Result<VirtualImageId, GpuError> {
    if planes.is_empty() {
        return Err(GpuError::InvalidGraph("cannot stage zero planes".to_owned()));
    }
    let is_16 = desc.format.bit_depth > 8;
    let r_fmt = if is_16 { wgpu::TextureFormat::R16Unorm } else { wgpu::TextureFormat::R8Unorm };
    let rg_fmt = if is_16 { wgpu::TextureFormat::Rg16Unorm } else { wgpu::TextureFormat::Rg8Unorm };
    let rgba_fmt =
        if is_16 { wgpu::TextureFormat::Rgba16Unorm } else { wgpu::TextureFormat::Rgba8Unorm };

    let (h0, h1, h2) = match desc.format.layout {
        PlaneLayoutKind::Planar3 | PlaneLayoutKind::PlanarGbr => {
            if planes.len() < 3 {
                return Err(GpuError::InvalidGraph(format!(
                    "3-plane format expected 3 planes, got {}",
                    planes.len()
                )));
            }
            let h0 = stage_plane_upload(
                gpu,
                pool,
                graph,
                PlaneUploadSpec {
                    width: planes[0].width,
                    height: planes[0].height,
                    format: r_fmt,
                    packing: PlanePacking::Direct { src_row_bytes: planes[0].row_bytes },
                    src_data: planes[0].data,
                    label: "media-plane-0",
                },
            )?;
            let h1 = stage_plane_upload(
                gpu,
                pool,
                graph,
                PlaneUploadSpec {
                    width: planes[1].width,
                    height: planes[1].height,
                    format: r_fmt,
                    packing: PlanePacking::Direct { src_row_bytes: planes[1].row_bytes },
                    src_data: planes[1].data,
                    label: "media-plane-1",
                },
            )?;
            let h2 = stage_plane_upload(
                gpu,
                pool,
                graph,
                PlaneUploadSpec {
                    width: planes[2].width,
                    height: planes[2].height,
                    format: r_fmt,
                    packing: PlanePacking::Direct { src_row_bytes: planes[2].row_bytes },
                    src_data: planes[2].data,
                    label: "media-plane-2",
                },
            )?;
            (h0, h1, h2)
        }
        PlaneLayoutKind::SemiPlanar2 => {
            if planes.len() < 2 {
                return Err(GpuError::InvalidGraph(format!(
                    "semi-planar format expected 2 planes, got {}",
                    planes.len()
                )));
            }
            let h0 = stage_plane_upload(
                gpu,
                pool,
                graph,
                PlaneUploadSpec {
                    width: planes[0].width,
                    height: planes[0].height,
                    format: r_fmt,
                    packing: PlanePacking::Direct { src_row_bytes: planes[0].row_bytes },
                    src_data: planes[0].data,
                    label: "media-plane-y",
                },
            )?;
            let h1 = stage_plane_upload(
                gpu,
                pool,
                graph,
                PlaneUploadSpec {
                    width: planes[1].width,
                    height: planes[1].height,
                    format: rg_fmt,
                    packing: PlanePacking::Direct { src_row_bytes: planes[1].row_bytes },
                    src_data: planes[1].data,
                    label: "media-plane-uv",
                },
            )?;
            let h2 = stage_dummy_plane(gpu, pool, graph, "media-dummy-p2")?;
            (h0, h1, h2)
        }
        PlaneLayoutKind::PackedRgb3 | PlaneLayoutKind::PackedRgba4 => {
            let packing = match (desc.format.layout, is_16) {
                (PlaneLayoutKind::PackedRgb3, false) => {
                    PlanePacking::ExpandRgb8ToRgba8 { src_row_bytes: planes[0].row_bytes }
                }
                (PlaneLayoutKind::PackedRgb3, true) => {
                    PlanePacking::ExpandRgb16ToRgba16 { src_row_bytes: planes[0].row_bytes }
                }
                _ => PlanePacking::Direct { src_row_bytes: planes[0].row_bytes },
            };
            let h0 = stage_plane_upload(
                gpu,
                pool,
                graph,
                PlaneUploadSpec {
                    width: planes[0].width,
                    height: planes[0].height,
                    format: rgba_fmt,
                    packing,
                    src_data: planes[0].data,
                    label: "media-packed-rgba",
                },
            )?;
            let h1 = stage_dummy_plane(gpu, pool, graph, "media-dummy-p1")?;
            let h2 = stage_dummy_plane(gpu, pool, graph, "media-dummy-p2")?;
            (h0, h1, h2)
        }
    };

    *frames_copied_cpu = frames_copied_cpu.saturating_add(1);
    enqueue_yuv_compute_passes(
        graph,
        desc,
        BindingResourceDesc::PoolSampledTexture(h0),
        BindingResourceDesc::PoolSampledTexture(h1),
        BindingResourceDesc::PoolSampledTexture(h2),
        target,
    )
}

/// Bind an already-decoded Path A zero-copy hardware surface (or fall back to Path B CPU
/// staging if `frame.is_gpu_surface == false`) and enqueue `yuv_to_rgb.wgsl` + `csc.wgsl`.
#[allow(clippy::too_many_arguments)]
pub fn enqueue_gpu_frame_to_working_rgb(
    gpu: &GpuDevice,
    pool: &mut TexturePool,
    graph: &mut RenderGraph,
    desc: &YuvFrameDesc,
    frame: &GpuDecodedVideoFrame,
    target: &WorkingColorTarget<'_>,
    frames_copied_cpu: &mut u64,
) -> Result<VirtualImageId, GpuError> {
    if !frame.is_gpu_surface {
        let planes = extract_decoded_planes(&frame.cpu_frame).map_err(GpuError::InvalidGraph)?;
        return enqueue_planes_to_working_rgb(
            gpu,
            pool,
            graph,
            desc,
            &planes,
            target,
            frames_copied_cpu,
        );
    }

    let surface = match frame.backend_kind {
        1 => {
            let owner = frame
                .dx12_lease
                .clone()
                .ok_or_else(|| GpuError::Interop("missing dx12_lease on GPU frame".to_owned()))?;
            GpuDecodedSurface::Dx12 {
                resource_ptr: frame.d3d12_resource,
                subresource_index: frame.d3d12_subresource,
                fence_ptr: frame.d3d12_fence,
                fence_value: frame.d3d12_fence_value,
                dxgi_format: frame.dxgi_format,
                width: frame.cpu_frame.width,
                height: frame.cpu_frame.height,
                sw_pix_fmt: frame.sw_pix_fmt.clone(),
                owner,
            }
        }
        2 => {
            let lease = frame
                .vk_lease
                .clone()
                .ok_or_else(|| GpuError::Interop("missing vk_lease on GPU frame".to_owned()))?;
            GpuDecodedSurface::Vulkan {
                frame_ops: Arc::new(FfiVulkanFrameOps(lease)),
                width: frame.cpu_frame.width,
                height: frame.cpu_frame.height,
                sw_pix_fmt: frame.sw_pix_fmt.clone(),
            }
        }
        other => {
            return Err(GpuError::Interop(format!("unsupported GPU surface backend {other}")));
        }
    };

    let imported = gpu.import_decoded_gpu_frame(&surface)?;
    graph.add_external_submit_guard(Arc::clone(&imported.submit_guard));

    let b0 = BindingResourceDesc::ExternalSampledView(Arc::clone(&imported.plane0));
    let b1 = BindingResourceDesc::ExternalSampledView(Arc::clone(&imported.plane1));
    let b2 = match &imported.plane2 {
        Some(v2) => BindingResourceDesc::ExternalSampledView(Arc::clone(v2)),
        None => {
            // Acquire a zero-upload 1x1 dummy texture from `pool` so `frames_copied_cpu` stays 0.
            let dummy = pool.acquire(
                gpu,
                TextureKey::plane(1, 1, wgpu::TextureFormat::R8Unorm),
                "media-dummy-p2",
            )?;
            BindingResourceDesc::PoolSampledTexture(dummy)
        }
    };

    enqueue_yuv_compute_passes(graph, desc, b0, b1, b2, target)
}

/// Convert [`DecodedCodecGpuPlanes`] (produced on GPU by `prores_dequant`/`dnx_dequant` +
/// `idct8x8.wgsl`) into scene-linear working-space `Rgba32Float` without any CPU pixel copy.
pub fn enqueue_codec_planes_to_working_rgb(
    graph: &mut RenderGraph,
    planes: &DecodedCodecGpuPlanes,
    probe: &ProbeResult,
    target: &WorkingColorTarget<'_>,
) -> Result<VirtualImageId, GpuError> {
    let sub444 = planes.chroma_width == planes.width && planes.chroma_height == planes.height;
    let sub420 = planes.chroma_width < planes.width && planes.chroma_height < planes.height;
    let pix_fmt = match (sub444, sub420, planes.bit_depth) {
        (true, _, 12) => "yuv444p12le",
        (true, _, 10) => "yuv444p10le",
        (true, _, _) => "yuv444p",
        (false, true, 10) => "yuv420p10le",
        (false, true, _) => "yuv420p",
        (false, false, 12) => "yuv422p12le",
        (false, false, 10) => "yuv422p10le",
        (false, false, _) => "yuv422p",
    };
    let desc = YuvFrameDesc::from_stream_tags(StreamColorTags {
        width: planes.width,
        height: planes.height,
        pixel_format: pix_fmt,
        bit_depth: planes.bit_depth,
        color_matrix: &probe.color_matrix,
        color_range: &probe.color_range,
        color_primaries: &probe.color_primaries,
        color_transfer: &probe.color_transfer,
        chroma_location: "left",
        input_color_space: "",
    })
    .map_err(GpuError::InvalidGraph)?;

    enqueue_yuv_compute_passes(
        graph,
        &desc,
        BindingResourceDesc::PoolSampledTexture(planes.y),
        BindingResourceDesc::PoolSampledTexture(planes.cb),
        BindingResourceDesc::PoolSampledTexture(planes.cr),
        target,
    )
}

/// Enqueue `yuv_to_rgb.wgsl` + optional input `csc.wgsl` on `graph` from already-populated Y/Cb/Cr
/// texture resources (`M2-04`, `M2-12`, `M2-13`).
pub fn enqueue_yuv_compute_passes(
    graph: &mut RenderGraph,
    desc: &YuvFrameDesc,
    plane0: BindingResourceDesc,
    plane1: BindingResourceDesc,
    plane2: BindingResourceDesc,
    target: &WorkingColorTarget<'_>,
) -> Result<VirtualImageId, GpuError> {
    let signal_img =
        graph.create_image(ImageDesc::rgba32f(desc.width, desc.height, "yuv_signal"))?;
    let u = desc.to_wgsl_uniforms();
    let uniform = YuvToRgbUniformGpu {
        dims: u.dims,
        chroma: u.chroma,
        range_y: u.range_y,
        mode: u.mode,
        luma_k: u.luma_k,
    };
    let dispatch = [desc.width.div_ceil(8), desc.height.div_ceil(8), 1];
    graph.add_compute_pass(ComputePassDesc {
        name: "yuv_to_rgb".to_owned(),
        shader_path: "color/yuv_to_rgb.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch,
        bindings: vec![
            PassBindingDesc { group: 0, binding: 0, resource: plane0 },
            PassBindingDesc { group: 0, binding: 1, resource: plane1 },
            PassBindingDesc { group: 0, binding: 2, resource: plane2 },
            PassBindingDesc {
                group: 0,
                binding: 3,
                resource: BindingResourceDesc::StorageWriteTexture(signal_img),
            },
            PassBindingDesc {
                group: 1,
                binding: 0,
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&uniform).to_vec()),
            },
        ],
    })?;

    if target.dst_primaries.is_none() && target.out_transfer == desc.in_transfer {
        return Ok(signal_img);
    }

    let mat = match target.dst_primaries {
        Some(dst) => gamut::conversion(&desc.src_primaries, dst),
        None => DMat3::IDENTITY,
    };
    let working_img =
        graph.create_image(ImageDesc::rgba32f(desc.width, desc.height, "working_rgb"))?;
    let csc = InputCscUniformGpu {
        m0: [mat.row(0).x as f32, mat.row(0).y as f32, mat.row(0).z as f32, 0.0],
        m1: [mat.row(1).x as f32, mat.row(1).y as f32, mat.row(1).z as f32, 0.0],
        m2: [mat.row(2).x as f32, mat.row(2).y as f32, mat.row(2).z as f32, 0.0],
        tf: [
            desc.in_transfer.shader_id() as f32,
            target.out_transfer.shader_id() as f32,
            0.0,
            target.ref_white_nits as f32,
        ],
        mode: [0.0; 4],
    };
    graph.add_compute_pass(ComputePassDesc {
        name: "input_csc".to_owned(),
        shader_path: "color/csc.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch,
        bindings: vec![
            PassBindingDesc {
                group: 0,
                binding: 0,
                resource: BindingResourceDesc::SampledTexture(signal_img),
            },
            PassBindingDesc {
                group: 0,
                binding: 1,
                resource: BindingResourceDesc::StorageWriteTexture(working_img),
            },
            PassBindingDesc {
                group: 1,
                binding: 0,
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&csc).to_vec()),
            },
        ],
    })?;
    Ok(working_img)
}

fn stage_dummy_plane(
    gpu: &GpuDevice,
    pool: &mut TexturePool,
    graph: &mut RenderGraph,
    label: &str,
) -> Result<umbra_gpu::pool::TextureHandle, GpuError> {
    const ZERO: [u8; 1] = [0];
    stage_plane_upload(
        gpu,
        pool,
        graph,
        PlaneUploadSpec {
            width: 1,
            height: 1,
            format: wgpu::TextureFormat::R8Unorm,
            packing: PlanePacking::Direct { src_row_bytes: 1 },
            src_data: &ZERO,
            label,
        },
    )
}

/// Convert planes into working-space `Rgba32Float` pixels on the GPU in one submit.
pub fn convert_planes_gpu_working(
    gpu: &GpuDevice,
    pool: &mut TexturePool,
    shaders: &mut ShaderCache,
    desc: &YuvFrameDesc,
    planes: &[PlaneDataRef<'_>],
    target: &WorkingColorTarget<'_>,
    frames_copied_cpu: &mut u64,
) -> Result<Vec<[f32; 4]>, GpuError> {
    let mut graph = RenderGraph::new();
    pool.begin_frame();
    let out_id = enqueue_planes_to_working_rgb(
        gpu,
        pool,
        &mut graph,
        desc,
        planes,
        target,
        frames_copied_cpu,
    );
    let out_id = match out_id {
        Ok(id) => id,
        Err(e) => {
            pool.end_frame();
            return Err(e);
        }
    };
    let res = graph.execute_and_readback_rgba32f(gpu, pool, shaders, out_id);
    pool.end_frame();
    res
}

/// CPU oracle equivalent for [`convert_planes_gpu_working`].
pub fn convert_planes_cpu_working(
    desc: &YuvFrameDesc,
    planes: &[PlaneDataRef<'_>],
    target: &WorkingColorTarget<'_>,
) -> Result<Vec<[f32; 4]>, String> {
    cpu_yuv_to_working_rgba32f(
        desc,
        planes,
        target.dst_primaries,
        target.out_transfer,
        target.ref_white_nits,
    )
}

/// Convert scene-linear UWG `Rgba32Float` frame pixels to Rec.709 BT.1886 8-bit PNG (same pipeline as `render_ref.rs`).
#[must_use]
pub fn uwg_linear_to_rec709_png(
    width: u32,
    height: u32,
    pixels: &[[f32; 4]],
) -> ImageBuffer<Rgba<u8>, Vec<u8>> {
    let to_rec709 = gamut::conversion(&gamut::UMBRA_WIDE_GAMUT, &gamut::REC709);
    let mut img = ImageBuffer::new(width, height);
    for (idx, px) in pixels.iter().enumerate() {
        let x = (idx as u32) % width;
        let y = (idx as u32) / width;
        let lin = to_rec709 * DVec3::new(f64::from(px[0]), f64::from(px[1]), f64::from(px[2]));
        let r = (bt1886::encode(lin.x.clamp(0.0, 1.0)) * 255.0).round() as u8;
        let g = (bt1886::encode(lin.y.clamp(0.0, 1.0)) * 255.0).round() as u8;
        let b = (bt1886::encode(lin.z.clamp(0.0, 1.0)) * 255.0).round() as u8;
        let a = (f64::from(px[3]).clamp(0.0, 1.0) * 255.0).round() as u8;
        img.put_pixel(x, y, Rgba([r, g, b, a]));
    }
    img
}

/// Compute maximum relative component error `|gpu - cpu| / max(|cpu|, 1e-3)` across RGBA32F frames.
#[must_use]
pub fn max_relative_rgba32f_diff(gpu: &[[f32; 4]], cpu: &[[f32; 4]]) -> (f64, usize) {
    let mut worst = 0.0_f64;
    let mut worst_idx = 0usize;
    for (idx, (g, c)) in gpu.iter().zip(cpu.iter()).enumerate() {
        for ch in 0..4 {
            let gf = f64::from(g[ch]);
            let cf = f64::from(c[ch]);
            let rel = (gf - cf).abs() / cf.abs().max(1e-3);
            if rel > worst {
                worst = rel;
                worst_idx = idx;
            }
        }
    }
    (worst, worst_idx)
}

/// Create the shared FFmpeg [`SharedHwDevice`] anchored to `gpu`'s live D3D12/Vulkan device (`ARCH §9.4`).
pub fn create_shared_hw_device(gpu: &GpuDevice) -> Result<SharedHwDevice, String> {
    let d = gpu.shared_device_desc();
    let ffi_desc = FfiSharedDeviceDesc {
        backend_kind: d.backend_kind,
        adapter_vendor_id: d.adapter_vendor_id,
        adapter_device_id: d.adapter_device_id,
        adapter_luid: d.adapter_luid,
        d3d12_device: d.d3d12_device,
        d3d12_queue: d.d3d12_queue,
        vk_instance: d.vk_instance,
        vk_physical_device: d.vk_physical_device,
        vk_device: d.vk_device,
        vk_get_instance_proc_addr: d.vk_get_instance_proc_addr,
        vk_graphics_queue_family: d.vk_graphics_queue_family,
        vk_graphics_queue_index: d.vk_graphics_queue_index,
        vk_inst_extensions: d.vk_inst_extensions.clone(),
        vk_dev_extensions: d.vk_dev_extensions.clone(),
        vk_queue_families: d
            .vk_queue_families
            .iter()
            .map(|q| FfiVulkanQueueFamily {
                index: q.index,
                queue_count: q.queue_count,
                flags: q.flags,
                video_caps: q.video_caps,
            })
            .collect(),
    };
    SharedHwDevice::create(&ffi_desc).map_err(|e| e.to_string())
}

#[derive(Debug)]
struct FfiVulkanFrameOps(Arc<VulkanFrameLease>);

fn to_gpu_vk_snapshot(s: FfiVulkanFrameSnapshot) -> VulkanFrameSnapshot {
    VulkanFrameSnapshot {
        vk_images: s.vk_images,
        vk_layouts: s.vk_layouts,
        vk_sems: s.vk_sems,
        vk_sem_values: s.vk_sem_values,
        vk_queue_families: s.vk_queue_families,
        vk_formats: s.vk_formats,
        num_images: s.num_images,
    }
}

impl VulkanFrameOps for FfiVulkanFrameOps {
    fn snapshot_unlocked(&self) -> Result<VulkanFrameSnapshot, GpuError> {
        self.0.snapshot().map(to_gpu_vk_snapshot).map_err(|e| GpuError::Interop(e.to_string()))
    }

    fn lock_frame(&self) -> Result<VulkanFrameSnapshot, GpuError> {
        self.0.lock().map(to_gpu_vk_snapshot).map_err(|e| GpuError::Interop(e.to_string()))
    }

    fn unlock_frame(&self, layouts: &[i32; 4], sem_values: &[u64; 4]) -> Result<(), GpuError> {
        self.0.unlock(*layouts, *sem_values).map_err(|e| GpuError::Interop(e.to_string()))
    }
}

/// Convert a [`GpuDecodedVideoFrame`] into working-space `Rgba32Float` pixels (`Path A` or `Path B`).
#[allow(clippy::too_many_arguments)]
pub fn convert_gpu_frame_working(
    gpu: &GpuDevice,
    pool: &mut TexturePool,
    shaders: &mut ShaderCache,
    desc: &YuvFrameDesc,
    frame: &GpuDecodedVideoFrame,
    target: &WorkingColorTarget<'_>,
    frames_copied_cpu: &mut u64,
) -> Result<Vec<[f32; 4]>, GpuError> {
    let mut graph = RenderGraph::new();
    pool.begin_frame();
    let out_id = enqueue_gpu_frame_to_working_rgb(
        gpu,
        pool,
        &mut graph,
        desc,
        frame,
        target,
        frames_copied_cpu,
    );
    let out_id = match out_id {
        Ok(id) => id,
        Err(e) => {
            pool.end_frame();
            return Err(e);
        }
    };
    let res = graph.execute_and_readback_rgba32f(gpu, pool, shaders, out_id);
    pool.end_frame();
    res
}

/// Configuration for GPU-side `Rgba32Float` -> Y'CbCr encoding (`rgb_to_yuv.wgsl`, `ARCH §9.2`).
#[derive(Debug, Clone, Copy)]
pub struct GpuYuvEncodeConfig<'a> {
    pub width: u32,
    pub height: u32,
    pub bit_depth: u8,
    pub yuv_matrix: YuvMatrix,
    pub color_range: ColorRange,
    pub src_primaries: Option<&'a Primaries>,
    pub dst_primaries: Option<&'a Primaries>,
    pub in_transfer: InputTransfer,
    pub out_transfer: InputTransfer,
    pub ref_white_nits: f64,
}

/// Stateful zero-copy GPU encode session running `csc.wgsl` + `rgb_to_yuv.wgsl` and copying
/// directly onto the hardware encoder's native GPU surfaces (`ARCH §9.2`, `M2-12`).
pub struct GpuYuvEncodeSession {
    even_w: u32,
    even_h: u32,
    bit_depth: u8,
    y_bpr: u32,
    uv_bpr: u32,
    y_buf: GpuBuffer,
    uv_buf: GpuBuffer,
    v_buf: GpuBuffer,
    csc_uniform_buf: Option<GpuBuffer>,
    csc_signal_tex: Option<GpuTexture>,
    csc_signal_view: Option<wgpu::TextureView>,
    csc_pipeline: Option<Arc<wgpu::ComputePipeline>>,
    csc_bg_layout: Option<Arc<wgpu::BindGroupLayout>>,
    csc_uniform_bg: Option<wgpu::BindGroup>,
    rgb_to_yuv_pipeline: wgpu::ComputePipeline,
    rgb_to_yuv_tex_bgl: wgpu::BindGroupLayout,
    rgb_to_yuv_uniform_bg: wgpu::BindGroup,
    rgb_to_yuv_uniform_buf: GpuBuffer,
    #[cfg(windows)]
    dx12_ring: Vec<Dx12SharedEncodeSurface>,
    #[cfg(windows)]
    dx12_waiters: Vec<Option<mpsc::Receiver<()>>>,
    #[cfg(windows)]
    dx12_cursor: usize,
    shared_hw: Option<SharedHwDevice>,
}

impl std::fmt::Debug for GpuYuvEncodeSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuYuvEncodeSession")
            .field("even_w", &self.even_w)
            .field("even_h", &self.even_h)
            .field("bit_depth", &self.bit_depth)
            .field("y_bpr", &self.y_bpr)
            .field("uv_bpr", &self.uv_bpr)
            .finish_non_exhaustive()
    }
}

impl GpuYuvEncodeSession {
    /// Allocate GPU staging buffers, compile `rgb_to_yuv.wgsl` (and `csc.wgsl` if needed), and prepare encoding.
    pub fn new(
        gpu: &GpuDevice,
        shared_hw: Option<&SharedHwDevice>,
        shaders: &mut ShaderCache,
        cfg: &GpuYuvEncodeConfig<'_>,
    ) -> Result<Self, GpuError> {
        let device = gpu.device();
        let even_w = cfg.width.max(2).next_multiple_of(2);
        let even_h = cfg.height.max(2).next_multiple_of(2);
        let bit_depth = if cfg.bit_depth > 8 { 10 } else { 8 };
        let is_16 = bit_depth > 8;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let y_bpr = (even_w * if is_16 { 2 } else { 1 }).div_ceil(align) * align;
        let uv_bpr = ((even_w / 2) * if is_16 { 4 } else { 2 }).div_ceil(align) * align;

        let y_bytes = u64::from(y_bpr) * u64::from(even_h);
        let uv_bytes = u64::from(uv_bpr) * u64::from(even_h / 2);
        let storage_usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC;

        let y_buf = gpu.alloc_buffer(
            MemPool::Codec,
            &wgpu::BufferDescriptor {
                label: Some("umbra-enc-y-buf"),
                size: y_bytes,
                usage: storage_usage,
                mapped_at_creation: false,
            },
        );
        let uv_buf = gpu.alloc_buffer(
            MemPool::Codec,
            &wgpu::BufferDescriptor {
                label: Some("umbra-enc-uv-buf"),
                size: uv_bytes,
                usage: storage_usage,
                mapped_at_creation: false,
            },
        );
        let v_buf = gpu.alloc_buffer(
            MemPool::Codec,
            &wgpu::BufferDescriptor {
                label: Some("umbra-enc-v-dummy-buf"),
                size: 16,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            },
        );

        let need_csc = cfg.in_transfer != cfg.out_transfer
            || match (cfg.src_primaries, cfg.dst_primaries) {
                (Some(s), Some(d)) => s != d,
                (None, None) => false,
                _ => true,
            };

        let (
            csc_uniform_buf,
            csc_signal_tex,
            csc_signal_view,
            csc_pipeline,
            csc_bg_layout,
            csc_uniform_bg,
        ) = if need_csc {
            use umbra_gpu::shader_cache::{BindingKind, LayoutEntryKey};
            let layout_key = vec![
                vec![
                    LayoutEntryKey { binding: 0, kind: BindingKind::SampledTexture2d },
                    LayoutEntryKey { binding: 1, kind: BindingKind::StorageWriteRgba32f },
                ],
                vec![LayoutEntryKey { binding: 0, kind: BindingKind::UniformBuffer }],
            ];
            let (pipe, bgls) = shaders.get_or_create_compute_pipeline(
                device,
                "color/csc.wgsl",
                "cs_main",
                &layout_key,
            )?;
            let mat = match (cfg.src_primaries, cfg.dst_primaries) {
                (Some(s), Some(d)) => gamut::conversion(s, d),
                _ => DMat3::IDENTITY,
            };
            let csc_uni = InputCscUniformGpu {
                m0: [mat.row(0).x as f32, mat.row(0).y as f32, mat.row(0).z as f32, 0.0],
                m1: [mat.row(1).x as f32, mat.row(1).y as f32, mat.row(1).z as f32, 0.0],
                m2: [mat.row(2).x as f32, mat.row(2).y as f32, mat.row(2).z as f32, 0.0],
                tf: [
                    cfg.in_transfer.shader_id() as f32,
                    cfg.out_transfer.shader_id() as f32,
                    0.0,
                    cfg.ref_white_nits as f32,
                ],
                mode: [0.0; 4],
            };
            let ubuf = gpu.alloc_buffer(
                MemPool::Codec,
                &wgpu::BufferDescriptor {
                    label: Some("umbra-enc-csc-uni"),
                    size: std::mem::size_of::<InputCscUniformGpu>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
            gpu.queue().write_buffer(&ubuf, 0, bytemuck::bytes_of(&csc_uni));
            let ubg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("umbra-enc-csc-ubg"),
                layout: &bgls[1],
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: ubuf.as_entire_binding() }],
            });
            let tex = gpu.alloc_texture(
                MemPool::Codec,
                &wgpu::TextureDescriptor {
                    label: Some("umbra-enc-csc-signal"),
                    size: wgpu::Extent3d {
                        width: even_w,
                        height: even_h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba32Float,
                    usage: wgpu::TextureUsages::STORAGE_BINDING
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
            );
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            (Some(ubuf), Some(tex), Some(view), Some(pipe), Some(Arc::clone(&bgls[0])), Some(ubg))
        } else {
            (None, None, None, None, None, None)
        };

        let (_, module) = shaders.get_or_compile_module(device, "color/rgb_to_yuv.wgsl")?;
        let rgb_to_yuv_tex_bgl =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("umbra-rgb-to-yuv-bgl0"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: false },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: false },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: false },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                ],
            });
        let uniform_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("umbra-rgb-to-yuv-bgl1"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("umbra-rgb-to-yuv-pl"),
            bind_group_layouts: &[Some(&rgb_to_yuv_tex_bgl), Some(&uniform_bgl)],
            immediate_size: 0,
        });
        let rgb_to_yuv_pipeline =
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("color/rgb_to_yuv.wgsl"),
                layout: Some(&pl),
                module: &module,
                entry_point: Some("cs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            });

        let scale_n = f32::from(1u16 << (u32::from(bit_depth) - 8));
        let max_code = ((1u32 << u32::from(bit_depth)) - 1) as f32;
        let quant = match cfg.color_range {
            ColorRange::Video => {
                [16.0 * scale_n, 219.0 * scale_n, 128.0 * scale_n, 224.0 * scale_n]
            }
            ColorRange::Full => {
                [0.0, max_code, (1u32 << (u32::from(bit_depth) - 1)) as f32, max_code]
            }
        };
        let lw = cfg.yuv_matrix.luma_weights();
        let params = RgbToYuvUniformGpu {
            dims: [even_w, even_h, even_w / 2, even_h / 2],
            layout_stride: [y_bpr / 4, uv_bpr / 4, 1, u32::from(bit_depth)],
            mode: [2, 2, 1, if bit_depth == 10 { 6 } else { 0 }],
            quant,
            luma_k: [lw.kr, lw.kg, lw.kb, max_code],
        };
        let rgb_to_yuv_uniform_buf = gpu.alloc_buffer(
            MemPool::Codec,
            &wgpu::BufferDescriptor {
                label: Some("umbra-enc-yuv-uni"),
                size: std::mem::size_of::<RgbToYuvUniformGpu>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        );
        gpu.queue().write_buffer(&rgb_to_yuv_uniform_buf, 0, bytemuck::bytes_of(&params));
        let rgb_to_yuv_uniform_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("umbra-enc-yuv-ubg"),
            layout: &uniform_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: rgb_to_yuv_uniform_buf.as_entire_binding(),
            }],
        });

        Ok(Self {
            even_w,
            even_h,
            bit_depth,
            y_bpr,
            uv_bpr,
            y_buf,
            uv_buf,
            v_buf,
            csc_uniform_buf,
            csc_signal_tex,
            csc_signal_view,
            csc_pipeline,
            csc_bg_layout,
            csc_uniform_bg,
            rgb_to_yuv_pipeline,
            rgb_to_yuv_tex_bgl,
            rgb_to_yuv_uniform_bg,
            rgb_to_yuv_uniform_buf,
            #[cfg(windows)]
            dx12_ring: Vec::new(),
            #[cfg(windows)]
            dx12_waiters: Vec::new(),
            #[cfg(windows)]
            dx12_cursor: 0,
            shared_hw: shared_hw.cloned(),
        })
    }

    /// Encode `src_view` (`Rgba32Float`) directly into `writer` with 0 CPU pixel copies on hardware GPUs.
    pub fn encode_view(
        &mut self,
        gpu: &GpuDevice,
        src_view: &wgpu::TextureView,
        writer: &mut MediaWriter,
        allow_cpu_fallback: bool,
        frames_copied_cpu: &mut u64,
    ) -> Result<(), GpuError> {
        let _ = (&self.csc_uniform_buf, &self.csc_signal_tex, &self.rgb_to_yuv_uniform_buf);
        let device = gpu.device();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("umbra-gpu-encode-yuv"),
        });

        let yuv_input_view: &wgpu::TextureView =
            if let (Some(pipe), Some(bgl), Some(ubg), Some(sig_view)) = (
                &self.csc_pipeline,
                &self.csc_bg_layout,
                &self.csc_uniform_bg,
                &self.csc_signal_view,
            ) {
                let bg0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("umbra-enc-csc-bg0"),
                    layout: bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(src_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(sig_view),
                        },
                    ],
                });
                let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("encode_csc"),
                    timestamp_writes: None,
                });
                cpass.set_pipeline(pipe);
                cpass.set_bind_group(0, &bg0, &[]);
                cpass.set_bind_group(1, ubg, &[]);
                cpass.dispatch_workgroups(self.even_w.div_ceil(8), self.even_h.div_ceil(8), 1);
                sig_view
            } else {
                src_view
            };

        let yuv_bg0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("umbra-enc-yuv-bg0"),
            layout: &self.rgb_to_yuv_tex_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(yuv_input_view),
                },
                wgpu::BindGroupEntry { binding: 1, resource: self.y_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: self.uv_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: self.v_buf.as_entire_binding() },
            ],
        });
        let y_px_per_word = if self.bit_depth <= 8 { 4 } else { 2 };
        let max_y_words = self.even_w.div_ceil(y_px_per_word);
        let cw = self.even_w / 2;
        let max_uv_words = if self.bit_depth <= 8 { cw.div_ceil(2) } else { cw };
        {
            let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rgb_to_yuv"),
                timestamp_writes: None,
            });
            cpass.set_pipeline(&self.rgb_to_yuv_pipeline);
            cpass.set_bind_group(0, &yuv_bg0, &[]);
            cpass.set_bind_group(1, &self.rgb_to_yuv_uniform_bg, &[]);
            cpass.dispatch_workgroups(
                max_y_words.max(max_uv_words).div_ceil(8),
                self.even_h.div_ceil(8),
                1,
            );
        }

        let backend = gpu.shared_device_desc().backend();
        if writer.accepts_gpu_encode_surfaces() {
            #[cfg(windows)]
            if backend == InteropBackend::Dx12 {
                if self.dx12_ring.is_empty() {
                    let sh = self.shared_hw.as_ref().ok_or_else(|| {
                        GpuError::Interop(
                            "DX12 zero-copy encode requires SharedHwDevice on GpuYuvEncodeSession::new"
                                .to_owned(),
                        )
                    })?;
                    for _ in 0..4 {
                        let (res_nt_handle, fence_nt_handle, _) = sh
                            .create_d3d11_shared_encode_handles(
                                self.even_w,
                                self.even_h,
                                self.bit_depth,
                            )
                            .map_err(|e| GpuError::Interop(e.to_string()))?;
                        self.dx12_ring.push(dx12::open_shared_encode_surface(
                            gpu,
                            dx12::Dx12SharedEncodeHandles {
                                res_nt_handle,
                                fence_nt_handle,
                                width: self.even_w,
                                height: self.even_h,
                                bit_depth: self.bit_depth,
                            },
                        )?);
                        self.dx12_waiters.push(None);
                    }
                }
                let idx = self.dx12_cursor % self.dx12_ring.len();
                self.dx12_cursor = self.dx12_cursor.wrapping_add(1);
                if let Some(rx) = self.dx12_waiters[idx].take() {
                    let _ = device.poll(wgpu::PollType::wait_indefinitely());
                    let _ = rx.recv();
                }

                let slot = &mut self.dx12_ring[idx];
                slot.signal_fence_value = slot.signal_fence_value.saturating_add(1);
                encoder.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: &self.y_buf,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(self.y_bpr),
                            rows_per_image: Some(self.even_h),
                        },
                    },
                    slot.y_texture.as_image_copy(),
                    wgpu::Extent3d {
                        width: self.even_w,
                        height: self.even_h,
                        depth_or_array_layers: 1,
                    },
                );
                encoder.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: &self.uv_buf,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(self.uv_bpr),
                            rows_per_image: Some(self.even_h / 2),
                        },
                    },
                    slot.uv_texture.as_image_copy(),
                    wgpu::Extent3d {
                        width: self.even_w / 2,
                        height: self.even_h / 2,
                        depth_or_array_layers: 1,
                    },
                );

                dx12::stage_signal_shared_fence(gpu, slot.raw_fence_ptr, slot.signal_fence_value)?;
                gpu.queue().submit(std::iter::once(encoder.finish()));
                let (tx, rx) = mpsc::channel();
                gpu.queue().on_submitted_work_done(move || {
                    let _ = tx.send(());
                });
                self.dx12_waiters[idx] = Some(rx);

                writer
                    .write_video_gpu_dx12_shared(
                        slot.resource_nt_handle,
                        slot.fence_nt_handle,
                        slot.signal_fence_value,
                        self.even_w,
                        self.even_h,
                        slot.dxgi_format,
                    )
                    .map_err(|e| GpuError::Interop(e.to_string()))?;
                return Ok(());
            }

            if backend == InteropBackend::Vulkan {
                let lease = writer
                    .acquire_vulkan_encode_frame()
                    .map_err(|e| GpuError::Interop(e.to_string()))?;
                gpu.queue().submit(std::iter::once(encoder.finish()));
                let ops: Arc<dyn VulkanFrameOps> = Arc::new(FfiVulkanFrameOps(Arc::clone(&lease)));
                vulkan::copy_buffers_to_vk_encode_frame(
                    gpu,
                    vulkan::VulkanEncodeCopyDesc {
                        y_buffer: &self.y_buf,
                        y_bytes_per_row: self.y_bpr,
                        uv_buffer: Some((&self.uv_buf, self.uv_bpr)),
                        width: self.even_w,
                        height: self.even_h,
                        bit_depth: self.bit_depth,
                    },
                    &ops,
                )?;
                writer
                    .submit_vulkan_encode_frame(&lease)
                    .map_err(|e| GpuError::Interop(e.to_string()))?;
                return Ok(());
            }
        }

        if !allow_cpu_fallback {
            return Err(GpuError::Interop(
                "encoder requires CPU readback fallback while zero-copy-only mode is active"
                    .to_owned(),
            ));
        }

        let y_bytes = self.y_buf.size();
        let uv_bytes = self.uv_buf.size();
        let y_map = gpu.alloc_buffer(
            MemPool::Staging,
            &wgpu::BufferDescriptor {
                label: Some("umbra-enc-y-readback"),
                size: y_bytes,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            },
        );
        let uv_map = gpu.alloc_buffer(
            MemPool::Staging,
            &wgpu::BufferDescriptor {
                label: Some("umbra-enc-uv-readback"),
                size: uv_bytes,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            },
        );
        encoder.copy_buffer_to_buffer(&self.y_buf, 0, &y_map, 0, y_bytes);
        encoder.copy_buffer_to_buffer(&self.uv_buf, 0, &uv_map, 0, uv_bytes);
        gpu.queue().submit(std::iter::once(encoder.finish()));

        let (tx_y, rx_y) = mpsc::channel();
        let (tx_uv, rx_uv) = mpsc::channel();
        y_map.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx_y.send(r);
        });
        uv_map.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx_uv.send(r);
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| GpuError::Readback(format!("encode readback poll: {e}")))?;
        rx_y.recv()
            .map_err(|e| GpuError::Readback(e.to_string()))?
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        rx_uv
            .recv()
            .map_err(|e| GpuError::Readback(e.to_string()))?
            .map_err(|e| GpuError::Readback(e.to_string()))?;

        let y_src =
            y_map.slice(..).get_mapped_range().map_err(|e| GpuError::Readback(e.to_string()))?;
        let uv_src =
            uv_map.slice(..).get_mapped_range().map_err(|e| GpuError::Readback(e.to_string()))?;
        let y_tight_row = (self.even_w * if self.bit_depth > 8 { 2 } else { 1 }) as usize;
        let uv_tight_row = ((self.even_w / 2) * if self.bit_depth > 8 { 4 } else { 2 }) as usize;
        let y_plane_bytes = y_tight_row * self.even_h as usize;
        let uv_plane_bytes = uv_tight_row * (self.even_h / 2) as usize;
        let mut packed = Vec::with_capacity(y_plane_bytes + uv_plane_bytes);
        for row in 0..self.even_h as usize {
            let off = row * self.y_bpr as usize;
            packed.extend_from_slice(&y_src[off..off + y_tight_row]);
        }
        for row in 0..(self.even_h / 2) as usize {
            let off = row * self.uv_bpr as usize;
            packed.extend_from_slice(&uv_src[off..off + uv_tight_row]);
        }
        drop(y_src);
        drop(uv_src);
        y_map.unmap();
        uv_map.unmap();

        *frames_copied_cpu = frames_copied_cpu.saturating_add(1);
        let planes = [
            FramePlane {
                offset: 0,
                row_bytes: y_tight_row as u32,
                width: self.even_w,
                height: self.even_h,
            },
            FramePlane {
                offset: y_plane_bytes as u32,
                row_bytes: uv_tight_row as u32,
                width: self.even_w / 2,
                height: self.even_h / 2,
            },
        ];
        let pix_fmt = if self.bit_depth > 8 { "p010le" } else { "nv12" };
        writer
            .write_video_frame(self.even_w, self.even_h, pix_fmt, &planes, &packed)
            .map_err(|e| GpuError::Interop(e.to_string()))
    }
}
