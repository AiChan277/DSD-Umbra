//! CPU reference for Color page scopes (`SPEC_COLOR_PAGE.md` §11, M4-10).
//!
//! Mirrors `shaders/scopes/scope_accumulate.wgsl` and `scope_resolve.wgsl` bin-for-bin.

use crate::luma::LumaWeights;

/// Skin-tone indicator angle counter-clockwise from `+Cb` axis (`SPEC_COLOR 11`).
pub const SKIN_TONE_ANGLE_DEG: f32 = 123.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScopeKind {
    #[default]
    Waveform,
    Parade,
    Vectorscope,
    Histogram,
    Cie1931,
}

impl ScopeKind {
    pub const ALL: [Self; 5] =
        [Self::Waveform, Self::Parade, Self::Vectorscope, Self::Histogram, Self::Cie1931];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Waveform => "Waveform",
            Self::Parade => "Parade",
            Self::Vectorscope => "Vectorscope",
            Self::Histogram => "Histogram",
            Self::Cie1931 => "CIE 1931 xy",
        }
    }

    #[must_use]
    pub const fn entry_point(self) -> &'static str {
        match self {
            Self::Waveform => "cs_waveform",
            Self::Parade => "cs_parade",
            Self::Vectorscope => "cs_vectorscope",
            Self::Histogram => "cs_histogram",
            Self::Cie1931 => "cs_cie",
        }
    }

    /// Default `(bins_w, bins_h, planes)` matching `SPEC_COLOR 11`.
    #[must_use]
    pub const fn default_dims(self) -> (u32, u32, u32) {
        match self {
            Self::Waveform => (512, 512, 4),
            Self::Parade => (768, 512, 1),
            Self::Vectorscope => (512, 512, 1),
            Self::Histogram => (1024, 1, 4),
            Self::Cie1931 => (512, 512, 1),
        }
    }
}

/// Shared scope options (`SPEC_COLOR 11`, [RM18 p.2880]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScopeOptions {
    pub colorize: bool,
    pub extents: bool,
    pub combine: bool,
    /// Low/High tonal range dividers (default `0.30` / `0.70`).
    pub low_range: f32,
    pub high_range: f32,
    pub zoom_2x: bool,
    pub show_skin_line: bool,
    pub graph_brightness: f32,
    pub graticule_brightness: f32,
    pub ref_low: f32,
    pub ref_high: f32,
}

impl Default for ScopeOptions {
    fn default() -> Self {
        Self {
            colorize: true,
            extents: false,
            combine: false,
            low_range: 0.30,
            high_range: 0.70,
            zoom_2x: false,
            show_skin_line: true,
            graph_brightness: 0.5,
            graticule_brightness: 0.5,
            ref_low: 0.0,
            ref_high: 1.0,
        }
    }
}

/// Phosphor log-response curve (`SPEC_COLOR 11`).
#[must_use]
pub fn phosphor_intensity(count: u32, gain: f32, max_expected: f32) -> f32 {
    let denom = (1.0 + max_expected * gain).ln().max(1e-6);
    (1.0 + count as f32 * gain).ln() / denom
}

/// Map `brightness` slider (`0..=1`, neutral `0.5 -> gain 1.0`) to log gain (`1/16 .. 16`).
#[must_use]
pub fn brightness_to_gain(brightness: f32) -> f32 {
    (2.0_f32).powf((brightness.clamp(0.0, 1.0) - 0.5) * 8.0)
}

/// Synthetic 7-bar 75% SMPTE colour bars (`White, Yellow, Cyan, Green, Magenta, Red, Blue`).
#[must_use]
pub fn smpte_bars_75(w: u32, h: u32) -> Vec<[f32; 4]> {
    const BARS: [[f32; 3]; 7] = [
        [0.75, 0.75, 0.75],
        [0.75, 0.75, 0.0],
        [0.0, 0.75, 0.75],
        [0.0, 0.75, 0.0],
        [0.75, 0.0, 0.75],
        [0.75, 0.0, 0.0],
        [0.0, 0.0, 0.75],
    ];
    let mut out = Vec::with_capacity((w * h) as usize);
    for _y in 0..h {
        for x in 0..w {
            let idx = ((x as usize) * BARS.len() / (w as usize).max(1)).min(BARS.len() - 1);
            let b = BARS[idx];
            out.push([b[0], b[1], b[2], 1.0]);
        }
    }
    out
}

