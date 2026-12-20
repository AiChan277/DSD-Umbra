//! LUT browser data model and node LUT helpers (`SPEC_COLOR_PAGE.md` §6.2, §9, M4-05).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Supported LUT extensions (`SPEC_COLOR_PAGE.md` §9.1).
pub const LUT_EXTENSIONS: &[&str] =
    &["cube", "3dl", "csp", "clf", "ctf", "spi1d", "spi3d", "cdl", "cc", "ccc"];

/// One discovered LUT entry shown in the Color page LUT browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LutBrowserEntry {
    pub name: String,
    /// Relative folder group inside its scan root (`""` for root-level files).
    pub folder: String,
    pub path: PathBuf,
    pub extension: String,
    pub favorite: bool,
}

/// Recursive folder-grouped LUT browser state (no thumbnail decode yet; M5-08 adds previews).
#[derive(Debug, Clone, Default)]
pub struct LutBrowserModel {
    pub roots: Vec<PathBuf>,
    pub entries: Vec<LutBrowserEntry>,
    pub favorites: BTreeSet<PathBuf>,
    pub search: String,
}

impl LutBrowserModel {
    #[must_use]
    pub fn new(roots: Vec<PathBuf>) -> Self {
        let mut m = Self { roots, ..Self::default() };
        m.rescan();
        m
    }

    /// Recursively scan configured LUT folders (`SPEC_COLOR 9.2`).
    pub fn rescan(&mut self) {
        self.entries.clear();
        for root in &self.roots.clone() {
            if root.is_dir() {
                scan_dir(root, root, &self.favorites, &mut self.entries);
            }
        }
        self.entries.sort_by(|a, b| a.folder.cmp(&b.folder).then_with(|| a.name.cmp(&b.name)));
    }

    /// Toggle favourite flag for `path`.
    pub fn toggle_favorite(&mut self, path: &Path) -> bool {
        let fav = if self.favorites.remove(path) {
            false
        } else {
            self.favorites.insert(path.to_path_buf());
            true
        };
        for e in &mut self.entries {
            if e.path == path {
                e.favorite = fav;
            }
        }
        fav
    }

    /// Entries filtered by `self.search` and grouped by folder name.
    #[must_use]
    pub fn grouped(&self) -> BTreeMap<String, Vec<&LutBrowserEntry>> {
        let q = self.search.trim().to_ascii_lowercase();
        let mut out: BTreeMap<String, Vec<&LutBrowserEntry>> = BTreeMap::new();
        for e in &self.entries {
            if !q.is_empty()
                && !e.name.to_ascii_lowercase().contains(&q)
                && !e.folder.to_ascii_lowercase().contains(&q)
            {
                continue;
            }
            out.entry(e.folder.clone()).or_default().push(e);
        }
        out
    }

    /// Returns only favourite entries.
    #[must_use]
    pub fn favorite_entries(&self) -> Vec<&LutBrowserEntry> {
        self.entries.iter().filter(|e| e.favorite).collect()
    }
}

