// DSD Umbra — Shift+H highlight display: shows the key of the current node.
// Modes (Resolve parity): 0 = grey background, 1 = high-contrast (black/white),
// 2 = matte only. Display-only; never part of the render path.
//!include "common/bindings.wgsl"

struct HlParams {
    // mode, unused x3
    mode: vec4f,
};

@group(1) @binding(0) var<uniform> HL: HlParams;
@group(1) @binding(1) var key_img: texture_2d<f32>;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let px = load_src(vec2i(id.xy));
    let k = textureLoad(key_img, vec2i(id.xy), 0).a;
    var o: vec3f;
    let m = i32(HL.mode.x);
    if (m == 2) {
        o = vec3f(k);
    } else if (m == 1) {
        o = mix(vec3f(0.0), px.rgb, k) + vec3f(1.0 - k) * select(0.0, 1.0, k < 0.001);
    } else {
        o = mix(vec3f(0.18), px.rgb, k);
    }
    textureStore(dst_img, vec2i(id.xy), vec4f(o, 1.0));
}
