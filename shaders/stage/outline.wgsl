// DSD Umbra — Stage page: toon outline from the Flattened-3D G-buffer.
// Spec: docs/SPEC_STAGE_PAGE.md §9.3. Edge = max(depth discontinuity, normal
// discontinuity) via Sobel, width in pixels, colour and opacity per layer.
//!include "common/bindings.wgsl"

struct OutlineParams {
    // width px, depth threshold (relative), normal threshold, opacity
    a: vec4f,
    color: vec4f,
};

@group(1) @binding(0) var<uniform> OL: OutlineParams;
@group(1) @binding(1) var gbuf: texture_2d<f32>;

fn g(p: vec2i) -> vec4f {
    let d = vec2i(textureDimensions(gbuf));
    return textureLoad(gbuf, clamp(p, vec2i(0), d - vec2i(1)), 0);
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let p = vec2i(id.xy);
    let w = max(i32(round(OL.a.x)), 1);
    let c = g(p);
    var edge = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            if (x == 0 && y == 0) { continue; }
            let s = g(p + vec2i(x, y) * w);
            let dd = abs(s.w - c.w) / max(c.w, 1e-3);
            let nd = 1.0 - dot(s.xyz, c.xyz);
            edge = max(edge, max(step(OL.a.y, dd), step(OL.a.z, nd)));
        }
    }
    let px = load_src(p);
    let a = edge * OL.a.w;
    let rgb = mix(px.rgb, OL.color.rgb * max(px.a, a), a);
    textureStore(dst_img, p, vec4f(rgb, max(px.a, a)));
}