/// Exact CPU twin of `shaders/scopes/scope_accumulate.wgsl` bin accumulation.
#[must_use]
pub fn accumulate_cpu(
    kind: ScopeKind,
    dims: (u32, u32),
    rgba: &[[f32; 4]],
    bin_dims: (u32, u32),
    zoom: f32,
    weights: LumaWeights,
) -> Vec<u32> {
    let (w, h) = dims;
    let (bins_w, bins_h) = bin_dims;
    let (_, _, planes) = kind.default_dims();
    let mut bins = vec![0u32; (planes * bins_w * bins_h) as usize];
    let mut bump = |x: u32, y: u32, plane: u32| {
        if x < bins_w && y < bins_h {
            let idx = (plane * bins_w * bins_h + y * bins_w + x) as usize;
            bins[idx] = bins[idx].saturating_add(1);
        }
    };
    let level_row = |v: f32| -> u32 {
        let hf = bins_h as f32;
        ((1.0 - v.clamp(0.0, 1.0)) * (hf - 1.0)).clamp(0.0, hf - 1.0) as u32
    };

    for py in 0..h {
        for px in 0..w {
            let p = rgba[(py * w + px) as usize];
            let rgb = [p[0], p[1], p[2]];
            match kind {
                ScopeKind::Waveform => {
                    let x = px * bins_w / w;
                    bump(x, level_row(rgb[0]), 0);
                    bump(x, level_row(rgb[1]), 1);
                    bump(x, level_row(rgb[2]), 2);
                    bump(x, level_row(weights.luma(rgb)), 3);
                }
                ScopeKind::Parade => {
                    let third = bins_w / 3;
                    let x = px * third / w;
                    bump(x, level_row(rgb[0]), 0);
                    bump(x + third, level_row(rgb[1]), 0);
                    bump(x + 2 * third, level_row(rgb[2]), 0);
                }
                ScopeKind::Vectorscope => {
                    let [_y, cb, cr] = weights.to_ycbcr(rgb);
                    let x = (cb * zoom + 0.5) * (bins_w - 1) as f32;
                    let y = (0.5 - cr * zoom) * (bins_h - 1) as f32;
                    if x >= 0.0 && y >= 0.0 {
                        bump(x as u32, y as u32, 0);
                    }
                }
                ScopeKind::Histogram => {
                    let n = (bins_w - 1) as f32;
                    let yv = weights.luma(rgb);
                    let vals = [rgb[0], rgb[1], rgb[2], yv];
                    for (pl, &v) in vals.iter().enumerate() {
                        let b = (v.clamp(0.0, 1.0) * n) as u32;
                        bump(b, 0, pl as u32);
                    }
                }
                ScopeKind::Cie1931 => {
                    let r = rgb[0].max(0.0);
                    let g = rgb[1].max(0.0);
                    let b = rgb[2].max(0.0);
                    let xx = 0.412_390_8 * r + 0.357_584_3 * g + 0.180_480_8 * b;
                    let yy = 0.212_639 * r + 0.715_168_7 * g + 0.072_192_3 * b;
                    let zz = 0.019_330_8 * r + 0.119_194_8 * g + 0.950_532_2 * b;
                    let s = xx + yy + zz;
                    if s > 1e-6 {
                        let cx = xx / s;
                        let cy = yy / s;
                        let bx = (cx / 0.8 * (bins_w - 1) as f32) as u32;
                        let by = ((1.0 - cy / 0.9) * (bins_h - 1) as f32) as u32;
                        bump(bx, by, 0);
                    }
                }
            }
        }
    }
    bins
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::luma::BT709;

    #[test]
    fn defaults_match_spec_color_11() {
        let o = ScopeOptions::default();
        assert!((o.low_range - 0.30).abs() < 1e-6);
        assert!((o.high_range - 0.70).abs() < 1e-6);
        assert!((SKIN_TONE_ANGLE_DEG - 123.0).abs() < 1e-6);
        assert!((brightness_to_gain(0.5) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn smpte_bars_hit_expected_histogram_and_vectorscope_bins() {
        let (w, h) = (700, 100);
        let bars = smpte_bars_75(w, h);
        let hist = accumulate_cpu(ScopeKind::Histogram, (w, h), &bars, (1024, 1), 1.0, BT709);
        // Each channel in 75% bars has 4 bars at 0.75 and 3 bars at 0.0 (75% bin = 767).
        assert_eq!(hist[767], 40_000);
        assert_eq!(hist[0], 30_000);
        let vec_bins =
            accumulate_cpu(ScopeKind::Vectorscope, (w, h), &bars, (512, 512), 1.0, BT709);
        let total: u32 = vec_bins.iter().sum();
        assert_eq!(total, w * h);
    }
}
