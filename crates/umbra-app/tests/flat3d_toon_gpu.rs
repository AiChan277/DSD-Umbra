//! M7-05 / M7-06 GPU vs CPU parity test for `shaders/stage/flat3d_toon.wgsl` and
//! `shaders/stage/outline.wgsl` (`SPEC_STAGE_PAGE.md` §9).

#![allow(clippy::expect_used)]

use std::path::PathBuf;

use umbra_app::stage_gpu::{emit_blend, emit_outline_gpu, render_flat3d_gpu};
use umbra_core::scene::Flat3dStyle;
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::{BindingResourceDesc, RenderGraph};
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;
use umbra_stage::camera::perspective_matrix;
use umbra_stage::eval::EvaluatedCamera;
use umbra_stage::flat3d::{
    Flat3dCamera, Flat3dMaterial, apply_outline_cpu, cube_mesh, inverted_hull_mesh,
    rasterize_flat3d_cpu, shade_mtoon_fragment, uv_sphere_mesh,
};
use umbra_stage::glam::{Mat4, Vec3};

fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[test]
fn toon_glb_gpu_matches_cpu_and_outline_pass() {
    const W: u32 = 96;
    const H: u32 = 72;
    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open gpu");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);

    let cam_ev = EvaluatedCamera {
        id: umbra_core::ids::SceneNodeId::new(),
        world: Mat4::from_translation(Vec3::new(0.0, 0.0, 220.0)),
        view: Mat4::from_translation(Vec3::new(0.0, 0.0, -220.0)),
        focal_length_mm: 35.0,
        sensor_width_mm: 24.89,
        f_stop: 4.0,
        focus_distance_cm: 220.0,
        dof_enabled: false,
    };
    let proj = perspective_matrix(&cam_ev, W, H);
    let cam = Flat3dCamera { view: cam_ev.view, view_proj: proj * cam_ev.view };
    let mesh = uv_sphere_mesh(45.0, 20, 14);
    let model = Mat4::from_rotation_y(0.4) * Mat4::from_rotation_x(0.2);

    // Check inverted hull extrusion & winding reversal.
    let cube = cube_mesh(40.0);
    let hull = inverted_hull_mesh(&cube, 1.5);
    assert_eq!(hull.indices.len(), cube.indices.len());
    assert_eq!(hull.indices[1], cube.indices[2]);
    assert_eq!(hull.indices[2], cube.indices[1]);
    let mtoon = shade_mtoon_fragment(Vec3::Z, &Flat3dMaterial::default(), 0.1, [0.05, 0.0, 0.0]);
    assert!(mtoon[0] > 0.0 && (mtoon[3] - 1.0).abs() < 1e-6);

    for style in [Flat3dStyle::Toon, Flat3dStyle::Flat, Flat3dStyle::Silhouette] {
        let mat = Flat3dMaterial { style, ..Flat3dMaterial::default() };
        let (col_v, gbuf_v) = render_flat3d_gpu(
            &gpu,
            &mut shaders,
            &mesh,
            &[],
            model,
            &cam,
            &mat,
            [W, H],
            "toon_test",
        )
        .expect("render_flat3d_gpu");
        let mut graph = RenderGraph::new();
        let ol = emit_outline_gpu(
            &mut graph,
            "outline_test".into(),
            BindingResourceDesc::ExternalSampledView(col_v.clone()),
            BindingResourceDesc::ExternalSampledView(gbuf_v),
            [W, H],
            1.5,
            0.05,
            0.25,
            1.0,
            [0.02, 0.02, 0.04, 1.0],
        )
        .expect("emit_outline_gpu");
        let out_gpu = graph
            .execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, ol)
            .expect("outline readback");

        let cpu_buf = rasterize_flat3d_cpu(&mesh, &[], model, &cam, &mat, W, H);
        let out_cpu = apply_outline_cpu(&cpu_buf, 1.5, 0.05, 0.25, 1.0, [0.02, 0.02, 0.04]);

        // Interior coverage & outline must match CPU closely (allow edge rasterization variance).
        let mut matched = 0usize;
        let mut interior = 0usize;
        for (gp, cp) in out_gpu.iter().zip(out_cpu.iter()) {
            let max_d = (0..4).map(|c| to_u8(gp[c]).abs_diff(to_u8(cp[c]))).max().unwrap_or(0);
            if cp[3] > 0.9 && gp[3] > 0.9 {
                interior += 1;
                if max_d <= 2 {
                    matched += 1;
                }
            }
        }
        assert!(interior > 500, "style {style:?} expected >500 covered pixels, got {interior}");
        assert!(
            matched as f32 / interior as f32 >= 0.97,
            "style {style:?} GPU vs CPU matched {matched}/{interior}"
        );

        // Also ensure raw color texture binds cleanly in RenderGraph.
        let mut g2 = RenderGraph::new();
        let copy = emit_blend(
            &mut g2,
            "raw_copy".into(),
            BindingResourceDesc::ExternalSampledView(col_v.clone()),
            BindingResourceDesc::ExternalSampledView(col_v),
            [W, H],
            0,
            0.0,
            [0.2126, 0.7152, 0.0722],
        )
        .expect("emit_blend");
        let raw_px = g2
            .execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, copy)
            .expect("raw readback");
        assert!(raw_px.iter().filter(|p| p[3] > 0.5).count() > 500);
    }
}

