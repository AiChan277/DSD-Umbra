// DSD Umbra — Final display-referred Rgba32Float -> Rgba8Unorm viewer texture blit.
// Uses textureLoad (no FLOAT32_FILTERABLE required, GV-5) and explicit round-to-nearest
// quantization so Rec.709 Gamma 2.4 and sRGB viewer frames match golden 8-bit values across vendors.

@group(0) @binding(0) var src_img: texture_2d<f32>;
@group(0) @binding(1) var dst_img: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    let dim = textureDimensions(dst_img);
    if (id.x >= dim.x || id.y >= dim.y) {
        return;
    }
    let src_dim = vec2i(textureDimensions(src_img));
    let px = textureLoad(src_img, clamp(vec2i(id.xy), vec2i(0), src_dim - vec2i(1)), 0);
    let safe_rgb = select(px.rgb, vec3f(0.0), px.rgb != px.rgb);
    let safe_a = select(px.a, 0.0, px.a != px.a);
    let q_rgb = round(clamp(safe_rgb, vec3f(0.0), vec3f(1.0)) * 255.0) / 255.0;
    textureStore(dst_img, vec2i(id.xy), vec4f(q_rgb, clamp(safe_a, 0.0, 1.0)));
}
