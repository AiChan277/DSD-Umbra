//! CPU reference for Color page viewer tools (`SPEC_COLOR_PAGE.md` §12, M4-11):
//! highlight display (matching `shaders/color/highlight.wgsl`), split/wipe comparison
//! (matching `shaders/color/viewer_wipe.wgsl`), split-screen layout, and unmix.

/// Highlight mode (`SPEC_COLOR_PAGE.md` §12.3, `shaders/color/highlight.wgsl`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HighlightMode {
    #[default]
    Off,
    /// Mode 0: 18% grey background, keyed area in full colour.
    GreyColor,
    /// Mode 1: high-contrast black/white matte overlay (`Shift+Alt+H`).
    BlackWhite,
    /// Mode 2: greyscale matte only.
    Matte,
}

impl HighlightMode {
    #[must_use]
    pub const fn shader_id(self) -> i32 {
        match self {
            Self::Off | Self::GreyColor => 0,
            Self::BlackWhite => 1,
            Self::Matte => 2,
        }
    }
}

/// Wipe comparison mode (`SPEC_COLOR_PAGE.md` §12.2, `shaders/color/viewer_wipe.wgsl`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WipeMode {
    #[default]
    Horizontal,
    Vertical,
    Mix,
    Box,
    Alpha,
    Difference,
    VenetianBlinds,
}

impl WipeMode {
    pub const ALL: [Self; 7] = [
        Self::Horizontal,
        Self::Vertical,
        Self::Mix,
        Self::Box,
        Self::Alpha,
        Self::Difference,
        Self::VenetianBlinds,
    ];

    #[must_use]
    pub const fn shader_id(self) -> i32 {
        match self {
            Self::Horizontal => 0,
            Self::Vertical => 1,
            Self::Mix => 2,
            Self::Box => 3,
            Self::Alpha => 4,
            Self::Difference => 5,
            Self::VenetianBlinds => 6,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Horizontal => "Horizontal",
            Self::Vertical => "Vertical",
            Self::Mix => "Mix",
            Self::Box => "Box",
            Self::Alpha => "Alpha",
            Self::Difference => "Difference",
            Self::VenetianBlinds => "Venetian Blinds",
        }
    }
}

/// Parameters matching `viewer_wipe.wgsl`'s uniform buffer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WipeParams {
    pub mode: WipeMode,
    /// Wipe split or mix position in `0.0..=1.0`.
    pub pos: f32,
    pub invert: bool,
    pub blinds_count: u32,
}

impl Default for WipeParams {
    fn default() -> Self {
        Self { mode: WipeMode::Horizontal, pos: 0.5, invert: false, blinds_count: 8 }
    }
}

/// Exact CPU twin of `shaders/color/highlight.wgsl` (`SPEC_COLOR 12.3`).
#[must_use]
pub fn apply_highlight_cpu(src: [f32; 4], key_alpha: f32, mode: HighlightMode) -> [f32; 4] {
    if mode == HighlightMode::Off {
        return src;
    }
    let k = key_alpha;
    let out = match mode {
        HighlightMode::Off => unreachable!(),
        HighlightMode::Matte => [k, k, k],
        HighlightMode::BlackWhite => {
            let add = if k < 0.001 { 1.0 - k } else { 0.0 };
            [src[0] * k + add, src[1] * k + add, src[2] * k + add]
        }
        HighlightMode::GreyColor => {
            let inv = 1.0 - k;
            [0.18 * inv + src[0] * k, 0.18 * inv + src[1] * k, 0.18 * inv + src[2] * k]
        }
    };
    [out[0], out[1], out[2], 1.0]
}

/// Exact CPU twin of `shaders/color/viewer_wipe.wgsl` (`SPEC_COLOR 12.2`).
#[must_use]
pub fn apply_wipe_cpu(
    live: [f32; 4],
    still: [f32; 4],
    xy: (u32, u32),
    dims: (u32, u32),
    params: WipeParams,
) -> [f32; 4] {
    let (w, h) = (dims.0.max(1) as f32, dims.1.max(1) as f32);
    let u = (xy.0 as f32 + 0.5) / w;
    let v = (xy.1 as f32 + 0.5) / h;
    let p = params.pos.clamp(0.0, 1.0);
    let (a, b) = if params.invert { (still, live) } else { (live, still) };
    let blinds = params.blinds_count.max(1) as f32;

    match params.mode {
        WipeMode::Horizontal => {
            if u < p {
                a
            } else {
                b
            }
        }
        WipeMode::Vertical => {
            if v < p {
                a
            } else {
                b
            }
        }
        WipeMode::Mix => [
            a[0] * (1.0 - p) + b[0] * p,
            a[1] * (1.0 - p) + b[1] * p,
            a[2] * (1.0 - p) + b[2] * p,
            a[3] * (1.0 - p) + b[3] * p,
        ],
        WipeMode::Box => {
            let inside = (u - 0.5).abs() <= p * 0.5 && (v - 0.5).abs() <= p * 0.5;
            if inside { a } else { b }
        }
        WipeMode::Alpha => {
            let t = b[3].clamp(0.0, 1.0);
            [
                a[0] * (1.0 - t) + b[0] * t,
                a[1] * (1.0 - t) + b[1] * t,
                a[2] * (1.0 - t) + b[2] * t,
                1.0,
            ]
        }
        WipeMode::Difference => {
            [(a[0] - b[0]).abs(), (a[1] - b[1]).abs(), (a[2] - b[2]).abs(), 1.0]
        }
        WipeMode::VenetianBlinds => {
            let frac = (v * blinds).fract();
            if frac < p { a } else { b }
        }
    }
}

