//! Build script for `umbra-ui`: rasterises every SVG under `docs/design/icons`
//! via `resvg` into an 8-bit SDF icon atlas embedded in the crate (`TASKS.md` M1-08).

#[path = "src/atlas_gen.rs"]
mod atlas_gen;

use std::fmt::Write as _;
use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let icons_dir = manifest_dir.join("../../docs/design/icons");
    println!("cargo:rerun-if-changed={}", icons_dir.display());

    let atlas = match atlas_gen::build_atlas(&icons_dir) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("umbra-ui icon atlas build failed: {e}");
            std::process::exit(1);
        }
    };
    for p in &atlas.source_files {
        println!("cargo:rerun-if-changed={}", p.display());
    }
    for icon in &atlas.icons {
        if icon.inside_pixels == 0 || icon.outside_pixels == 0 || icon.max_border_sdf >= 128 {
            eprintln!(
                "invalid SDF glyph for '{}' (in={}, out={}, max_border={})",
                icon.id, icon.inside_pixels, icon.outside_pixels, icon.max_border_sdf
            );
            std::process::exit(1);
        }
    }

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
    if let Err(e) = std::fs::write(out_dir.join("icon_atlas.bin"), &atlas.sdf_bytes) {
        eprintln!("failed to write icon_atlas.bin: {e}");
        std::process::exit(1);
    }

    let mut rs = String::new();
    let _ = writeln!(rs, "pub const ATLAS_WIDTH: u32 = {};", atlas.width);
    let _ = writeln!(rs, "pub const ATLAS_HEIGHT: u32 = {};", atlas.height);
    let _ = writeln!(rs, "pub const ICON_CELL_PX: u32 = {};", atlas_gen::CELL_PX);
    let _ = writeln!(rs, "pub const ICON_SDF_SPREAD_PX: f32 = {:.1};", atlas_gen::SPREAD_PX);
    let _ = writeln!(rs, "pub static ICON_ENTRIES: &[IconEntry] = &[");
    for icon in &atlas.icons {
        let [x, y, w, h] = icon.px_rect;
        let _ = writeln!(
            rs,
            "    IconEntry {{ id: {:?}, category: {:?}, name: {:?}, px_rect: [{x}, {y}, {w}, {h}], uv_min: [{x}.0 / ATLAS_WIDTH as f32, {y}.0 / ATLAS_HEIGHT as f32], uv_max: [{}.0 / ATLAS_WIDTH as f32, {}.0 / ATLAS_HEIGHT as f32] }},",
            icon.id,
            icon.category,
            icon.name,
            x + w,
            y + h,
        );
    }
    let _ = writeln!(rs, "];");
    if let Err(e) = std::fs::write(out_dir.join("icon_atlas.rs"), rs) {
        eprintln!("failed to write icon_atlas.rs: {e}");
        std::process::exit(1);
    }

    let keymaps_dir = manifest_dir.join("../../assets/keymaps");
    let mut km_rs = String::new();
    for (const_name, stem) in [
        ("BUILTIN_KEYMAP_DEFAULT", "davinci"),
        ("BUILTIN_KEYMAP_PREMIERE", "premiere"),
        ("BUILTIN_KEYMAP_BLENDER", "blender"),
    ] {
        let p = keymaps_dir.join(format!("{stem}.toml"));
        println!("cargo:rerun-if-changed={}", p.display());
        let text = match std::fs::read_to_string(&p) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("failed to read {}: {e}", p.display());
                std::process::exit(1);
            }
        };
        let _ = writeln!(km_rs, "const {const_name}: &str = {text:?};");
    }
    if let Err(e) = std::fs::write(out_dir.join("builtin_keymaps.rs"), km_rs) {
        eprintln!("failed to write builtin_keymaps.rs: {e}");
        std::process::exit(1);
    }
}
