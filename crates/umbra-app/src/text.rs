//! Text generator (EMAD 11, M3-12): shaping with `rustybuzz`, glyph outlines rasterised with
//! `swash` at [`SDF_EM`] pixels per em into a signed distance field atlas, laid out into frame
//! space. [`sample`] is the CPU reference of `shaders/compositing/text.wgsl`: both read the same
//! atlas and glyph table, so CPU and GPU agree to float rounding.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use umbra_color::gamut::{DMat3, DVec3};
use umbra_color::transfer::{bt1886, srgb};
use umbra_core::timeline::{TextAlign, TextStyle};

use crate::render_ref::{OutputTransfer, RenderError};

/// Em size of the atlas glyphs in atlas pixels.
pub const SDF_EM: f32 = 64.0;
/// Largest distance stored, in atlas pixels; also the glyph padding.
pub const SPREAD: f32 = 12.0;
const PAD: i32 = SPREAD as i32 + 1;
const ATLAS_W: usize = 1024;

/// One glyph quad: frame-pixel rectangle `dst` and atlas-pixel rectangle `src` (x0, y0, x1, y1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    pub dst: [f32; 4],
    pub src: [f32; 4],
}

/// A laid-out text clip, ready to sample on the CPU or upload to the GPU.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayer {
    /// Signed distance in atlas pixels (negative inside), row-major `atlas_w * atlas_h`.
    pub atlas: Vec<f32>,
    pub atlas_w: u32,
    pub atlas_h: u32,
    pub glyphs: Vec<Glyph>,
    /// Frame pixels per atlas pixel (`size_px / SDF_EM`).
    pub scale: f32,
    /// Scene-linear straight-alpha colours.
    pub fill: [f32; 4],
    pub stroke: [f32; 4],
    pub shadow: [f32; 4],
    pub background: [f32; 4],
    pub stroke_px: f32,
    pub shadow_offset: [f32; 2],
    pub shadow_softness: f32,
    /// Background box in frame pixels (x0, y0, x1, y1).
    pub bg_rect: [f32; 4],
}

/// Parameters of one text clip.
#[derive(Debug, Clone, Copy)]
pub struct TextSpec<'a> {
    pub text: &'a str,
    pub font: &'a str,
    pub size_px: f32,
    pub rgba: [f32; 4],
    pub style: &'a TextStyle,
}

/// Display-referred colour to scene-linear through the inverse output transform (EMAD 11):
/// white text is display white.
#[must_use]
pub fn to_scene_linear(
    rgba: [f32; 4],
    transfer: OutputTransfer,
    to_display: Option<DMat3>,
) -> [f32; 4] {
    let decode: fn(f64) -> f64 = match transfer {
        OutputTransfer::Rec709Gamma24 => bt1886::decode,
        OutputTransfer::Srgb => srgb::decode,
    };
    let d = DVec3::new(
        decode(f64::from(rgba[0]).clamp(0.0, 1.0)),
        decode(f64::from(rgba[1]).clamp(0.0, 1.0)),
        decode(f64::from(rgba[2]).clamp(0.0, 1.0)),
    );
    let l = to_display.map_or(d, |m| m.inverse() * d);
    [l.x as f32, l.y as f32, l.z as f32, rgba[3].clamp(0.0, 1.0)]
}

/// Font file of a family in `assets/fonts`, or `font` itself when it names a TTF/OTF file.
fn font_path(font: &str) -> Result<PathBuf, RenderError> {
    let file = match font.to_ascii_lowercase().as_str() {
        "open sans" | "open sans regular" => Some("OpenSans-Regular-tnum.ttf"),
        "open sans semibold" => Some("OpenSans-SemiBold-tnum.ttf"),
        "noto sans jp" => Some("NotoSansJP-Subset.ttf"),
        _ => None,
    };
    if let Some(f) = file {
        let assets = crate::gui::resolve_assets_dir()
            .map_err(|e| RenderError::Unsupported(format!("{e}")))?;
        return Ok(assets.join("fonts").join(f));
    }
    let p = Path::new(font);
    if p.is_file() {
        return Ok(p.to_path_buf());
    }
    Err(RenderError::Unsupported(format!(
        "font '{font}' not found (bundled: Open Sans, Open Sans SemiBold, Noto Sans JP)"
    )))
}

