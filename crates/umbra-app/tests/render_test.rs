//! Gate VG-CLI-001 (headless render test). Drives the real `umbra-app` binary the
//! same way the agent and CI do:
//!
//! ```text
//! umbra-app --make-test-scene solid_grey --out scene.umbra
//! umbra-app --render-test scene.umbra --frame 0 --out out.png [--backend cpu-reference|gpu]
//! ```
//!
//! Pass criteria: exit code 0, PNG exists, every pixel of `solid_grey` equals the
//! documented 8-bit value 125 (scene-linear 0.18 grey in Umbra Wide Gamut,
//! converted to Rec.709 and encoded with BT.1886 2.4), `solid_grey` matches the
//! committed golden image byte-for-byte on CPU, and `--backend gpu` matches the
//! CPU reference within max abs diff <= 1 and mean <= 0.05 (ARCHITECTURE §11.3).

// Tests may fail loudly: panicking helpers are the assertion mechanism here.
#![allow(clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_umbra-app")
}

fn work_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("umbra-render-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("create temp dir");
    d
}

fn run(args: &[&str]) -> std::process::Output {
    Command::new(bin()).args(args).output().expect("failed to spawn umbra-app")
}

fn render_with_backend(scene: &str, dir: &Path, backend: &str) -> Result<image::RgbaImage, String> {
    let scene_path = dir.join(format!("{scene}.umbra"));
    let png = dir.join(format!("{scene}_{backend}.png"));
    let s = scene_path.to_string_lossy().into_owned();
    let p = png.to_string_lossy().into_owned();
    let o = run(&["--make-test-scene", scene, "--out", &s]);
    assert!(o.status.success(), "make-test-scene failed: {}", String::from_utf8_lossy(&o.stderr));
    let o = run(&["--render-test", &s, "--frame", "0", "--out", &p, "--backend", backend]);
    if o.status.code() != Some(0) {
        return Err(String::from_utf8_lossy(&o.stderr).into_owned());
    }
    Ok(image::open(&png)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", png.display()))
        .to_rgba8())
}

fn render(scene: &str, dir: &Path) -> image::RgbaImage {
    render_with_backend(scene, dir, "cpu-reference")
        .unwrap_or_else(|err| panic!("cpu-reference render failed: {err}"))
}

#[test]
fn solid_grey_renders_documented_value() {
    let dir = work_dir("grey");
    let img = render("solid_grey", &dir);
    assert_eq!(img.dimensions(), (64, 36));
    for px in img.pixels() {
        assert_eq!(px.0, [125, 125, 125, 255]);
    }
}

#[test]
fn solid_grey_matches_golden() {
    let dir = work_dir("golden");
    let img = render("solid_grey", &dir);
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/golden/expected/solid_grey_f0.png");
    let expected = image::open(&golden)
        .unwrap_or_else(|e| {
            panic!(
                "missing golden {}: {e} (regenerate with tools/ci.ps1 -UpdateGolden)",
                golden.display()
            )
        })
        .to_rgba8();
    assert_eq!(img.dimensions(), expected.dimensions());
    let max_diff = img
        .pixels()
        .zip(expected.pixels())
        .flat_map(|(a, b)| a.0.iter().zip(b.0.iter()).map(|(x, y)| x.abs_diff(*y)))
        .max()
        .unwrap_or(0);
    assert_eq!(max_diff, 0, "golden mismatch");
}

#[test]
fn gradient_over_solid_is_monotonic() {
    let dir = work_dir("grad");
    let img = render("gradient_over_solid", &dir);
    let y = img.height() / 2;
    let row: Vec<u8> = (0..img.width()).map(|x| img.get_pixel(x, y).0[0]).collect();
    assert!(row.windows(2).all(|w| w[0] <= w[1]), "gradient row not monotonic: {row:?}");
    assert!(row.first() < row.last());
}