fn scan_dir(
    root: &Path,
    dir: &Path,
    favorites: &BTreeSet<PathBuf>,
    out: &mut Vec<LutBrowserEntry>,
) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_dir(root, &path, favorites, out);
            continue;
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if !LUT_EXTENSIONS.contains(&ext.as_str()) {
            continue;
        }
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
        let folder = path
            .parent()
            .and_then(|p| p.strip_prefix(root).ok())
            .map(|rel| rel.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let favorite = favorites.contains(&path);
        out.push(LutBrowserEntry { name, folder, path, extension: ext, favorite });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_lut_position_is_post() {
        assert_eq!(
            umbra_core::color_graph::LutPosition::default(),
            umbra_core::color_graph::LutPosition::Post
        );
    }

    #[test]
    fn browser_scans_groups_filters_and_favorites() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("umbra_lut_browser_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Film"))?;
        std::fs::create_dir_all(dir.join("Camera"))?;
        let f1 = dir.join("Film/Warm.cube");
        let f2 = dir.join("Camera/LogTo709.spi3d");
        let f3 = dir.join("readme.txt");
        std::fs::write(&f1, "# stub\n")?;
        std::fs::write(&f2, "# stub\n")?;
        std::fs::write(&f3, "ignored\n")?;

        let mut model = LutBrowserModel::new(vec![dir.clone()]);
        assert_eq!(model.entries.len(), 2);
        let groups = model.grouped();
        assert!(groups.contains_key("Film"));
        assert!(groups.contains_key("Camera"));
        assert!(model.toggle_favorite(&f1));
        assert_eq!(model.favorite_entries().len(), 1);
        model.search = "warm".into();
        assert_eq!(model.grouped().len(), 1);

        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn cube_export_parse_tetrahedral_roundtrip_and_cdl() -> Result<(), String> {
        let eval_grade = |c: [f32; 3]| {
            [
                (c[0] * 1.15 + 0.02).clamp(0.0, 1.0).powf(0.92),
                (c[1] * 0.96 + 0.01).clamp(0.0, 1.0).powf(1.04),
                (c[2] * 1.08 - 0.01).clamp(0.0, 1.0).powf(0.98),
            ]
        };
        for (size, bound) in [(17_usize, 0.02_f32), (33, 0.008), (65, 0.004)] {
            let text = export_cube_3d(size, "Umbra Test", [0.0; 3], [1.0; 3], None, &eval_grade)?;
            let lut = parse_cube(&text)?;
            assert_eq!(lut.size_3d, size);
            let mut max_err = 0.0_f32;
            for r in 0..7 {
                for g in 0..7 {
                    for b in 0..7 {
                        let px = [r as f32 / 6.0, g as f32 / 6.0, b as f32 / 6.0];
                        let exp = eval_grade(px);
                        let got = eval_tetrahedral(&lut, px);
                        for ch in 0..3 {
                            max_err = max_err.max((got[ch] - exp[ch]).abs());
                        }
                    }
                }
            }
            assert!(max_err <= bound, "size {size} max_err {max_err} > {bound}");
        }

        // Spatial-op rejection (`SPEC_COLOR 9.5`).
        let mut g = umbra_core::color_graph::NodeGraph::default_clip_graph();
        if let Some(umbra_core::color_graph::ColorNodeKind::Corrector(c)) =
            g.nodes.iter_mut().find_map(|n| match &mut n.kind {
                umbra_core::color_graph::ColorNodeKind::Corrector(_) => Some(&mut n.kind),
                _ => None,
            })
        {
            c.primaries.midtone_detail = 15.0;
        }
        assert!(check_lut_exportable(&g).is_err());

        // CDL XML round-trip.
        let cdl = CdlParams {
            slope: [1.1, 0.95, 1.05],
            offset: [0.02, -0.01, 0.0],
            power: [0.9, 1.0, 1.1],
            sat: 1.12,
        };
        let xml = cdl.to_cdl_xml("shot_010")?;
        let back = CdlParams::parse_cdl_xml(&xml)?;
        for ch in 0..3 {
            assert!((back.slope[ch] - cdl.slope[ch]).abs() < 1e-6);
            assert!((back.offset[ch] - cdl.offset[ch]).abs() < 1e-6);
            assert!((back.power[ch] - cdl.power[ch]).abs() < 1e-6);
        }
        assert!((back.sat - cdl.sat).abs() < 1e-6);

        // Thumbnail preview generation.
        let text = export_cube_3d(17, "Thumb", [0.0; 3], [1.0; 3], None, &eval_grade)?;
        let lut = parse_cube(&text)?;
        let thumb = render_lut_thumbnail(&lut, 128, 72);
        assert_eq!(thumb.len(), 128 * 72);
        Ok(())
    }
}

/// Parsed `.cube` 1D-shaper + 3D LUT (`SPEC_COLOR_PAGE.md` §9.1, M5-08).
#[derive(Debug, Clone, PartialEq)]
pub struct CubeLut {
    pub title: String,
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
    pub shaper_min: f32,
    pub shaper_max: f32,
    pub lut_1d: Vec<[f32; 3]>,
    pub size_3d: usize,
    /// Red varies fastest, then green, then blue (`len == size_3d^3`).
    pub lut_3d: Vec<[f32; 3]>,
}

