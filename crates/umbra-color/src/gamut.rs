//! Colour primaries and matrices (`SPEC_COLOR_PAGE.md` §3.2).
//! RGB->XYZ normalized primary matrices (NPM) are *derived* from chromaticities
//! per SMPTE RP 177-1993 rather than hard-coded, then checked against
//! published values in tests.

pub use glam::{DMat3, DVec3};

/// CIE 1931 xy chromaticities of R, G, B and white.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Primaries {
    pub r: [f64; 2],
    pub g: [f64; 2],
    pub b: [f64; 2],
    pub w: [f64; 2],
}

pub const D65: [f64; 2] = [0.3127, 0.3290];
pub const D60_ACES: [f64; 2] = [0.32168, 0.33767];

pub const REC709: Primaries =
    Primaries { r: [0.640, 0.330], g: [0.300, 0.600], b: [0.150, 0.060], w: D65 };
pub const SMPTE_170M: Primaries =
    Primaries { r: [0.630, 0.340], g: [0.310, 0.595], b: [0.155, 0.070], w: D65 };
pub const BT470_BG: Primaries =
    Primaries { r: [0.640, 0.330], g: [0.290, 0.600], b: [0.150, 0.060], w: D65 };
pub const P3_D65: Primaries =
    Primaries { r: [0.680, 0.320], g: [0.265, 0.690], b: [0.150, 0.060], w: D65 };
pub const REC2020: Primaries =
    Primaries { r: [0.708, 0.292], g: [0.170, 0.797], b: [0.131, 0.046], w: D65 };
pub const ACES_AP0: Primaries =
    Primaries { r: [0.7347, 0.2653], g: [0.0, 1.0], b: [0.0001, -0.0770], w: D60_ACES };
pub const ACES_AP1: Primaries =
    Primaries { r: [0.713, 0.293], g: [0.165, 0.830], b: [0.128, 0.044], w: D60_ACES };
/// Umbra Wide Gamut — numerically identical to DaVinci Wide Gamut (v1.1 green-x correction) for
/// 1:1 interchange of grades and LUTs (ADR-0004).
pub const UMBRA_WIDE_GAMUT: Primaries =
    Primaries { r: [0.8000, 0.3130], g: [0.1682, 0.9877], b: [0.0790, -0.1155], w: D65 };

fn xy_to_xyz(xy: [f64; 2]) -> DVec3 {
    DVec3::new(xy[0] / xy[1], 1.0, (1.0 - xy[0] - xy[1]) / xy[1])
}

/// RGB -> XYZ (Y of white = 1).
#[must_use]
pub fn rgb_to_xyz(p: &Primaries) -> DMat3 {
    let m = DMat3::from_cols(xy_to_xyz(p.r), xy_to_xyz(p.g), xy_to_xyz(p.b));
    let s = m.inverse() * xy_to_xyz(p.w);
    DMat3::from_cols(m.x_axis * s.x, m.y_axis * s.y, m.z_axis * s.z)
}

#[must_use]
pub fn xyz_to_rgb(p: &Primaries) -> DMat3 {
    rgb_to_xyz(p).inverse()
}

/// Bradford chromatic adaptation from white `src` to white `dst`.
#[must_use]
pub fn bradford(src: [f64; 2], dst: [f64; 2]) -> DMat3 {
    // Row-major Bradford matrix transposed into glam's column-major constructor.
    let m = DMat3::from_cols_array(&[
        0.8951, -0.7502, 0.0389, 0.2664, 1.7135, -0.0685, -0.1614, 0.0367, 1.0296,
    ]);
    let s = m * xy_to_xyz(src);
    let d = m * xy_to_xyz(dst);
    m.inverse() * DMat3::from_diagonal(d / s) * m
}

/// Full RGB(src) -> RGB(dst) conversion with Bradford CAT when whites differ.
#[must_use]
pub fn conversion(src: &Primaries, dst: &Primaries) -> DMat3 {
    let same_white = (src.w[0] - dst.w[0]).abs() < 1e-12 && (src.w[1] - dst.w[1]).abs() < 1e-12;
    let cat = if same_white { DMat3::IDENTITY } else { bradford(src.w, dst.w) };
    xyz_to_rgb(dst) * cat * rgb_to_xyz(src)
}

/// CIE daylight-locus chromaticity for a CCT in Kelvin (CIE 15:2004, valid 4000..25000 K;
/// below 4000 K the Planckian locus approximation of Kim et al. 2002 is used).
#[must_use]
pub fn cct_to_xy(cct: f64) -> [f64; 2] {
    let t = cct.clamp(1667.0, 25000.0);
    if t >= 4000.0 {
        let x = if t <= 7000.0 {
            -4.6070e9 / t.powi(3) + 2.9678e6 / t.powi(2) + 0.09911e3 / t + 0.244063
        } else {
            -2.0064e9 / t.powi(3) + 1.9018e6 / t.powi(2) + 0.24748e3 / t + 0.237040
        };
        [x, -3.000 * x * x + 2.870 * x - 0.275]
    } else {
        let x = -0.2661239e9 / t.powi(3) - 0.2343589e6 / t.powi(2) + 0.8776956e3 / t + 0.179910;
        let y = if t <= 2222.0 {
            -1.1063814 * x.powi(3) - 1.34811020 * x * x + 2.18555832 * x - 0.20219683
        } else {
            -0.9549476 * x.powi(3) - 1.37418593 * x * x + 2.09137015 * x - 0.16748867
        };
        [x, y]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: DMat3, b: [[f64; 3]; 3], eps: f64) -> bool {
        (0..3).all(|r| (0..3).all(|c| (a.row(r)[c] - b[r][c]).abs() < eps))
    }

    #[test]
    fn rec709_luma_row() {
        let m = rgb_to_xyz(&REC709);
        let y = m.row(1);
        assert!(
            (y.x - 0.2126).abs() < 1e-4
                && (y.y - 0.7152).abs() < 1e-4
                && (y.z - 0.0722).abs() < 1e-4
        );
    }

    #[test]
    fn umbra_wide_gamut_matches_published_dwg_matrix() {
        // colour-science MATRIX_DAVINCI_WIDE_GAMUT_TO_XYZ
        let expect = [
            [0.700_622_39, 0.148_774_82, 0.101_058_72],
            [0.274_118_51, 0.873_631_90, -0.147_750_41],
            [-0.098_962_91, -0.137_895_33, 1.325_915_99],
        ];
        assert!(close(rgb_to_xyz(&UMBRA_WIDE_GAMUT), expect, 1e-6));
    }

    #[test]
    fn conversion_preserves_white() {
        let m = conversion(&ACES_AP1, &REC709);
        let w = m * DVec3::ONE;
        assert!((w - DVec3::ONE).abs().max_element() < 1e-9);
    }

    #[test]
    fn d65_from_cct() {
        let xy = cct_to_xy(6504.0);
        assert!((xy[0] - 0.3127).abs() < 2e-3 && (xy[1] - 0.3290).abs() < 2e-3);
    }
}