#[test]
fn gpu_matches_cpu_reference() {
    let dir = work_dir("gpu_parity");
    for scene in [
        "solid_grey",
        "gradient_over_solid",
        "three_track_transform",
        "compound_nested",
        "text_title",
    ] {
        let cpu = render(scene, &dir);
        let gpu = match render_with_backend(scene, &dir, "gpu") {
            Ok(img) => img,
            Err(stderr) if ci_without_gpu(&stderr) => {
                umbra_ffi::skip_unless_full_backends(&format!(
                    "CI without GPU adapter on {scene}: {stderr}"
                ));
                return;
            }
            Err(stderr) => panic!("gpu render failed on {scene}: {stderr}"),
        };
        assert_eq!(gpu.dimensions(), cpu.dimensions(), "dimension mismatch on {scene}");
        let mut max_diff = 0u8;
        let mut sum_diff = 0u64;
        let mut samples = 0u64;
        for (g, c) in gpu.pixels().zip(cpu.pixels()) {
            for ch in 0..4 {
                let d = g.0[ch].abs_diff(c.0[ch]);
                max_diff = max_diff.max(d);
                sum_diff += u64::from(d);
                samples += 1;
            }
        }
        let mean_diff = sum_diff as f64 / samples as f64;
        assert!(
            max_diff <= 1 && mean_diff <= 0.05,
            "{scene} GPU vs CPU mismatch: max_diff={max_diff} (limit 1), mean_diff={mean_diff:.6} (limit 0.05)"
        );
    }
}

/// M3-07 and M3-12 golden scenes: the CPU reference equals the committed golden exactly (GPU
/// parity is checked by `gpu_matches_cpu_reference`).
#[test]
fn m3_07_compositing_scenes_match_golden() {
    let dir = work_dir("m3_07");
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for scene in ["three_track_transform", "compound_nested", "text_title"] {
        let committed = repo_root.join(format!("tests/scenes/{scene}.umbra"));
        let cpu = render(scene, &dir);
        assert_eq!(
            std::fs::read_to_string(dir.join(format!("{scene}.umbra"))).expect("read regen"),
            std::fs::read_to_string(&committed).expect("read committed scene"),
            "committed {scene}.umbra drifted from --make-test-scene"
        );
        let golden = repo_root.join(format!("tests/golden/expected/{scene}_f0.png"));
        let expected = image::open(&golden)
            .unwrap_or_else(|e| panic!("missing golden {}: {e}", golden.display()))
            .to_rgba8();
        let (max_diff, _) = diff_stats(&cpu, &expected);
        assert_eq!(max_diff, 0, "{scene} CPU output differs from its golden");
    }
}

/// M3-08: every transition at progress 0, 0.5 and 1 equals its golden (CPU) and the GPU render
/// matches the CPU reference within 1.
#[test]
fn m3_08_transition_frames_match_golden_and_gpu() {
    let dir = work_dir("m3_08");
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scene = dir.join("transitions.umbra");
    let scene_s = scene.to_string_lossy().into_owned();
    assert!(run(&["--make-test-scene", "transitions", "--out", &scene_s]).status.success());
    assert_eq!(
        std::fs::read_to_string(&scene).expect("read regen"),
        std::fs::read_to_string(repo_root.join("tests/scenes/transitions.umbra"))
            .expect("read committed scene"),
        "committed transitions.umbra drifted from --make-test-scene"
    );
    let frames = [18, 24, 30, 42, 48, 54, 66, 72, 78, 90, 96, 102, 114, 120, 126, 138, 144, 150];
    for f in frames {
        let out = |b: &str| dir.join(format!("transitions_{b}_f{f}.png"));
        let mut ran_gpu = false;
        for b in ["cpu-reference", "gpu"] {
            let o = run(&[
                "--render-test",
                &scene_s,
                "--frame",
                &f.to_string(),
                "--out",
                &out(b).to_string_lossy(),
                "--backend",
                b,
            ]);
            let stderr = String::from_utf8_lossy(&o.stderr);
            if b == "gpu" && !o.status.success() && ci_without_gpu(&stderr) {
                umbra_ffi::skip_unless_full_backends("transitions GPU (CI without adapter)");
                continue;
            }
            assert!(o.status.success(), "{b} frame {f}: {stderr}");
            if b == "gpu" {
                ran_gpu = true;
            }
        }
        let cpu = image::open(out("cpu-reference")).expect("cpu png").to_rgba8();
        let golden = repo_root.join(format!("tests/golden/expected/transitions_f{f}.png"));
        let expected = image::open(&golden)
            .unwrap_or_else(|e| panic!("missing golden {}: {e}", golden.display()))
            .to_rgba8();
        assert_eq!(diff_stats(&cpu, &expected).0, 0, "frame {f} CPU differs from its golden");
        if ran_gpu {
            let gpu = image::open(out("gpu")).expect("gpu png").to_rgba8();
            let (max, mean) = diff_stats(&gpu, &cpu);
            assert!(max <= 1 && mean <= 0.05, "frame {f} GPU vs CPU max {max} mean {mean}");
        }
    }
}

