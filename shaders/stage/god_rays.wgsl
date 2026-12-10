// DSD Umbra — Stage page: screen-space light shafts ("god rays").
// Spec: docs/SPEC_STAGE_PAGE.md §6.2. Radial march toward the light's screen
// position (Mitchell, GPU Gems 3 ch. 13) over an occlusion/brightness mask.
// L(x) = exposure * sum_i decay^i * weight * mask(x_i),  x_i = x - i * (x - p)/N * density
//!include "common/bindings.wgsl"

struct RayParams {
    // light uv x, y, samples, density
    a: vec4f,
    // decay, weight, exposure, threshold
    b: vec4f,
    // tint rgb, unused
    tint: vec4f,
};

@group(1) @binding(0) var<uniform> RP: RayParams;

fn mask(p: vec2f) -> vec3f {
    let c = sample_bilinear(p).rgb;
    return max(c - vec3f(RP.b.w), vec3f(0.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let dims = vec2f(textureDimensions(dst_img));
    var p = vec2f(id.xy) + vec2f(0.5);
    let light = RP.a.xy * dims;
    let n = clamp(i32(RP.a.z), 1, 256);
    let stp = (p - light) / f32(n) * RP.a.w;
    var illum = 1.0;
    var acc = vec3f(0.0);
    for (var i = 0; i < n; i = i + 1) {
        p = p - stp;
        acc = acc + mask(p) * illum * RP.b.y;
        illum = illum * RP.b.x;
    }
    let base = load_src(vec2i(id.xy));
    textureStore(dst_img, vec2i(id.xy), vec4f(base.rgb + acc * RP.b.z * RP.tint.rgb, base.a));
}
