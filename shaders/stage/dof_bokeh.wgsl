// DSD Umbra — Stage page: per-layer depth of field (thin-lens circle of confusion).
// Spec: docs/SPEC_STAGE_PAGE.md §5.2. CoC diameter (sensor mm):
//   c = |A * f * (s - z)| / (z * (s - f)),  A = f / N
// converted to pixels on the CPU per layer (layers are planar, so CoC is
// constant per layer; Flattened-3D layers pass a per-pixel CoC in alpha of
// coc_img). Gather with a golden-angle disc (Vogel spiral), optional
// anamorphic squeeze and cat's-eye vignetting.
//!include "common/bindings.wgsl"

struct DofParams {
    // coc_radius_px (layer constant, < 0 = use coc_img), samples, squeeze, cats_eye
    a: vec4f,
    // highlight boost threshold, boost gain, unused, unused
    b: vec4f,
};

@group(1) @binding(0) var<uniform> DP: DofParams;
@group(1) @binding(1) var coc_img: texture_2d<f32>;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let dims = vec2f(textureDimensions(dst_img));
    let c = vec2f(id.xy) + vec2f(0.5);
    var r = DP.a.x;
    if (r < 0.0) { r = textureLoad(coc_img, vec2i(id.xy), 0).a; }
    if (r < 0.5) {
        textureStore(dst_img, vec2i(id.xy), load_src(vec2i(id.xy)));
        return;
    }
    let n = clamp(i32(DP.a.y), 8, 256);
    let golden = 2.39996322973;
    let center_dir = (c / dims - vec2f(0.5)) * 2.0;
    var acc = vec4f(0.0);
    var wsum = 0.0;
    for (var i = 0; i < n; i = i + 1) {
        let t = (f32(i) + 0.5) / f32(n);
        let rad = sqrt(t) * r;
        let th = f32(i) * golden;
        var o = vec2f(cos(th), sin(th)) * rad;
        o.x = o.x / max(DP.a.z, 0.1);
        // Cat's eye: reject samples outside a disc offset toward the frame centre.
        if (length(o / r + center_dir * DP.a.w) > 1.0 + DP.a.w) { continue; }
        let s = sample_bilinear(c + o);
        let lum = dot(s.rgb, vec3f(0.2126, 0.7152, 0.0722));
        let w = 1.0 + DP.b.y * max(lum - DP.b.x, 0.0);
        acc = acc + s * w;
        wsum = wsum + w;
    }
    textureStore(dst_img, vec2i(id.xy), acc / max(wsum, 1e-6));
}
