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

var<workgroup> wg_w: array<f32, 257>;

@compute @workgroup_size(8, 8, 1)
fn cs_main(
    @builtin(global_invocation_id) id: vec3u,
    @builtin(local_invocation_index) li: u32,
) {
    let sigma = PB.a.x;
    let r = min(i32(ceil(3.0 * sigma)), 256);
    if (sigma >= 0.3) {
        let inv_2s2 = -0.5 / (sigma * sigma);
        for (var k = li; k <= u32(r); k = k + 64u) {
            wg_w[k] = exp(f32(k * k) * inv_2s2);
        }
    }
    workgroupBarrier();
    if (!in_bounds(id)) { return; }
    if (sigma < 0.3) {
        textureStore(dst_img, vec2i(id.xy), load_src(vec2i(id.xy)));
        return;
    }
    let dir = vec2i(i32(PB.a.y), i32(PB.a.z));
    let xy = vec2i(id.xy);
    var acc = load_src(xy);
    var wsum = 1.0;
    for (var i = 1; i <= r; i = i + 1) {
        let w = wg_w[u32(i)];
        let d = dir * i;
        acc = acc + w * (load_src(xy - d) + load_src(xy + d));
        wsum = wsum + 2.0 * w;
    }
    textureStore(dst_img, xy, acc / wsum);
}
