// DSD Umbra — render-graph tile origin (include-only, docs/ARCHITECTURE.md §6.5, ME-4).
// The graph binds TILE at group 2 binding 0 for every pass that declares it. Untiled it is
// origin (0, 0) and the full frame size, so tiled and untiled renders compute every pixel from
// the same frame coordinates (VG-MEM-002: forced tiling is bit-exact).

struct TileInfo {
    // x, y of the tile's first pixel in the frame; frame width, height.
    origin_frame: vec4u,
};

@group(2) @binding(0) var<uniform> TILE: TileInfo;

// Frame pixel coordinates of invocation `id` inside the current tile.
fn tile_frame_px(id: vec3u) -> vec2u {
    return id.xy + TILE.origin_frame.xy;
}

fn tile_frame_size() -> vec2u {
    return TILE.origin_frame.zw;
}
