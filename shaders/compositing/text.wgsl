// DSD Umbra — Edit compositing: text generator from a signed distance field atlas (EMAD 11, M3-12).
// Mirrors umbra-app text::sample: background box, shadow, stroke and fill composited "over",
// output premultiplied scene-linear RGBA32F. Frame coordinates come from TILE (ME-4).
//!include "common/tile.wgsl"

struct TextParams {
    fill: vec4f,
    stroke: vec4f,
    shadow: vec4f,
    background: vec4f,
    bg_rect: vec4f,
    // scale (frame px per atlas px), stroke px, shadow softness, glyph count
    a: vec4f,
    // shadow offset x, y, spread (atlas px), unused
    b: vec4f,
};

// Signed distance in atlas pixels (R channel), negative inside.
@group(0) @binding(0) var atlas: texture_2d<f32>;
// Two texels per glyph: frame-pixel rectangle, atlas-pixel rectangle (x0, y0, x1, y1).
@group(0) @binding(1) var glyphs: texture_2d<f32>;
@group(0) @binding(2) var dst_img: texture_storage_2d<rgba32float, write>;
@group(1) @binding(0) var<uniform> T: TextParams;

fn atlas_texel(x: f32, y: f32) -> f32 {
    let dims = vec2f(textureDimensions(atlas));
    let p = vec2i(clamp(vec2f(x, y), vec2f(0.0), dims - vec2f(1.0)));
    return textureLoad(atlas, p, 0).r;
}

fn atlas_at(x: f32, y: f32) -> f32 {
    let f = vec2f(x, y) - vec2f(0.5);
    let i = floor(f);
    let t = f - i;
    let top = atlas_texel(i.x, i.y) * (1.0 - t.x) + atlas_texel(i.x + 1.0, i.y) * t.x;
    let bot = atlas_texel(i.x, i.y + 1.0) * (1.0 - t.x) + atlas_texel(i.x + 1.0, i.y + 1.0) * t.x;
    return top * (1.0 - t.y) + bot * t.y;
}

fn distance_at(p: vec2f) -> f32 {
    var d = T.b.z * T.a.x;
    let n = i32(T.a.w);
    for (var g = 0; g < n; g = g + 1) {
        let r = textureLoad(glyphs, vec2i(2 * g, 0), 0);
        if (p.x < r.x || p.x >= r.z || p.y < r.y || p.y >= r.w) { continue; }
        let s = textureLoad(glyphs, vec2i(2 * g + 1, 0), 0);
        let a = vec2f(s.x, s.y) + (p - r.xy) / T.a.x;
        d = min(d, atlas_at(a.x, a.y) * T.a.x);
    }
    return d;
}

fn over(dst: vec4f, c: vec4f, cov: f32) -> vec4f {
    let a = c.a * cov;
    return vec4f(c.rgb * a + dst.rgb * (1.0 - a), a + dst.a * (1.0 - a));
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    let dims = textureDimensions(dst_img);
    if (id.x >= dims.x || id.y >= dims.y) { return; }
    let p = vec2f(tile_frame_px(id)) + vec2f(0.5);
    var c = vec4f(0.0);
    if (T.background.a > 0.0) {
        let r = T.bg_rect;
        let cx = clamp(p.x - r.x + 0.5, 0.0, 1.0) * clamp(r.z - p.x + 0.5, 0.0, 1.0);
        let cy = clamp(p.y - r.y + 0.5, 0.0, 1.0) * clamp(r.w - p.y + 0.5, 0.0, 1.0);
        c = over(c, T.background, cx * cy);
    }
    if (T.shadow.a > 0.0) {
        let ds = distance_at(p - T.b.xy) - T.a.y;
        c = over(c, T.shadow, clamp(0.5 - ds / max(T.a.z, 1.0), 0.0, 1.0));
    }
    let d = distance_at(p);
    if (T.stroke.a > 0.0 && T.a.y > 0.0) {
        c = over(c, T.stroke, clamp(0.5 - (d - T.a.y), 0.0, 1.0));
    }
    c = over(c, T.fill, clamp(0.5 - d, 0.0, 1.0));
    textureStore(dst_img, vec2i(id.xy), c);
}
