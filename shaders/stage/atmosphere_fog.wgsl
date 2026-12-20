// DSD Umbra — Stage page: exponential height fog with single-scattering.
// Spec: docs/SPEC_STAGE_PAGE.md §6.1. Density rho(y) = rho0 * exp(-k (y - y0)).
// Optical depth along the view ray to a layer at distance d with direction v:
//   tau = rho0 * exp(-k (y_c - y0)) * (1 - exp(-k v_y d)) / (k v_y)   (v_y != 0)
//   tau = rho0 * exp(-k (y_c - y0)) * d                              (v_y == 0)
// Transmittance T = exp(-tau). In-scatter = (1 - T) * L_amb + (1 - T) * L_sun * HG(cos, g).
// Layers are planar: d and per-pixel ray direction come from the camera on the CPU
// as a plane equation; this pass evaluates per pixel.
//!include "common/color.wgsl"
//!include "common/bindings.wgsl"

struct FogParams {
    // rho0, k (falloff per cm), y0 (cm), camera y (cm)
    a: vec4f,
    // ambient rgb, hg g (-1..1)
    amb: vec4f,
    // sun rgb, 1 - g^2 (cancellation-free numerator)
    sun: vec4f,
    // unit sun direction (view space), layer depth (cm along -Z)
    sun_dir: vec4f,
    // tan(fov_y/2), aspect, hg_c0 (= 1 + g^2 - 2g|sun|), hg_gl (= g|sun|)
    cam: vec4f,
};

@group(1) @binding(0) var<uniform> F: FogParams;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let px = load_src(vec2i(id.xy));
    if (all(px == vec4f(0.0))) {
        textureStore(dst_img, vec2i(id.xy), vec4f(0.0));
        return;
    }
    let dims = vec2f(textureDimensions(dst_img));
    let ndc = ((vec2f(id.xy) + vec2f(0.5)) / dims) * 2.0 - vec2f(1.0);
    let raw_v = vec3f(ndc.x * F.cam.x * F.cam.y, -ndc.y * F.cam.x, -1.0);
    let v = raw_v * (1.0 / sqrt(dot(raw_v, raw_v)));
    let depth = F.sun_dir.w;
    let d = depth / max(-v.z, 1e-4);
    let k = max(F.a.y, 1e-8);
    let base = F.a.x * exp_exact(-k * (F.a.w - F.a.z));
    let kv = k * v.y * d;
    var tau: f32;
    if (abs(kv) < 1e-2) {
        tau = base * d * (1.0 - kv * (0.5 - kv * (0.16666667 - kv * 0.041666668)));
    } else {
        tau = base * (1.0 - exp_exact(-kv)) / (k * v.y);
    }
    let T = exp_exact(-max(tau, 0.0));
    let diff = v - F.sun_dir.xyz;
    let hg_d = max(F.cam.z + F.cam.w * dot(diff, diff), 1e-4);
    let phase4pi = F.sun.w / (hg_d * sqrt(hg_d));
    let inscatter = (1.0 - T) * (F.amb.rgb + F.sun.rgb * phase4pi);
    textureStore(dst_img, vec2i(id.xy), vec4f(px.rgb * T + inscatter * px.a, px.a));
}
