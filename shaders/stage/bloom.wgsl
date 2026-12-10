// DSD Umbra — Stage page: bloom and film halation (anime atmosphere set).
// Spec: docs/SPEC_STAGE_PAGE.md §7.1. Dual-filter pyramid:
//   cs_prefilter: soft-knee threshold (knee k): w = clamp((b - t + k)^2 / (4k), 0, b - t) / b
//   cs_down     : 13-tap downsample (Jimenez 2014, "Next Generation Post Processing in CoD:AW")
//   cs_up       : 3x3 tent upsample, accumulated into the next larger mip
//   cs_halation : red-weighted, wider bloom added back (film emulsion back-scatter)
//!include "common/bindings.wgsl"

struct BloomParams {
    // threshold, knee, intensity, src_texel_scale (2 for down, 0.5 for up)
    a: vec4f,
    // halation tint rgb, halation amount
    hal: vec4f,
};

@group(1) @binding(0) var<uniform> BP: BloomParams;
@group(1) @binding(1) var add_img: texture_2d<f32>;

fn brightness(c: vec3f) -> f32 { return max(c.r, max(c.g, c.b)); }

@compute @workgroup_size(8, 8, 1)
fn cs_prefilter(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let c = load_src(vec2i(id.xy)).rgb;
    let b = brightness(c);
    let t = BP.a.x;
    let k = max(BP.a.y, 1e-4);
    let soft = clamp(b - t + k, 0.0, 2.0 * k);
    let contrib = max(soft * soft / (4.0 * k), b - t) / max(b, 1e-5);
    textureStore(dst_img, vec2i(id.xy), vec4f(c * max(contrib, 0.0), 1.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_down(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let p = (vec2f(id.xy) + vec2f(0.5)) * BP.a.w;
    let a = sample_bilinear(p + vec2f(-2.0, -2.0)).rgb;
    let b = sample_bilinear(p + vec2f(0.0, -2.0)).rgb;
    let c = sample_bilinear(p + vec2f(2.0, -2.0)).rgb;
    let d = sample_bilinear(p + vec2f(-2.0, 0.0)).rgb;
    let e = sample_bilinear(p).rgb;
    let f = sample_bilinear(p + vec2f(2.0, 0.0)).rgb;
    let g = sample_bilinear(p + vec2f(-2.0, 2.0)).rgb;
    let h = sample_bilinear(p + vec2f(0.0, 2.0)).rgb;
    let i = sample_bilinear(p + vec2f(2.0, 2.0)).rgb;
    let j = sample_bilinear(p + vec2f(-1.0, -1.0)).rgb;
    let k = sample_bilinear(p + vec2f(1.0, -1.0)).rgb;
    let l = sample_bilinear(p + vec2f(-1.0, 1.0)).rgb;
    let m = sample_bilinear(p + vec2f(1.0, 1.0)).rgb;
    var o = e * 0.125;
    o = o + (a + c + g + i) * 0.03125;
    o = o + (b + d + f + h) * 0.0625;
    o = o + (j + k + l + m) * 0.125;
    textureStore(dst_img, vec2i(id.xy), vec4f(o, 1.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_up(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let p = (vec2f(id.xy) + vec2f(0.5)) * BP.a.w;
    var o = vec3f(0.0);
    o = o + sample_bilinear(p + vec2f(-1.0, -1.0)).rgb;
    o = o + sample_bilinear(p + vec2f(0.0, -1.0)).rgb * 2.0;
    o = o + sample_bilinear(p + vec2f(1.0, -1.0)).rgb;
    o = o + sample_bilinear(p + vec2f(-1.0, 0.0)).rgb * 2.0;
    o = o + sample_bilinear(p).rgb * 4.0;
    o = o + sample_bilinear(p + vec2f(1.0, 0.0)).rgb * 2.0;
    o = o + sample_bilinear(p + vec2f(-1.0, 1.0)).rgb;
    o = o + sample_bilinear(p + vec2f(0.0, 1.0)).rgb * 2.0;
    o = o + sample_bilinear(p + vec2f(1.0, 1.0)).rgb;
    let prev = textureLoad(add_img, vec2i(id.xy), 0).rgb;
    textureStore(dst_img, vec2i(id.xy), vec4f(prev + o / 16.0, 1.0));
}

// Final composite: scene (src_img) + bloom (add_img) * intensity + halation.
@compute @workgroup_size(8, 8, 1)
fn cs_halation(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let s = load_src(vec2i(id.xy));
    let bl = textureLoad(add_img, vec2i(id.xy), 0).rgb;
    let hal = vec3f(dot(bl, vec3f(0.6, 0.3, 0.1))) * BP.hal.rgb * BP.hal.w;
    textureStore(dst_img, vec2i(id.xy), vec4f(s.rgb + bl * BP.a.z + hal, s.a));
}