/// Parse an Adobe/Resolve `.cube` file supporting optional 1D shaper + 3D lattice.
pub fn parse_cube(text: &str) -> Result<CubeLut, String> {
    let mut title = String::new();
    let mut domain_min = [0.0_f32; 3];
    let mut domain_max = [1.0_f32; 3];
    let mut shaper_min = 0.0_f32;
    let mut shaper_max = 1.0_f32;
    let mut size_1d = 0_usize;
    let mut size_3d = 0_usize;
    let mut raw: Vec<[f32; 3]> = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let mut parts = t.split_whitespace();
        let Some(head) = parts.next() else { continue };
        match head {
            "TITLE" => {
                title = t.trim_start_matches("TITLE").trim().trim_matches('"').to_owned();
            }
            "LUT_1D_SIZE" => {
                size_1d = parts
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| format!("invalid LUT_1D_SIZE: {t}"))?;
            }
            "LUT_3D_SIZE" => {
                size_3d = parts
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| format!("invalid LUT_3D_SIZE: {t}"))?;
            }
            "DOMAIN_MIN" => {
                domain_min = parse_triple(&mut parts, t)?;
            }
            "DOMAIN_MAX" => {
                domain_max = parse_triple(&mut parts, t)?;
            }
            "LUT_1D_INPUT_RANGE" => {
                shaper_min = parts
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| format!("invalid LUT_1D_INPUT_RANGE: {t}"))?;
                shaper_max = parts
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| format!("invalid LUT_1D_INPUT_RANGE: {t}"))?;
            }
            "LUT_3D_INPUT_RANGE" => {
                let lo = parts
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| format!("invalid LUT_3D_INPUT_RANGE: {t}"))?;
                let hi = parts
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| format!("invalid LUT_3D_INPUT_RANGE: {t}"))?;
                domain_min = [lo; 3];
                domain_max = [hi; 3];
            }
            _ => {
                let r: f32 = head.parse().map_err(|_| format!("unexpected token in .cube: {t}"))?;
                let g: f32 = parts
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| format!("missing G in .cube row: {t}"))?;
                let b: f32 = parts
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| format!("missing B in .cube row: {t}"))?;
                raw.push([r, g, b]);
            }
        }
    }
    let expected_3d = size_3d.saturating_mul(size_3d).saturating_mul(size_3d);
    let expected_total = size_1d + expected_3d;
    if raw.len() != expected_total {
        return Err(format!(
            ".cube sample count mismatch: expected {expected_total} ({size_1d} 1D + {expected_3d} 3D), got {}",
            raw.len()
        ));
    }
    if size_3d > 0 && size_3d < 2 {
        return Err("LUT_3D_SIZE must be >= 2".to_owned());
    }
    let lut_1d = raw[..size_1d].to_vec();
    let lut_3d = raw[size_1d..].to_vec();
    Ok(CubeLut { title, domain_min, domain_max, shaper_min, shaper_max, lut_1d, size_3d, lut_3d })
}

fn parse_triple<'a>(
    parts: &mut impl Iterator<Item = &'a str>,
    line: &str,
) -> Result<[f32; 3], String> {
    let x = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("invalid triple in .cube: {line}"))?;
    let y = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("invalid triple in .cube: {line}"))?;
    let z = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("invalid triple in .cube: {line}"))?;
    Ok([x, y, z])
}

fn eval_1d_shaper(lut: &CubeLut, rgb: [f32; 3]) -> [f32; 3] {
    let n = lut.lut_1d.len();
    if n < 2 {
        return rgb;
    }
    let inv = 1.0 / (lut.shaper_max - lut.shaper_min).max(1e-6);
    std::array::from_fn(|ch| {
        let t = ((rgb[ch] - lut.shaper_min) * inv).clamp(0.0, 1.0) * (n - 1) as f32;
        let i0 = (t.floor() as usize).min(n - 2);
        let f = t - i0 as f32;
        lut.lut_1d[i0][ch] + (lut.lut_1d[i0 + 1][ch] - lut.lut_1d[i0][ch]) * f
    })
}

#[inline]
fn at_3d(lut: &CubeLut, r: usize, g: usize, b: usize) -> [f32; 3] {
    lut.lut_3d[(b * lut.size_3d + g) * lut.size_3d + r]
}