/// Squared Euclidean distance transform of one row (Felzenszwalb and Huttenlocher).
fn edt_1d(f: &[f32], d: &mut [f32], v: &mut [usize], z: &mut [f32]) {
    let n = f.len();
    let mut k = 0;
    v[0] = 0;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;
    for q in 1..n {
        loop {
            let p = v[k];
            let s =
                ((f[q] + (q * q) as f32) - (f[p] + (p * p) as f32)) / (2.0 * (q as f32 - p as f32));
            if s <= z[k] && k > 0 {
                k -= 1;
                continue;
            }
            if s <= z[k] {
                v[0] = q;
                z[0] = f32::NEG_INFINITY;
                z[1] = f32::INFINITY;
                k = 0;
                break;
            }
            k += 1;
            v[k] = q;
            z[k] = s;
            z[k + 1] = f32::INFINITY;
            break;
        }
    }
    k = 0;
    for (q, out) in d.iter_mut().enumerate().take(n) {
        while z[k + 1] < q as f32 {
            k += 1;
        }
        let p = v[k];
        *out = (q as f32 - p as f32).powi(2) + f[p];
    }
}

/// Distance (pixels) from each pixel to the nearest pixel where `seed` is set.
fn edt(seed: &[bool], w: usize, h: usize) -> Vec<f32> {
    const BIG: f32 = 1e12;
    let mut g: Vec<f32> = seed.iter().map(|&s| if s { 0.0 } else { BIG }).collect();
    let n = w.max(h);
    let (mut f, mut d, mut v, mut z) = (vec![0.0; n], vec![0.0; n], vec![0; n], vec![0.0; n + 1]);
    for x in 0..w {
        for y in 0..h {
            f[y] = g[y * w + x];
        }
        edt_1d(&f[..h], &mut d[..h], &mut v, &mut z);
        for y in 0..h {
            g[y * w + x] = d[y];
        }
    }
    for y in 0..h {
        f[..w].copy_from_slice(&g[y * w..(y + 1) * w]);
        edt_1d(&f[..w], &mut d[..w], &mut v, &mut z);
        g[y * w..(y + 1) * w].copy_from_slice(&d[..w]);
    }
    g.iter().map(|x| x.sqrt()).collect()
}

/// Signed distance of a coverage bitmap (negative inside), clamped to `SPREAD`.
fn sdf(cov: &[u8], w: usize, h: usize) -> Vec<f32> {
    let inside: Vec<bool> = cov.iter().map(|&a| a >= 128).collect();
    let outside: Vec<bool> = inside.iter().map(|i| !i).collect();
    let to_in = edt(&inside, w, h);
    let to_out = edt(&outside, w, h);
    (0..w * h)
        .map(|i| {
            let d = if inside[i] { -(to_out[i] - 0.5) } else { to_in[i] - 0.5 };
            d.clamp(-SPREAD, SPREAD)
        })
        .collect()
}

/// Atlas rectangle and `(left, top)` placement of a rasterised glyph.
type Placed = Option<([f32; 4], [i32; 2])>;

struct AtlasBuilder {
    data: Vec<f32>,
    h: usize,
    shelf: (usize, usize, usize),
    placed: HashMap<u16, Placed>,
}

