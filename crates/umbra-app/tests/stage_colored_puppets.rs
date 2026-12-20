//! M6-05 Coloured puppets, deterministic flicker, and hand-held puppet shake.

#![allow(clippy::expect_used, clippy::panic)]

use umbra_stage::wayang::{render_two_lamp_wayang_cpu, shadow_centroid};

#[test]
fn stage_wayang_colored_puppets_deterministic_per_seed_and_shakes() {
    let (w, h) = (128u32, 96u32);
    let f24_a = render_two_lamp_wayang_cpu(w, h, 24.0, 24.0, 7).expect("render a");
    let _other = render_two_lamp_wayang_cpu(w, h, 5.0, 24.0, 7).expect("render intermediate");
    let f24_b = render_two_lamp_wayang_cpu(w, h, 24.0, 24.0, 7).expect("render b");

    // Frame 24 renders bit-identically regardless of prior frames.
    assert_eq!(f24_a.len(), f24_b.len());
    for i in 0..f24_a.len() {
        for ch in 0..4 {
            assert_eq!(f24_a[i][ch].to_bits(), f24_b[i][ch].to_bits(), "bit mismatch at {i}:{ch}");
        }
    }

    // Distinct seeds yield distinct flicker / shake trajectories.
    let f24_seed99 = render_two_lamp_wayang_cpu(w, h, 24.0, 24.0, 99).expect("seed 99");
    let c7 = shadow_centroid(&f24_a, w, h);
    let c99 = shadow_centroid(&f24_seed99, w, h);
    assert!((c7 - c99).length() > 0.05, "seeds should displace puppet shadow: {c7:?} vs {c99:?}");

    // Warm translucent leather tint passes more red than blue through the lit torso shadow.
    let center = f24_a[(h as usize / 2) * w as usize + (w as usize / 2)];
    assert!(center[0] > center[2], "expected warm colour transmission, got {center:?}");
}
