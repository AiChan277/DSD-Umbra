// DSD Umbra — Photo page, pass 2 of 3 (EMAD 3.5, M3-17): separable Gaussian of the luma for
// Midtone Detail (r, sigma 1 % of the height) and the Shadows/Highlights mask (g, sigma 2 %).
// The horizontal pass reads luma from the graded image, the vertical pass reads r and g.
// Clamp-to-edge, weights normalised over the window. CPU twin: umbra_color::photo::apply.
//!include "common/color.wgsl"
//!include "common/bindings.wgsl"

struct PhotoBlur {
    // direction x, direction y, source is graded rgb (1) or the r/g pair (0), unused
    dir: vec4f,
    // sigma r, sigma g, radius r, radius g
    sigma: vec4f,
    luma_k: vec4f,
};

@group(1) @binding(0) var<uniform> B: PhotoBlur;

fn value(p: vec2i, ch: i32) -> f32 {
    let v = load_src(p);
    if (B.dir.z > 0.5) { return luma(v.rgb, B.luma_k.xyz); }
    return v[ch];
}

fn blur(p: vec2i, ch: i32, sigma: f32, radius: i32) -> f32 {
    let d = vec2i(i32(B.dir.x), i32(B.dir.y));
    var sum = 0.0;
    var wsum = 0.0;
    for (var i = -radius; i <= radius; i = i + 1) {
        let w = exp_exact(-f32(i * i) / (2.0 * sigma * sigma));
        sum = sum + value(p + d * i, ch) * w;
        wsum = wsum + w;
    }
    return sum / wsum;
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let p = vec2i(id.xy);
    let r = blur(p, 0, B.sigma.x, i32(B.sigma.z));
    let g = blur(p, 1, B.sigma.y, i32(B.sigma.w));
    textureStore(dst_img, p, vec4f(r, g, 0.0, 1.0));
}
