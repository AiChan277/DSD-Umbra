// DSD Umbra — Color page: Primaries palette (wheels + bars).
// Spec: docs/SPEC_COLOR_PAGE.md §7.1. CPU oracle: crates/umbra-color/src/primaries.rs.
// Operates on grading-space code values (Umbra Intermediate or ACEScct).
// Order: Lift/Gamma/Gain -> Contrast/Pivot -> Offset -> Hue -> Saturation,
// per the Corrector order of operations [RM18 p.3169].
//!include "common/color.wgsl"
//!include "common/bindings.wgsl"

struct PrimariesParams {
    lift: vec4f,      // r, g, b, y
    gamma: vec4f,     // r, g, b, y
    gain: vec4f,      // r, g, b, y
    offset: vec4f,    // r, g, b, unused (already includes master offset)
    luma_k: vec4f,    // Kr, Kg, Kb, unused
    // contrast, pivot, saturation (0..100), hue (0..100)
    cphs: vec4f,
    // lum_mix (0..100), use_s_curve (0/1), unused x2
    misc: vec4f,
};

@group(1) @binding(0) var<uniform> P: PrimariesParams;

fn lgg(x: f32, gamma: f32, lift: f32, gain: f32) -> f32 {
    let b = sgn_pow(x, exp2_exact(-2.0 * gamma));
    let c = lift + b * (1.0 - lift);
    return c * gain;
}

fn primaries(rgb: vec3f) -> vec3f {
    let k = P.luma_k.xyz;
    let lgg_neutral = all(P.lift == vec4f(0.0)) && all(P.gamma == vec4f(0.0)) && all(P.gain == vec4f(1.0));
    var out = rgb;
    if (!lgg_neutral) {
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
        out = lum_only + m * (equal - lum_only);
    }

    let contrast = P.cphs.x;
    let pivot = P.cphs.y;
    if (contrast != 1.0) {
        if (P.misc.y > 0.5 && contrast > 1.0) {
            let d = out - vec3f(pivot);
            out = vec3f(pivot) + d * contrast / (vec3f(1.0) + abs(d) * (contrast - 1.0));
        } else {
            out = (out - vec3f(pivot)) * contrast + vec3f(pivot);
        }
    }
    out = out + P.offset.xyz;

    if (P.cphs.w == 50.0 && P.cphs.z == 50.0) {
        return out;
    }

    let ycc = to_ycbcr(out, k);
    let angle = ((P.cphs.w - 50.0) / 50.0) * 3.14159265358979;
    let sc = sin_cos_exact(angle);
    let s = sc.x;
    let co = sc.y;
    let sat = P.cphs.z / 50.0;
    let cb2 = (ycc.y * co - ycc.z * s) * sat;
    let cr2 = (ycc.y * s + ycc.z * co) * sat;
    return from_ycbcr(vec3f(ycc.x, cb2, cr2), k);
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let px = load_src(vec2i(id.xy));
    textureStore(dst_img, vec2i(id.xy), vec4f(primaries(px.rgb), px.a));
}
