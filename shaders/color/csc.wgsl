// DSD Umbra — Color Space Transform node and timeline input/output transforms.
// Spec: docs/SPEC_COLOR_PAGE.md §3-§4.
// decode(in_tf) -> 3x3 gamut matrix -> optional Umbra Tone Map -> optional gamut compress -> encode(out_tf).
// Transfer ids: 0 linear, 1 Umbra Intermediate, 2 ACEScct, 3 sRGB, 4 BT.1886 (2.4),
// 5 PQ (1.0 = 10000 nits, X.tf.w = ref white nits), 6 HLG, 7 Gamma 2.2. Camera logs use OCIO LUTs.
//!include "common/color.wgsl"
//!include "common/bindings.wgsl"

struct CscParams {
    m0: vec4f,
    m1: vec4f,
    m2: vec4f,
    // in_tf, out_tf, exposure_stops, ref_or_peak_nits (default 100 for PQ input/output)
    tf: vec4f,
    // tone_map_enabled (0/1), gamut_compress_enabled (0/1), lmax_in, lmax_out
    mode: vec4f,
};

@group(1) @binding(0) var<uniform> X: CscParams;

fn decode(v: f32, tf: i32) -> f32 {
    switch tf {
        case 1: { return umbra_intermediate_decode(v); }
        case 2: { return acescct_decode(v); }
        case 3: { return srgb_decode(v); }
        case 4: { return bt1886_decode(v); }
        case 5: { return pq_decode(v) * (10000.0 / max(X.tf.w, 1.0)); }
        case 6: { return hlg_decode(v); }
        case 7: { return gamma22_decode(v); }
        default: { return v; }
    }
}

fn encode(l: f32, tf: i32) -> f32 {
    switch tf {
        case 1: { return umbra_intermediate_encode(l); }
        case 2: { return acescct_encode(l); }
        case 3: { return srgb_encode(clamp(l, 0.0, 1.0)); }
        case 4: { return bt1886_encode(clamp(l, 0.0, 1.0)); }
        case 5: { return pq_encode(l * X.tf.w / 10000.0); }
        case 6: { return hlg_encode(l); }
        case 7: { return gamma22_encode(clamp(l, 0.0, 1.0)); }
        default: { return l; }
    }
}

fn umbra_tone_map(rgb: vec3f, lmax_in: f32, lmax_out: f32) -> vec3f {
    if (lmax_out >= lmax_in || lmax_in <= 0.18 || lmax_out <= 0.18) { return rgb; }
    let m = max(max(rgb.r, rgb.g), rgb.b);
    if (m <= 1e-12) { return rgb; }
    let inv_l2 = 1.0 / (lmax_in * lmax_in);
    let f_max = lmax_in * (1.0 + lmax_in * inv_l2) / (1.0 + lmax_in);
    let f_grey = 0.18 * (1.0 + 0.18 * inv_l2) / 1.18;
    let p = ln_exact(0.18 / lmax_out) / ln_exact(f_grey / f_max);
    let f_m = m * (1.0 + m * inv_l2) / (1.0 + m);
    let u = max(f_m / f_max, 0.0);
    let m_out = lmax_out * pow_exact(u, p);
    return rgb * (m_out / m);
}

fn gc_channel(c: f32, ach: f32, t: f32, lim: f32) -> f32 {
    let d = (ach - c) / ach;
    if (d <= t) { return c; }
    let p = 1.2;
    let s = (lim - t) / pow_exact(pow_exact((1.0 - t) / (lim - t), -p) - 1.0, 1.0 / p);
    let nd = (d - t) / s;
    let cd = t + s * nd / pow_exact(1.0 + pow_exact(nd, p), 1.0 / p);
    return ach - cd * ach;
}

fn gamut_compress(rgb: vec3f) -> vec3f {
    let ach = max(max(rgb.r, rgb.g), rgb.b);
    if (ach <= 1e-12) { return rgb; }
    return vec3f(
        gc_channel(rgb.r, ach, 0.8, 1.147),
        gc_channel(rgb.g, ach, 0.8, 1.264),
        gc_channel(rgb.b, ach, 0.8, 1.312),
    );
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let px = load_src(vec2i(id.xy));
    let ti = i32(X.tf.x);
    let to = i32(X.tf.y);
    var l = vec3f(decode(px.r, ti), decode(px.g, ti), decode(px.b, ti)) * exp2_exact(X.tf.z);
    l = vec3f(dot(X.m0.xyz, l), dot(X.m1.xyz, l), dot(X.m2.xyz, l));
    if (X.mode.x > 0.5) {
        l = umbra_tone_map(l, X.mode.z, X.mode.w);
    }
    if (X.mode.y > 0.5) {
        l = gamut_compress(l);
    }
    let o = vec3f(encode(l.r, to), encode(l.g, to), encode(l.b, to));
    textureStore(dst_img, vec2i(id.xy), vec4f(o, px.a));
}
