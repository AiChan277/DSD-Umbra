//! Build-time SVG rasterisation (via `resvg`) and 8-bit SDF icon atlas builder
//! (`docs/UI_TOKENS.md` §6, `TASKS.md` M1-08). Compiled both in `build.rs` and in
//! `icons::tests` so there is a single source of truth.

use std::path::{Path, PathBuf};

pub const CELL_PX: u32 = 64;
pub const PAD_PX: f32 = 8.0;
pub const SPREAD_PX: f32 = 6.0;

#[derive(Debug, Clone)]
pub struct BuiltIcon {
    pub id: String,
    pub category: String,
    pub name: String,
    pub px_rect: [u32; 4],
    pub inside_pixels: usize,
    pub outside_pixels: usize,
    pub max_border_sdf: u8,
}

#[derive(Debug, Clone)]
pub struct BuiltAtlas {
    pub width: u32,
    pub height: u32,
    pub sdf_bytes: Vec<u8>,
    pub icons: Vec<BuiltIcon>,
    pub source_files: Vec<PathBuf>,
}

pub fn collect_svgs(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    walk_svgs(root, &mut files)?;
    files.sort();
    Ok(files)
}

fn walk_svgs(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let rd = std::fs::read_dir(dir)
        .map_err(|e| format!("failed to read icon dir {}: {e}", dir.display()))?;
    for entry in rd {
        let entry = entry.map_err(|e| format!("dir entry error in {}: {e}", dir.display()))?;
        let path = entry.path();
        if path.is_dir() {
            walk_svgs(&path, out)?;
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
            out.push(path);
        }
    }
    Ok(())
}

pub fn build_atlas(icons_root: &Path) -> Result<BuiltAtlas, String> {
    let files = collect_svgs(icons_root)?;
    if files.is_empty() {
        return Err(format!("no SVG icons found under {}", icons_root.display()));
    }

    let count = files.len();
    let cols = (count as f64).sqrt().ceil() as u32;
    let rows = (count as u32).div_ceil(cols);
    let width = cols * CELL_PX;
    let height = rows * CELL_PX;
    let mut sdf_bytes = vec![0u8; (width * height) as usize];
    let mut icons = Vec::with_capacity(count);

    for (idx, path) in files.iter().enumerate() {
        let rel = path
            .strip_prefix(icons_root)
            .map_err(|e| format!("strip_prefix failed for {}: {e}", path.display()))?;
        let rel_no_ext = rel.with_extension("");
        let id = rel_no_ext.to_string_lossy().replace('\\', "/");
        let name = rel_no_ext
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| id.clone());
        let category =
            rel_no_ext.parent().and_then(|p| p.to_str()).unwrap_or("").replace('\\', "/");

        let raw_svg = std::fs::read_to_string(path)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        let normalized_svg = raw_svg.replace("currentColor", "#FFFFFF");
        let opts = resvg::usvg::Options::default();
        let resolvers = resvg::usvg::Resolvers::default();
        let tree = resvg::usvg::Tree::from_str(&normalized_svg, &opts, &resolvers)
            .map_err(|e| format!("failed to parse SVG {}: {e}", path.display()))?;

        let mut pixmap = resvg::tiny_skia::Pixmap::new(CELL_PX, CELL_PX)
            .ok_or_else(|| "failed to allocate tiny_skia Pixmap".to_owned())?;
        let svg_size = tree.size();
        let max_dim = svg_size.width().max(svg_size.height()).max(1.0);
        let draw_box = CELL_PX as f32 - 2.0 * PAD_PX;
        let scale = draw_box / max_dim;
        let tx = PAD_PX + (draw_box - svg_size.width() * scale) * 0.5;
        let ty = PAD_PX + (draw_box - svg_size.height() * scale) * 0.5;
        let transform =
            resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);
        let mut pix_mut = pixmap.as_mut();
        resvg::render(&tree, transform, &mut pix_mut);

        let cell_sdf = compute_cell_sdf(pixmap.data(), CELL_PX as usize);

        let col = (idx as u32) % cols;
        let row = (idx as u32) / cols;
        let x0 = col * CELL_PX;
        let y0 = row * CELL_PX;

        let mut inside_pixels = 0usize;
        let mut outside_pixels = 0usize;
        let mut max_border_sdf = 0u8;
        let n = CELL_PX as usize;
        for ly in 0..n {
            for lx in 0..n {
                let v = cell_sdf[ly * n + lx];
                if v > 128 {
                    inside_pixels += 1;
                } else if v < 128 {
                    outside_pixels += 1;
                }
                if lx == 0 || ly == 0 || lx + 1 == n || ly + 1 == n {
                    max_border_sdf = max_border_sdf.max(v);
                }
                let gy = (y0 as usize) + ly;
                let gx = (x0 as usize) + lx;
                sdf_bytes[gy * (width as usize) + gx] = v;
            }
        }

        icons.push(BuiltIcon {
            id,
            category,
            name,
            px_rect: [x0, y0, CELL_PX, CELL_PX],
            inside_pixels,
            outside_pixels,
            max_border_sdf,
        });
    }

    Ok(BuiltAtlas { width, height, sdf_bytes, icons, source_files: files })
}