/// Evaluate a [`CubeLut`] using tetrahedral interpolation (`SPEC_COLOR 9.4`, matches `lut3d.wgsl`).
#[must_use]
pub fn eval_tetrahedral(lut: &CubeLut, rgb: [f32; 3]) -> [f32; 3] {
    let c = eval_1d_shaper(lut, rgb);
    let n = lut.size_3d;
    if n < 2 {
        return c;
    }
    let max_i = (n - 2) as f32;
    let coord = |ch: usize| {
        let span = (lut.domain_max[ch] - lut.domain_min[ch]).max(1e-6);
        ((c[ch] - lut.domain_min[ch]) / span).clamp(0.0, 1.0) * (n - 1) as f32
    };
    let xr = coord(0);
    let xg = coord(1);
    let xb = coord(2);
    let r0 = xr.floor().min(max_i) as usize;
    let g0 = xg.floor().min(max_i) as usize;
    let b0 = xb.floor().min(max_i) as usize;
    let fr = xr - r0 as f32;
    let fg = xg - g0 as f32;
    let fb = xb - b0 as f32;
    let c000 = at_3d(lut, r0, g0, b0);
    let c111 = at_3d(lut, r0 + 1, g0 + 1, b0 + 1);
    let (w0, c1, w1, c2, w2, w3) = if fr >= fg {
        if fg >= fb {
            (
                1.0 - fr,
                at_3d(lut, r0 + 1, g0, b0),
                fr - fg,
                at_3d(lut, r0 + 1, g0 + 1, b0),
                fg - fb,
                fb,
            )
        } else if fr >= fb {
            (
                1.0 - fr,
                at_3d(lut, r0 + 1, g0, b0),
                fr - fb,
                at_3d(lut, r0 + 1, g0, b0 + 1),
                fb - fg,
                fg,
            )
        } else {
            (
                1.0 - fb,
                at_3d(lut, r0, g0, b0 + 1),
                fb - fr,
                at_3d(lut, r0 + 1, g0, b0 + 1),
                fr - fg,
                fg,
            )
        }
    } else if fb >= fg {
        (1.0 - fb, at_3d(lut, r0, g0, b0 + 1), fb - fg, at_3d(lut, r0, g0 + 1, b0 + 1), fg - fr, fr)
    } else if fb >= fr {
        (1.0 - fg, at_3d(lut, r0, g0 + 1, b0), fg - fb, at_3d(lut, r0, g0 + 1, b0 + 1), fb - fr, fr)
    } else {
        (1.0 - fg, at_3d(lut, r0, g0 + 1, b0), fg - fr, at_3d(lut, r0 + 1, g0 + 1, b0), fr - fb, fb)
    };
    std::array::from_fn(|i| w0 * c000[i] + w1 * c1[i] + w2 * c2[i] + w3 * c111[i])
}

/// Evaluate a [`CubeLut`] using trilinear interpolation (`PAR-COL-LUT-1` option).
#[must_use]
pub fn eval_trilinear(lut: &CubeLut, rgb: [f32; 3]) -> [f32; 3] {
    let c = eval_1d_shaper(lut, rgb);
    let n = lut.size_3d;
    if n < 2 {
        return c;
    }
    let max_i = (n - 2) as f32;
    let coord = |ch: usize| {
        let span = (lut.domain_max[ch] - lut.domain_min[ch]).max(1e-6);
        ((c[ch] - lut.domain_min[ch]) / span).clamp(0.0, 1.0) * (n - 1) as f32
    };
    let xr = coord(0);
    let xg = coord(1);
    let xb = coord(2);
    let r0 = xr.floor().min(max_i) as usize;
    let g0 = xg.floor().min(max_i) as usize;
    let b0 = xb.floor().min(max_i) as usize;
    let fr = xr - r0 as f32;
    let fg = xg - g0 as f32;
    let fb = xb - b0 as f32;
    let lerp = |a: [f32; 3], b: [f32; 3], t: f32| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
    let c00 = lerp(at_3d(lut, r0, g0, b0), at_3d(lut, r0 + 1, g0, b0), fr);
    let c10 = lerp(at_3d(lut, r0, g0 + 1, b0), at_3d(lut, r0 + 1, g0 + 1, b0), fr);
    let c01 = lerp(at_3d(lut, r0, g0, b0 + 1), at_3d(lut, r0 + 1, g0, b0 + 1), fr);
    let c11 = lerp(at_3d(lut, r0, g0 + 1, b0 + 1), at_3d(lut, r0 + 1, g0 + 1, b0 + 1), fr);
    lerp(lerp(c00, c10, fg), lerp(c01, c11, fg), fb)
}

