// DSD Umbra — Color Space Transform node and timeline input/output transforms.
// Spec: docs/SPEC_COLOR_PAGE.md §3-§4. decode(in_tf) -> 3x3 gamut matrix -> encode(out_tf).
// Transfer ids: 0 linear, 1 Umbra Intermediate, 2 ACEScct, 3 sRGB, 4 BT.1886 (2.4),
// 5 PQ (1 = 10000 nits). Camera logs are handled by OCIO-baked LUTs (lut3d.wgsl).
//!include "common/color.wgsl"
//!include "common/bindings.wgsl"

struct CscParams {
    m0: vec4f,
    m1: vec4f,
    m2: vec4f,
    // in_tf, out_tf, exposure_stops, peak_nits (for PQ)
    tf: vec4f,
};

@group(1) @binding(0) var<uniform> X: CscParams;

fn decode(v: f32, tf: i32) -> f32 {
    switch tf {
        case 1: { return umbra_intermediate_decode(v); }
        case 2: { return acescct_decode(v); }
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
        default: { return l; }
    }
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let px = load_src(vec2i(id.xy));
    let ti = i32(X.tf.x);
    let to = i32(X.tf.y);
    var l = vec3f(decode(px.r, ti), decode(px.g, ti), decode(px.b, ti)) * exp2(X.tf.z);
    l = vec3f(dot(X.m0.xyz, l), dot(X.m1.xyz, l), dot(X.m2.xyz, l));
    let o = vec3f(encode(l.r, to), encode(l.g, to), encode(l.b, to));
    textureStore(dst_img, vec2i(id.xy), vec4f(o, px.a));
}
