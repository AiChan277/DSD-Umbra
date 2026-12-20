//! Output transforms, tone mapping and gamut compression (`SPEC_COLOR_PAGE.md` §4).
//!
//! CPU f64 reference matching `shaders/color/csc.wgsl` (f32).

use crate::gamut::{self, DMat3, DVec3, Primaries};
use crate::transfer::{acescct, bt1886, gamma22, hlg, pq, srgb, umbra_intermediate};

/// Analytic transfer encoding matching `shaders/color/csc.wgsl` ids `0..=7`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferKind {
    Linear = 0,
    UmbraIntermediate = 1,
    AcesCct = 2,
    Srgb = 3,
    Rec709Gamma24 = 4,
    Pq = 5,
    Hlg = 6,
    Rec709Gamma22 = 7,
}

impl TransferKind {
    #[must_use]
    pub const fn shader_id(self) -> i32 {
        self as i32
    }

    /// Encode scene-linear value (`1.0 = ref_white_nits` for PQ) into signal space.
    #[must_use]
    pub fn encode(self, l: f64, ref_white_nits: f64) -> f64 {
        match self {
            Self::Linear => l,
            Self::UmbraIntermediate => umbra_intermediate::encode(l),
            Self::AcesCct => acescct::encode(l),
            Self::Srgb => srgb::encode(l.clamp(0.0, 1.0)),
            Self::Rec709Gamma24 => bt1886::encode(l.clamp(0.0, 1.0)),
            Self::Pq => pq::encode(l * ref_white_nits / 10_000.0),
            Self::Hlg => hlg::encode(l),
            Self::Rec709Gamma22 => gamma22::encode(l.clamp(0.0, 1.0)),
        }
    }

    /// Decode signal value into scene-linear (`1.0 = ref_white_nits` for PQ).
    #[must_use]
    pub fn decode(self, v: f64, ref_white_nits: f64) -> f64 {
        match self {
            Self::Linear => v,
            Self::UmbraIntermediate => umbra_intermediate::decode(v),
            Self::AcesCct => acescct::decode(v),
            Self::Srgb => srgb::decode(v),
            Self::Rec709Gamma24 => bt1886::decode(v),
            Self::Pq => pq::decode(v) * (10_000.0 / ref_white_nits.max(1.0)),
            Self::Hlg => hlg::decode(v),
            Self::Rec709Gamma22 => gamma22::decode(v),
        }
    }
}

/// Parameters for an analytic working-linear -> display-referred output transform.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutputTransform {
    /// 3x3 gamut conversion matrix from working linear primaries to output primaries.
    pub matrix: DMat3,
    /// Display transfer function.
    pub transfer: TransferKind,
    /// Reference white luminance in nits (`100.0` default for PQ / HDR scaling).
    pub ref_white_nits: f64,
    /// Apply Umbra Tone Map (`SPEC_COLOR_PAGE.md` §4.3).
    pub tone_map: bool,
    /// Apply ACES S-2021-001 style saturation compression (`SPEC_COLOR_PAGE.md` §4.4).
    pub gamut_compress: bool,
    /// Input peak luminance normalized to `1.0 = 100 nits` (default `10.0` for 1000 nits).
    pub lmax_in: f64,
    /// Output peak luminance normalized to `1.0 = 100 nits` (SDR `1.0`, PQ 1000 `10.0`).
    pub lmax_out: f64,
}

impl OutputTransform {
    /// Build a standard analytic output transform from `src_primaries` to `dst_primaries`
    /// with default reference white of `100.0` nits (`SPEC_COLOR_PAGE.md` §3.3).
    #[must_use]
    pub fn new(
        src_primaries: Option<&Primaries>,
        dst_primaries: &Primaries,
        transfer: TransferKind,
        lmax_in: f64,
        lmax_out: f64,
        tone_map: bool,
        gamut_compress: bool,
    ) -> Self {
        let matrix = match src_primaries {
            Some(src) => gamut::conversion(src, dst_primaries),
            None => DMat3::IDENTITY,
        };
        Self {
            matrix,
            transfer,
            ref_white_nits: 100.0,
            tone_map,
            gamut_compress,
            lmax_in,
            lmax_out,
        }
    }

    /// Override reference white luminance in nits (default `100.0`).
    #[must_use]
    pub const fn with_ref_white_nits(mut self, ref_white_nits: f64) -> Self {
        self.ref_white_nits = ref_white_nits;
        self
    }

    /// Pack the uniform `mode` vector matching `shaders/color/csc.wgsl`.
    #[must_use]
    pub fn shader_mode(self) -> [f32; 4] {
        [
            if self.tone_map { 1.0 } else { 0.0 },
            if self.gamut_compress { 1.0 } else { 0.0 },
            self.lmax_in as f32,
            self.lmax_out as f32,
        ]
    }
}

/// Extended Reinhard closed-form curve (`SPEC_COLOR_PAGE.md` §4.3).
///
/// Anchored so `0.18 -> 0.18` and `lmax_in -> lmax_out` while preserving hue ratio.
/// Returns `rgb` unchanged when `lmax_out >= lmax_in` or `max(rgb) <= 0`.
#[must_use]
pub fn umbra_tone_map(rgb: [f64; 3], lmax_in: f64, lmax_out: f64) -> [f64; 3] {
    if lmax_out >= lmax_in || lmax_in <= 0.18 || lmax_out <= 0.18 {
        return rgb;
    }
    let m = rgb[0].max(rgb[1]).max(rgb[2]);
    if m <= 1e-12 {
        return rgb;
    }
    let inv_l2 = 1.0 / (lmax_in * lmax_in);
    let f = |x: f64| x * (1.0 + x * inv_l2) / (1.0 + x);
    let f_max = f(lmax_in);
    let f_grey = f(0.18);
    let u_grey = f_grey / f_max;
    let p = (0.18 / lmax_out).ln() / u_grey.ln();
    let u = (f(m) / f_max).max(0.0);
    let m_out = lmax_out * u.powf(p);
    let s = m_out / m;
    [rgb[0] * s, rgb[1] * s, rgb[2] * s]
}

