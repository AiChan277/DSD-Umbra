// DSD Umbra — GPU scopes: resolve bin counts into a trace image.
// Intensity = log(1 + count * gain) / log(1 + max_expected * gain) (Resolve-like
// phosphor response). Colour per plane: R, G, B, Y(white) or scope amber.
//!include "common/color.wgsl"
//!include "common/fullscreen.wgsl"

struct ResolveParams {
    // bins_w, bins_h, planes, gain
    a: vec4f,
    // max_expected, colorize (0 mono amber, 1 RGB), brightness, unused
    b: vec4f,
};

@group(0) @binding(0) var<storage, read> counts: array<u32>;
@group(0) @binding(1) var<uniform> R: ResolveParams;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> FsOut {
    return fullscreen_vertex(vi);
}

const PLANE_TINTS: array<vec3f, 4> = array<vec3f, 4>(
    vec3f(1.0, 0.25, 0.2),
    vec3f(0.3, 1.0, 0.3),
    vec3f(0.3, 0.45, 1.0),
    vec3f(1.0, 1.0, 1.0),
);
const SCOPE_AMBER: vec3f = vec3f(0.725, 0.604, 0.290); // #B99A4A

@fragment
fn fs_main(i: FsOut) -> @location(0) vec4f {
    let w = u32(R.a.x);
    let h = u32(R.a.y);
    let planes = u32(R.a.z);
    let gain = R.a.w;
    let x = min(u32(i.uv.x * f32(w)), w - 1u);
    let y = min(u32(i.uv.y * f32(h)), h - 1u);
    let plane_stride = w * h;
    let base_idx = y * w + x;
    let inv_denom_bright = R.b.z / ln_exact(1.0 + R.b.x * gain);
    let colorize = R.b.y > 0.5;
    var col = vec3f(0.0);
    for (var p = 0u; p < planes; p = p + 1u) {
        let raw = counts[p * plane_stride + base_idx];
        // Skip empty bins: `ln_exact(1.0 + 0 * gain) == 0.0`, preserving bit-exact black output.
        if (raw == 0u) {
            continue;
        }
        let v = ln_exact(1.0 + f32(raw) * gain) * inv_denom_bright;
        if (colorize) {
            col = col + v * PLANE_TINTS[min(p, 3u)];
        } else {
            col = col + v * SCOPE_AMBER;
        }
    }
    return vec4f(clamp(col, vec3f(0.0), vec3f(1.0)), 1.0);
}