impl AtlasBuilder {
    /// Atlas rectangle and placement `(left, top)` of glyph `gid` (None for an empty glyph).
    fn glyph(&mut self, scaler: &mut swash::scale::Scaler<'_>, gid: u16) -> Placed {
        if let Some(p) = self.placed.get(&gid) {
            return *p;
        }
        let img = swash::scale::Render::new(&[swash::scale::Source::Outline])
            .format(swash::zeno::Format::Alpha)
            .render(scaler, gid);
        let placed = img.filter(|i| i.placement.width > 0 && i.placement.height > 0).map(|i| {
            let (gw, gh) = (i.placement.width as usize, i.placement.height as usize);
            let (w, h) = (gw + 2 * PAD as usize, gh + 2 * PAD as usize);
            let mut cov = vec![0_u8; w * h];
            for y in 0..gh {
                let row = &i.data[y * gw..(y + 1) * gw];
                cov[(y + PAD as usize) * w + PAD as usize..][..gw].copy_from_slice(row);
            }
            let d = sdf(&cov, w, h);
            let (mut x, mut y, mut row_h) = self.shelf;
            if x + w > ATLAS_W {
                (x, y, row_h) = (0, y + row_h, 0);
            }
            row_h = row_h.max(h);
            if y + h > self.h {
                self.h = y + h;
                self.data.resize(ATLAS_W * self.h, SPREAD);
            }
            for r in 0..h {
                self.data[(y + r) * ATLAS_W + x..][..w].copy_from_slice(&d[r * w..(r + 1) * w]);
            }
            self.shelf = (x + w, y, row_h);
            (
                [x as f32, y as f32, (x + w) as f32, (y + h) as f32],
                [i.placement.left - PAD, i.placement.top + PAD],
            )
        });
        self.placed.insert(gid, placed);
        placed
    }
}

type Cache = Mutex<HashMap<String, Arc<TextLayer>>>;
static CACHE: std::sync::OnceLock<Cache> = std::sync::OnceLock::new();

/// Lay out `spec` on a `w x h` frame with colours already in scene-linear (`linear`). Results are
/// cached by their inputs (playback re-renders the same title every frame).
// shortcut: the cache keeps at most 64 layouts and is cleared when full; an LRU would keep a
// long title sequence warm.
pub fn layout(
    spec: &TextSpec<'_>,
    (w, h): (u32, u32),
    linear: &dyn Fn([f32; 4]) -> [f32; 4],
) -> Result<Arc<TextLayer>, RenderError> {
    let st = spec.style;
    let colours = [spec.rgba, st.stroke_rgba, st.shadow_rgba, st.background_rgba].map(linear);
    let key = format!("{:?}|{}|{}|{st:?}|{w}x{h}|{colours:?}", spec.text, spec.font, spec.size_px);
    let cache = CACHE.get_or_init(Cache::default);
    if let Some(l) = cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
        return Ok(l);
    }
    let layer = Arc::new(build(spec, (w, h), colours)?);
    if let Ok(mut c) = cache.lock() {
        if c.len() >= 64 {
            c.clear();
        }
        c.insert(key, Arc::clone(&layer));
    }
    Ok(layer)
}

