// DSD Umbra — frame cache store: Rgba32Float processing image -> Rgba16Float cache entry.
// ME-2 (docs/ARCHITECTURE.md §9.5): anything kept beyond one frame is stored as Rgba16Float.

@group(0) @binding(0) var src_img: texture_2d<f32>;
@group(0) @binding(1) var dst_img: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    let d = textureDimensions(dst_img);
    if (id.x >= d.x || id.y >= d.y) { return; }
    textureStore(dst_img, vec2i(id.xy), textureLoad(src_img, vec2i(id.xy), 0));
}
