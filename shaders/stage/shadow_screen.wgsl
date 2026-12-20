// DSD Umbra — Stage page: shadow-puppet screen (diffuser) image formation.
// Spec: docs/SPEC_STAGE_PAGE.md §4. Inputs (all rgba32float, scene-linear):
//   src_img   : accumulated transmittance of all puppet layers seen from the
//               lamp, already penumbra-blurred per layer (penumbra_blur.wgsl):
//               rgb = spectral transmittance (coloured leather), a = occlusion.
// Output: radiance leaving the viewer side of the screen.
// L_out = E_lamp(x) * T_screen * weave(x) * (1 - occ + occ * T_puppet)
// E_lamp: inverse-square + cos^3 falloff for a point lamp at distance D_l from
// the screen plane, plus optional flicker gain (noise.wgsl fbm, shared with CPU).
//!include "common/noise.wgsl"
//!include "common/bindings.wgsl"

struct ScreenParams {
    // lamp position on screen plane (uv), lamp distance (screen heights), intensity
    lamp: vec4f,
    // lamp colour rgb (linear), flicker amount
    lamp_col: vec4f,
    // screen transmission, weave strength, weave frequency (threads per screen height), seed
    fabric: vec4f,
    // time seconds, flicker speed (Hz), flicker octaves, aspect
    anim: vec4f,
};

@group(1) @binding(0) var<uniform> SP: ScreenParams;

fn weave(px: vec2f) -> f32 {
    let f = SP.fabric.z;
    let p = px * f;
    let warp = 0.5 + 0.5 * sin(p.x * 6.28318530718);
    let weft = 0.5 + 0.5 * sin(p.y * 6.28318530718);
    let n = hash2(vec2u(floor(p)), u32(SP.fabric.w));
    let threads = mix(warp * weft, max(warp, weft), 0.5);
    return 1.0 - SP.fabric.y * (1.0 - mix(threads, n, 0.25));
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let dims = vec2f(textureDimensions(dst_img));
    let uv = (vec2f(id.xy) + vec2f(0.5)) / dims;
    let aspect = SP.anim.w;
    let d = (uv - SP.lamp.xy) * vec2f(aspect, 1.0);
    let dl = max(SP.lamp.z, 1e-3);
    let r2 = dot(d, d) + dl * dl;
    let cos_t = dl / sqrt(r2);
    let e = SP.lamp.w * cos_t * cos_t * cos_t / (r2 / (dl * dl));
    var flick = 1.0;
    if (SP.lamp_col.w != 0.0) {
        flick = 1.0 + SP.lamp_col.w * fbm(SP.anim.x * SP.anim.y, u32(SP.anim.z), u32(SP.fabric.w) + 17u);
    }
    let t = load_src(vec2i(id.xy));
    let occ = clamp(t.a, 0.0, 1.0);
    let pass_through = vec3f(1.0 - occ) + occ * t.rgb;
    var wv = 1.0;
    if (SP.fabric.y != 0.0) {
        wv = weave(uv * vec2f(aspect, 1.0));
    }
    let L = SP.lamp_col.rgb * e * flick * SP.fabric.x * wv * pass_through;
    textureStore(dst_img, vec2i(id.xy), vec4f(L, 1.0));
}