fn ci_without_gpu(stderr: &str) -> bool {
    !umbra_ffi::require_full_backends()
        && std::env::var_os("CI").is_some()
        && std::env::var_os("UMBRA_GPU_ADAPTER").is_none()
        && (stderr.contains("no suitable GPU adapter")
            || stderr.contains("no hardware GPU adapter"))
}

fn diff_stats(a: &image::RgbaImage, b: &image::RgbaImage) -> (u8, f64) {
    assert_eq!(a.dimensions(), b.dimensions(), "dimension mismatch");
    let mut max_diff = 0u8;
    let mut sum_diff = 0u64;
    let mut samples = 0u64;
    for (pa, pb) in a.pixels().zip(b.pixels()) {
        for ch in 0..4 {
            let d = pa.0[ch].abs_diff(pb.0[ch]);
            max_diff = max_diff.max(d);
            sum_diff += u64::from(d);
            samples += 1;
        }
    }
    (max_diff, sum_diff as f64 / samples.max(1) as f64)
}

fn render_scene_file(
    scene_path: &Path,
    frame: i64,
    out_png: &Path,
    backend: &str,
) -> Result<image::RgbaImage, (Option<i32>, String)> {
    let s = scene_path.to_string_lossy().into_owned();
    let f = frame.to_string();
    let p = out_png.to_string_lossy().into_owned();
    let o = run(&["--render-test", &s, "--frame", &f, "--out", &p, "--backend", backend]);
    if o.status.code() != Some(0) {
        return Err((o.status.code(), String::from_utf8_lossy(&o.stderr).into_owned()));
    }
    Ok(image::open(out_png)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", out_png.display()))
        .to_rgba8())
}

#[test]
fn media_testsrc2_frames_0_and_47_match_golden_and_gpu() {
    let dir = work_dir("media_testsrc2");
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scene_path = repo_root.join("tests/scenes/media_testsrc2.umbra");
    assert!(scene_path.is_file(), "missing scene {}", scene_path.display());

    // Confirm --make-test-scene generates identical project structure.
    let regen = dir.join("regen_media_testsrc2.umbra");
    let regen_s = regen.to_string_lossy().into_owned();
    let o = run(&["--make-test-scene", "media_testsrc2", "--out", &regen_s]);
    assert!(o.status.success(), "--make-test-scene media_testsrc2 failed");
    assert_eq!(
        std::fs::read_to_string(&regen).expect("read regen"),
        std::fs::read_to_string(&scene_path).expect("read committed scene"),
        "committed media_testsrc2.umbra drifted from --make-test-scene"
    );

    let media_file = repo_root.join("target/test-media/prores_hq_10bit.mov");
    if !umbra_ffi::media_backend_info().ffmpeg_enabled {
        let err = render_scene_file(&scene_path, 0, &dir.join("unsupported.png"), "cpu-reference")
            .expect_err("expected EXIT_UNSUPPORTED when ffmpeg compiled out");
        assert_eq!(err.0, Some(3), "expected exit code 3, got {:?}: {}", err.0, err.1);
        umbra_ffi::skip_unless_full_backends("media_testsrc2 pixel checks (UMBRA_WITH_FFMPEG=OFF)");
        return;
    }
    if !media_file.is_file() {
        umbra_ffi::skip_unless_full_backends(
            "media_testsrc2 pixel checks: generate fixtures via tools/generate_test_media.ps1",
        );
        return;
    }

    for frame in [0_i64, 47] {
        let cpu = render_scene_file(
            &scene_path,
            frame,
            &dir.join(format!("cpu_f{frame}.png")),
            "cpu-reference",
        )
        .unwrap_or_else(|(code, err)| {
            panic!("cpu-reference failed on media_testsrc2 frame {frame} (code={code:?}): {err}")
        });
        let golden_path =
            repo_root.join(format!("tests/golden/expected/media_testsrc2_f{frame}.png"));
        let expected = image::open(&golden_path)
            .unwrap_or_else(|e| panic!("missing golden {}: {e}", golden_path.display()))
            .to_rgba8();
        let (max_gold_diff, mean_gold_diff) = diff_stats(&cpu, &expected);
        assert_eq!(
            max_gold_diff, 0,
            "media_testsrc2 frame {frame} CPU output differed from golden (max={max_gold_diff}, mean={mean_gold_diff:.6})"
        );

        let gpu = match render_scene_file(
            &scene_path,
            frame,
            &dir.join(format!("gpu_f{frame}.png")),
            "gpu",
        ) {
            Ok(img) => img,
            Err((_, stderr)) if ci_without_gpu(&stderr) => {
                umbra_ffi::skip_unless_full_backends(&format!(
                    "media_testsrc2 GPU check frame {frame} (CI without adapter)"
                ));
                continue;
            }
            Err((code, stderr)) => {
                panic!(
                    "gpu render failed on media_testsrc2 frame {frame} (code={code:?}): {stderr}"
                )
            }
        };
        let (max_diff, mean_diff) = diff_stats(&gpu, &cpu);
        assert!(
            max_diff <= 1 && mean_diff <= 0.05,
            "media_testsrc2 frame {frame} GPU vs CPU mismatch: max_diff={max_diff}, mean_diff={mean_diff:.6}"
        );
    }
}

