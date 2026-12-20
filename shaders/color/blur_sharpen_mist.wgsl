// DSD Umbra — Color page: Blur tab (Blur / Sharpen / Mist).
// Spec: docs/SPEC_COLOR_PAGE.md §8.5. Resolve parity: radius 0.50 = neutral,
// < 0.50 sharpens, > 0.50 blurs; H/V ratio 0.50 = equal; scaling 0.25.
// Separable Gaussian; run twice (dir = (1,0) then (0,1)). The final pass mixes
// with the original according to mode.
//!include "common/color.wgsl"
//!include "common/bindings.wgsl"

struct BlurParams {
    // sigma_px (already mapped from radius on CPU), dir x, dir y, mode (0 blur,1 sharpen,2 mist)
    a: vec4f,
    // amount (sharpen/mist strength), mist_mix, coring, level (0..1 threshold)
    b: vec4f,
};

@group(1) @binding(0) var<uniform> B: BlurParams;
@group(1) @binding(1) var orig_img: texture_2d<f32>;

@compute @workgroup_size(8, 8, 1)
fn cs_blur(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let sigma = max(B.a.x, 1e-3);
    let r = i32(ceil(3.0 * sigma));
    let dir = vec2i(i32(B.a.y), i32(B.a.z));
    var acc = vec4f(0.0);
    var wsum = 0.0;
    for (var i = -r; i <= r; i = i + 1) {
        let w = exp_exact(-f32(i * i) / (2.0 * sigma * sigma));
        acc = acc + w * load_src(vec2i(id.xy) + dir * i);
        wsum = wsum + w;
    }
    textureStore(dst_img, vec2i(id.xy), acc / wsum);
}

// Combine: input = blurred image (src_img), orig = unblurred.
@compute @workgroup_size(8, 8, 1)
fn cs_combine(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let blurred = load_src(vec2i(id.xy));
    let orig = textureLoad(orig_img, vec2i(id.xy), 0);
    let mode = i32(B.a.w);
    var o = blurred.rgb;
    if (mode == 1) {
        var detail = orig.rgb - blurred.rgb;
        let coring = B.b.z;
        detail = sign(detail) * max(abs(detail) - vec3f(coring), vec3f(0.0));
        o = orig.rgb + B.a.xyz * detail;
    } else if (mode == 2) {
        // Mist: screen-like lift of highlights from the blurred image above `level`.
        let hi = max(blurred.rgb - vec3f(B.b.w), vec3f(0.0));
        let mist = orig.rgb + hi - orig.rgb * hi;
        o = mix(orig.rgb, mist, B.b.y);
    }
    textureStore(dst_img, vec2i(id.xy), vec4f(o, orig.a));
}
