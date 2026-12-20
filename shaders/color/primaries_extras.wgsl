// DSD Umbra — Color page: Primaries extras (Temp/Tint, Color Boost, RGB Mixer).
// Spec: docs/SPEC_COLOR_PAGE.md §7.1.4, §7.1.7, §7.5.
//!include "common/color.wgsl"
//!include "common/bindings.wgsl"

struct ExtrasParams {
    // Bradford temp/tint 3x3 matrix rows (applied in scene-linear light)
    wb0: vec4f,
    wb1: vec4f,
    wb2: vec4f,
    // RGB Mixer 3x3 matrix rows (pre-normalized when Preserve Luminance is on)
    mx0: vec4f,
    mx1: vec4f,
    mx2: vec4f,
    luma_k: vec4f,
    // color_boost (-100..100), wb_enabled (0/1), mixer_enabled (0/1), unused
    flags: vec4f,
};

@group(1) @binding(0) var<uniform> E: ExtrasParams;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let px = load_src(vec2i(id.xy));
    var c = px.rgb;
    if (E.flags.y > 0.5) {
        let lin = vec3f(
            umbra_intermediate_decode(c.r),
            umbra_intermediate_decode(c.g),
            umbra_intermediate_decode(c.b),
        );
        let adapted = max(vec3f(dot(E.wb0.xyz, lin), dot(E.wb1.xyz, lin), dot(E.wb2.xyz, lin)), vec3f(0.0));
        c = vec3f(
            umbra_intermediate_encode(adapted.r),
            umbra_intermediate_encode(adapted.g),
            umbra_intermediate_encode(adapted.b),
        );
    }
    if (abs(E.flags.x) > 1e-6) {
        let k = E.luma_k.xyz;
        let ycc = to_ycbcr(c, k);
        let s = length(ycc.yz);
        let w = 1.0 - smoothstep(0.0, 0.25, s);
        let factor = 1.0 + (E.flags.x / 100.0) * w;
        c = from_ycbcr(vec3f(ycc.x, ycc.y * factor, ycc.z * factor), k);
    }
    if (E.flags.z > 0.5) {
        c = vec3f(dot(E.mx0.xyz, c), dot(E.mx1.xyz, c), dot(E.mx2.xyz, c));
    }
    textureStore(dst_img, vec2i(id.xy), vec4f(c, px.a));
}