#[test]
fn image_sequence_and_exr_media_render_cpu_and_gpu() {
    use umbra_app::image_seq::{
        ExrChromaticities, ExrCompression, ExrPixels, PngImage, PngPixels, write_exr_rgba,
        write_png,
    };
    use umbra_core::ids::{BinId, MediaId};
    use umbra_core::project::{MediaItem, MediaKind, MediaMetadata, Project};
    use umbra_core::time::{FrameRange, Rational};
    use umbra_core::timeline::{Clip, ClipSource, Timeline, Track, TrackKind};

    let dir = work_dir("img_seq_render");
    let seq_dir = dir.join("seq");
    std::fs::create_dir_all(&seq_dir).expect("seq dir");

    // 2 frames of 16-bit PNG sequence (`64x36`) with distinct colour per frame.
    let (w, h) = (32u32, 24u32);
    for (idx, val) in [(1u32, [60000u16, 12000, 8000]), (2u32, [8000u16, 52000, 18000])] {
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for _ in 0..(w * h) {
            rgb.extend_from_slice(&val);
        }
        write_png(
            &seq_dir.join(format!("bg_{idx:04}.png")),
            &PngImage { width: w, height: h, pixels: PngPixels::Rgb16(rgb) },
        )
        .expect("write png frame");
    }

    // Half-float EXR overlay with UWG chromaticities at 50% opacity.
    let exr_path = dir.join("overlay.exr");
    let exr_f32 = [0.25_f32, 0.45, 0.15, 1.0].repeat((w * h) as usize);
    write_exr_rgba(
        &exr_path,
        w as usize,
        h as usize,
        ExrCompression::Piz,
        Some(ExrChromaticities::uwg()),
        &ExrPixels::half_from_rgba32f(&exr_f32),
    )
    .expect("write exr");

    let mut proj = Project::new("seq_render");
    proj.settings.timeline_width = w;
    proj.settings.timeline_height = h;
    let png_id = MediaId::from_u128(101);
    let exr_id = MediaId::from_u128(102);
    proj.media_pool.items.push(MediaItem {
        id: png_id,
        kind: MediaKind::ImageSequence,
        path: "seq/bg_%04d.png".to_owned(),
        name: "bg_seq".to_owned(),
        metadata: MediaMetadata::default(),
        proxy_path: None,
        waveform_cache: None,
        fingerprint: None,
        bin: BinId::from_u128(1),
        color: None,
    });
    proj.media_pool.items.push(MediaItem {
        id: exr_id,
        kind: MediaKind::Image,
        path: "overlay.exr".to_owned(),
        name: "overlay".to_owned(),
        metadata: MediaMetadata::default(),
        proxy_path: None,
        waveform_cache: None,
        fingerprint: None,
        bin: BinId::from_u128(1),
        color: None,
    });

    let mut tl = Timeline::new("Main", Rational::FPS_24);
    tl.video_tracks[0]
        .insert_clip(Clip::new("bg", ClipSource::Media(png_id), FrameRange::new(0, 2)))
        .expect("insert bg");
    let mut v2 = Track::new(TrackKind::Video, "V2");
    let mut ov = Clip::new("exr", ClipSource::Media(exr_id), FrameRange::new(0, 2));
    ov.opacity = 0.5;
    v2.insert_clip(ov).expect("insert exr");
    tl.video_tracks.push(v2);
    proj.active_timeline = Some(tl.id);
    proj.timelines.push(tl);

    let scene_path = dir.join("seq_scene.umbra");
    umbra_core::io::save(&proj, &scene_path).expect("save seq scene");

    let f0_cpu =
        render_scene_file(&scene_path, 0, &dir.join("cpu0.png"), "cpu-reference").expect("cpu0");
    let f1_cpu =
        render_scene_file(&scene_path, 1, &dir.join("cpu1.png"), "cpu-reference").expect("cpu1");
    assert_ne!(f0_cpu.get_pixel(0, 0).0, f1_cpu.get_pixel(0, 0).0);

    for f in [0_i64, 1] {
        let cpu = if f == 0 { &f0_cpu } else { &f1_cpu };
        match render_scene_file(&scene_path, f, &dir.join(format!("gpu{f}.png")), "gpu") {
            Ok(gpu) => {
                let (max_diff, mean_diff) = diff_stats(&gpu, cpu);
                assert!(
                    max_diff <= 1 && mean_diff <= 0.05,
                    "PNG16+EXR seq frame {f} GPU vs CPU mismatch: max={max_diff}, mean={mean_diff:.6}"
                );
            }
            Err((_, stderr)) if ci_without_gpu(&stderr) => {
                umbra_ffi::skip_unless_full_backends(&format!(
                    "image_sequence GPU check frame {f} (CI without adapter)"
                ));
            }
            Err((code, stderr)) => {
                panic!("image_sequence GPU render failed frame {f} (code={code:?}): {stderr}");
            }
        }
    }
}

