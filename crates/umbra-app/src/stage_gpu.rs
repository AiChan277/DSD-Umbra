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

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct GenSolidUniform {
    pub from_rgba: [f32; 4],
    pub to_rgba: [f32; 4],
    pub opts: [f32; 4],
}

/// Emit `compositing/generator.wgsl` solid fill on GPU (zero CPU allocation / PCIe upload).
pub fn emit_solid_gpu(
    graph: &mut RenderGraph,
    name: String,
    dst_dims: [u32; 2],
    rgba: [f32; 4],
) -> Result<VirtualImageId, GpuError> {
    let out = graph.create_image(ImageDesc::rgba32f(dst_dims[0], dst_dims[1], name.clone()))?;
    let u = GenSolidUniform { from_rgba: rgba, to_rgba: rgba, opts: [0.0; 4] };
    graph.add_compute_pass(ComputePassDesc {
        name,
        shader_path: "compositing/generator.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch: [dst_dims[0].div_ceil(8), dst_dims[1].div_ceil(8), 1],
        bindings: vec![
            PassBindingDesc {
                group: 0,
                binding: 0,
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

/// Emit all GPU passes for a `StageScene` onto `graph` (`SPEC_STAGE_PAGE.md` §12; M6-09).
#[allow(clippy::too_many_arguments)]
pub fn enqueue_stage_scene_gpu(
    gpu: &GpuDevice,
    graph: &mut RenderGraph,
    scene: &umbra_core::scene::StageScene,
    curves: &std::collections::BTreeMap<umbra_core::ids::CurveId, umbra_core::keyframe::Curve>,
    frame: f64,
    fps: f64,
    dst_dims: [u32; 2],
    tag: &str,
    resolver: &umbra_stage::render_cpu::MediaResolver<'_>,
) -> Result<VirtualImageId, GpuError> {
    let ev = umbra_stage::eval::evaluate_scene(scene, curves, frame, fps);
    if !ev.flat3d.is_empty() {
        return Err(GpuError::InvalidGraph("Unsupported: Flat3d layers (M7-05)".into()));
    }
    if !ev.rigs.is_empty() {
        return Err(GpuError::InvalidGraph("Unsupported: 2D Rig deformation (M7-01)".into()));
    }
    let [w, h] = dst_dims;
    let black_id = emit_solid_gpu(graph, format!("{tag}_bg"), dst_dims, [0.0, 0.0, 0.0, 1.0])?;
    let mut cur = BindingResourceDesc::SampledTextureWhole(black_id);
    let mut cur_id: Option<VirtualImageId> = Some(black_id);

    let Some(ref cam) = ev.camera else {
        return Ok(black_id);
    };

    // Diffuser screen passes (steps 4–5), executed 100% on GPU compute shaders.
    let diffuser_cam_z =
        ev.diffuser.as_ref().map(|df| cam.view.transform_point3(df.world.w_axis.truncate()).z);
    if let Some(ref df) = ev.diffuser {
        let df_pos = df.world.w_axis.truncate();
        let weave_freq = umbra_stage::shadow::diffuser_weave_freq(df);
        let px_per_cm = w as f32 / df.size_cm[0].max(1e-4);
        let mut screen_acc: Option<VirtualImageId> = None;
        for (li_idx, light) in ev.lights.iter().enumerate() {
            // Build lamp-space transmittance map on GPU for shadow-casting layers.
            let mut tr_res = BindingResourceDesc::SampledTextureWhole(black_id);
            if light.casts_shadows {
                for (si, layer) in ev.layers.iter().enumerate() {
                    if !layer.casts_shadow {
                        continue;
                    }
                    let l_pos = layer.world.w_axis.truncate();
                    let Some(geom) = umbra_stage::shadow::compute_lamp_shadow_geom(
                        light,
                        l_pos,
                        df_pos,
                        df.scatter_sigma_cm,
                    ) else {
                        continue;
                    };
                    let (sw, sh, src_rgba) = layer.media.and_then(resolver).unwrap_or_else(|| {
                        (
                            256,
                            256,
                            umbra_stage::render_cpu::default_layer_rgba(&layer.name, 256, 256),
                        )
                    });
                    let t_occ = umbra_stage::shadow::puppet_to_transmittance(&src_rgba, 0.35);
                    let src_v = upload_rgba32f_view(
                        gpu,
                        &format!("{tag}_d{li_idx}_s{si}_src"),
                        sw,
                        sh,
                        &t_occ,
                    );
                    let lamp_uv = umbra_stage::glam::Vec2::new(
                        0.5 + (light.position_cm.x - df_pos.x) / df.size_cm[0].max(1e-4),
                        0.5 - (light.position_cm.y - df_pos.y) / df.size_cm[1].max(1e-4),
                    );
                    let layer_uv = umbra_stage::glam::Vec2::new(
                        0.5 + (l_pos.x - df_pos.x) / df.size_cm[0].max(1e-4),
                        0.5 - (l_pos.y - df_pos.y) / df.size_cm[1].max(1e-4),
                    );
                    let inv_h = umbra_stage::shadow::shadow_inverse_homography(
                        geom.magnification,
                        lamp_uv,
                        layer_uv,
                        layer.size_cm,
                        df.size_cm,
                        [sw, sh],
                        [w, h],
                    );
                    let proj = emit_layer_project(
                        graph,
                        format!("{tag}_d{li_idx}_s{si}_proj"),
                        BindingResourceDesc::ExternalSampledView(src_v),
                        dst_dims,
                        inv_h,
                        umbra_stage::camera::LayerFilter::Bilinear,
                    )?;
                    let sigma_eq_px = geom.sigma_eq_cm * px_per_cm;
                    let blurred = emit_penumbra_blur_separable(
                        graph,
                        format!("{tag}_d{li_idx}_s{si}_blur"),
                        BindingResourceDesc::SampledTextureWhole(proj),
                        dst_dims,
                        sigma_eq_px,
                    )?;
                    tr_res = BindingResourceDesc::SampledTextureWhole(blurred);
                }
            }
            let lamp_uv = [
                0.5 + (light.position_cm.x - df_pos.x) / df.size_cm[0].max(1e-4),
                0.5 - (light.position_cm.y - df_pos.y) / df.size_cm[1].max(1e-4),
            ];
            let lamp_dist_h = (df_pos - light.position_cm).length() / df.size_cm[1].max(1e-4);
            let cct = umbra_stage::shadow::cct_to_linear_rgb(light.temperature_k);
            let lamp_rgb =
                [cct[0] * light.gel_rgb[0], cct[1] * light.gel_rgb[1], cct[2] * light.gel_rgb[2]];
            let lit = emit_shadow_screen(
                graph,
                format!("{tag}_lamp{li_idx}"),
                tr_res,
                dst_dims,
                lamp_uv,
                lamp_dist_h,
                light.intensity,
                lamp_rgb,
                if light.light.flicker.enabled { light.light.flicker.amount } else { 0.0 },
                df.transmittance,
                df.weave_strength,
                weave_freq,
                df.seed,
                ev.seconds,
                light.light.flicker.frequency_hz,
                u32::from(light.light.flicker.octaves),
            )?;
            screen_acc = Some(match screen_acc {
                None => lit,
                Some(prev) => emit_blend(
                    graph,
                    format!("{tag}_lamps_add{li_idx}"),
                    BindingResourceDesc::SampledTextureWhole(prev),
                    BindingResourceDesc::SampledTextureWhole(lit),
                    dst_dims,
                    1,
                    1.0,
                    [0.2126, 0.7152, 0.0722],
                )?,
            });
        }
        if let Some(scr) = screen_acc {
            let blended = emit_blend(
                graph,
                format!("{tag}_diffuser_over"),
                cur,
                BindingResourceDesc::SampledTextureWhole(scr),
                dst_dims,
                0,
                1.0,
                [0.2126, 0.7152, 0.0722],
            )?;
            cur = BindingResourceDesc::SampledTextureWhole(blended);
            cur_id = Some(blended);
        }
    }

    let tan_fy = umbra_stage::camera::tan_half_fovy(cam.focal_length_mm, cam.sensor_width_mm, w, h);
    let atm = ev.atmosphere.first();

    // Multiplane layers back-to-front (steps 6–7).
    for (li, layer) in ev.layers.iter().enumerate() {
        // Audience-side view: layers behind the opaque diffuser only cast shadows.
        if let Some(df_z) = diffuser_cam_z
            && layer.camera_z < df_z
        {
            continue;
        }
        let (sw, sh, src_rgba) = layer.media.and_then(resolver).unwrap_or_else(|| {
            (256, 256, umbra_stage::render_cpu::default_layer_rgba(&layer.name, 256, 256))
        });
        let Some(inv_h) = umbra_stage::camera::layer_inverse_homography(
            cam,
            layer.world,
            layer.size_cm,
            sw,
            sh,
            w,
            h,
        ) else {
            continue;
        };
        let src_v = upload_rgba32f_view(gpu, &format!("{tag}_l{li}_src"), sw, sh, &src_rgba);
        let mut layer_id = emit_layer_project(
            graph,
            format!("{tag}_l{li}_proj"),
            BindingResourceDesc::ExternalSampledView(src_v),
            dst_dims,
            inv_h,
            umbra_stage::camera::LayerFilter::Bicubic,
        )?;
        if cam.dof_enabled {
            let coc = umbra_stage::camera::layer_coc_px(cam, layer.camera_z, w);
            if coc >= 1.0 {
                let samples = umbra_stage::camera::dof_sample_count(coc);
                layer_id = emit_dof_bokeh(
                    graph,
                    format!("{tag}_l{li}_dof"),
                    BindingResourceDesc::SampledTextureWhole(layer_id),
                    BindingResourceDesc::SampledTextureWhole(black_id),
                    dst_dims,
                    0.5 * coc,
                    samples,
                    1.0,
                    0.0,
                    1.0,
                    0.0,
                )?;
            }
        }
        if let Some(a) = atm {
            let fog = umbra_stage::fog::FogSettings {
                rho0: a.density,
                height_falloff: a.height_falloff,
                ambient_rgb: a.color,
                anisotropy_g: a.anisotropy_g,
                ..umbra_stage::fog::FogSettings::default()
            };
            layer_id = emit_atmosphere_fog(
                graph,
                format!("{tag}_l{li}_fog"),
                BindingResourceDesc::SampledTextureWhole(layer_id),
                dst_dims,
                &fog,
                (-layer.camera_z).max(1.0),
                tan_fy,
            )?;
        }
        let comp_mode =
            if layer.composite == umbra_core::timeline::CompositeMode::Add { 1 } else { 0 };
        let next = emit_blend(
            graph,
            format!("{tag}_l{li}_comp"),
            cur,
            BindingResourceDesc::SampledTextureWhole(layer_id),
            dst_dims,
            comp_mode,
            layer.opacity,
            [0.2126, 0.7152, 0.0722],
        )?;
        cur = BindingResourceDesc::SampledTextureWhole(next);
        cur_id = Some(next);
    }

    let mut final_id = match cur_id {
        Some(id) => id,
        None => black_id,
    };

    if ev.atmosphere.iter().any(|a| a.god_rays) {
        let mut gr = umbra_stage::fog::GodRaySettings {
            enabled: true,
            ..umbra_stage::fog::GodRaySettings::default()
        };
        if let Some(l) = ev.lights.first()
            && let Some((pt, _)) =
                umbra_stage::camera::project_world_point(cam, l.position_cm, w, h)
        {
            gr.light_uv = [pt.x / w as f32, pt.y / h as f32];
        }
        final_id = emit_god_rays(
            graph,
            format!("{tag}_godrays"),
            BindingResourceDesc::SampledTextureWhole(final_id),
            dst_dims,
            &gr,
        )?;
    }
    if !scene.post.is_empty() {
        final_id = emit_bloom_halation(
            graph,
            format!("{tag}_bloom"),
            BindingResourceDesc::SampledTextureWhole(final_id),
            dst_dims,
            &umbra_stage::fog::BloomSettings::default(),
        )?;
    }
    Ok(final_id)
}
