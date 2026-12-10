// DSD Umbra — Stage page: physically-derived penumbra blur for one puppet layer.
// Spec: docs/SPEC_STAGE_PAGE.md §3.3. For lamp diameter D, lamp-puppet distance a
// and puppet-screen distance b (all cm): penumbra radius r_p = (D/2) * b / a,
// projected onto the screen in pixels by the CPU. Equivalent Gaussian:
// sigma = sqrt((r_p / 2)^2 + sigma_diffuser^2). Separable, two passes.
// Magnification M = (a + b) / a is applied by the layer transform, not here.
//!include "common/bindings.wgsl"

struct PenumbraParams {
    // sigma_px, dir x, dir y, unused
    a: vec4f,
};

@group(1) @binding(0) var<uniform> PB: PenumbraParams;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let sigma = PB.a.x;
    if (sigma < 0.3) {
        textureStore(dst_img, vec2i(id.xy), load_src(vec2i(id.xy)));
        return;
    }
    let r = min(i32(ceil(3.0 * sigma)), 256);
    let dir = vec2i(i32(PB.a.y), i32(PB.a.z));
    var acc = vec4f(0.0);
    var wsum = 0.0;
    for (var i = -r; i <= r; i = i + 1) {
        let w = exp(-f32(i * i) / (2.0 * sigma * sigma));
        acc = acc + w * load_src(vec2i(id.xy) + dir * i);
        wsum = wsum + w;
    }
    textureStore(dst_img, vec2i(id.xy), acc / wsum);
}
