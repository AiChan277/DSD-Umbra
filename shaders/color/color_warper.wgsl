// DSD Umbra — Color page: Color Warper (Hue-Saturation and Chroma-Luma meshes).
// Spec: docs/SPEC_COLOR_PAGE.md §8.1. The CPU solves the pinned mesh into a dense
// displacement field (resolution H x S, default 12 hue x 4 rings, upsampled to
// 256 x 64) storing (delta_hue_turns, sat_gain, luma_offset, unused).
// The pixel's polar chroma coordinate looks up the field bilinearly with hue wrap.
//!include "common/color.wgsl"
//!include "common/bindings.wgsl"

struct WarpParams {
    // field width, field height, max_sat (normalization), unused
    a: vec4f,
    luma_k: vec4f,
};

@group(1) @binding(0) var<uniform> WP: WarpParams;
@group(1) @binding(1) var field: texture_2d<f32>;

fn field_at(h: f32, s: f32) -> vec4f {
    let w = WP.a.x;
    let hh = WP.a.y;
    let x = fract(h) * w;
    let y = clamp(s, 0.0, 1.0) * (hh - 1.0);
    let x0 = i32(floor(x)) % i32(w);
    let x1 = (x0 + 1) % i32(w);
    let y0 = i32(floor(y));
    let y1 = min(y0 + 1, i32(hh) - 1);
    let fx = x - floor(x);
    let fy = y - floor(y);
    let a = textureLoad(field, vec2i(x0, y0), 0);
    let b = textureLoad(field, vec2i(x1, y0), 0);
    let c = textureLoad(field, vec2i(x0, y1), 0);
    let d = textureLoad(field, vec2i(x1, y1), 0);
    return mix(mix(a, b, fx), mix(c, d, fx), fy);
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let px = load_src(vec2i(id.xy));
    let k = WP.luma_k.xyz;
    let ycc = to_ycbcr(px.rgb, k);
    let chroma = length(ycc.yz);
    let h = fract(atan2_exact(ycc.z, ycc.y) / 6.28318530718 + 1.0);
    let s = chroma / max(WP.a.z, 1e-4);
    let f = field_at(h, s);
    let nh = (h + f.x) * 6.28318530718;
    let nc = chroma * f.y;
    let sc = sin_cos_exact(nh);
    let o = from_ycbcr(vec3f(ycc.x + f.z, nc * sc.y, nc * sc.x), k);
    textureStore(dst_img, vec2i(id.xy), vec4f(o, px.a));
}