fn build(
    spec: &TextSpec<'_>,
    (w, h): (u32, u32),
    colours: [[f32; 4]; 4],
) -> Result<TextLayer, RenderError> {
    let st = spec.style;
    let path = font_path(spec.font)?;
    let data = std::fs::read(&path)
        .map_err(|e| RenderError::Unsupported(format!("font {}: {e}", path.display())))?;
    let face = rustybuzz::Face::from_slice(&data, 0).ok_or_else(|| {
        RenderError::Unsupported(format!("font {} is not a TTF/OTF face", path.display()))
    })?;
    let font = swash::FontRef::from_index(&data, 0).ok_or_else(|| {
        RenderError::Unsupported(format!("font {} is not readable", path.display()))
    })?;
    let mut ctx = swash::scale::ScaleContext::new();
    let mut scaler = ctx.builder(font).size(SDF_EM).hint(false).build();
    let size = spec.size_px.max(1.0);
    let upem = face.units_per_em().max(1) as f32;
    let s = size / upem;
    let k = size / SDF_EM;
    let ascent = f32::from(face.ascender()) * s;
    let line_h = (f32::from(face.ascender()) - f32::from(face.descender())
        + f32::from(face.line_gap()))
        * s
        * st.line_spacing;
    let features = if st.kerning {
        Vec::new()
    } else {
        vec![rustybuzz::Feature::new(rustybuzz::ttf_parser::Tag::from_bytes(b"kern"), 0, ..)]
    };
    let mut atlas =
        AtlasBuilder { data: Vec::new(), h: 0, shelf: (0, 0, 0), placed: HashMap::new() };
    // Pen-relative quads per line, then the line widths for alignment.
    let mut lines: Vec<(f32, Vec<Glyph>)> = Vec::new();
    for line in spec.text.split('\n') {
        let mut buf = rustybuzz::UnicodeBuffer::new();
        buf.push_str(line);
        let out = rustybuzz::shape(&face, &features, buf);
        let mut pen = 0.0_f32;
        let mut quads = Vec::new();
        for (info, pos) in out.glyph_infos().iter().zip(out.glyph_positions()) {
            let gid = u16::try_from(info.glyph_id).unwrap_or(0);
            if let Some((src, [left, top])) = atlas.glyph(&mut scaler, gid) {
                let x0 = pen + pos.x_offset as f32 * s + left as f32 * k;
                let y0 = -(pos.y_offset as f32) * s - top as f32 * k;
                let dst = [x0, y0, x0 + (src[2] - src[0]) * k, y0 + (src[3] - src[1]) * k];
                quads.push(Glyph { dst, src });
            }
            pen += pos.x_advance as f32 * s + st.tracking;
        }
        let width = (pen - if line.is_empty() { 0.0 } else { st.tracking }).max(0.0);
        lines.push((width, quads));
    }
    let block_w = lines.iter().map(|l| l.0).fold(0.0, f32::max);
    let block_h = line_h * lines.len() as f32;
    let (cx, cy) = (st.position[0] * w as f32, st.position[1] * h as f32);
    let (bx0, by0) = (cx - block_w * 0.5, cy - block_h * 0.5);
    let mut glyphs = Vec::new();
    for (i, (lw, quads)) in lines.iter().enumerate() {
        let lx = match st.align {
            TextAlign::Left => bx0,
            TextAlign::Center => bx0 + (block_w - lw) * 0.5,
            TextAlign::Right => bx0 + block_w - lw,
        };
        let baseline = by0 + ascent + i as f32 * line_h;
        for g in quads {
            let d = g.dst;
            glyphs.push(Glyph {
                dst: [d[0] + lx, d[1] + baseline, d[2] + lx, d[3] + baseline],
                src: g.src,
            });
        }
    }
    let pad = st.background_pad;
    let atlas_h = atlas.h.max(1);
    let mut data = atlas.data;
    data.resize(ATLAS_W * atlas_h, SPREAD);
    Ok(TextLayer {
        atlas: data,
        atlas_w: ATLAS_W as u32,
        atlas_h: atlas_h as u32,
        glyphs,
        scale: k,
        fill: colours[0],
        stroke: colours[1],
        shadow: colours[2],
        background: colours[3],
        // The atlas stores distances up to SPREAD: wider strokes are clamped to what it holds.
        stroke_px: st.stroke_px.clamp(0.0, (SPREAD - 1.0) * k),
        shadow_offset: st.shadow_offset,
        shadow_softness: st.shadow_softness.clamp(0.0, (SPREAD - 1.0) * k),
        bg_rect: [bx0 - pad, by0 - pad, bx0 + block_w + pad, by0 + block_h + pad],
    })
}

/// Bilinear read of the atlas at atlas-pixel position `(x, y)` (centres at +0.5).
fn atlas_at(l: &TextLayer, x: f32, y: f32) -> f32 {
    let (fx, fy) = (x - 0.5, y - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - x0, fy - y0);
    let at = |xi: f32, yi: f32| {
        let xi = xi.clamp(0.0, l.atlas_w as f32 - 1.0) as usize;
        let yi = yi.clamp(0.0, l.atlas_h as f32 - 1.0) as usize;
        l.atlas[yi * l.atlas_w as usize + xi]
    };
    let top = at(x0, y0) * (1.0 - tx) + at(x0 + 1.0, y0) * tx;
    let bot = at(x0, y0 + 1.0) * (1.0 - tx) + at(x0 + 1.0, y0 + 1.0) * tx;
    top * (1.0 - ty) + bot * ty
}

