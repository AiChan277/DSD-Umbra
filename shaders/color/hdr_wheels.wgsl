// DSD Umbra — Color page: HDR palette (zone-based exposure and chroma).
// Spec: docs/SPEC_COLOR_PAGE.md §7.3. Works on scene-linear values (stops domain).
// Zones: Black, Dark, Shadow, Light, Highlight, Specular, Global (7 entries).
//!include "common/color.wgsl"
//!include "common/bindings.wgsl"

struct HdrZone {
    // enabled (0/1), range_stops, falloff, exposure_stops
    a: vec4f,
    // chroma x (Cb), chroma y (Cr), saturation, unused
    b: vec4f,
};

struct HdrParams {
    zones: array<HdrZone, 7>,
    // zone_pivot_stops, black_offset, unused, unused
    pivot: vec4f,
    luma_k: vec4f,
};

@group(1) @binding(0) var<uniform> H: HdrParams;

// Signed distance (stops) of `s` from the zone boundary; zones below the pivot
// affect values darker than their range, zones above affect brighter values.
fn zone_weight(z: HdrZone, idx: i32, s: f32) -> f32 {
    if (z.a.x < 0.5) { return 0.0; }
    if (idx == 6) { return 1.0; } // global
    let r = z.a.y + H.pivot.x;
    let fall = max(z.a.z, 1e-3);
    if (z.a.y < 0.0) {
        return 1.0 - smoothstep(r - fall, r + fall, s);
    }
    return smoothstep(r - fall, r + fall, s);
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let px = load_src(vec2i(id.xy));
    let k = H.luma_k.xyz;
    var c = px.rgb + vec3f(H.pivot.y);
    let y = max(luma(c, k), 1e-6);
    let s = log2_exact(y / 0.18);
    var gain_stops = 0.0;
    var chroma = vec2f(0.0);
    var sat = 1.0;
    for (var i = 0; i < 7; i = i + 1) {
        let z = H.zones[i];
        let w = zone_weight(z, i, s);
        gain_stops = gain_stops + w * z.a.w;
        chroma = chroma + w * z.b.xy;
        sat = sat * mix(1.0, z.b.z, w);
    }
    c = c * exp2_exact(gain_stops);
    var ycc = to_ycbcr(c, k);
    ycc = vec3f(ycc.x, ycc.y * sat + chroma.x * ycc.x, ycc.z * sat + chroma.y * ycc.x);
    textureStore(dst_img, vec2i(id.xy), vec4f(from_ycbcr(ycc, k), px.a));
}
