// DSD Umbra — Stage page: exact-disk penumbra gather (final render quality mode).
// Spec: docs/SPEC_STAGE_PAGE.md §3.3. Replaces the Gaussian penumbra approximation
// with a 64-sample Vogel spiral uniform disk gather of radius r_p (in screen px),
// followed by separable penumbra_blur.wgsl with the diffuser's sigma_d.
//!include "common/bindings.wgsl"

struct DiskParams {
    // radius_px, samples, unused, unused
    a: vec4f,
};

@group(1) @binding(0) var<uniform> DK: DiskParams;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let r = DK.a.x;
    if (r < 0.3) {
        textureStore(dst_img, vec2i(id.xy), load_src(vec2i(id.xy)));
        return;
    }
    let n = clamp(i32(DK.a.y), 16, 256);
    let golden = 2.39996322973;
    let c = vec2f(id.xy) + vec2f(0.5);
    var acc = vec4f(0.0);
    for (var i = 0; i < n; i = i + 1) {
        let t = (f32(i) + 0.5) / f32(n);
        let rad = sqrt(t) * r;
        let th = f32(i) * golden;
        acc = acc + sample_bilinear(c + vec2f(cos(th), sin(th)) * rad);
    }
    textureStore(dst_img, vec2i(id.xy), acc / f32(n));
}
