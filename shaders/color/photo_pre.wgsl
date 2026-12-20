// DSD Umbra — Photo page, pass 1 of 3 (EMAD 3.5, M3-17): source transform and crop by integer
// mapping, straight colour, white balance (Temp/Tint matrix), Gamma 2.4 encode (PAR-PHO-1) and the
// Primaries palette. Output: graded code values, alpha kept. CPU twin: umbra_color::photo::pre.
//!include "common/color.wgsl"
//!include "common/bindings.wgsl"

struct PhotoPre {
    // destination (x, y) reads source (m0.x*x + m0.y*y + m0.z, m0.w*x + m1.x*y + m1.y)
    m0: vec4f,
    m1: vec4f,
    wb0: vec4f,
    wb1: vec4f,
    wb2: vec4f,
    lift: vec4f,
    gamma: vec4f,
    gain: vec4f,
    offset: vec4f,
    luma_k: vec4f,
    // contrast, pivot, saturation, hue
    cphs: vec4f,
    // lum_mix, unused x3
    misc: vec4f,
};

@group(1) @binding(0) var<uniform> P: PhotoPre;

fn lgg(x: f32, gamma: f32, lift: f32, gain: f32) -> f32 {
    let b = sgn_pow(x, exp2_exact(-2.0 * gamma));
    return (lift + b * (1.0 - lift)) * gain;
}

// Same math as color/primaries.wgsl (oracle: umbra_color::primaries::apply).
fn primaries(rgb: vec3f) -> vec3f {
    let k = P.luma_k.xyz;
    var equal: vec3f;
    var chroma_only: vec3f;
    for (var c = 0; c < 3; c = c + 1) {
        equal[c] = lgg(rgb[c], P.gamma[c] + P.gamma.w, P.lift[c] + P.lift.w, P.gain[c] * P.gain.w);
        chroma_only[c] = lgg(rgb[c], P.gamma[c], P.lift[c], P.gain[c]);
    }
    let y0 = luma(chroma_only, k);
    let y1 = lgg(y0, P.gamma.w, P.lift.w, P.gain.w);
    let lum_only = chroma_only + vec3f(y1 - y0);
    let m = clamp(P.misc.x / 100.0, 0.0, 1.0);
    var out = lum_only + m * (equal - lum_only);
    out = (out - vec3f(P.cphs.y)) * P.cphs.x + vec3f(P.cphs.y) + P.offset.xyz;
    let ycc = to_ycbcr(out, k);
    let angle = ((P.cphs.w - 50.0) / 50.0) * 3.14159265358979;
    let sc = sin_cos_exact(angle);
    let s = sc.x;
    let co = sc.y;
    let sat = P.cphs.z / 50.0;
    return from_ycbcr(vec3f(ycc.x, (ycc.y * co - ycc.z * s) * sat, (ycc.y * s + ycc.z * co) * sat), k);
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let x = f32(id.x);
    let y = f32(id.y);
    let sp = vec2i(i32(P.m0.x * x + P.m0.y * y + P.m0.z), i32(P.m0.w * x + P.m1.x * y + P.m1.y));
    let px = load_src(sp);
    var c = px.rgb;
    if (px.a > 0.0) { c = c / px.a; }
    let lin = vec3f(dot(P.wb0.xyz, c), dot(P.wb1.xyz, c), dot(P.wb2.xyz, c));
    let e = 1.0 / 2.4;
    let code = vec3f(sgn_pow(lin.r, e), sgn_pow(lin.g, e), sgn_pow(lin.b, e));
    textureStore(dst_img, vec2i(id.xy), vec4f(primaries(code), px.a));
}