/// Reject grades containing spatially variant ops or keys before `.cube` export (`SPEC_COLOR 9.5`).
pub fn check_lut_exportable(graph: &umbra_core::color_graph::NodeGraph) -> Result<(), String> {
    use umbra_core::color_graph::{ColorNodeKind, Port, Qualifier};
    for node in &graph.nodes {
        if !node.enabled {
            continue;
        }
        let corr = match &node.kind {
            ColorNodeKind::Corrector(c) => Some(c.as_ref()),
            ColorNodeKind::Outside { .. } => {
                return Err(format!(
                    "node {:02}: Outside key node cannot be baked to a 3D LUT",
                    node.label_number
                ));
            }
            ColorNodeKind::Compound { graph: sub } => {
                check_lut_exportable(sub)?;
                None
            }
            _ => None,
        };
        if let Some(c) = corr {
            if c.windows.iter().any(|w| w.enabled) {
                return Err(format!(
                    "node {:02}: Power Window cannot be baked to a 3D LUT",
                    node.label_number
                ));
            }
            if !crate::blur::is_neutral(&c.blur) {
                return Err(format!(
                    "node {:02}: Blur/Sharpen/Mist cannot be baked to a 3D LUT",
                    node.label_number
                ));
            }
            if crate::node_graph::has_local_tone(&c.primaries) {
                return Err(format!(
                    "node {:02}: Midtone Detail/Shadows/Highlights cannot be baked to a 3D LUT",
                    node.label_number
                ));
            }
            if !matches!(c.qualifier, Qualifier::None)
                && crate::qualifier::has_spatial_finesse(&c.matte_finesse)
            {
                return Err(format!(
                    "node {:02}: Qualifier spatial Matte Finesse cannot be baked to a 3D LUT",
                    node.label_number
                ));
            }
        }
    }
    if graph.edges.iter().any(|e| matches!(e.to.1, Port::Key(_))) {
        return Err("connected Key input cannot be baked to a 3D LUT".to_owned());
    }
    Ok(())
}

/// Optional 1D shaper spec `(size, min_in, max_in, transfer_fn)` for `.cube` export.
pub type ShaperSpec<'a> = (usize, f32, f32, &'a dyn Fn(f32) -> f32);

/// Export a 17/33/65 `.cube` 3D LUT (with optional 1D shaper) from an evaluation closure.
pub fn export_cube_3d(
    size: usize,
    title: &str,
    domain_min: [f32; 3],
    domain_max: [f32; 3],
    shaper: Option<ShaperSpec<'_>>,
    eval_fn: &dyn Fn([f32; 3]) -> [f32; 3],
) -> Result<String, String> {
    if !matches!(size, 17 | 33 | 65) {
        return Err(format!("unsupported LUT export size {size} (expected 17, 33, or 65)"));
    }
    let mut out = String::new();
    out.push_str(&format!("TITLE \"{title}\"\n"));
    if let Some((n1, lo, hi, f)) = shaper {
        out.push_str(&format!("LUT_1D_SIZE {n1}\n"));
        out.push_str(&format!("LUT_1D_INPUT_RANGE {lo:.6} {hi:.6}\n"));
        out.push_str(&format!("LUT_3D_SIZE {size}\n"));
        out.push_str(&format!(
            "DOMAIN_MIN {:.6} {:.6} {:.6}\nDOMAIN_MAX {:.6} {:.6} {:.6}\n",
            domain_min[0],
            domain_min[1],
            domain_min[2],
            domain_max[0],
            domain_max[1],
            domain_max[2]
        ));
        for i in 0..n1 {
            let x = lo + (hi - lo) * (i as f32 / (n1.max(2) - 1) as f32);
            let y = f(x);
            out.push_str(&format!("{y:.6} {y:.6} {y:.6}\n"));
        }
    } else {
        out.push_str(&format!("LUT_3D_SIZE {size}\n"));
        out.push_str(&format!(
            "DOMAIN_MIN {:.6} {:.6} {:.6}\nDOMAIN_MAX {:.6} {:.6} {:.6}\n",
            domain_min[0],
            domain_min[1],
            domain_min[2],
            domain_max[0],
            domain_max[1],
            domain_max[2]
        ));
    }
    let denom = (size - 1) as f32;
    for b in 0..size {
        let fb = domain_min[2] + (domain_max[2] - domain_min[2]) * (b as f32 / denom);
        for g in 0..size {
            let fg = domain_min[1] + (domain_max[1] - domain_min[1]) * (g as f32 / denom);
            for r in 0..size {
                let fr = domain_min[0] + (domain_max[0] - domain_min[0]) * (r as f32 / denom);
                let y = eval_fn([fr, fg, fb]);
                out.push_str(&format!("{:.6} {:.6} {:.6}\n", y[0], y[1], y[2]));
            }
        }
    }
    Ok(out)
}

