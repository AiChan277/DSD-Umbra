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

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct PenumbraUniform {
    pub a: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct ScreenUniform {
    pub lamp: [f32; 4],
    pub lamp_col: [f32; 4],
    pub fabric: [f32; 4],
    pub anim: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct BlendUniform {
    pub a: [f32; 4],
    pub luma_k: [f32; 4],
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

/// Emit separable Gaussian `stage/penumbra_blur.wgsl` (X then Y).
pub fn emit_penumbra_blur_separable(
    graph: &mut RenderGraph,
    name: String,
    src: BindingResourceDesc,
    dst_dims: [u32; 2],
    sigma_px: f32,
) -> Result<VirtualImageId, GpuError> {
    let u_x = PenumbraUniform { a: [sigma_px, 1.0, 0.0, 0.0] };
    let mid =
        graph.create_image(ImageDesc::rgba32f(dst_dims[0], dst_dims[1], format!("{name}_x")))?;
    graph.add_compute_pass(ComputePassDesc {
        name: format!("{name}_x"),
        shader_path: "stage/penumbra_blur.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch: [dst_dims[0].div_ceil(8), dst_dims[1].div_ceil(8), 1],
        bindings: vec![
            PassBindingDesc { group: 0, binding: 0, resource: src },
            PassBindingDesc {
                group: 0,
                binding: 1,
                resource: BindingResourceDesc::StorageWriteTexture(mid),
            },
            PassBindingDesc {
                group: 1,
                binding: 0,
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&u_x).to_vec()),
            },
        ],
    })?;
    let u_y = PenumbraUniform { a: [sigma_px, 0.0, 1.0, 0.0] };
    let out = graph.create_image(ImageDesc::rgba32f(dst_dims[0], dst_dims[1], name.clone()))?;
    graph.add_compute_pass(ComputePassDesc {
        name,
        shader_path: "stage/penumbra_blur.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch: [dst_dims[0].div_ceil(8), dst_dims[1].div_ceil(8), 1],
        bindings: vec![
            PassBindingDesc {
                group: 0,
                binding: 0,
                resource: BindingResourceDesc::SampledTextureWhole(mid),
            },
            PassBindingDesc {
                group: 0,
                binding: 1,
                resource: BindingResourceDesc::StorageWriteTexture(out),
            },
            PassBindingDesc {
                group: 1,
                binding: 0,
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&u_y).to_vec()),
            },
        ],
    })?;
    Ok(out)
}

/// Emit exact-disk `stage/penumbra_disk.wgsl` followed by diffuser Gaussian `stage/penumbra_blur.wgsl`.
pub fn emit_penumbra_disk(
    graph: &mut RenderGraph,
    name: String,
    src: BindingResourceDesc,
    dst_dims: [u32; 2],
    radius_px: f32,
    diffuser_sigma_px: f32,
    samples: u32,
) -> Result<VirtualImageId, GpuError> {
    let u = PenumbraUniform { a: [radius_px, samples as f32, 0.0, 0.0] };
    let disk =
        graph.create_image(ImageDesc::rgba32f(dst_dims[0], dst_dims[1], format!("{name}_disk")))?;
    graph.add_compute_pass(ComputePassDesc {
        name: format!("{name}_disk"),
        shader_path: "stage/penumbra_disk.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch: [dst_dims[0].div_ceil(8), dst_dims[1].div_ceil(8), 1],
        bindings: vec![
            PassBindingDesc { group: 0, binding: 0, resource: src },
            PassBindingDesc {
                group: 0,
                binding: 1,
                resource: BindingResourceDesc::StorageWriteTexture(disk),
            },
            PassBindingDesc {
                group: 1,
                binding: 0,
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&u).to_vec()),
            },
        ],
    })?;
    emit_penumbra_blur_separable(
        graph,
        name,
        BindingResourceDesc::SampledTextureWhole(disk),
        dst_dims,
        diffuser_sigma_px,
    )
}

