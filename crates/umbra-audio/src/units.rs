//! Level and pan conversions.

#[must_use]
pub fn db_to_gain(db: f32) -> f32 {
    if db <= -144.0 { 0.0 } else { 10.0_f32.powf(db / 20.0) }
}

#[must_use]
pub fn gain_to_db(g: f32) -> f32 {
    if g <= 1.0e-8 { -160.0 } else { 20.0 * g.log10() }
}

/// Pan law applied by mono-to-stereo panners. Default: -3 dB constant power (Resolve Fairlight default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PanLaw {
    #[default]
    ConstantPower3Db,
    Linear6Db,
    ZeroDb,
}

/// Returns (left, right) gains for `pan` in [-1, 1].
#[must_use]
pub fn pan_gains(pan: f32, law: PanLaw) -> (f32, f32) {
    let p = pan.clamp(-1.0, 1.0);
    match law {
        PanLaw::ConstantPower3Db => {
            let theta = (p + 1.0) * std::f32::consts::FRAC_PI_4;
            (theta.cos(), theta.sin())
        }
        PanLaw::Linear6Db => ((1.0 - p) * 0.5, (1.0 + p) * 0.5),
        PanLaw::ZeroDb => ((1.0 - p).min(1.0), (1.0 + p).min(1.0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_roundtrip() {
        for db in [-60.0f32, -6.0, 0.0, 12.0] {
            assert!((gain_to_db(db_to_gain(db)) - db).abs() < 1e-4);
        }
    }

    #[test]
    fn centre_is_minus_3db() {
        let (l, r) = pan_gains(0.0, PanLaw::ConstantPower3Db);
        assert!((gain_to_db(l) + 3.0103).abs() < 1e-3 && (l - r).abs() < 1e-6);
    }
}
