// DSD Umbra — Stage/Color keying: chroma key, luma key and spill suppression.
// Spec: docs/SPEC_STAGE_PAGE.md §8. Chroma key uses distance in normalized
// Y'CbCr from the key colour with separate inner/outer tolerances (3D keyer
// style); spill methods: 0 average, 1 double-average, 2 limit, 3 projection (3D).
//!include "common/color.wgsl"
//!include "common/bindings.wgsl"

struct KeyParams {
    // key colour rgb, method (0 chroma, 1 luma)
    key: vec4f,
    // tolerance_in, tolerance_out, luma_weight, spill method
    tol: vec4f,
    // spill amount, despill luma restore, clip black, clip white
    spill: vec4f,
    luma_k: vec4f,
};

@group(1) @binding(0) var<uniform> K: KeyParams;

fn chroma_matte(c: vec3f) -> f32 {
    let k = K.luma_k.xyz;
    let a = to_ycbcr(c, k);
    let b = to_ycbcr(K.key.rgb, k);
    let d = length(vec3f((a.x - b.x) * K.tol.z, a.y - b.y, a.z - b.z));
    return smoothstep(K.tol.x, max(K.tol.y, K.tol.x + 1e-4), d);
}

fn luma_matte(c: vec3f) -> f32 {
    let y = luma(c, K.luma_k.xyz);
    return smoothstep(K.tol.x, max(K.tol.y, K.tol.x + 1e-4), y);
}

fn despill(c: vec3f) -> vec3f {
    let m = i32(K.tol.w);
    let key = K.key.rgb;
    // Dominant channel of the key colour.
    var ch = 1;
    if (key.b > key.g && key.b > key.r) { ch = 2; }
    if (key.r > key.g && key.r > key.b) { ch = 0; }
    var o = c;
    var dom = c.g;
    var others = vec2f(c.b, c.r);
    var lk = K.luma_k.y;
    if (ch == 0) {
        dom = c.r;
        others = vec2f(c.g, c.b);
        lk = K.luma_k.x;
    } else if (ch == 2) {
        dom = c.b;
        others = vec2f(c.r, c.g);
        lk = K.luma_k.z;
    }
    var limit: f32;
    if (m == 0) { limit = (others.x + others.y) * 0.5; }
    else if (m == 1) { limit = (2.0 * others.x + others.y) / 3.0; }
    else if (m == 2) { limit = max(others.x, others.y); }
    else {
        // Projection: remove the component along the key direction beyond the neutral axis.
        let kd = normalize(key - vec3f(dot(key, vec3f(1.0 / 3.0))));
        let along = dot(c - vec3f(dot(c, vec3f(1.0 / 3.0))), kd);
        let removed = c - kd * max(along, 0.0) * K.spill.x;
        let dy = luma(c, K.luma_k.xyz) - luma(removed, K.luma_k.xyz);
        return removed + vec3f(dy * K.spill.y);
    }
    let excess = max(dom - limit, 0.0) * K.spill.x;
    if (ch == 0) { o.r = c.r - excess; }
    else if (ch == 1) { o.g = c.g - excess; }
    else { o.b = c.b - excess; }
    return o + vec3f(excess * K.spill.y * lk);
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let px = load_src(vec2i(id.xy));
    let c = px.rgb / max(px.a, 1e-6);
    var m: f32;
    if (K.key.w > 0.5) { m = luma_matte(c); } else { m = chroma_matte(c); }
    m = clamp((m - K.spill.z) / max(K.spill.w - K.spill.z, 1e-4), 0.0, 1.0);
    let a = px.a * m;
    textureStore(dst_img, vec2i(id.xy), vec4f(despill(c) * a, a));
}
