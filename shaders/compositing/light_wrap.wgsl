// DSD Umbra — compositing: light wrap (background light bleeding over foreground edges).
// Spec: docs/SPEC_STAGE_PAGE.md §8.4. wrap = blur(bg) * (1 - blur(fg.a)) restricted to fg.
// src_img = blurred background, fg_img = foreground (premultiplied), fga_img = blurred fg alpha.
//!include "common/bindings.wgsl"

struct WrapParams {
    // amount, unused x3
    a: vec4f,
};

@group(1) @binding(0) var<uniform> LW: WrapParams;
@group(1) @binding(1) var fg_img: texture_2d<f32>;
@group(1) @binding(2) var fga_img: texture_2d<f32>;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let p = vec2i(id.xy);
    let bgb = load_src(p).rgb;
    let fg = textureLoad(fg_img, p, 0);
    let soft_a = textureLoad(fga_img, p, 0).a;
    let edge = fg.a * (1.0 - soft_a);
    textureStore(dst_img, p, vec4f(fg.rgb + bgb * edge * LW.a.x, fg.a));
}
