//! Deterministic 1D value noise (fBm) for flicker and camera shake.
//! Must be bit-identical between CPU and `shaders/common/noise.wgsl` (same hash).

/// PCG-style integer hash (identical constants in WGSL).
#[must_use]
pub const fn hash_u32(x: u32) -> u32 {
    let state = x.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((state >> ((state >> 28).wrapping_add(4))) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

fn rand_i(i: i32, seed: u32) -> i32 {
    let q11 = (hash_u32((i as u32) ^ hash_u32(seed)) >> 21) as i32;
    q11 * 2 - 2047
}

fn value_noise_i(t: f32, seed: u32) -> i32 {
    let ft = t.floor();
    let i = ft as i32;
    let f = t - ft;
    let q = (f * 1024.0).clamp(0.0, 1024.0) as u32;
    let u_q = ((q * q * (3072 - 2 * q)) >> 20) as i32;
    let a = rand_i(i, seed);
    let b = rand_i(i.wrapping_add(1), seed);
    a * 1024 + (b - a) * u_q
}

/// Smooth value noise in [-1, 1], integer-exact between CPU and `shaders/common/noise.wgsl`.
#[must_use]
pub fn value_noise(t: f32, seed: u32) -> f32 {
    value_noise_i(t, seed) as f32 * (1.0 / 2_097_152.0)
}

/// Fractal Brownian motion: `octaves` layers, lacunarity 2, gain 0.5, normalized to [-1, 1].
#[must_use]
pub fn fbm(t: f32, octaves: u8, seed: u32) -> f32 {
    let n = u32::from(octaves).clamp(1, 8);
    let mut sum_i = 0_i32;
    let mut norm_i = 0_i32;
    let mut freq = 1.0_f32;
    for o in 0..n {
        let w = (256_u32 >> o) as i32;
        sum_i += value_noise_i(t * freq, seed.wrapping_add(o)) * w;
        norm_i += w;
        freq *= 2.0;
    }
    (sum_i / norm_i) as f32 * (1.0 / 2_097_152.0)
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
