//! GPU engine integration tests (`TASKS.md` M1-07: `pool_reuses_textures`,
//! intra-frame aliasing, shader module cache, VRAM budget enforcement).

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use umbra_gpu::budget;
use umbra_gpu::device::{GpuBackend, GpuConfig, GpuDevice, enumerate_adapters};
use umbra_gpu::error::GpuError;
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph,
};
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;

fn shaders_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders")
}

fn try_gpu() -> Option<GpuDevice> {
    let cfg = GpuConfig::from_env().expect("invalid UMBRA_GPU_* env var");
    match GpuDevice::new(&cfg) {
        Ok(gpu) => Some(gpu),
        Err(GpuError::NoAdapter(reason)) if std::env::var_os("CI").is_some() => {
            eprintln!("SKIPPED (CI without GPU adapter): {reason}");
            None
        }
        Err(e) => panic!("GPU initialisation failed: {e}"),
    }
}

fn solid_pass(
    name: &str,
    dst: umbra_gpu::graph::VirtualImageId,
    rgba: [f32; 4],
    w: u32,
    h: u32,
) -> ComputePassDesc {
    let params: [f32; 12] =
        [rgba[0], rgba[1], rgba[2], rgba[3], 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    ComputePassDesc {
        name: name.to_owned(),
        shader_path: "compositing/generator.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch: [w.div_ceil(8), h.div_ceil(8), 1],
        bindings: vec![
            PassBindingDesc {
                group: 0,
                binding: 0,
                resource: BindingResourceDesc::StorageWriteTexture(dst),
            },
            PassBindingDesc {
                group: 1,
                binding: 0,
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&params).to_vec()),
            },
            PassBindingDesc::tile_info(),
        ],
    }
}

fn blend_pass(
    name: &str,
    bg: umbra_gpu::graph::VirtualImageId,
    fg: umbra_gpu::graph::VirtualImageId,
    dst: umbra_gpu::graph::VirtualImageId,
    opacity: f32,
    w: u32,
    h: u32,
) -> ComputePassDesc {
    let params: [f32; 8] = [0.0, opacity, 0.0, 0.0, 0.2126, 0.7152, 0.0722, 0.0];
    ComputePassDesc {
        name: name.to_owned(),
        shader_path: "compositing/blend_modes.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch: [w.div_ceil(8), h.div_ceil(8), 1],
        bindings: vec![
            PassBindingDesc {
                group: 0,
                binding: 0,
                resource: BindingResourceDesc::SampledTexture(bg),
            },
            PassBindingDesc {
                group: 0,
                binding: 1,
                resource: BindingResourceDesc::StorageWriteTexture(dst),
            },
            PassBindingDesc {
                group: 1,
                binding: 0,
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&params).to_vec()),
            },
            PassBindingDesc {
                group: 1,
                binding: 1,
                resource: BindingResourceDesc::SampledTexture(fg),
            },
        ],
    }
}

#[test]
fn enumerate_adapters_finds_hardware_locally() {
    let adapters = enumerate_adapters(GpuBackend::Auto);
    let non_cpu = adapters.iter().filter(|a| !a.is_warp).count();
    if non_cpu == 0 && std::env::var_os("CI").is_some() {
        eprintln!("SKIPPED (CI without hardware GPU adapter); saw {} adapter(s)", adapters.len());
        return;
    }
    assert!(non_cpu > 0, "expected at least one hardware adapter locally, saw: {adapters:?}");
}