/// Apply unmix: return the raw uncomposited clip RGB with opaque alpha.
#[must_use]
pub const fn apply_unmix_cpu(src: [f32; 4]) -> [f32; 4] {
    [src[0], src[1], src[2], 1.0]
}

/// Compose up to 4 frames into a 2x2 split-screen viewer grid (`SPEC_COLOR 12.2`).
#[must_use]
pub fn compose_split_screen_2x2(quads: [&[[f32; 4]]; 4], w: u32, h: u32) -> Vec<[f32; 4]> {
    let mut out = vec![[0.0_f32; 4]; (w * h) as usize];
    let hw = (w / 2).max(1);
    let hh = (h / 2).max(1);
    for y in 0..h {
        let qy = usize::from(y >= hh);
        let sy = ((if qy == 0 { y } else { y - hh }) * 2).min(h.saturating_sub(1));
        for x in 0..w {
            let qx = usize::from(x >= hw);
            let sx = ((if qx == 0 { x } else { x - hw }) * 2).min(w.saturating_sub(1));
            out[(y * w + x) as usize] = quads[qy * 2 + qx][(sy * w + sx) as usize];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlight_modes_match_spec_color_12_3() {
        let src = [0.8, 0.2, 0.4, 1.0];
        assert_eq!(apply_highlight_cpu(src, 0.0, HighlightMode::Off), src);
        let g0 = apply_highlight_cpu(src, 0.0, HighlightMode::GreyColor);
        assert!((g0[0] - 0.18).abs() < 1e-6);
        let g1 = apply_highlight_cpu(src, 1.0, HighlightMode::GreyColor);
        assert_eq!(g1, src);
        let bw0 = apply_highlight_cpu(src, 0.0, HighlightMode::BlackWhite);
        assert!((bw0[0] - 1.0).abs() < 1e-6);
        let m = apply_highlight_cpu(src, 0.42, HighlightMode::Matte);
        assert!((m[0] - 0.42).abs() < 1e-6 && (m[2] - 0.42).abs() < 1e-6);
    }

    #[test]
    fn wipe_horizontal_difference_and_invert() {
        let live = [1.0, 0.2, 0.0, 1.0];
        let still = [0.2, 0.6, 0.0, 0.5];
        let p = WipeParams { mode: WipeMode::Horizontal, pos: 0.5, invert: false, blinds_count: 8 };
        assert_eq!(apply_wipe_cpu(live, still, (1, 0), (10, 10), p), live);
        assert_eq!(apply_wipe_cpu(live, still, (8, 0), (10, 10), p), still);
        let pinv = WipeParams { invert: true, ..p };
        assert_eq!(apply_wipe_cpu(live, still, (1, 0), (10, 10), pinv), still);
        let diff = apply_wipe_cpu(
            live,
            still,
            (0, 0),
            (10, 10),
            WipeParams { mode: WipeMode::Difference, ..p },
        );
        assert!((diff[0] - 0.8).abs() < 1e-6 && (diff[1] - 0.4).abs() < 1e-6);
    }

    #[test]
    fn split_screen_places_four_quadrants() {
        let w = 4u32;
        let h = 4u32;
        let q0 = vec![[1.0, 0.0, 0.0, 1.0]; 16];
        let q1 = vec![[0.0, 1.0, 0.0, 1.0]; 16];
        let q2 = vec![[0.0, 0.0, 1.0, 1.0]; 16];
        let q3 = vec![[1.0, 1.0, 0.0, 1.0]; 16];
        let img = compose_split_screen_2x2([&q0, &q1, &q2, &q3], w, h);
        assert_eq!(img[0], q0[0]);
        assert_eq!(img[3], q1[0]);
        assert_eq!(img[12], q2[0]);
        assert_eq!(img[15], q3[0]);
    }
}
