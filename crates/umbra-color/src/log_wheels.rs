//! CPU reference for the Log Wheels palette (`SPEC_COLOR_PAGE.md` §7.2).
//!
//! Mirrors `shaders/color/log_wheels.wgsl` exactly.

use umbra_core::color_graph::LogWheels;

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Smooth tonal zone weights `(shadow, midtone, highlight)` that always sum to `1.0`.
/// When `low_soft` / `high_soft` are `0`, falls back to `[0, low_range]` and `[high_range, 1]`
/// per `SPEC_COLOR_PAGE.md` §7.2.
#[must_use]
pub fn zone_weights_soft(
    x: f32,
    low_range: f32,
    high_range: f32,
    low_soft: f32,
    high_soft: f32,
) -> [f32; 3] {
    let lo = low_range.max(1e-4);
    let hi = high_range.min(1.0 - 1e-4);
    let ws = if low_soft > 1e-5 {
        let half = low_soft * 0.5;
        1.0 - smoothstep(lo - half, lo + half, x)
    } else {
        1.0 - smoothstep(0.0, lo, x)
    };
    let wh = if high_soft > 1e-5 {
        let half = high_soft * 0.5;
        smoothstep(hi - half, hi + half, x)
    } else {
        smoothstep(hi, 1.0, x)
    };
    let wm = (1.0 - ws - wh).max(0.0);
    [ws, wm, wh]
}

#[must_use]
pub fn zone_weights(x: f32, low_range: f32, high_range: f32) -> [f32; 3] {
    zone_weights_soft(x, low_range, high_range, 0.0, 0.0)
}

/// True when Shadow, Midtone and Highlight wheels are all zero (allows fused Primaries compile).
#[must_use]
pub fn is_neutral_smh(l: &LogWheels) -> bool {
    l.shadow.iter().all(|v| v.abs() < 1e-7)
        && l.midtone.iter().all(|v| v.abs() < 1e-7)
        && l.highlight.iter().all(|v| v.abs() < 1e-7)
}

/// True when all four Log wheels (including Offset) are zero.
#[must_use]
pub fn is_neutral(l: &LogWheels) -> bool {
    is_neutral_smh(l) && l.offset.iter().all(|v| v.abs() < 1e-7)
}

/// Apply Log wheels (with optional contrast/pivot, matching `log_wheels.wgsl`).
#[must_use]
pub fn apply(l: &LogWheels, rgb: [f32; 3], contrast: f32, pivot: f32) -> [f32; 3] {
    let mut out = [0.0; 3];
    for c in 0..3 {
        let v = if contrast.to_bits() == 1.0_f32.to_bits() {
            rgb[c]
        } else {
            (rgb[c] - pivot) * contrast + pivot
        };
        let w = zone_weights_soft(v, l.low_range, l.high_range, l.low_soft, l.high_soft);
        out[c] = v + w[0] * l.shadow[c] + w[1] * l.midtone[c] + w[2] * l.highlight[c] + l.offset[c];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zone_weights_partition_of_unity() {
        for (ls, hs) in [(0.0, 0.0), (0.1, 0.15), (0.25, 0.25)] {
            for i in 0..=200 {
                let x = i as f32 / 200.0;
                let [ws, wm, wh] = zone_weights_soft(x, 0.333, 0.550, ls, hs);
                assert!(ws >= 0.0 && wm >= 0.0 && wh >= 0.0);
                assert!(
                    (ws + wm + wh - 1.0).abs() < 1e-6,
                    "sum drifted at x={x} ({ls},{hs}): {ws},{wm},{wh}"
                );
            }
        }
    }

    #[test]
    fn neutral_log_wheels_are_identity() {
        let l = LogWheels::default();
        for px in [[0.0, 0.2, 0.9], [0.336, 0.5, 1.2], [-0.05, 0.4, 0.7]] {
            assert_eq!(apply(&l, px, 1.0, 0.435), px);
        }
    }
}
