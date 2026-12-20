// DSD Umbra — deterministic noise (include-only). Bit-identical to
// crates/umbra-stage/src/noise.rs (same PCG hash constants).

fn hash_u32(x: u32) -> u32 {
    let state = x * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn rand_i(i: i32, seed: u32) -> i32 {
    let q11 = i32(hash_u32(bitcast<u32>(i) ^ hash_u32(seed)) >> 21u);
    return q11 * 2 - 2047;
}

fn value_noise_i(t: f32, seed: u32) -> i32 {
    let ft = floor(t);
    let i = i32(ft);
    let f = t - ft;
    let q = u32(clamp(f * 1024.0, 0.0, 1024.0));
    let u_q = i32((q * q * (3072u - 2u * q)) >> 20u);
    let a = rand_i(i, seed);
    let b = rand_i(i + 1, seed);
    return a * 1024 + (b - a) * u_q;
}

fn value_noise(t: f32, seed: u32) -> f32 {
    return f32(value_noise_i(t, seed)) * (1.0 / 2097152.0);
}

fn fbm(t: f32, octaves: u32, seed: u32) -> f32 {
    let n = clamp(octaves, 1u, 8u);
    var sum_i = 0;
    var norm_i = 0;
    var freq = 1.0;
    for (var o = 0u; o < n; o = o + 1u) {
        let w = i32(256u >> o);
        sum_i = sum_i + value_noise_i(t * freq, seed + o) * w;
        norm_i = norm_i + w;
        freq = freq * 2.0;
    }
    return f32(sum_i / norm_i) * (1.0 / 2097152.0);
}

// 2D hash -> [0,1) for procedural textures (fabric weave, grain).
fn hash2(p: vec2u, seed: u32) -> f32 {
    return f32(hash_u32(p.x ^ hash_u32(p.y ^ hash_u32(seed))) >> 8u) * (1.0 / 16777216.0);
}
