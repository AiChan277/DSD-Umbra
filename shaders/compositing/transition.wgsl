// DSD Umbra — Edit transitions: Cross Dissolve, Dip to Colour, Wipe, Push, Slide, Iris.
// Spec: docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md §4.4. Inputs are the premultiplied layers of the
// outgoing (src_img) and incoming (in_img) clips at frame size; the output is one premultiplied
// layer. CPU mirror: crates/umbra-app/src/transitions.rs (same operation order).
//!include "common/bindings.wgsl"
//!include "common/tile.wgsl"

struct TrParams {
    // mode (0 dissolve, 1 dip, 2 wipe, 3 push, 4 slide, 5 iris), progress, opacity out, opacity in
    a: vec4f,
    // direction x, direction y (y down), softness (fraction of the frame), unused
    d: vec4f,
    // dip colour, premultiplied
    c: vec4f,
};

@group(1) @binding(0) var<uniform> TR: TrParams;
@group(1) @binding(1) var in_img: texture_2d<f32>;

fn load_or_clear(t: texture_2d<f32>, p: vec2i) -> vec4f {
    let d = vec2i(textureDimensions(t));
    if (p.x < 0 || p.y < 0 || p.x >= d.x || p.y >= d.y) { return vec4f(0.0); }
    return textureLoad(t, p, 0);
}

fn edge(t: f32, p: f32, soft: f32) -> f32 {
    if (soft > 0.0) { return clamp((p * (1.0 + soft) - t) / soft, 0.0, 1.0); }
    return select(0.0, 1.0, t < p);
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let q = vec2i(tile_frame_px(id));
    let size = vec2f(tile_frame_size());
    let mode = i32(TR.a.x);
    let p = TR.a.y;
    let dir = TR.d.xy;
    var o: vec4f;
    if (mode == 3 || mode == 4) {
        let full = floor(size * dir + vec2f(0.5));
        let s = floor(p * full + vec2f(0.5));
        let b = load_or_clear(in_img, q - vec2i(s - full)) * TR.a.w;
        if (mode == 3) {
            o = load_or_clear(src_img, q - vec2i(s)) * TR.a.z + b;
        } else {
            o = b + load_or_clear(src_img, q) * TR.a.z * (1.0 - b.a);
        }
    } else {
        let a = load_or_clear(src_img, q) * TR.a.z;
        let b = load_or_clear(in_img, q) * TR.a.w;
        let uv = (vec2f(q) + vec2f(0.5)) / size;
        if (mode == 1) {
            if (p < 0.5) { o = mix(a, TR.c, 2.0 * p); } else { o = mix(TR.c, b, 2.0 * p - 1.0); }
        } else if (mode == 2) {
            let h = 0.5 * (abs(dir.x) + abs(dir.y));
            let t = (dot(uv - vec2f(0.5), dir) + h) / (2.0 * h);
            o = mix(a, b, edge(t, p, TR.d.z));
        } else if (mode == 5) {
            let c = 0.5 * size;
            let t = length(vec2f(q) + vec2f(0.5) - c) / length(c);
            o = mix(a, b, edge(t, p, TR.d.z));
        } else {
            o = mix(a, b, p);
        }
    }
    textureStore(dst_img, vec2i(id.xy), o);
}
