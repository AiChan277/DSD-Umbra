// @fx name="Soft Glow" category="Stylize" kind=filter
// @param float blur_radius 0.0..50.0 default=8.0 label="Blur Radius"
// @param float threshold 0.0..4.0 default=0.8 label="Threshold"
// @param float amount 0.0..2.0 default=0.5 label="Amount"
// @param color tint default=1,0.92,0.8,1 label="Tint"
//
// DSD Umbra user FX example. The engine prepends `struct UserParams` (one vec4
// per @param, value in .x for scalars) and hot-reloads this file on save.
// Contract (SPEC_EDIT_MEDIA_AUDIO_DELIVER.md §12.2): bind group 0 =
// src (texture_2d<f32>), dst (storage rgba32float), params (uniform), frame info.

struct FrameInfo {
    // width, height, time seconds, frame index
    a: vec4f,
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var<uniform> params: UserParams;
@group(0) @binding(3) var<uniform> frame: FrameInfo;

fn ld(p: vec2i) -> vec4f {
    let d = vec2i(textureDimensions(src));
    return textureLoad(src, clamp(p, vec2i(0), d - vec2i(1)), 0);
}

@compute @workgroup_size(8, 8, 1)
fn fx_main(@builtin(global_invocation_id) id: vec3u) {
    let d = textureDimensions(dst);
    if (id.x >= d.x || id.y >= d.y) { return; }
    let r = params.blur_radius.x;
    let taps = 24;
    var acc = vec3f(0.0);
    for (var i = 0; i < taps; i = i + 1) {
        let t = (f32(i) + 0.5) / f32(taps);
        let a = f32(i) * 2.39996322973;
        let o = vec2f(cos(a), sin(a)) * sqrt(t) * r;
        let s = ld(vec2i(id.xy) + vec2i(round(o))).rgb;
        acc = acc + max(s - vec3f(params.threshold.x), vec3f(0.0));
    }
    let base = ld(vec2i(id.xy));
    let glow = acc / f32(taps) * params.tint.rgb * params.amount.x;
    textureStore(dst, vec2i(id.xy), vec4f(base.rgb + glow, base.a));
}
