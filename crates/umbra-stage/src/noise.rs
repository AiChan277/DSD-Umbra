//! Deterministic 1D value noise (fBm) for flicker and camera shake.
//! Must be bit-identical between CPU and `shaders/common/noise.wgsl` (same hash).

/// PCG-style integer hash (identical constants in WGSL).
#[must_use]
pub const fn hash_u32(x: u32) -> u32 {
    let state = x.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((state >> ((state >> 28).wrapping_add(4))) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

fn rand01(i: i32, seed: u32) -> f32 {
    ((hash_u32((i as u32) ^ hash_u32(seed)) >> 8) as f32) * (1.0 / 16_777_216.0)
}

/// Smooth value noise in [-1, 1].
#[must_use]
pub fn value_noise(t: f32, seed: u32) -> f32 {
    let i = t.floor() as i32;
    let f = t - t.floor();
    let u = f * f * (-2.0_f32).mul_add(f, 3.0);
    let a = rand01(i, seed);
    let b = rand01(i + 1, seed);
    (b - a).mul_add(u, a).mul_add(2.0, -1.0)
}

/// Fractal Brownian motion: `octaves` layers, lacunarity 2, gain 0.5, normalized to [-1, 1].
#[must_use]
pub fn fbm(t: f32, octaves: u8, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 1.0;
    let mut norm = 0.0;
    let mut freq = 1.0;
    for o in 0..octaves.max(1) {
        sum += amp * value_noise(t * freq, seed.wrapping_add(u32::from(o)));
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    sum / norm
}

/// Flicker multiplier at time `seconds`: `1 + amount · fbm(seconds · freq)`, clamped >= 0.
#[must_use]
pub fn flicker(seconds: f32, amount: f32, frequency_hz: f32, octaves: u8, seed: u32) -> f32 {
    (1.0 + amount * fbm(seconds * frequency_hz, octaves, seed)).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_and_bounded() {
        for i in 0..1000 {
            let t = i as f32 * 0.137;
            let v = fbm(t, 4, 7);
            assert!((-1.0..=1.0).contains(&v));
            assert_eq!(v.to_bits(), fbm(t, 4, 7).to_bits());
        }
        assert!((flicker(1.0, 0.0, 7.0, 3, 1) - 1.0).abs() <= f32::EPSILON);
    }
}
