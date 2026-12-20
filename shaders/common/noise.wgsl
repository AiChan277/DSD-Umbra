// DSD Umbra — deterministic noise (include-only). Bit-identical to
// crates/umbra-stage/src/noise.rs (same PCG hash constants).

fn hash_u32(x: u32) -> u32 {
    let state = x * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn rand01(i: i32, seed: u32) -> f32 {
    return f32(hash_u32(bitcast<u32>(i) ^ hash_u32(seed)) >> 8u) * (1.0 / 16777216.0);
}

fn value_noise(t: f32, seed: u32) -> f32 {
    let i = i32(floor(t));
    let f = t - floor(t);
    let u = f * f * fma(-2.0, f, 3.0);
    let a = rand01(i, seed);
    let b = rand01(i + 1, seed);
    return fma(fma(b - a, u, a), 2.0, -1.0);
}

fn fbm(t: f32, octaves: u32, seed: u32) -> f32 {
    var sum = 0.0;
    var amp = 1.0;
    var norm = 0.0;
    var freq = 1.0;
    for (var o = 0u; o < max(octaves, 1u); o = o + 1u) {
        sum = sum + amp * value_noise(t * freq, seed + o);
        norm = norm + amp;
        amp = amp * 0.5;
        freq = freq * 2.0;
    }
    return sum / norm;
}

// 2D hash -> [0,1) for procedural textures (fabric weave, grain).
fn hash2(p: vec2u, seed: u32) -> f32 {
    return f32(hash_u32(p.x ^ hash_u32(p.y ^ hash_u32(seed))) >> 8u) * (1.0 / 16777216.0);
}
