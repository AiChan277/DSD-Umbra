//! GPU render-graph pass emitters for the Stage page (`SPEC_STAGE_PAGE.md` §12).
//!
//! Shared across M6-02 (multiplane projection + DOF), M6-04/05 (penumbra + diffuser),
//! M6-06 (fog, god rays, bloom/halation), M6-07 (keying + light wrap), and M6-09
//! (full Stage clip rendering through the Edit timeline).

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use umbra_gpu::device::GpuDevice;
use umbra_gpu::error::GpuError;
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph, VirtualImageId,
};
use umbra_gpu::memory::MemPool;
use umbra_gpu::wgpu;
use umbra_stage::camera::{LayerFilter, pack_homography_uniform};
use umbra_stage::glam::Mat3;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct LayerXfUniform {
    pub rows: [[f32; 4]; 5],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct DofUniform {
    pub a: [f32; 4],
    pub b: [f32; 4],
}

/// Upload an `RGBA32F` CPU buffer into a GPU texture tracked by `MemoryLedger` (HR-14)
/// and return its `Arc<wgpu::TextureView>`.
#[must_use]
pub fn upload_rgba32f_view(
    gpu: &GpuDevice,
    label: &str,
    width: u32,
    height: u32,
    pixels: &[[f32; 4]],
) -> Arc<wgpu::TextureView> {
    let w = width.max(1);
    let h = height.max(1);
    let tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
    );
    gpu.queue().write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(pixels),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 16),
            rows_per_image: Some(h),
        },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    Arc::new(tex.create_view(&wgpu::TextureViewDescriptor::default()))
}

/// Emit `compositing/layer_transform.wgsl` projecting a planar layer via inverse homography `inv_h`.
pub fn emit_layer_project(
    graph: &mut RenderGraph,
    name: String,
    src: BindingResourceDesc,
    dst_dims: [u32; 2],
    inv_h: Mat3,
    filter: LayerFilter,
) -> Result<VirtualImageId, GpuError> {
    let out = graph.create_image(ImageDesc::rgba32f(dst_dims[0], dst_dims[1], name.clone()))?;
    let u = LayerXfUniform { rows: pack_homography_uniform(inv_h, filter) };
    graph.add_compute_pass(ComputePassDesc {
        name,
        shader_path: "compositing/layer_transform.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch: [dst_dims[0].div_ceil(8), dst_dims[1].div_ceil(8), 1],
        bindings: vec![
            PassBindingDesc { group: 0, binding: 0, resource: src },
            PassBindingDesc {
                group: 0,
                binding: 1,
                resource: BindingResourceDesc::StorageWriteTexture(out),
            },
            PassBindingDesc {
                group: 1,
                binding: 0,
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&u).to_vec()),
            },
            PassBindingDesc { group: 2, binding: 0, resource: BindingResourceDesc::TileInfo },
        ],
    })?;
    Ok(out)
}

/// Emit `stage/dof_bokeh.wgsl` for a planar layer (constant `coc_radius_px`) or per-pixel CoC map.
#[allow(clippy::too_many_arguments)]
pub fn emit_dof_bokeh(
    graph: &mut RenderGraph,
    name: String,
    src: BindingResourceDesc,
    coc_img: BindingResourceDesc,
    dst_dims: [u32; 2],
    coc_radius_px: f32,
    samples: u32,
    squeeze: f32,
    cats_eye: f32,
    boost_threshold: f32,
    boost_gain: f32,
) -> Result<VirtualImageId, GpuError> {
    let out = graph.create_image(ImageDesc::rgba32f(dst_dims[0], dst_dims[1], name.clone()))?;
    let u = DofUniform {
        a: [coc_radius_px, samples as f32, squeeze, cats_eye],
        b: [boost_threshold, boost_gain, 0.0, 0.0],
    };
    graph.add_compute_pass(ComputePassDesc {
        name,
        shader_path: "stage/dof_bokeh.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch: [dst_dims[0].div_ceil(8), dst_dims[1].div_ceil(8), 1],
        bindings: vec![
            PassBindingDesc { group: 0, binding: 0, resource: src },
            PassBindingDesc {
                group: 0,
                binding: 1,
                resource: BindingResourceDesc::StorageWriteTexture(out),
            },
            PassBindingDesc {
                group: 1,
                binding: 0,
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&u).to_vec()),
            },
            PassBindingDesc { group: 1, binding: 1, resource: coc_img },
        ],
    })?;
    Ok(out)
}
