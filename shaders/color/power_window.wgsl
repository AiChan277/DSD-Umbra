// DSD Umbra — Color page: Power Windows (circle, linear, polygon, curve, gradient).
// Spec: docs/SPEC_COLOR_PAGE.md §8.3. Writes the window matte into alpha.
// Shapes are signed-distance functions in normalized frame space (0..1, y down,
// aspect-corrected). Softness uses inside/outside soft distances (Soft 1..4 in
// Resolve are mapped to soft_in / soft_out per edge by the CPU).
//!include "common/color.wgsl"
//!include "common/bindings.wgsl"

struct WindowParams {
    // shape (0 circle, 1 linear, 2 polygon, 3 curve-polyline, 4 gradient), invert, point_count, aspect
    head: vec4f,
    // center x, y, size x, size y
    xf: vec4f,
    // rotation radians, soft_in, soft_out, opacity
    soft: vec4f,
};

@group(1) @binding(0) var<uniform> W: WindowParams;
@group(1) @binding(1) var<storage, read> poly: array<vec2f>;

fn rot(p: vec2f, a: f32) -> vec2f {
    let sc = sin_cos_exact(a);
    let s = sc.x;
    let c = sc.y;
    return vec2f(c * p.x + s * p.y, -s * p.x + c * p.y);
}

fn sd_ellipse_approx(p: vec2f, r: vec2f) -> f32 {
    let k0 = length(p / r);
    let k1 = length(p / (r * r));
    return k0 * (k0 - 1.0) / max(k1, 1e-6);
}

fn sd_box(p: vec2f, b: vec2f) -> f32 {
    let d = abs(p) - b;
    return length(max(d, vec2f(0.0))) + min(max(d.x, d.y), 0.0);
}

fn sd_polygon(p: vec2f) -> f32 {
    let n = u32(W.head.z);
    if (n < 3u) { return 1e6; }
    var d = dot(p - poly[0], p - poly[0]);
    var s = 1.0;
    var j = n - 1u;
    for (var i = 0u; i < n; i = i + 1u) {
        let e = poly[j] - poly[i];
        let w = p - poly[i];
        let b = w - e * clamp(dot(w, e) / dot(e, e), 0.0, 1.0);
        d = min(d, dot(b, b));
        let c1 = p.y >= poly[i].y;
        let c2 = p.y < poly[j].y;
        let c3 = e.x * w.y > e.y * w.x;
        if ((c1 && c2 && c3) || (!c1 && !c2 && !c3)) { s = -s; }
        j = i;
    }
    return s * sqrt(d);
}

fn window_sd(uv: vec2f) -> f32 {
    let shape = i32(W.head.x);
    let aspect = W.head.w;
    var p = uv - W.xf.xy;
    p.x = p.x * aspect;
    p = rot(p, W.soft.x);
    if (shape == 0) { return sd_ellipse_approx(p, max(W.xf.zw, vec2f(1e-4))); }
    if (shape == 1) { return sd_box(p, max(W.xf.zw, vec2f(1e-4))); }
    if (shape == 4) { return -p.y; }
    return sd_polygon(uv * vec2f(aspect, 1.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let dims = vec2f(textureDimensions(dst_img));
    let uv = (vec2f(id.xy) + vec2f(0.5)) / dims;
    let d = window_sd(uv);
    // d < 0 inside. Inside softness ramps from -soft_in to 0, outside from 0 to soft_out.
    let si = max(W.soft.y, 1e-5);
    let so = max(W.soft.z, 1e-5);
    var m = 1.0 - smoothstep(-si, so, d);
    if (W.head.y > 0.5) { m = 1.0 - m; }
    m = m * W.soft.w;
    let px = load_src(vec2i(id.xy));
    textureStore(dst_img, vec2i(id.xy), vec4f(px.rgb, m));
}
