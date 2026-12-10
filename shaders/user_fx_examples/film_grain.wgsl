// @fx name="Film Grain" category="Film" kind=filter
// @param float amount 0.0..1.0 default=0.15 label="Amount"
// @param float size 0.5..4.0 default=1.0 label="Grain Size"
// @param float luma_response 0.0..1.0 default=0.6 label="Luma Response"
// @param int seed 0..65535 default=7 label="Seed"
//
// Deterministic per-frame grain (same frame index -> same grain, required for
// golden-image tests and render farm determinism). Grain is applied in a
// log-like domain so it scales with exposure like photographic grain.

struct FrameInfo {
    a: vec4f,
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var<uniform> params: UserParams;
@group(0) @binding(3) var<uniform> frame: FrameInfo;

fn hash(x: u32) -> u32 {
    let state = x * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn rnd(p: vec2u, s: u32) -> f32 {
    return f32(hash(p.x ^ hash(p.y ^ hash(s)))) / 4294967295.0;
}

@compute @workgroup_size(8, 8, 1)
fn fx_main(@builtin(global_invocation_id) id: vec3u) {
    let d = textureDimensions(dst);
    if (id.x >= d.x || id.y >= d.y) { return; }
    let px = textureLoad(src, vec2i(id.xy), 0);
    let cell = vec2u(vec2f(id.xy) / max(params.size.x, 0.5));
    let s = u32(params.seed.x) ^ (u32(frame.a.w) * 2654435761u);
    // Approximate Gaussian: sum of 4 uniforms, centred.
    let n = (rnd(cell, s) + rnd(cell, s + 1u) + rnd(cell, s + 2u) + rnd(cell, s + 3u) - 2.0) * 0.866;
    let y = dot(px.rgb, vec3f(0.2126, 0.7152, 0.0722));
    let resp = mix(1.0, 4.0 * y * (1.0 - min(y, 1.0)), params.luma_response.x);
    let g = exp2(n * params.amount.x * resp);
    textureStore(dst, vec2i(id.xy), vec4f(px.rgb * g, px.a));
}
