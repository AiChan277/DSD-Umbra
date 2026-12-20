// DSD Umbra — Stage page: multi-caster lamp-space transmittance accumulation.
// Matches umbra_stage::shadow::accumulate_layer_transmittance (SPEC_STAGE §3.4).
//!include "common/bindings.wgsl"

@group(1) @binding(0) var layer_t: texture_2d<f32>;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let xy = vec2i(id.xy);
    let acc = load_src(xy);
    let src = textureLoad(layer_t, xy, 0);
    let occ = clamp(src.a, 0.0, 1.0);
    let factor = vec3f(1.0 - occ) + occ * clamp(src.rgb, vec3f(0.0), vec3f(1.0));
    textureStore(dst_img, xy, vec4f(acc.rgb * factor, 1.0));
}
