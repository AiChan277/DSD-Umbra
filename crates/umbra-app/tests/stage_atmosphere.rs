//! M6-06 Atmosphere fog transmittance (`<= 1e-5` GPU vs CPU), god rays,
//! dual-filter bloom/halation parity, and `assets/stage_presets/*.ron` loading.

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use umbra_app::stage_gpu::{
    emit_atmosphere_fog, emit_bloom_halation, emit_god_rays, upload_rgba32f_view,
};
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::{BindingResourceDesc, RenderGraph};
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;
use umbra_stage::fog::{
    AtmospherePreset, apply_atmosphere_fog_cpu, apply_bloom_halation_cpu, apply_god_rays_cpu,
};

#[test]
fn stage_atmosphere_fog_godrays_bloom_gpu_parity_and_presets() {
    let presets_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/stage_presets");
    for file in ["summer_haze.ron", "dusk_god_rays.ron", "night_lantern.ron", "rain_diffusion.ron"]
    {
        let s = std::fs::read_to_string(presets_dir.join(file)).expect("read preset");
        let p = AtmospherePreset::from_ron_str(&s).expect("parse preset");
        assert!(!p.name.is_empty());
    }

    let dusk_s = std::fs::read_to_string(presets_dir.join("dusk_god_rays.ron")).expect("read dusk");
    let dusk = AtmospherePreset::from_ron_str(&dusk_s).expect("parse dusk");

    let (w, h) = (64u32, 64u32);
    let mut src = vec![[0.12_f32, 0.16, 0.24, 1.0]; (w * h) as usize];
    for y in 16..26 {
        for x in 14..24 {
            src[(y * w + x) as usize] = [4.0, 2.5, 1.2, 1.0];
        }
    }

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open gpu");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);
    let src_view = upload_rgba32f_view(&gpu, "atm-src", w, h, &src);

    // 1a. Pure transmittance parity <= 1e-5 (`M6-06` acceptance criterion).
    let white = vec![[1.0_f32, 1.0, 1.0, 1.0]; (w * h) as usize];
    let white_view = upload_rgba32f_view(&gpu, "atm-white", w, h, &white);
    let mut t_fog = dusk.fog;
    t_fog.ambient_rgb = [0.0; 3];
    t_fog.sun_rgb = [0.0; 3];
    let mut gft = RenderGraph::new();
    let oft = emit_atmosphere_fog(
        &mut gft,
        "fog_t".into(),
        BindingResourceDesc::ExternalSampledView(white_view),
        [w, h],
        &t_fog,
        400.0,
        0.35,
    )
    .expect("emit fog_t");
    let gpu_t =
        gft.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, oft).expect("run fog_t");
    let cpu_t = apply_atmosphere_fog_cpu(&white, w, h, &t_fog, 400.0, 0.35);
    let max_t =
        cpu_t.iter().zip(gpu_t.iter()).map(|(a, b)| (a[0] - b[0]).abs()).fold(0.0_f32, f32::max);
    assert!(max_t <= 1e-5, "atmosphere fog transmittance GPU vs CPU max err {max_t} > 1e-5");

    // 1b. Full HDR dusk fog parity (relative <= 1.5e-5).
    let mut gf = RenderGraph::new();
    let of = emit_atmosphere_fog(
        &mut gf,
        "fog".into(),
        BindingResourceDesc::ExternalSampledView(src_view.clone()),
        [w, h],
        &dusk.fog,
        400.0,
        0.35,
    )
    .expect("emit fog");
    let gpu_fog =
        gf.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, of).expect("run fog");
    let cpu_fog = apply_atmosphere_fog_cpu(&src, w, h, &dusk.fog, 400.0, 0.35);
    let max_rel = cpu_fog
        .iter()
        .zip(gpu_fog.iter())
        .flat_map(|(a, b)| (0..4).map(move |c| (a[c] - b[c]).abs() / a[c].abs().max(1.0)))
        .fold(0.0_f32, f32::max);
    assert!(max_rel <= 1.5e-5, "atmosphere fog HDR relative err {max_rel} > 1.5e-5");

    // 2. God rays parity.
    let mut gr = RenderGraph::new();
    let or = emit_god_rays(
        &mut gr,
        "rays".into(),
        BindingResourceDesc::ExternalSampledView(src_view.clone()),
        [w, h],
        &dusk.god_rays,
    )
    .expect("emit rays");
    let gpu_rays =
        gr.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, or).expect("run rays");
    let cpu_rays = apply_god_rays_cpu(&src, w, h, &dusk.god_rays);
    let max_rays = cpu_rays
        .iter()
        .zip(gpu_rays.iter())
        .flat_map(|(a, b)| (0..4).map(move |c| (a[c] - b[c]).abs()))
        .fold(0.0_f32, f32::max);
    assert!(max_rays <= 1e-4, "god_rays GPU vs CPU max err {max_rays}");

    // 3. Bloom & halation dual-filter pyramid parity.
    let mut gb = RenderGraph::new();
    let ob = emit_bloom_halation(
        &mut gb,
        "bloom".into(),
        BindingResourceDesc::ExternalSampledView(src_view),
        [w, h],
        &dusk.bloom,
    )
    .expect("emit bloom");
    let gpu_bloom =
        gb.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, ob).expect("run bloom");
    let cpu_bloom = apply_bloom_halation_cpu(&src, w, h, &dusk.bloom);
    let max_bloom = cpu_bloom
        .iter()
        .zip(gpu_bloom.iter())
        .flat_map(|(a, b)| (0..4).map(move |c| (a[c] - b[c]).abs()))
        .fold(0.0_f32, f32::max);
    assert!(max_bloom <= 1e-4, "bloom_halation GPU vs CPU max err {max_bloom}");
}
