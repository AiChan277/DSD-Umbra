// DSD Umbra — Color node graph mixers and key handling.
// Spec: docs/SPEC_COLOR_PAGE.md §6.
//  * Parallel Mixer: average of N inputs' deltas from the shared input.
//  * Layer Mixer: bottom-to-top stack, upper inputs win where their key is 1,
//    with a per-input composite mode (subset: normal, add, multiply, screen).
//  * Key output: node RGB is mixed with its input by (key * key_output_gain).
// This pass blends exactly two images; N-input mixers are folded by the
// render graph (pairwise, deterministic order).
//!include "common/bindings.wgsl"

struct MixParams {
    // op (0 key-mix, 1 parallel-accumulate, 2 layer-over), mode, weight, key_gain
    a: vec4f,
};

@group(1) @binding(0) var<uniform> MX: MixParams;
@group(1) @binding(1) var top_img: texture_2d<f32>;   // node output / upper layer
@group(1) @binding(2) var base_img: texture_2d<f32>;  // node input / shared input

fn blend(m: i32, b: vec3f, t: vec3f) -> vec3f {
    switch m {
        case 1: { return b + t; }
        case 2: { return b * t; }
        case 3: { return b + t - b * t; }
        default: { return t; }
    }
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let p = vec2i(id.xy);
    let acc = load_src(p);
    let top = textureLoad(top_img, p, 0);
    let base = textureLoad(base_img, p, 0);
    let op = i32(MX.a.x);
    var o: vec4f;
    if (op == 0) {
        let k = clamp(top.a * MX.a.w, 0.0, 1.0);
        o = vec4f(mix(base.rgb, top.rgb, k), base.a);
    } else if (op == 1) {
        o = vec4f(acc.rgb + MX.a.z * (top.rgb - base.rgb), acc.a);
    } else {
        let k = clamp(top.a, 0.0, 1.0);
        o = vec4f(mix(acc.rgb, blend(i32(MX.a.y), acc.rgb, top.rgb), k), acc.a);
    }
    textureStore(dst_img, p, o);
}