#[test]
fn wayang_two_lamps_colored_matches_golden() {
    let dir = work_dir("wayang_two_lamps_colored");
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scene_path = repo_root.join("tests/scenes/wayang_two_lamps_colored.umbra");
    let golden_path = repo_root.join("tests/golden/wayang_two_lamps_colored_f24.png");
    let expected = image::open(&golden_path)
        .unwrap_or_else(|e| panic!("missing golden {}: {e}", golden_path.display()))
        .to_rgba8();

    let cpu = render_scene_file(&scene_path, 24, &dir.join("cpu_f24.png"), "cpu-reference")
        .expect("wayang cpu f24");
    let (cpu_max, cpu_mean) = diff_stats(&cpu, &expected);
    assert!(
        cpu_max <= 1 && cpu_mean <= 0.01,
        "wayang CPU f24 vs golden mismatch: max={cpu_max}, mean={cpu_mean:.6}"
    );

    match render_scene_file(&scene_path, 24, &dir.join("gpu_f24.png"), "gpu") {
        Ok(gpu) => {
            let (gpu_max, gpu_mean) = diff_stats(&gpu, &expected);
            assert!(
                gpu_max <= 1 && gpu_mean <= 0.05,
                "wayang GPU f24 vs golden mismatch: max={gpu_max}, mean={gpu_mean:.6}"
            );
            let (par_max, par_mean) = diff_stats(&gpu, &cpu);
            assert!(
                par_max <= 1 && par_mean <= 0.05,
                "wayang GPU vs CPU f24 mismatch: max={par_max}, mean={par_mean:.6}"
            );
        }
        Err((_, stderr)) if ci_without_gpu(&stderr) => {
            umbra_ffi::skip_unless_full_backends("wayang GPU check (CI without adapter)");
        }
        Err((code, stderr)) => {
            panic!("wayang GPU render failed f24 (code={code:?}): {stderr}");
        }
    }
}
