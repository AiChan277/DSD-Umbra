//! Luma and colour-difference conversions shared by Saturation, Hue, qualifiers and scopes.

/// Luma weights (Kr, Kg, Kb).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LumaWeights {
    pub kr: f32,
    pub kg: f32,
    pub kb: f32,
}

/// ITU-R BT.601.
pub const BT601: LumaWeights = LumaWeights { kr: 0.299, kg: 0.587, kb: 0.114 };
/// ITU-R BT.709.
pub const BT709: LumaWeights = LumaWeights { kr: 0.2126, kg: 0.7152, kb: 0.0722 };
/// ITU-R BT.2020 / BT.2100 non-constant luminance.
pub const BT2020: LumaWeights = LumaWeights { kr: 0.2627, kg: 0.6780, kb: 0.0593 };

impl LumaWeights {
    #[must_use]
    pub fn luma(self, rgb: [f32; 3]) -> f32 {
        self.kr * rgb[0] + self.kg * rgb[1] + self.kb * rgb[2]
    }

    /// R'G'B' -> Y'CbCr (Cb, Cr in -0.5..0.5 for in-gamut input).
    #[must_use]
    pub fn to_ycbcr(self, rgb: [f32; 3]) -> [f32; 3] {
        let y = self.luma(rgb);
        [y, (rgb[2] - y) / (2.0 * (1.0 - self.kb)), (rgb[0] - y) / (2.0 * (1.0 - self.kr))]
    }

    #[must_use]
    pub fn from_ycbcr(self, ycc: [f32; 3]) -> [f32; 3] {
        let [y, cb, cr] = ycc;
        let r = y + 2.0 * (1.0 - self.kr) * cr;
        let b = y + 2.0 * (1.0 - self.kb) * cb;
        let g = (y - self.kr * r - self.kb * b) / self.kg;
        [r, g, b]
    }
}

/// Hue in turns (0..1), measured counter-clockwise from +Cb on a vectorscope.
#[must_use]
pub fn hue_turns(cb: f32, cr: f32) -> f32 {
    let a = cr.atan2(cb) / std::f32::consts::TAU;
    a.rem_euclid(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ycbcr_roundtrip() {
        for rgb in [[0.1, 0.5, 0.9], [1.0, 0.0, 0.0], [0.18, 0.18, 0.18]] {
            let back = BT709.from_ycbcr(BT709.to_ycbcr(rgb));
            for c in 0..3 {
                assert!((back[c] - rgb[c]).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn red_on_vectorscope_is_about_103_degrees() {
        // BT.709 100% red sits at ~103.5 deg from +Cb (standard vectorscope graticule).
        let [_, cb, cr] = BT709.to_ycbcr([1.0, 0.0, 0.0]);
        let deg = hue_turns(cb, cr) * 360.0;
        assert!((deg - 103.5).abs() < 1.0, "{deg}");
    }
}