/// Render a 2D preview thumbnail (`w x h`, default `128 x 72`) through a [`CubeLut`].
#[must_use]
pub fn render_lut_thumbnail(lut: &CubeLut, w: usize, h: usize) -> Vec<[f32; 4]> {
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let v = y as f32 / h.max(2).saturating_sub(1) as f32;
        for x in 0..w {
            let u = x as f32 / w.max(2).saturating_sub(1) as f32;
            let src = [u, v, (1.0 - u) * 0.5 + v * 0.5];
            let dst = eval_tetrahedral(lut, src);
            out.push([dst[0].clamp(0.0, 1.0), dst[1].clamp(0.0, 1.0), dst[2].clamp(0.0, 1.0), 1.0]);
        }
    }
    out
}

/// ASC CDL Slope / Offset / Power / Saturation interchange parameters (`SPEC_COLOR 10`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CdlParams {
    pub slope: [f32; 3],
    pub offset: [f32; 3],
    pub power: [f32; 3],
    pub sat: f32,
}

impl Default for CdlParams {
    fn default() -> Self {
        Self { slope: [1.0; 3], offset: [0.0; 3], power: [1.0; 3], sat: 1.0 }
    }
}

impl CdlParams {
    /// Extract ASC CDL parameters from a `Primaries` struct (`slope = gain`, `offset = offset`, `power = 2^(-2*gamma)`).
    #[must_use]
    pub fn from_primaries(p: &umbra_core::color_graph::Primaries) -> Self {
        let slope = [p.gain.r * p.gain.y, p.gain.g * p.gain.y, p.gain.b * p.gain.y];
        let offset = p.offset;
        let power = [
            2.0_f32.powf(-2.0 * (p.gamma.r + p.gamma.y)),
            2.0_f32.powf(-2.0 * (p.gamma.g + p.gamma.y)),
            2.0_f32.powf(-2.0 * (p.gamma.b + p.gamma.y)),
        ];
        let sat = p.saturation / 50.0;
        Self { slope, offset, power, sat }
    }

    /// Evaluate ASC CDL SOP + Saturation on an RGB triplet.
    #[must_use]
    pub fn eval(&self, rgb: [f32; 3]) -> [f32; 3] {
        let sop: [f32; 3] = std::array::from_fn(|i| {
            (rgb[i] * self.slope[i] + self.offset[i]).max(0.0).powf(self.power[i])
        });
        let luma = 0.2126 * sop[0] + 0.7152 * sop[1] + 0.0722 * sop[2];
        sop.map(|c| luma + self.sat * (c - luma))
    }

    /// Serialize to ASC CDL XML (`<ColorCorrection id="...">`).
    pub fn to_cdl_xml(&self, id: &str) -> Result<String, String> {
        if id.is_empty() {
            return Err("CDL id must not be empty".to_owned());
        }
        Ok(format!(
            "<ColorCorrection id=\"{id}\">\n  <SOPNode>\n    <Slope>{:.6} {:.6} {:.6}</Slope>\n    <Offset>{:.6} {:.6} {:.6}</Offset>\n    <Power>{:.6} {:.6} {:.6}</Power>\n  </SOPNode>\n  <SatNode>\n    <Saturation>{:.6}</Saturation>\n  </SatNode>\n</ColorCorrection>\n",
            self.slope[0],
            self.slope[1],
            self.slope[2],
            self.offset[0],
            self.offset[1],
            self.offset[2],
            self.power[0],
            self.power[1],
            self.power[2],
            self.sat
        ))
    }

    /// Parse ASC CDL XML (`<Slope>`, `<Offset>`, `<Power>`, `<Saturation>`).
    pub fn parse_cdl_xml(xml: &str) -> Result<Self, String> {
        let extract = |tag: &str| -> Result<String, String> {
            let open = format!("<{tag}>");
            let close = format!("</{tag}>");
            let start = xml.find(&open).ok_or_else(|| format!("missing <{tag}>"))? + open.len();
            let end = xml[start..].find(&close).ok_or_else(|| format!("missing </{tag}>"))? + start;
            Ok(xml[start..end].trim().to_owned())
        };
        let triple = |tag: &str| -> Result<[f32; 3], String> {
            let s = extract(tag)?;
            let mut it = s.split_whitespace();
            parse_triple(&mut it, &s)
        };
        let sat = extract("Saturation")?
            .parse::<f32>()
            .map_err(|e| format!("invalid CDL Saturation: {e}"))?;
        Ok(Self {
            slope: triple("Slope")?,
            offset: triple("Offset")?,
            power: triple("Power")?,
            sat,
        })
    }
}