/// Emit `stage/shadow_screen.wgsl` for one lamp leaving the audience side of the diffuser screen.
#[allow(clippy::too_many_arguments)]
pub fn emit_shadow_screen(
    graph: &mut RenderGraph,
    name: String,
    transmittance: BindingResourceDesc,
    dst_dims: [u32; 2],
    lamp_uv: [f32; 2],
    lamp_dist_heights: f32,
    intensity: f32,
    lamp_rgb: [f32; 3],
    flicker_amount: f32,
    screen_transmittance: f32,
    weave_strength: f32,
    weave_freq: f32,
    seed: u32,
    seconds: f32,
    flicker_hz: f32,
    flicker_octaves: u32,
) -> Result<VirtualImageId, GpuError> {
    let aspect = dst_dims[0] as f32 / dst_dims[1].max(1) as f32;
    let u = ScreenUniform {
        lamp: [lamp_uv[0], lamp_uv[1], lamp_dist_heights, intensity],
        lamp_col: [lamp_rgb[0], lamp_rgb[1], lamp_rgb[2], flicker_amount],
        fabric: [screen_transmittance, weave_strength, weave_freq, seed as f32],
        anim: [seconds, flicker_hz, flicker_octaves as f32, aspect],
    };
    let out = graph.create_image(ImageDesc::rgba32f(dst_dims[0], dst_dims[1], name.clone()))?;
    graph.add_compute_pass(ComputePassDesc {
        name,
        shader_path: "stage/shadow_screen.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch: [dst_dims[0].div_ceil(8), dst_dims[1].div_ceil(8), 1],
        bindings: vec![
            PassBindingDesc { group: 0, binding: 0, resource: transmittance },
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
        ],
    })?;
    Ok(out)
}

