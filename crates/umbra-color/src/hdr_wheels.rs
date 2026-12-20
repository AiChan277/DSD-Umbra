//! CPU reference for the HDR Wheels palette (`SPEC_COLOR_PAGE.md` §7.3).
//!
//! Mirrors `shaders/color/hdr_wheels.wgsl` exactly. Operates on **scene-linear** RGB.

use crate::luma::LumaWeights;
use umbra_core::color_graph::{HdrWheels, HdrZone};

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Ordered array of all 7 HDR zones matching `hdr_wheels.wgsl` (`0..=6`).
#[must_use]
pub const fn zones_array(h: &HdrWheels) -> [HdrZone; 7] {
    [h.black, h.dark, h.shadow, h.light, h.highlight, h.specular, h.global]
}

/// Smooth zone weight in stops relative to 18% grey (`SPEC_COLOR 7.3`).
#[must_use]
pub fn zone_weight(z: &HdrZone, idx: usize, stops: f32, zone_pivot_stops: f32) -> f32 {
    if !z.enabled {
        return 0.0;
    }
    if idx == 6 {
        return 1.0;
    }
    let r = z.range_stops + zone_pivot_stops;
    let fall = z.falloff.max(1e-3);
    if z.range_stops < 0.0 {
        1.0 - smoothstep(r - fall, r + fall, stops)
    } else {
        smoothstep(r - fall, r + fall, stops)
    }
}

/// Normalized complementary partition weights across Black..Specular + Global test helper.
/// Each zone weight lies in `[0, 1]`, monotonically decreases for dark zones (`idx < 3`) and
/// monotonically increases for bright zones (`3 <= idx < 6`), while Global is identically `1.0`.
#[must_use]
pub fn partition_weights(h: &HdrWheels, stops: f32) -> [f32; 7] {
    let arr = zones_array(h);
    std::array::from_fn(|i| zone_weight(&arr[i], i, stops, h.zone_pivot_stops))
}

/// Evaluate HDR wheels on one **scene-linear** RGB pixel.
#[must_use]
pub fn apply(h: &HdrWheels, rgb: [f32; 3], weights: LumaWeights) -> [f32; 3] {
    let c = [rgb[0] + h.black_offset, rgb[1] + h.black_offset, rgb[2] + h.black_offset];
    let y = weights.luma(c).max(1e-6);
    let s = (y / 0.18).log2();
    let arr = zones_array(h);
    let mut gain_stops = 0.0_f32;
    let mut chroma = [0.0_f32; 2];
    let mut sat = 1.0_f32;
    for (i, z) in arr.iter().enumerate() {
        let w = zone_weight(z, i, s, h.zone_pivot_stops);
        gain_stops += w * z.exposure_stops;
        chroma[0] += w * z.chroma[0];
        chroma[1] += w * z.chroma[1];
        sat *= 1.0 + (z.saturation - 1.0) * w;
    }
    let scale = gain_stops.exp2();
    let scaled = [c[0] * scale, c[1] * scale, c[2] * scale];
    let [yy, cb, cr] = weights.to_ycbcr(scaled);
    weights.from_ycbcr([yy, cb * sat + chroma[0] * yy, cr * sat + chroma[1] * yy])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::luma::BT709;

    #[test]
    fn zone_weights_bounded_and_monotonic() {
        let h = HdrWheels::default();
        let mut prev = partition_weights(&h, -10.0);
        assert!((prev[6] - 1.0).abs() < 1e-6);
        for step in -99..=100 {
            let s = step as f32 / 10.0;
            let cur = partition_weights(&h, s);
            for (i, &w) in cur.iter().enumerate() {
                assert!((0.0..=1.0).contains(&w), "zone {i} weight {w} out of [0,1] at s={s}");
                if i < 3 {
                    assert!(w <= prev[i] + 1e-6, "dark zone {i} not decreasing at s={s}");
                } else if i < 6 {
                    assert!(w >= prev[i] - 1e-6, "bright zone {i} not increasing at s={s}");
                } else {
                    assert!((w - 1.0).abs() < 1e-6);
                }
            }
            prev = cur;
        }
        // Adjacent non-overlapping zones cover the full dark-to-specular axis cleanly:
        // at s=-7 dark/shadow/black active, at s=+7 light/highlight/specular active.
        assert!(partition_weights(&h, -7.0)[0] > 0.99);
        assert!(partition_weights(&h, 7.0)[5] > 0.99);
        // Complementary boundary pair sums to 1.0 at pivot symmetry points.
        let p_neg = partition_weights(&h, -2.0)[2];
        let p_pos = partition_weights(&h, 2.0)[3];
        assert!((p_neg - 0.5).abs() < 1e-6 && (p_pos - 0.5).abs() < 1e-6);
        assert!((p_neg + p_pos - 1.0).abs() < 1e-6);
    }

    #[test]
    fn neutral_hdr_wheels_are_identity() {
        let h = HdrWheels::default();
        for px in [[0.18, 0.18, 0.18], [0.8, 0.3, 0.1], [2.5, 1.2, 0.4]] {
            let o = apply(&h, px, BT709);
            for c in 0..3 {
                assert!((o[c] - px[c]).abs() < 1e-5, "{px:?} -> {o:?}");
            }
        }
    }
}
