// DSD Umbra — compositing: 2D/2.5D layer resample (inverse-mapped affine or
// planar homography for multiplane layers), with bilinear or bicubic (Catmull-Rom)
// filtering. Spec: docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md §4.5 and SPEC_STAGE_PAGE.md §2.
//!include "common/bindings.wgsl"
//!include "common/tile.wgsl"

struct XfParams {
    // inverse 3x3 homography rows (dst px -> src px)
    h0: vec4f,
    h1: vec4f,
    h2: vec4f,
    // filter (0 nearest, 1 bilinear, 2 bicubic), crop left, crop right (source px), unused
    f: vec4f,
    // crop top, crop bottom (source px), crop softness (source px), unused
    c: vec4f,
};

@group(1) @binding(0) var<uniform> XF: XfParams;

fn cubic_w(x: f32) -> vec4f {
    let x2 = x * x;
    let x3 = x2 * x;
    return vec4f(
        -0.5 * x3 + x2 - 0.5 * x,
        1.5 * x3 - 2.5 * x2 + 1.0,
        -1.5 * x3 + 2.0 * x2 + 0.5 * x,
        0.5 * x3 - 0.5 * x2);
}

fn sample_bicubic(uv_px: vec2f) -> vec4f {
    let p = uv_px - vec2f(0.5);
    let i = vec2i(floor(p));
    let f = p - floor(p);
    let wx = cubic_w(f.x);
    let wy = cubic_w(f.y);
    var acc = vec4f(0.0);
    for (var y = 0; y < 4; y = y + 1) {
        var row = vec4f(0.0);
        for (var x = 0; x < 4; x = x + 1) {
            row = row + wx[x] * load_src(i + vec2i(x - 1, y - 1));
        }
        acc = acc + wy[y] * row;
    }
    return acc;
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    // Inverse-map from frame coordinates: TILE gives this tile's origin (ME-4).
    let d = vec3f(vec2f(tile_frame_px(id)) + vec2f(0.5), 1.0);
    let s = vec3f(dot(XF.h0.xyz, d), dot(XF.h1.xyz, d), dot(XF.h2.xyz, d));
    let uv = s.xy / s.z;
    let sd = vec2f(textureDimensions(src_img));
    var o = vec4f(0.0);
    // Distances to the four crop edges (EMAD 4.5); the layer is transparent outside them.
    let dl = uv.x - XF.f.y;
    let dr = sd.x - XF.f.z - uv.x;
    let dt = uv.y - XF.c.x;
    let db = sd.y - XF.c.y - uv.y;
    let inside = s.z > 0.0 && dl >= 0.0 && dr > 0.0 && dt >= 0.0 && db > 0.0;
    if (inside) {
        let m = i32(XF.f.x);
        if (m == 0) { o = load_src(vec2i(floor(uv))); }
        else if (m == 1) { o = sample_bilinear(uv); }
        else {
            // Catmull-Rom overshoots at hard edges: keep alpha in [0, 1] and colour >= 0 so a
            // ring around a transparent edge cannot turn into negative coverage.
            o = sample_bicubic(uv);
            o = vec4f(max(o.rgb, vec3f(0.0)), clamp(o.a, 0.0, 1.0));
        }
        // Crop softness fades the (premultiplied) layer linearly over the last `softness` px.
        if (XF.c.z > 0.0) {
            o = o * clamp(min(min(dl, dr), min(dt, db)) / XF.c.z, 0.0, 1.0);
        }
    }
    textureStore(dst_img, vec2i(id.xy), o);
}