/// Emit `compositing/blend_modes.wgsl` (`mode` matches `CompositeMode` discriminant).
#[allow(clippy::too_many_arguments)]
pub fn emit_blend(
    graph: &mut RenderGraph,
    name: String,
    base: BindingResourceDesc,
    fg: BindingResourceDesc,
    dst_dims: [u32; 2],
    mode: u32,
    opacity: f32,
    luma_k: [f32; 3],
) -> Result<VirtualImageId, GpuError> {
    let u = BlendUniform {
        a: [mode as f32, opacity, 0.0, 0.0],
        luma_k: [luma_k[0], luma_k[1], luma_k[2], 0.0],
    };
    let out = graph.create_image(ImageDesc::rgba32f(dst_dims[0], dst_dims[1], name.clone()))?;
    graph.add_compute_pass(ComputePassDesc {
        name,
        shader_path: "compositing/blend_modes.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch: [dst_dims[0].div_ceil(8), dst_dims[1].div_ceil(8), 1],
        bindings: vec![
            PassBindingDesc { group: 0, binding: 0, resource: base },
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
            PassBindingDesc { group: 1, binding: 1, resource: fg },
        ],
    })?;
    Ok(out)
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct FogUniform {
    pub a: [f32; 4],
    pub amb: [f32; 4],
    pub sun: [f32; 4],
    pub sun_dir: [f32; 4],
    pub cam: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct GodRayUniform {
    pub a: [f32; 4],
    pub b: [f32; 4],
    pub tint: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct BloomUniform {
    pub a: [f32; 4],
    pub hal: [f32; 4],
}

/// Emit `stage/atmosphere_fog.wgsl` matching `umbra_stage::fog::apply_atmosphere_fog_cpu`.
pub fn emit_atmosphere_fog(
    graph: &mut RenderGraph,
    name: String,
    src: BindingResourceDesc,
    dst_dims: [u32; 2],
    fog: &umbra_stage::fog::FogSettings,
    depth_cm: f32,
    tan_half_fovy: f32,
) -> Result<VirtualImageId, GpuError> {
    let aspect = dst_dims[0] as f32 / dst_dims[1].max(1) as f32;
    let u = FogUniform {
        a: [fog.rho0, fog.height_falloff, fog.base_y_cm, fog.cam_y_cm],
        amb: [fog.ambient_rgb[0], fog.ambient_rgb[1], fog.ambient_rgb[2], fog.anisotropy_g],
        sun: [fog.sun_rgb[0], fog.sun_rgb[1], fog.sun_rgb[2], 0.0],
        sun_dir: [fog.sun_dir_view[0], fog.sun_dir_view[1], fog.sun_dir_view[2], depth_cm],
        cam: [tan_half_fovy, aspect, 0.0, 0.0],
    };
    let out = graph.create_image(ImageDesc::rgba32f(dst_dims[0], dst_dims[1], name.clone()))?;
    graph.add_compute_pass(ComputePassDesc {
        name,
        shader_path: "stage/atmosphere_fog.wgsl".to_owned(),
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
        ],
    })?;
    Ok(out)
}

/// Emit `stage/god_rays.wgsl`.
pub fn emit_god_rays(
    graph: &mut RenderGraph,
    name: String,
    src: BindingResourceDesc,
    dst_dims: [u32; 2],
    gr: &umbra_stage::fog::GodRaySettings,
) -> Result<VirtualImageId, GpuError> {
    let u = GodRayUniform {
        a: [gr.light_uv[0], gr.light_uv[1], gr.samples as f32, gr.density],
        b: [gr.decay, gr.weight, gr.exposure, gr.threshold],
        tint: [gr.tint_rgb[0], gr.tint_rgb[1], gr.tint_rgb[2], 0.0],
    };
    let out = graph.create_image(ImageDesc::rgba32f(dst_dims[0], dst_dims[1], name.clone()))?;
    graph.add_compute_pass(ComputePassDesc {
        name,
        shader_path: "stage/god_rays.wgsl".to_owned(),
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
        ],
    })?;
    Ok(out)
}

/// Emit dual-filter bloom and halation pyramid using `stage/bloom.wgsl`.
pub fn emit_bloom_halation(
    graph: &mut RenderGraph,
    name: String,
    src: BindingResourceDesc,
    dst_dims: [u32; 2],
    bs: &umbra_stage::fog::BloomSettings,
) -> Result<VirtualImageId, GpuError> {
    let pre_u = BloomUniform {
        a: [bs.threshold, bs.knee, bs.intensity, 1.0],
        hal: [bs.halation_tint[0], bs.halation_tint[1], bs.halation_tint[2], bs.halation_amount],
    };
    let pre =
        graph.create_image(ImageDesc::rgba32f(dst_dims[0], dst_dims[1], format!("{name}_pre")))?;
    graph.add_compute_pass(ComputePassDesc {
        name: format!("{name}_pre"),
        shader_path: "stage/bloom.wgsl".to_owned(),
        entry_point: "cs_prefilter".to_owned(),
        dispatch: [dst_dims[0].div_ceil(8), dst_dims[1].div_ceil(8), 1],
        bindings: vec![
            PassBindingDesc { group: 0, binding: 0, resource: src.clone() },
            PassBindingDesc {
                group: 0,
                binding: 1,
                resource: BindingResourceDesc::StorageWriteTexture(pre),
            },
            PassBindingDesc {
                group: 1,
                binding: 0,
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&pre_u).to_vec()),
            },
        ],
    })?;

    let mut mips: Vec<(u32, u32, VirtualImageId)> = vec![(dst_dims[0], dst_dims[1], pre)];
    let levels = bs.mips.clamp(1, 6);
    for lvl in 0..levels {
        let Some(&(pw, ph, prev)) = mips.last() else { break };
        if pw <= 2 || ph <= 2 {
            break;
        }
        let nw = (pw / 2).max(1);
        let nh = (ph / 2).max(1);
        let down = graph.create_image(ImageDesc::rgba32f(nw, nh, format!("{name}_d{lvl}")))?;
        let du = BloomUniform {
            a: [bs.threshold, bs.knee, bs.intensity, 2.0],
            hal: [
                bs.halation_tint[0],
                bs.halation_tint[1],
                bs.halation_tint[2],
                bs.halation_amount,
            ],
        };
        graph.add_compute_pass(ComputePassDesc {
            name: format!("{name}_d{lvl}"),
            shader_path: "stage/bloom.wgsl".to_owned(),
            entry_point: "cs_down".to_owned(),
            dispatch: [nw.div_ceil(8), nh.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTextureWhole(prev),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(down),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&du).to_vec()),
                },
            ],
        })?;
        mips.push((nw, nh, down));
    }

    let mut cur = mips[mips.len() - 1].2;
    for lvl in (0..(mips.len() - 1)).rev() {
        let (lw, lh, large) = mips[lvl];
        let up = graph.create_image(ImageDesc::rgba32f(lw, lh, format!("{name}_u{lvl}")))?;
        let uu = BloomUniform {
            a: [bs.threshold, bs.knee, bs.intensity, 0.5],
            hal: [
                bs.halation_tint[0],
                bs.halation_tint[1],
                bs.halation_tint[2],
                bs.halation_amount,
            ],
        };
        graph.add_compute_pass(ComputePassDesc {
            name: format!("{name}_u{lvl}"),
            shader_path: "stage/bloom.wgsl".to_owned(),
            entry_point: "cs_up".to_owned(),
            dispatch: [lw.div_ceil(8), lh.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTextureWhole(cur),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(up),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&uu).to_vec()),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 1,
                    resource: BindingResourceDesc::SampledTextureWhole(large),
                },
            ],
        })?;
        cur = up;
    }

    let out = graph.create_image(ImageDesc::rgba32f(dst_dims[0], dst_dims[1], name.clone()))?;
    graph.add_compute_pass(ComputePassDesc {
        name,
        shader_path: "stage/bloom.wgsl".to_owned(),
        entry_point: "cs_halation".to_owned(),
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
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&pre_u).to_vec()),
            },
            PassBindingDesc {
                group: 1,
                binding: 1,
                resource: BindingResourceDesc::SampledTextureWhole(cur),
            },
        ],
    })?;
    Ok(out)
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct KeyUniform {
    pub key: [f32; 4],
    pub tol: [f32; 4],
    pub spill: [f32; 4],
    pub luma_k: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct LightWrapUniform {
    pub a: [f32; 4],
}

/// Emit `compositing/keyer.wgsl` matching `umbra_stage::keying::apply_keyer_cpu`.
pub fn emit_keyer(
    graph: &mut RenderGraph,
    name: String,
    src: BindingResourceDesc,
    dst_dims: [u32; 2],
    ks: &umbra_stage::keying::KeyerSettings,
) -> Result<VirtualImageId, GpuError> {
    let spill_id = match ks.spill_method {
        umbra_core::scene::SpillMethod::Average => 0.0,
        umbra_core::scene::SpillMethod::DoubleAverage => 1.0,
        umbra_core::scene::SpillMethod::Limit => 2.0,
        umbra_core::scene::SpillMethod::Projection3d => 3.0,
    };
    let u = KeyUniform {
        key: [ks.key_rgb[0], ks.key_rgb[1], ks.key_rgb[2], if ks.is_luma { 1.0 } else { 0.0 }],
        tol: [ks.tol_in, ks.tol_out, ks.luma_weight, spill_id],
        spill: [ks.spill_amount, ks.despill_luma_restore, ks.clip_black, ks.clip_white],
        luma_k: [ks.luma_k[0], ks.luma_k[1], ks.luma_k[2], 0.0],
    };
    let out = graph.create_image(ImageDesc::rgba32f(dst_dims[0], dst_dims[1], name.clone()))?;
    graph.add_compute_pass(ComputePassDesc {
        name,
        shader_path: "compositing/keyer.wgsl".to_owned(),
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
        ],
    })?;
    Ok(out)
}

/// Emit `compositing/light_wrap.wgsl` matching `umbra_stage::keying::apply_light_wrap_cpu`.
pub fn emit_light_wrap(
    graph: &mut RenderGraph,
    name: String,
    bg_blurred: BindingResourceDesc,
    fg: BindingResourceDesc,
    fg_alpha_blurred: BindingResourceDesc,
    dst_dims: [u32; 2],
    amount: f32,
) -> Result<VirtualImageId, GpuError> {
    let u = LightWrapUniform { a: [amount, 0.0, 0.0, 0.0] };
    let out = graph.create_image(ImageDesc::rgba32f(dst_dims[0], dst_dims[1], name.clone()))?;
    graph.add_compute_pass(ComputePassDesc {
        name,
        shader_path: "compositing/light_wrap.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch: [dst_dims[0].div_ceil(8), dst_dims[1].div_ceil(8), 1],
        bindings: vec![
            PassBindingDesc { group: 0, binding: 0, resource: bg_blurred },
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
            PassBindingDesc { group: 1, binding: 1, resource: fg },
            PassBindingDesc { group: 1, binding: 2, resource: fg_alpha_blurred },
        ],
    })?;
    Ok(out)
}
