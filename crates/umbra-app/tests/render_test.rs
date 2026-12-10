//! Gate VG-CLI-001 (headless render test). Drives the real `umbra-app` binary the
//! same way the agent and CI do:
//!
//! ```text
//! umbra-app --make-test-scene solid_grey --out scene.umbra
//! umbra-app --render-test scene.umbra --frame 0 --out out.png
//! ```
//!
//! Pass criteria: exit code 0, PNG exists, every pixel of `solid_grey` equals the
//! documented 8-bit value 125 (scene-linear 0.18 grey in Umbra Wide Gamut,
//! converted to Rec.709 and encoded with BT.1886 2.4), and the frame matches the
//! committed golden image `tests/golden/expected/solid_grey_f0.png` exactly.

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

fn render(scene: &str, dir: &Path) -> image::RgbaImage {
    let scene_path = dir.join(format!("{scene}.umbra"));
    let png = dir.join(format!("{scene}.png"));
    let s = scene_path.to_string_lossy().into_owned();
    let p = png.to_string_lossy().into_owned();
    let o = run(&["--make-test-scene", scene, "--out", &s]);
    assert!(o.status.success(), "make-test-scene failed: {}", String::from_utf8_lossy(&o.stderr));
    let o = run(&["--render-test", &s, "--frame", "0", "--out", &p]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "render-test failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    image::open(&png).unwrap_or_else(|e| panic!("cannot read {}: {e}", png.display())).to_rgba8()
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
fn gpu_backend_reports_unsupported_until_m1_07() {
    let dir = work_dir("gpu");
    let s = dir.join("s.umbra").to_string_lossy().into_owned();
    let p = dir.join("o.png").to_string_lossy().into_owned();
    assert!(run(&["--make-test-scene", "solid_grey", "--out", &s]).status.success());
    let o = run(&["--render-test", &s, "--out", &p, "--backend", "gpu"]);
    assert_eq!(o.status.code(), Some(3));
}
