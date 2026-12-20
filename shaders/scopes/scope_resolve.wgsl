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

@fragment
fn fs_main(i: FsOut) -> @location(0) vec4f {
    let w = u32(R.a.x);
    let h = u32(R.a.y);
    let planes = u32(R.a.z);
    let x = min(u32(i.uv.x * f32(w)), w - 1u);
    let y = min(u32(i.uv.y * f32(h)), h - 1u);
    let denom = ln_exact(1.0 + R.b.x * R.a.w);
    var tints = array<vec3f, 4>(vec3f(1.0, 0.25, 0.2), vec3f(0.3, 1.0, 0.3), vec3f(0.3, 0.45, 1.0), vec3f(1.0, 1.0, 1.0));
    var col = vec3f(0.0);
    for (var p = 0u; p < planes; p = p + 1u) {
        let n = f32(counts[p * w * h + y * w + x]);
        let v = ln_exact(1.0 + n * R.a.w) / denom * R.b.z;
        if (R.b.y > 0.5) {
            col = col + v * tints[min(p, 3u)];
        } else {
            col = col + v * vec3f(0.725, 0.604, 0.290); // scope amber #B99A4A
        }
    }
    return vec4f(clamp(col, vec3f(0.0), vec3f(1.0)), 1.0);
}
