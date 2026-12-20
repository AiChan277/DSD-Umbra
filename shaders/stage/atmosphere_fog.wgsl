// DSD Umbra — Stage page: exponential height fog with single-scattering.
// Spec: docs/SPEC_STAGE_PAGE.md §6.1. Density rho(y) = rho0 * exp(-k (y - y0)).
// Optical depth along the view ray to a layer at distance d with direction v:
//   tau = rho0 * exp(-k (y_c - y0)) * (1 - exp(-k v_y d)) / (k v_y)   (v_y != 0)
//   tau = rho0 * exp(-k (y_c - y0)) * d                              (v_y == 0)
// Transmittance T = exp(-tau). In-scatter = (1 - T) * L_amb + (1 - T) * L_sun * HG(cos, g).
// Layers are planar: d and per-pixel ray direction come from the camera on the CPU
// as a plane equation; this pass evaluates per pixel.
//!include "common/bindings.wgsl"

struct FogParams {
    // rho0, k (falloff per cm), y0 (cm), camera y (cm)
    a: vec4f,
    // ambient rgb, hg g (-1..1)
    amb: vec4f,
    // sun rgb, unused
    sun: vec4f,
    // sun direction (view space, normalized), layer depth (cm along -Z)
    sun_dir: vec4f,
    // tan(fov_y/2), aspect, unused, unused
    cam: vec4f,
};

@group(1) @binding(0) var<uniform> F: FogParams;

fn henyey_greenstein(cos_t: f32, g: f32) -> f32 {
    let g2 = g * g;
    let d = max(1.0 + g2 - 2.0 * g * cos_t, 1e-4);
    return (1.0 - g2) / (12.5663706144 * d * sqrt(d));
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let dims = vec2f(textureDimensions(dst_img));
    let ndc = ((vec2f(id.xy) + vec2f(0.5)) / dims) * 2.0 - vec2f(1.0);
    let v = normalize(vec3f(ndc.x * F.cam.x * F.cam.y, -ndc.y * F.cam.x, -1.0));
    let depth = F.sun_dir.w;
    let d = depth / max(-v.z, 1e-4);
    let k = max(F.a.y, 1e-8);
    let base = F.a.x * exp(-k * (F.a.w - F.a.z));
    let kv = k * v.y * d;
    var tau: f32;
    if (abs(kv) < 1e-2) {
        tau = base * d * (1.0 - kv * (0.5 - kv * (0.16666667 - kv * 0.041666668)));
    } else {
        tau = base * (1.0 - exp(-kv)) / (k * v.y);
    }
    let T = exp(-max(tau, 0.0));
    let phase = henyey_greenstein(dot(v, F.sun_dir.xyz), F.amb.w);
    let inscatter = (1.0 - T) * (F.amb.rgb + F.sun.rgb * phase * 12.5663706144);
    let px = load_src(vec2i(id.xy));
    textureStore(dst_img, vec2i(id.xy), vec4f(px.rgb * T + inscatter * px.a, px.a));
}