/// Signed distance in frame pixels at frame position `p` (nearest glyph).
fn distance(l: &TextLayer, p: [f32; 2]) -> f32 {
    let mut d = SPREAD * l.scale;
    for g in &l.glyphs {
        if p[0] < g.dst[0] || p[0] >= g.dst[2] || p[1] < g.dst[1] || p[1] >= g.dst[3] {
            continue;
        }
        let ax = g.src[0] + (p[0] - g.dst[0]) / l.scale;
        let ay = g.src[1] + (p[1] - g.dst[1]) / l.scale;
        d = d.min(atlas_at(l, ax, ay) * l.scale);
    }
    d
}

fn over(dst: [f32; 4], c: [f32; 4], cov: f32) -> [f32; 4] {
    let a = c[3] * cov;
    [
        c[0] * a + dst[0] * (1.0 - a),
        c[1] * a + dst[1] * (1.0 - a),
        c[2] * a + dst[2] * (1.0 - a),
        a + dst[3] * (1.0 - a),
    ]
}

/// Premultiplied scene-linear colour of the text layer at the pixel centre `p` (frame pixels):
/// background box, shadow, stroke and fill composited in that order.
#[must_use]
pub fn sample(l: &TextLayer, p: [f32; 2]) -> [f32; 4] {
    let mut c = [0.0; 4];
    if l.background[3] > 0.0 {
        let r = l.bg_rect;
        let cx = (p[0] - r[0] + 0.5).clamp(0.0, 1.0) * (r[2] - p[0] + 0.5).clamp(0.0, 1.0);
        let cy = (p[1] - r[1] + 0.5).clamp(0.0, 1.0) * (r[3] - p[1] + 0.5).clamp(0.0, 1.0);
        c = over(c, l.background, cx * cy);
    }
    if l.shadow[3] > 0.0 {
        let d = distance(l, [p[0] - l.shadow_offset[0], p[1] - l.shadow_offset[1]]) - l.stroke_px;
        c = over(c, l.shadow, (0.5 - d / l.shadow_softness.max(1.0)).clamp(0.0, 1.0));
    }
    let d = distance(l, p);
    if l.stroke[3] > 0.0 && l.stroke_px > 0.0 {
        c = over(c, l.stroke, (0.5 - (d - l.stroke_px)).clamp(0.0, 1.0));
    }
    over(c, l.fill, (0.5 - d).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edt_matches_brute_force() {
        let (w, h) = (9, 7);
        let seed: Vec<bool> = (0..w * h).map(|i| i == 3 * w + 4 || i == 0).collect();
        let d = edt(&seed, w, h);
        for y in 0..h {
            for x in 0..w {
                let want = [(4.0, 3.0), (0.0, 0.0)]
                    .iter()
                    .map(|(sx, sy): &(f32, f32)| {
                        ((x as f32 - sx).powi(2) + (y as f32 - sy).powi(2)).sqrt()
                    })
                    .fold(f32::INFINITY, f32::min);
                assert!((d[y * w + x] - want).abs() < 1e-4, "({x},{y}) {} vs {want}", d[y * w + x]);
            }
        }
    }

    #[test]
    fn white_text_is_display_white_and_glyphs_cover_their_centre() -> Result<(), RenderError> {
        let lin = to_scene_linear([1.0; 4], OutputTransfer::Rec709Gamma24, None);
        assert!(lin.iter().all(|c| (c - 1.0).abs() < 1e-6));
        let style = TextStyle::default();
        let spec =
            TextSpec { text: "I", font: "Open Sans", size_px: 64.0, rgba: [1.0; 4], style: &style };
        let l = layout(&spec, (128, 128), &|c| c)?;
        assert_eq!(l.glyphs.len(), 1);
        // The stem of "I" crosses the frame centre: full coverage there, none in a corner.
        assert!((sample(&l, [64.0, 64.0])[3] - 1.0).abs() < 1e-6);
        assert_eq!(sample(&l, [2.0, 2.0])[3], 0.0);
        Ok(())
    }
}
