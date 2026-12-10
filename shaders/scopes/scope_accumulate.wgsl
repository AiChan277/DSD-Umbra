// DSD Umbra — GPU scopes: accumulation passes (Waveform, Parade, Vectorscope,
// Histogram, CIE 1931 xy). Spec: docs/SPEC_COLOR_PAGE.md §11.
// Each pass reads the display-referred viewer image (decimated to <= 1920 wide)
// and atomically increments bins in a storage buffer. A resolve pass
// (scope_resolve.wgsl) turns counts into a log-scaled trace image. Budget:
// all five scopes together < 2.0 ms at 1920x1080 on the reference GPU (60 fps).
//!include "common/color.wgsl"

struct ScopeParams {
    // bins_x, bins_y, vectorscope zoom (1 or 2), luma mode (0 = Y, 1 = RGB overlay)
    a: vec4f,
    luma_k: vec4f,
};

@group(0) @binding(0) var view_img: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> bins: array<atomic<u32>>;
@group(0) @binding(2) var<uniform> S: ScopeParams;

fn bins_w() -> u32 { return u32(S.a.x); }
fn bins_h() -> u32 { return u32(S.a.y); }

fn bump(x: u32, y: u32, plane: u32) {
    let w = bins_w();
    let h = bins_h();
    if (x >= w || y >= h) { return; }
    atomicAdd(&bins[plane * w * h + y * w + x], 1u);
}

fn level_to_row(v: f32) -> u32 {
    let h = f32(bins_h());
    return u32(clamp((1.0 - clamp(v, 0.0, 1.0)) * (h - 1.0), 0.0, h - 1.0));
}

// Waveform: x = image column (scaled into bins), y = level. Planes 0..2 = R,G,B, 3 = Y.
@compute @workgroup_size(16, 16, 1)
fn cs_waveform(@builtin(global_invocation_id) id: vec3u) {
    let d = textureDimensions(view_img);
    if (id.x >= d.x || id.y >= d.y) { return; }
    let c = textureLoad(view_img, vec2i(id.xy), 0).rgb;
    let x = id.x * bins_w() / d.x;
    bump(x, level_to_row(c.r), 0u);
    bump(x, level_to_row(c.g), 1u);
    bump(x, level_to_row(c.b), 2u);
    bump(x, level_to_row(luma(c, S.luma_k.xyz)), 3u);
}

// Parade: same as waveform but each channel occupies one third of the width.
@compute @workgroup_size(16, 16, 1)
fn cs_parade(@builtin(global_invocation_id) id: vec3u) {
    let d = textureDimensions(view_img);
    if (id.x >= d.x || id.y >= d.y) { return; }
    let c = textureLoad(view_img, vec2i(id.xy), 0).rgb;
    let third = bins_w() / 3u;
    let x = id.x * third / d.x;
    bump(x, level_to_row(c.r), 0u);
    bump(x + third, level_to_row(c.g), 0u);
    bump(x + 2u * third, level_to_row(c.b), 0u);
}

// Vectorscope: Cb (x) / Cr (y), 75% graticule targets drawn by the UI.
// zoom 2 doubles the gain (Resolve "2x Zoom").
@compute @workgroup_size(16, 16, 1)
fn cs_vectorscope(@builtin(global_invocation_id) id: vec3u) {
    let d = textureDimensions(view_img);
    if (id.x >= d.x || id.y >= d.y) { return; }
    let c = textureLoad(view_img, vec2i(id.xy), 0).rgb;
    let ycc = to_ycbcr(c, S.luma_k.xyz) * vec3f(1.0, S.a.z, S.a.z);
    let w = f32(bins_w());
    let h = f32(bins_h());
    let x = (ycc.y + 0.5) * (w - 1.0);
    let y = (0.5 - ycc.z) * (h - 1.0);
    if (x < 0.0 || y < 0.0) { return; }
    bump(u32(x), u32(y), 0u);
}

// Histogram: bins_w buckets, planes R,G,B,Y (bins_h must be 1).
@compute @workgroup_size(16, 16, 1)
fn cs_histogram(@builtin(global_invocation_id) id: vec3u) {
    let d = textureDimensions(view_img);
    if (id.x >= d.x || id.y >= d.y) { return; }
    let c = textureLoad(view_img, vec2i(id.xy), 0).rgb;
    let n = f32(bins_w() - 1u);
    let k = S.luma_k.xyz;
    let v = clamp(vec4f(c, luma(c, k)), vec4f(0.0), vec4f(1.0)) * n;
    for (var i = 0u; i < 4u; i = i + 1u) {
        atomicAdd(&bins[i * bins_w() + u32(v[i])], 1u);
    }
}

// CIE 1931 xy: input must be linear Rec.709 / sRGB primaries (viewer applies
// inverse display transform first); RGB->XYZ uses the BT.709 matrix.
@compute @workgroup_size(16, 16, 1)
fn cs_cie(@builtin(global_invocation_id) id: vec3u) {
    let d = textureDimensions(view_img);
    if (id.x >= d.x || id.y >= d.y) { return; }
    let c = max(textureLoad(view_img, vec2i(id.xy), 0).rgb, vec3f(0.0));
    let X = dot(vec3f(0.4123908, 0.3575843, 0.1804808), c);
    let Y = dot(vec3f(0.2126390, 0.7151687, 0.0721923), c);
    let Z = dot(vec3f(0.0193308, 0.1191948, 0.9505322), c);
    let s = X + Y + Z;
    if (s <= 1e-6) { return; }
    let xy = vec2f(X / s, Y / s);
    // Diagram window: x in [0, 0.8], y in [0, 0.9]
    let w = f32(bins_w());
    let h = f32(bins_h());
    bump(u32(xy.x / 0.8 * (w - 1.0)), u32((1.0 - xy.y / 0.9) * (h - 1.0)), 0u);
}
