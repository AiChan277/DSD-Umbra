//! GPU + CPU media plane-to-RGBA32F upload and analytic input CSC (`EMAD §7.3`, `ARCH §9.1`).
//!
//! Stages decoded video/image planes into 256-byte row-pitched staging buffers onto a
//! [`RenderGraph`], runs `shaders/color/yuv_to_rgb.wgsl` followed by `shaders/color/csc.wgsl`
//! to convert from signal `R'G'B'` into the project working colour space in a single submit,
//! and mirrors the exact pipeline in [`umbra_color::ycbcr`] as the CPU reference oracle.

use bytemuck::{Pod, Zeroable};
use image::{ImageBuffer, Rgba};
use umbra_color::gamut::{self, DMat3, DVec3, Primaries};
use umbra_color::transfer::bt1886;
use umbra_color::ycbcr::{
    InputTransfer, PlaneDataRef, PlaneLayoutKind, StreamColorTags, YuvFrameDesc,
    cpu_yuv_to_working_rgba32f,
};
use umbra_ffi::DecodedVideoFrame;
use umbra_gpu::device::GpuDevice;
use umbra_gpu::error::GpuError;
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph, VirtualImageId,
};
use umbra_gpu::pool::TexturePool;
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
            PassBindingDesc {
                group: 0,
                binding: 0,
                resource: BindingResourceDesc::PoolSampledTexture(h0),
            },
            PassBindingDesc {
                group: 0,
                binding: 1,
                resource: BindingResourceDesc::PoolSampledTexture(h1),
            },
            PassBindingDesc {
                group: 0,
                binding: 2,
                resource: BindingResourceDesc::PoolSampledTexture(h2),
            },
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

/// Compute maximum relative component error `|gpu - cpu| / max(|cpu|, 1.0)` across RGBA32F frames.
#[must_use]
pub fn max_relative_rgba32f_diff(gpu: &[[f32; 4]], cpu: &[[f32; 4]]) -> (f64, usize) {
    let mut worst = 0.0_f64;
    let mut worst_idx = 0usize;
    for (idx, (g, c)) in gpu.iter().zip(cpu.iter()).enumerate() {
        for ch in 0..4 {
            let gf = f64::from(g[ch]);
            let cf = f64::from(c[ch]);
            let rel = (gf - cf).abs() / cf.abs().max(1.0);
            if rel > worst {
                worst = rel;
                worst_idx = idx;
            }
        }
    }
    (worst, worst_idx)
}
