// DSD Umbra — Color page: Log wheels (Shadow / Midtone / Highlight / Offset).
// Spec: docs/SPEC_COLOR_PAGE.md §7.2. Defaults: Low Range 0.333, High Range 0.550.
// Each wheel adds a colour offset weighted by a smooth tonal zone in code-value space.
//!include "common/bindings.wgsl"

struct LogParams {
    shadow: vec4f,     // rgb offset, unused
    midtone: vec4f,
    highlight: vec4f,
    offset: vec4f,
    // low_range, high_range, contrast, pivot
    ranges: vec4f,
    // low_soft, high_soft, unused, unused
    soft: vec4f,
};

@group(1) @binding(0) var<uniform> L: LogParams;

// Zone weights: shadow falls 1 -> 0 across [0, low_range] (or centered low_soft);
// highlight rises 0 -> 1 across [high_range, 1] (or centered high_soft); midtone is remainder.
fn zone_weights(x: f32) -> vec3f {
    let lo = max(L.ranges.x, 1e-4);
    let hi = min(L.ranges.y, 1.0 - 1e-4);
    var ws: f32;
    if (L.soft.x > 1e-5) {
        let half = L.soft.x * 0.5;
        ws = 1.0 - smoothstep(lo - half, lo + half, x);
    } else {
        ws = 1.0 - smoothstep(0.0, lo, x);
    }
    var wh: f32;
    if (L.soft.y > 1e-5) {
        let half = L.soft.y * 0.5;
        wh = smoothstep(hi - half, hi + half, x);
    } else {
        wh = smoothstep(hi, 1.0, x);
    }
    let wm = max(1.0 - ws - wh, 0.0);
    return vec3f(ws, wm, wh);
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let px = load_src(vec2i(id.xy));
    var c = px.rgb;
    if (L.ranges.z != 1.0) {
        c = (c - vec3f(L.ranges.w)) * L.ranges.z + vec3f(L.ranges.w);
    }
    var o: vec3f;
    for (var i = 0; i < 3; i = i + 1) {
        let w = zone_weights(c[i]);
        o[i] = c[i] + w.x * L.shadow[i] + w.y * L.midtone[i] + w.z * L.highlight[i] + L.offset[i];
    }
    textureStore(dst_img, vec2i(id.xy), vec4f(o, px.a));
}