#[test]
fn pool_reuses_textures() {
    let Some(gpu) = try_gpu() else { return };
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let mut shaders = ShaderCache::new(shaders_root());

    let (w, h) = (64, 36);
    let build_graph = || -> RenderGraph {
        let mut g = RenderGraph::new();
        let bg = g.create_image(ImageDesc::rgba32f(w, h, "bg")).expect("image");
        let fg = g.create_image(ImageDesc::rgba32f(w, h, "fg")).expect("image");
        let out = g.create_image(ImageDesc::rgba32f(w, h, "out")).expect("image");
        g.add_compute_pass(solid_pass("bg", bg, [0.5, 0.0, 0.0, 1.0], w, h)).expect("pass");
        g.add_compute_pass(solid_pass("fg", fg, [0.0, 0.5, 0.0, 1.0], w, h)).expect("pass");
        g.add_compute_pass(blend_pass("blend", bg, fg, out, 0.5, w, h)).expect("pass");
        g
    };

    // Frame 1: allocates physical textures and compiles shader modules/pipelines.
    pool.begin_frame();
    let g1 = build_graph();
    let px1 = g1
        .execute_and_readback_rgba32f(
            &gpu,
            &mut pool,
            &mut shaders,
            umbra_gpu::graph::VirtualImageId(2),
        )
        .expect("frame 1 execute");
    pool.end_frame();
    let stats1 = pool.stats();
    assert!(stats1.frame_allocations > 0, "frame 1 should allocate textures");
    assert_eq!(stats1.live_bytes, 0, "frame-scoped leases should all be released");
    let compiled_modules = shaders.module_compilations();
    let compiled_pipelines = shaders.pipeline_compilations();

    // Frame 2: second frame MUST allocate 0 textures and reuse shader cache.
    pool.begin_frame();
    let g2 = build_graph();
    let px2 = g2
        .execute_and_readback_rgba32f(
            &gpu,
            &mut pool,
            &mut shaders,
            umbra_gpu::graph::VirtualImageId(2),
        )
        .expect("frame 2 execute");
    pool.end_frame();
    let stats2 = pool.stats();
    assert_eq!(stats2.frame_allocations, 0, "second frame must allocate 0 textures: {stats2:?}");
    assert!(stats2.frame_reuses >= 3, "expected >= 3 pooled texture reuses: {stats2:?}");
    assert_eq!(stats2.total_allocations, stats1.total_allocations);
    assert_eq!(shaders.module_compilations(), compiled_modules);
    assert_eq!(shaders.pipeline_compilations(), compiled_pipelines);
    assert!(shaders.module_cache_hits() > 0);
    assert!(shaders.pipeline_cache_hits() > 0);
    assert_eq!(px1, px2);
    // Expected 0.5*(0,0.5,0) + 0.5*(0.5,0,0) = (0.25, 0.25, 0.0, 1.0)
    assert!((px2[0][0] - 0.25).abs() < 1e-5 && (px2[0][1] - 0.25).abs() < 1e-5);
}

#[test]
fn serial_chain_aliases_and_respects_budget() {
    let Some(gpu) = try_gpu() else { return };
    let (w, h) = (64, 36);
    let tex_bytes = budget::texture_bytes(w, h);
    // Budget allows exactly 2 frame textures: a 4-pass serial CSC chain must fit!
    let mut pool = TexturePool::new(2 * tex_bytes);
    let mut shaders = ShaderCache::new(shaders_root());

    let mut g = RenderGraph::new();
    let mut cur = g.create_image(ImageDesc::rgba32f(w, h, "v0")).expect("image");
    g.add_compute_pass(solid_pass("gen", cur, [0.18, 0.18, 0.18, 1.0], w, h)).expect("pass");
    let identity_csc: [f32; 20] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        0.0, 0.0,
    ];
    for step in 1..=4 {
        let next = g.create_image(ImageDesc::rgba32f(w, h, format!("v{step}"))).expect("image");
        g.add_compute_pass(ComputePassDesc {
            name: format!("csc_{step}"),
            shader_path: "color/csc.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [w.div_ceil(8), h.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTexture(cur),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(next),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(
                        bytemuck::bytes_of(&identity_csc).to_vec(),
                    ),
                },
            ],
        })
        .expect("pass");
        cur = next;
    }

    pool.begin_frame();
    let px = g
        .execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, cur)
        .expect("serial chain within 2-texture budget");
    pool.end_frame();
    assert_eq!(pool.stats().texture_count, 2);
    assert!((px[0][0] - 0.18).abs() < 1e-5);

    // Budget of 1 texture must fail cleanly with BudgetExceeded instead of crashing.
    let mut tiny_pool = TexturePool::new(tex_bytes);
    tiny_pool.begin_frame();
    let err = g
        .execute_and_readback_rgba32f(&gpu, &mut tiny_pool, &mut shaders, cur)
        .expect_err("1-texture budget must reject 2-live-texture graph");
    assert!(matches!(err, GpuError::BudgetExceeded { .. }), "unexpected error: {err}");
}