fn ensure_khronos_glb(name: &str, url: &str, expected_sha256: &str) -> Result<PathBuf, String> {
    use sha2::{Digest, Sha256};
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-media/gltf");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(name);
    let verify_sha = |p: &PathBuf| -> Option<String> {
        let bytes = std::fs::read(p).ok()?;
        let got = format!("{:X}", Sha256::digest(&bytes));
        (got == expected_sha256).then_some(got)
    };
    if path.is_file() && verify_sha(&path).is_some() {
        return Ok(path);
    }
    let tmp = dir.join(format!("{name}.part"));
    let _ = std::fs::remove_file(&tmp);
    let status = std::process::Command::new("curl.exe")
        .args(["-fsSL", url, "-o"])
        .arg(&tmp)
        .status()
        .map_err(|e| format!("spawn curl.exe for {name}: {e}"))?;
    if !status.success() {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("curl.exe download of {url} exited with {status}"));
    }
    std::fs::rename(&tmp, &path).map_err(|e| format!("rename {}: {e}", path.display()))?;
    let bytes = std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let got = format!("{:X}", Sha256::digest(&bytes));
    if got != expected_sha256 {
        return Err(format!("{name} SHA-256 mismatch: expected {expected_sha256}, got {got}"));
    }
    Ok(path)
}

#[test]
fn stage_vg_stg_009_gltf_fox_and_cesium_man_animate() {
    let info = umbra_ffi::model3d_backend_info();
    if !info.assimp_enabled || !info.ozz_enabled {
        umbra_ffi::skip_unless_full_backends(&format!(
            "VG-STG-009 glTF Assimp/ozz check (assimp_enabled={}, ozz_enabled={})",
            info.assimp_enabled, info.ozz_enabled
        ));
        return;
    }

    let cases = [
        (
            "Fox.glb",
            "https://raw.githubusercontent.com/KhronosGroup/glTF-Sample-Assets/main/Models/Fox/glTF-Binary/Fox.glb",
            "D97044E701822BAC5A62696459B27D7B375AADA5DE8574ED4362EDBBA94771F7",
            19_u32,
        ),
        (
            "CesiumMan.glb",
            "https://raw.githubusercontent.com/KhronosGroup/glTF-Sample-Assets/main/Models/CesiumMan/glTF-Binary/CesiumMan.glb",
            "B7001EAEEA8254BD44773BCD247E78696D94169388FBB2A1800FC69434E777D9",
            19_u32,
        ),
    ];

    for (name, url, sha, min_bones) in cases {
        let path = ensure_khronos_glb(name, url, sha).expect("ensure glTF asset");
        let path_str = path.to_string_lossy();
        let summary =
            umbra_ffi::import_model_summary(&path_str).expect("import glTF model summary");
        assert!(
            summary.bone_count >= min_bones,
            "{name}: expected >= {min_bones} bones, got {}",
            summary.bone_count
        );
        assert!(
            !summary.animation_names.is_empty(),
            "{name}: expected >= 1 animation clip, got none"
        );
        let chk = umbra_ffi::verify_model_ozz_playback(&path_str, 0);
        assert!(chk.ok, "{name}: ozz playback check failed: {}", chk.message);
        assert_eq!(chk.sample_count, 5, "{name}: expected 5 pose samples");
        assert!(
            chk.pose_motion_delta > 0.05,
            "{name}: skeleton did not animate across clip (motion delta = {})",
            chk.pose_motion_delta
        );
        let rel_err = chk.max_ref_error / chk.pose_motion_delta.max(1.0);
        eprintln!(
            "[VG-STG-009 {name}] joints={} anims={} motion_delta={:.4} max_ref_error={:.6} rel={:.6}",
            chk.joint_count, chk.anim_count, chk.pose_motion_delta, chk.max_ref_error, rel_err
        );
        // `ozz` stores quantized f16/smallest-3 tracks (~5e-4 relative across centimeter chains).
        assert!(
            rel_err <= 1e-3,
            "{name}: ozz joint palette relative error {rel_err:.6} exceeded 1e-3 (abs={:.6})",
            chk.max_ref_error
        );
    }
}
