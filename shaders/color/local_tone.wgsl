// DSD Umbra — Color page node local tone (SPEC_COLOR_PAGE.md §7.1.5, §7.1.6).
// Pairs with shaders/color/photo_blur.wgsl; operates in grading code values (no Gamma 2.4 decode).
//!include "common/color.wgsl"
//!include "common/bindings.wgsl"

struct LocalToneParams {
    // midtone_detail, shadows, highlights, blur_present (1) or use pixel luma (0)
    dt: vec4f,
    luma_k: vec4f,
};

@group(1) @binding(0) var<uniform> Q: LocalToneParams;
@group(1) @binding(1) var blur_img: texture_2d<f32>;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let p = vec2i(id.xy);
    let g = textureLoad(src_img, p, 0);
    let y = luma(g.rgb, Q.luma_k.xyz);
    var base = y;
    var mask = y;
    if (Q.dt.w > 0.5) {
        let b = textureLoad(blur_img, p, 0);
        base = b.r;
        mask = b.g;
    }
    let detail = y - base;
    let d_norm = (y - 0.5) / 0.25;
    let w = exp_exact(-(d_norm * d_norm));
    let e = smoothstep(0.0, 0.05, abs(detail));
    var edge = e;
    if (Q.dt.x < 0.0) { edge = 1.0 - e; }
    let md = Q.dt.x / 100.0 * 1.5 * w * detail * edge;
    let ws = 1.0 - smoothstep(0.0, 0.4, mask);
    let wh = smoothstep(0.6, 1.0, mask);
    let y2 = y + md + Q.dt.y / 100.0 * 0.25 * ws * (1.0 - y) + Q.dt.z / 100.0 * 0.25 * wh * y;
    var rgb = g.rgb + vec3f(y2 - y);
    if (abs(y) > 1e-6) { rgb = g.rgb * (y2 / y); }
    textureStore(dst_img, p, vec4f(rgb, g.a));
}
