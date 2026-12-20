// DSD Umbra — Color page: HSL qualifier + Matte Finesse -> key (alpha port).
// Spec: docs/SPEC_COLOR_PAGE.md §8.2. Output: rgb = input, a = key in [0,1].
// Shift+H highlight mode is a display-only pass (see highlight.wgsl).
//!include "common/color.wgsl"
//!include "common/bindings.wgsl"

struct Range {
    // low, high, low_soft, high_soft   (hue in turns 0..1, others 0..1)
    v: vec4f,
};

struct QualParams {
    hue: Range,
    sat: Range,
    lum: Range,
    // enable_h, enable_s, enable_l, invert
    flags: vec4f,
    // clean_black, clean_white, black_clip, white_clip
    finesse: vec4f,
    // matte gamma (1 = none), in/out ratio, unused, unused
    finesse2: vec4f,
    luma_k: vec4f,
};

@group(1) @binding(0) var<uniform> Q: QualParams;

fn soft_range(x: f32, r: vec4f) -> f32 {
    let lo = smoothstep(r.x - max(r.z, 1e-5), r.x, x);
    let hi = 1.0 - smoothstep(r.y, r.y + max(r.w, 1e-5), x);
    return lo * hi;
}

// Hue is circular: evaluate at x, x-1 and x+1 and take the max.
fn soft_range_circ(x: f32, r: vec4f) -> f32 {
    return max(soft_range(x, r), max(soft_range(x - 1.0, r), soft_range(x + 1.0, r)));
}

fn hsl(c: vec3f, k: vec3f) -> vec3f {
    let ycc = to_ycbcr(c, k);
    let h = fract(atan2_exact(ycc.z, ycc.y) / 6.28318530718 + 1.0);
    let s = clamp(length(ycc.yz) * 2.0, 0.0, 1.0);
    return vec3f(h, s, ycc.x);
}

fn finesse(k_in: f32) -> f32 {
    // Clean black / clean white remap the matte levels, clips hard-limit.
    let cb = Q.finesse.x;
    let cw = Q.finesse.y;
    var m = clamp((k_in - cb) / max(1.0 - cb - cw, 1e-4), 0.0, 1.0);
    m = pow(m, max(Q.finesse2.x, 1e-3));
    m = clamp((m - Q.finesse.z) / max(Q.finesse.w - Q.finesse.z, 1e-4), 0.0, 1.0);
    return m;
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let px = load_src(vec2i(id.xy));
    let q = hsl(px.rgb, Q.luma_k.xyz);
    var key = 1.0;
    if (Q.flags.x > 0.5) { key = key * soft_range_circ(q.x, Q.hue.v); }
    if (Q.flags.y > 0.5) { key = key * soft_range(q.y, Q.sat.v); }
    if (Q.flags.z > 0.5) { key = key * soft_range(q.z, Q.lum.v); }
    key = finesse(key);
    if (Q.flags.w > 0.5) { key = 1.0 - key; }
    textureStore(dst_img, vec2i(id.xy), vec4f(px.rgb, key));
}
