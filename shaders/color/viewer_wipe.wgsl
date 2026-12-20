// DSD Umbra — Color viewer wipe / compare pass (`SPEC_COLOR_PAGE.md` §12.2, M4-11).
// Modes: 0=Horizontal, 1=Vertical, 2=Mix, 3=Box, 4=Alpha, 5=Difference, 6=VenetianBlinds.
// Display-only; never part of the timeline render output.
//!include "common/bindings.wgsl"

struct WipeParams {
    // mode, pos (0..1), invert (0/1), blinds_count
    p: vec4f,
};

@group(1) @binding(0) var<uniform> WIPE: WipeParams;
@group(1) @binding(1) var still_img: texture_2d<f32>;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let d = textureDimensions(dst_img);
    let xy = vec2i(id.xy);
    let live = load_src(xy);
    let sd = vec2i(textureDimensions(still_img));
    let still = textureLoad(still_img, clamp(xy, vec2i(0), sd - vec2i(1)), 0);

    let inv = WIPE.p.z > 0.5;
    let a = select(live, still, inv);
    let b = select(still, live, inv);
    let u = (f32(id.x) + 0.5) / max(f32(d.x), 1.0);
    let v = (f32(id.y) + 0.5) / max(f32(d.y), 1.0);
    let pos = clamp(WIPE.p.y, 0.0, 1.0);
    let mode = i32(WIPE.p.x);
    let blinds = max(WIPE.p.w, 1.0);

    var o: vec4f;
    if (mode == 0) {
        o = select(b, a, u < pos);
    } else if (mode == 1) {
        o = select(b, a, v < pos);
    } else if (mode == 2) {
        o = mix(a, b, pos);
    } else if (mode == 3) {
        let inside = abs(u - 0.5) <= pos * 0.5 && abs(v - 0.5) <= pos * 0.5;
        o = select(b, a, inside);
    } else if (mode == 4) {
        let t = clamp(b.a, 0.0, 1.0);
        o = vec4f(mix(a.rgb, b.rgb, t), 1.0);
    } else if (mode == 5) {
        o = vec4f(abs(a.rgb - b.rgb), 1.0);
    } else {
        o = select(b, a, fract(v * blinds) < pos);
    }
    textureStore(dst_img, xy, o);
}
