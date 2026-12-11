// DSD Umbra — Planar Y'CbCr / RGB plane conversion to signal Rgba32Float.
// Spec: docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md §7.3, docs/ARCHITECTURE.md §9.1.
// Uses textureLoad (no FLOAT32_FILTERABLE required, GV-5), supports BT.601/709/2020 NCL,
// video & full range, 8/10/12/16-bit (LSB or MSB P010), GBR planar & RGBA passthrough,
// and 4-tap Catmull-Rom chroma upsampling respecting stream chroma siting.
//!include "common/color.wgsl"

@group(0) @binding(0) var plane0: texture_2d<f32>;
@group(0) @binding(1) var plane1: texture_2d<f32>;
@group(0) @binding(2) var plane2: texture_2d<f32>;
@group(0) @binding(3) var dst_img: texture_storage_2d<rgba32float, write>;

struct YuvToRgbParams {
    // (width, height, chroma_width, chroma_height)
    dims: vec4f,
    // (step_x, step_y, origin_x, origin_y)
    chroma: vec4f,
    // (tex_to_code_scale, y_black, y_scale, c_mid)
    range_y: vec4f,
    // (c_scale, matrix_mode: 0=YCbCr 1=IdentityRgba 2=PlanarGbr, layout_mode: 0=Planar3 1=SemiPlanar2, swap_rb)
    mode: vec4f,
    // (kr, kg, kb, 0.0)
    luma_k: vec4f,
};

@group(1) @binding(0) var<uniform> P: YuvToRgbParams;

fn catmull_rom_w(t: f32) -> vec4f {
    let t2 = t * t;
    let t3 = t2 * t;
    return vec4f(
        -0.5 * t + t2 - 0.5 * t3,
        1.0 - 2.5 * t2 + 1.5 * t3,
        0.5 * t + 2.0 * t2 - 1.5 * t3,
        -0.5 * t2 + 0.5 * t3,
    );
}

fn load_uv(p: vec2i) -> vec2f {
    let max_c = vec2i(max(i32(P.dims.z) - 1, 0), max(i32(P.dims.w) - 1, 0));
    let c = clamp(p, vec2i(0), max_c);
    if (P.mode.z > 0.5) {
        return textureLoad(plane1, c, 0).rg;
    }
    return vec2f(textureLoad(plane1, c, 0).r, textureLoad(plane2, c, 0).r);
}

fn sample_chroma_row(ix: i32, wx: vec4f, cy: i32) -> vec2f {
    let a = load_uv(vec2i(ix - 1, cy));
    let b = load_uv(vec2i(ix, cy));
    let c = load_uv(vec2i(ix + 1, cy));
    let d = load_uv(vec2i(ix + 2, cy));
    return a * wx.x + b * wx.y + c * wx.z + d * wx.w;
}

fn sample_chroma(px: vec2u) -> vec2f {
    if (P.chroma.x > 0.75 && P.chroma.y > 0.75) {
        return load_uv(vec2i(px));
    }
    let fx = f32(px.x) * P.chroma.x + P.chroma.z;
    let fxf = floor(fx);
    let ix = i32(fxf);
    let wx = catmull_rom_w(fx - fxf);
    if (P.chroma.y > 0.75) {
        return sample_chroma_row(ix, wx, i32(px.y));
    }
    let fy = f32(px.y) * P.chroma.y + P.chroma.w;
    let fyf = floor(fy);
    let iy = i32(fyf);
    let wy = catmull_rom_w(fy - fyf);
    let r0 = sample_chroma_row(ix, wx, iy - 1);
    let r1 = sample_chroma_row(ix, wx, iy);
    let r2 = sample_chroma_row(ix, wx, iy + 1);
    let r3 = sample_chroma_row(ix, wx, iy + 2);
    return r0 * wy.x + r1 * wy.y + r2 * wy.z + r3 * wy.w;
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    let d = textureDimensions(dst_img);
    if (id.x >= d.x || id.y >= d.y) { return; }

    let ip = vec2i(id.xy);
    if (P.mode.y > 1.5) {
        let g = (textureLoad(plane0, ip, 0).r * P.range_y.x - P.range_y.y) / P.range_y.z;
        let b = (textureLoad(plane1, ip, 0).r * P.range_y.x - P.range_y.y) / P.range_y.z;
        let r = (textureLoad(plane2, ip, 0).r * P.range_y.x - P.range_y.y) / P.range_y.z;
        textureStore(dst_img, ip, vec4f(r, g, b, 1.0));
        return;
    }
    if (P.mode.y > 0.5) {
        let rgba = textureLoad(plane0, ip, 0);
        if (P.mode.w > 0.5) {
            textureStore(dst_img, ip, vec4f(rgba.bgr, rgba.a));
        } else {
            textureStore(dst_img, ip, rgba);
        }
        return;
    }

    let y_norm = textureLoad(plane0, ip, 0).r;
    let uv_norm = sample_chroma(id.xy);
    let y_val = (y_norm * P.range_y.x - P.range_y.y) / P.range_y.z;
    let cb = (uv_norm.x * P.range_y.x - P.range_y.w) / P.mode.x;
    let cr = (uv_norm.y * P.range_y.x - P.range_y.w) / P.mode.x;
    let rgb = from_ycbcr(vec3f(y_val, cb, cr), P.luma_k.xyz);
    textureStore(dst_img, ip, vec4f(rgb, 1.0));
}
