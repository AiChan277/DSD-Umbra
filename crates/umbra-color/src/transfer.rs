//! Transfer functions. Constants are normative (`SPEC_COLOR_PAGE.md` §3.3) and
//! traceable to their publications in `docs/REFERENCES.md`.

/// Umbra Intermediate == DaVinci Intermediate (Blackmagic Design, "DaVinci Resolve 17
/// Wide Gamut Intermediate", 2020; constants as published in colour-science, BSD-3).
pub mod umbra_intermediate {
    pub const A: f64 = 0.0075;
    pub const B: f64 = 7.0;
    pub const C: f64 = 0.073_292_48;
    pub const M: f64 = 10.444_268_55;
    pub const LIN_CUT: f64 = 0.002_624_09;
    pub const LOG_CUT: f64 = 0.027_406_68;

    /// Scene-linear -> code value.
    #[must_use]
    pub fn encode(l: f64) -> f64 {
        if l <= LIN_CUT { l * M } else { C * ((l + A).log2() + B) }
    }

    /// Code value -> scene-linear.
    #[must_use]
    pub fn decode(v: f64) -> f64 {
        if v <= LOG_CUT { v / M } else { 2.0_f64.powf(v / C - B) - A }
    }
}

/// ACEScct (S-2016-001).
pub mod acescct {
    const X_BRK: f64 = 0.007_812_5;
    const Y_BRK: f64 = 0.155_251_141_552_511_4;
    const A: f64 = 10.540_237_741_654_5;
    const B: f64 = 0.072_905_534_195_835_5;

    #[must_use]
    pub fn encode(l: f64) -> f64 {
        if l <= X_BRK { A * l + B } else { (l.log2() + 9.72) / 17.52 }
    }

    #[must_use]
    pub fn decode(v: f64) -> f64 {
        if v <= Y_BRK { (v - B) / A } else { 2.0_f64.powf(v * 17.52 - 9.72) }
    }
}

/// IEC 61966-2-1 sRGB piecewise curve.
pub mod srgb {
    #[must_use]
    pub fn encode(l: f64) -> f64 {
        if l <= 0.003_130_8 { 12.92 * l } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }
    }
    #[must_use]
    pub fn decode(v: f64) -> f64 {
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    }
}

/// ITU-R BT.1886 reference EOTF with Lw=1, Lb=0 (pure 2.4 power) — Rec.709 display.
pub mod bt1886 {
    #[must_use]
    pub fn encode(l: f64) -> f64 {
        l.max(0.0).powf(1.0 / 2.4)
    }
    #[must_use]
    pub fn decode(v: f64) -> f64 {
        v.max(0.0).powf(2.4)
    }
}

/// Pure 2.2 power curve — Rec.709 Gamma 2.2 display option (`SPEC_COLOR_PAGE.md` §4).
pub mod gamma22 {
    #[must_use]
    pub fn encode(l: f64) -> f64 {
        l.max(0.0).powf(1.0 / 2.2)
    }
    #[must_use]
    pub fn decode(v: f64) -> f64 {
        v.max(0.0).powf(2.2)
    }
}

/// SMPTE ST 2084 (PQ). Linear input in cd/m^2 / 10000.
pub mod pq {
    const M1: f64 = 2610.0 / 16384.0;
    const M2: f64 = 2523.0 / 4096.0 * 128.0;
    const C1: f64 = 3424.0 / 4096.0;
    const C2: f64 = 2413.0 / 4096.0 * 32.0;
    const C3: f64 = 2392.0 / 4096.0 * 32.0;

    #[must_use]
    pub fn encode(y: f64) -> f64 {
        let yp = y.max(0.0).powf(M1);
        ((C1 + C2 * yp) / (1.0 + C3 * yp)).powf(M2)
    }
    #[must_use]
    pub fn decode(e: f64) -> f64 {
        let ep = e.clamp(0.0, 1.0).powf(1.0 / M2);
        ((ep - C1).max(0.0) / (C2 - C3 * ep)).powf(1.0 / M1)
    }
}

/// ITU-R BT.2100 HLG OETF (scene-linear 0..1 -> signal).
pub mod hlg {
    const A: f64 = 0.178_832_77;
    const B: f64 = 0.284_668_92;
    const C: f64 = 0.559_910_73;

    #[must_use]
    pub fn encode(e: f64) -> f64 {
        let e = e.max(0.0);
        if e <= 1.0 / 12.0 { (3.0 * e).sqrt() } else { A * (12.0 * e - B).ln() + C }
    }
    #[must_use]
    pub fn decode(v: f64) -> f64 {
        if v <= 0.5 {
            let c = v.max(0.0);
            c * c / 3.0
        } else {
            (((v - C) / A).exp() + B) / 12.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn umbra_intermediate_matches_published_mid_grey() {
        // colour-science doctest: oetf_DaVinciIntermediate(0.18) = 0.3360432...
        assert!((umbra_intermediate::encode(0.18) - 0.336_043_2).abs() < 1e-6);
    }

    #[test]
    fn roundtrips() {
        for i in 0..=2000 {
            let l = f64::from(i) / 100.0 - 0.01; // -0.01 .. 19.99
            let l = l.max(0.0);
            assert!(
                (umbra_intermediate::decode(umbra_intermediate::encode(l)) - l).abs()
                    < 1e-9 * (1.0 + l)
            );
            if l > 0.0 {
                assert!((acescct::decode(acescct::encode(l)) - l).abs() < 1e-9 * (1.0 + l));
            }
            let d = (l / 20.0).min(1.0);
            assert!((srgb::decode(srgb::encode(d)) - d).abs() < 1e-12);
            assert!((pq::decode(pq::encode(d)) - d).abs() < 1e-9);
            assert!((hlg::decode(hlg::encode(d)) - d).abs() < 1e-9);
        }
    }

    #[test]
    fn acescct_mid_grey() {
        // ACEScct(0.18) = 0.4135884...
        assert!((acescct::encode(0.18) - 0.413_588_4).abs() < 1e-6);
    }

    #[test]
    fn pq_reference_points() {
        // 100 nits -> 0.508078 ; 10000 nits -> 1.0
        assert!((pq::encode(0.01) - 0.508_078).abs() < 1e-5);
        assert!((pq::encode(1.0) - 1.0).abs() < 1e-12);
    }
}
