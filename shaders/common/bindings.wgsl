// DSD Umbra — standard bindings for single-input image passes (include-only).
// Contract (docs/ARCHITECTURE.md §6.3): group 0 = images, group 1 = node params.
// All intermediate images are rgba32float, linear or grading-space as stated by the pass.

@group(0) @binding(0) var src_img: texture_2d<f32>;
@group(0) @binding(1) var dst_img: texture_storage_2d<rgba32float, write>;

fn in_bounds(id: vec3u) -> bool {
    let d = textureDimensions(dst_img);
    return id.x < d.x && id.y < d.y;
}

fn load_src(p: vec2i) -> vec4f {
    let d = vec2i(textureDimensions(src_img));
    return textureLoad(src_img, clamp(p, vec2i(0), d - vec2i(1)), 0);
}

// Manual bilinear on a non-filterable rgba32float texture (no FLOAT32_FILTERABLE needed).
fn sample_bilinear(uv_px: vec2f) -> vec4f {
    let p = uv_px - vec2f(0.5);
    let i = vec2i(floor(p));
    let f = p - floor(p);
    let a = load_src(i);
    let b = load_src(i + vec2i(1, 0));
    let c = load_src(i + vec2i(0, 1));
    let d = load_src(i + vec2i(1, 1));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}
