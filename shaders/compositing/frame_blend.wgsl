// DSD Umbra — Frame Blend retime (EMAD 4.4, M3-15): mix of the two source frames around the
// retimed position, `(1 - w) * a + w * b` on premultiplied scene-linear RGBA32F. CPU twin:
// render_ref::clip_layer.
//!include "common/bindings.wgsl"

struct FrameBlendParams {
    // weight of the second frame, unused x3
    w: vec4f,
};

@group(1) @binding(0) var<uniform> FB: FrameBlendParams;
@group(1) @binding(1) var next_img: texture_2d<f32>;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let p = vec2i(id.xy);
    let a = textureLoad(src_img, p, 0);
    let b = textureLoad(next_img, p, 0);
    textureStore(dst_img, p, a + (b - a) * FB.w.x);
}
