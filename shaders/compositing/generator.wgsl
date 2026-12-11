// DSD Umbra — Edit/Stage compositing: solid and linear-gradient generators.
// Output is premultiplied scene-linear RGBA32F into dst_img (ARCHITECTURE §6.2).
// Gradients use frame coordinates from TILE, so tiled renders match untiled ones (ME-4).
//!include "common/tile.wgsl"

struct GenParams {
    from_rgba: vec4f,
    to_rgba: vec4f,
    // kind (0 = solid, 1 = gradient), cos(angle), sin(angle), unused
    opts: vec4f,
};

@group(0) @binding(0) var dst_img: texture_storage_2d<rgba32float, write>;
@group(1) @binding(0) var<uniform> G: GenParams;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    let dims = textureDimensions(dst_img);
    if (id.x >= dims.x || id.y >= dims.y) { return; }
    var col: vec4f;
    if (i32(G.opts.x) == 0) {
        col = G.from_rgba;
    } else {
        let uv = (vec2f(tile_frame_px(id)) + vec2f(0.5)) / vec2f(tile_frame_size());
        let t = clamp((uv.x - 0.5) * G.opts.y + (uv.y - 0.5) * G.opts.z + 0.5, 0.0, 1.0);
        col = mix(G.from_rgba, G.to_rgba, t);
    }
    let a = clamp(col.a, 0.0, 1.0);
    textureStore(dst_img, vec2i(id.xy), vec4f(col.rgb * a, a));
}