/// Exact 2D squared Euclidean distance transform (Felzenszwalb & Huttenlocher 2012)
/// converting an RGBA mask into an 8-bit SDF centered at 128.
fn compute_cell_sdf(rgba: &[u8], n: usize) -> Vec<u8> {
    const INF: f32 = 1e12;
    let mut outside_grid = vec![INF; n * n];
    let mut inside_grid = vec![INF; n * n];
    for i in 0..(n * n) {
        let a = rgba[i * 4 + 3];
        if a >= 128 {
            outside_grid[i] = 0.0;
        } else {
            inside_grid[i] = 0.0;
        }
    }

    let dist_out = edt_2d(&outside_grid, n);
    let dist_in = edt_2d(&inside_grid, n);

    let mut out = Vec::with_capacity(n * n);
    for i in 0..(n * n) {
        let a_norm = f32::from(rgba[i * 4 + 3]) / 255.0;
        let sd = if a_norm >= 0.5 {
            dist_in[i].sqrt() - 0.5 + (a_norm - 0.5)
        } else {
            -(dist_out[i].sqrt() - 0.5 + (0.5 - a_norm))
        };
        let encoded = (128.0 + (sd / SPREAD_PX) * 127.0).clamp(0.0, 255.0).round() as u8;
        out.push(encoded);
    }
    out
}

fn edt_2d(grid: &[f32], n: usize) -> Vec<f32> {
    let mut tmp = vec![0.0f32; n * n];
    let mut out = vec![0.0f32; n * n];
    let mut f = vec![0.0f32; n];
    let mut d = vec![0.0f32; n];
    let mut v = vec![0usize; n];
    let mut z = vec![0.0f32; n + 1];

    // Columns
    for x in 0..n {
        for y in 0..n {
            f[y] = grid[y * n + x];
        }
        edt_1d(&f, &mut d, &mut v, &mut z);
        for y in 0..n {
            tmp[y * n + x] = d[y];
        }
    }
    // Rows
    for y in 0..n {
        let row = &tmp[y * n..(y + 1) * n];
        edt_1d(row, &mut d, &mut v, &mut z);
        out[y * n..(y + 1) * n].copy_from_slice(&d);
    }
    out
}

fn edt_1d(f: &[f32], d: &mut [f32], v: &mut [usize], z: &mut [f32]) {
    let n = f.len();
    let mut k = 0usize;
    v[0] = 0;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;
    for q in 1..n {
        let mut s = loop {
            let vk = v[k] as f32;
            let qf = q as f32;
            let s_val = ((f[q] + qf * qf) - (f[v[k]] + vk * vk)) / (2.0 * qf - 2.0 * vk);
            if s_val <= z[k] {
                if k == 0 {
                    break s_val;
                }
                k -= 1;
            } else {
                break s_val;
            }
        };
        if k == 0 && s <= z[0] {
            v[0] = q;
            z[0] = f32::NEG_INFINITY;
            z[1] = f32::INFINITY;
        } else {
            k += 1;
            v[k] = q;
            z[k] = s;
            z[k + 1] = f32::INFINITY;
        }
        let _ = &mut s;
    }
    k = 0;
    for (q, dq) in d.iter_mut().enumerate().take(n) {
        let qf = q as f32;
        while z[k + 1] < qf {
            k += 1;
        }
        let dx = qf - v[k] as f32;
        *dq = dx * dx + f[v[k]];
    }
}