/// Gamut compression ("Saturation Compression", `SPEC_COLOR_PAGE.md` §4.4).
///
/// Uses the ACES Reference Gamut Compression parametric curve (S-2021-001 equivalent):
/// threshold `0.8`, power `1.2`, per-channel limits `[1.147, 1.264, 1.312]`.
#[must_use]
pub fn gamut_compress(rgb: [f64; 3]) -> [f64; 3] {
    const THRESH: [f64; 3] = [0.8, 0.8, 0.8];
    const LIMIT: [f64; 3] = [1.147, 1.264, 1.312];
    const POWER: f64 = 1.2;

    let ach = rgb[0].max(rgb[1]).max(rgb[2]);
    if ach <= 1e-12 {
        return rgb;
    }
    let mut out = [0.0; 3];
    for c in 0..3 {
        let d = (ach - rgb[c]) / ach;
        let t = THRESH[c];
        if d <= t {
            out[c] = rgb[c];
            continue;
        }
        let l = LIMIT[c];
        let s = (l - t) / (((1.0 - t) / (l - t)).powf(-POWER) - 1.0).powf(1.0 / POWER);
        let nd = (d - t) / s;
        let cd = t + s * nd / (1.0 + nd.powf(POWER)).powf(1.0 / POWER);
        out[c] = ach - cd * ach;
    }
    out
}

/// Evaluate the full analytic output transform (`matrix -> tone_map -> gamut_compress -> encode`).
#[must_use]
pub fn apply_output_transform(rgb_in: [f64; 3], xf: &OutputTransform) -> [f64; 3] {
    let v = xf.matrix * DVec3::from_array(rgb_in);
    let mut rgb = [v.x, v.y, v.z];
    if xf.tone_map {
        rgb = umbra_tone_map(rgb, xf.lmax_in, xf.lmax_out);
    }
    if xf.gamut_compress {
        rgb = gamut_compress(rgb);
    }
    [
        xf.transfer.encode(rgb[0], xf.ref_white_nits),
        xf.transfer.encode(rgb[1], xf.ref_white_nits),
        xf.transfer.encode(rgb[2], xf.ref_white_nits),
    ]
}

/// Apply output transform up to display-referred linear (before `transfer.encode`).
#[must_use]
pub fn apply_output_linear(rgb_in: [f64; 3], xf: &OutputTransform) -> [f64; 3] {
    let v = xf.matrix * DVec3::from_array(rgb_in);
    let mut rgb = [v.x, v.y, v.z];
    if xf.tone_map {
        rgb = umbra_tone_map(rgb, xf.lmax_in, xf.lmax_out);
    }
    if xf.gamut_compress {
        rgb = gamut_compress(rgb);
    }
    rgb
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tone_map_anchors_mid_grey_and_peak() {
        let g = umbra_tone_map([0.18, 0.18, 0.18], 10.0, 1.0);
        for c in g {
            assert!((c - 0.18).abs() < 1e-12, "mid grey drifted: {c}");
        }
        let peak = umbra_tone_map([10.0, 5.0, 2.0], 10.0, 1.0);
        assert!((peak[0] - 1.0).abs() < 1e-12, "peak drifted: {}", peak[0]);
        // Hue ratio preserved.
        assert!((peak[1] / peak[0] - 0.5).abs() < 1e-12);
        assert!((peak[2] / peak[0] - 0.2).abs() < 1e-12);
        // Identity when lmax_out >= lmax_in.
        assert_eq!(umbra_tone_map([0.5, 2.0, 8.0], 10.0, 10.0), [0.5, 2.0, 8.0]);
    }

    #[test]
    fn gamut_compress_identity_below_threshold_and_maps_limit_to_zero() {
        let inside = [1.0, 0.5, 0.3];
        assert_eq!(gamut_compress(inside), inside);
        // Red channel limit = 1.147 -> d = (1 - (-0.147)) / 1 = 1.147 -> compressed c' = 0.0.
        let at_limit = gamut_compress([-0.147, 1.0, 0.5]);
        assert!(at_limit[0].abs() < 1e-12, "limit did not map to boundary: {}", at_limit[0]);
        assert!((at_limit[1] - 1.0).abs() < 1e-12);
        assert!((at_limit[2] - 0.5).abs() < 1e-12);
    }

    #[test]
    fn output_transform_sdr_and_hdr_roundtrip_behaviour() {
        let rec709 = OutputTransform::new(
            Some(&gamut::UMBRA_WIDE_GAMUT),
            &gamut::REC709,
            TransferKind::Rec709Gamma24,
            10.0,
            1.0,
            false,
            false,
        );
        let grey = apply_output_transform([0.18, 0.18, 0.18], &rec709);
        let expect_g = 0.18_f64.powf(1.0 / 2.4);
        assert!((grey[0] - expect_g).abs() < 1e-9);

        let pq1000 = OutputTransform::new(
            Some(&gamut::UMBRA_WIDE_GAMUT),
            &gamut::REC2020,
            TransferKind::Pq,
            10.0,
            10.0,
            false,
            false,
        );
        let w100 = apply_output_transform([1.0, 1.0, 1.0], &pq1000);
        assert!((w100[0] - 0.508_078).abs() < 1e-5);
        let w1000 = apply_output_transform([10.0, 10.0, 10.0], &pq1000);
        assert!((w1000[0] - 0.751_827).abs() < 1e-5);
    }
}
