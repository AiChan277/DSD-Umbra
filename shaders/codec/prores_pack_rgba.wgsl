// DSD Umbra - Deliver GPU direct packer: display RGBA32F texture -> packed 10-bit BT.709
// Y/Cb/Cr planes (`u32` pairs matching `PlanePackSpec::unpadded_even` and `fdct8x8.wgsl`),
// avoiding host `Rgba32Float` readback and re-upload (`M7-15`).

struct PackParams {
    dst_w: u32,
    dst_h: u32,
    cw: u32,
    is_444: u32,
    base_y_u32: u32,
    base_cb_u32: u32,
    base_cr_u32: u32,
    row_y_u32: u32,
    row_c_u32: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

@group(0) @binding(0) var<uniform> P: PackParams;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> dst_packed: array<u32>;

fn sample_rgb(dx: u32, dy: u32) -> vec3<f32> {
    let sd = textureDimensions(src_tex);
    if (sd.x == P.dst_w && sd.y == P.dst_h) {
        let px = textureLoad(src_tex, vec2<i32>(i32(dx), i32(dy)), 0);
        return clamp(px.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let fx = clamp((f32(dx) + 0.5) * f32(sd.x) / f32(P.dst_w) - 0.5, 0.0, f32(sd.x - 1u));
    let fy = clamp((f32(dy) + 0.5) * f32(sd.y) / f32(P.dst_h) - 0.5, 0.0, f32(sd.y - 1u));
    let x0 = i32(floor(fx));
    let y0 = i32(floor(fy));
    let x1 = min(x0 + 1, i32(sd.x) - 1);
    let y1 = min(y0 + 1, i32(sd.y) - 1);
    let wx = fx - f32(x0);
    let wy = fy - f32(y0);
    let p00 = textureLoad(src_tex, vec2<i32>(x0, y0), 0).rgb;
    let p10 = textureLoad(src_tex, vec2<i32>(x1, y0), 0).rgb;
    let p01 = textureLoad(src_tex, vec2<i32>(x0, y1), 0).rgb;
    let p11 = textureLoad(src_tex, vec2<i32>(x1, y1), 0).rgb;
    let top = p00 + (p10 - p00) * wx;
    let bot = p01 + (p11 - p01) * wx;
    return clamp(top + (bot - top) * wy, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn to_bt709_yuv(rgb: vec3<f32>) -> vec3<f32> {
    let y = 0.2126 * rgb.r + 0.7152 * rgb.g + 0.0722 * rgb.b;
    return vec3<f32>(y, (rgb.b - y) / 1.8556, (rgb.r - y) / 1.5748);
}

fn q_y10(y: f32) -> u32 {
    return u32(clamp(round(64.0 + 876.0 * y), 64.0, 940.0));
}

fn q_c10_sum(c_sum: f32) -> u32 {
    return u32(clamp(round(512.0 + 448.0 * c_sum), 64.0, 960.0));
}

fn q_c10_single(c: f32) -> u32 {
    return u32(clamp(round(512.0 + 896.0 * c), 64.0, 960.0));
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let y = id.y;
    if (y >= P.dst_h || id.x >= P.row_c_u32) {
        return;
    }
    let w_max = P.dst_w - 1u;

    if (P.is_444 != 0u) {
        let x0 = min(id.x * 2u, w_max);
        let x1 = min(id.x * 2u + 1u, w_max);
        let a = to_bt709_yuv(sample_rgb(x0, y));
        let b = to_bt709_yuv(sample_rgb(x1, y));
        dst_packed[P.base_y_u32 + y * P.row_y_u32 + id.x] = q_y10(a.x) | (q_y10(b.x) << 16u);
        dst_packed[P.base_cb_u32 + y * P.row_c_u32 + id.x] =
            q_c10_single(a.y) | (q_c10_single(b.y) << 16u);
        dst_packed[P.base_cr_u32 + y * P.row_c_u32 + id.x] =
            q_c10_single(a.z) | (q_c10_single(b.z) << 16u);
        return;
    }

    // 4:2:2: each thread writes two Y u32 words (4 pixels) and one Cb/Cr u32 word (2 pairs).
    let y_word0 = id.x * 2u;
    let x0 = min(y_word0 * 2u, w_max);
    let x1 = min(y_word0 * 2u + 1u, w_max);
    let p0 = to_bt709_yuv(sample_rgb(x0, y));
    let p1 = to_bt709_yuv(sample_rgb(x1, y));
    if (y_word0 < P.row_y_u32) {
        dst_packed[P.base_y_u32 + y * P.row_y_u32 + y_word0] = q_y10(p0.x) | (q_y10(p1.x) << 16u);
    }

    let cc1 = min(id.x * 2u + 1u, P.cw - 1u);
    let x2 = min(cc1 * 2u, w_max);
    let x3 = min(cc1 * 2u + 1u, w_max);
    let p2 = to_bt709_yuv(sample_rgb(x2, y));
    let p3 = to_bt709_yuv(sample_rgb(x3, y));
    let y_word1 = y_word0 + 1u;
    if (y_word1 < P.row_y_u32) {
        dst_packed[P.base_y_u32 + y * P.row_y_u32 + y_word1] = q_y10(p2.x) | (q_y10(p3.x) << 16u);
    }

    let cb_w = q_c10_sum(p0.y + p1.y) | (q_c10_sum(p2.y + p3.y) << 16u);
    let cr_w = q_c10_sum(p0.z + p1.z) | (q_c10_sum(p2.z + p3.z) << 16u);
    dst_packed[P.base_cb_u32 + y * P.row_c_u32 + id.x] = cb_w;
    dst_packed[P.base_cr_u32 + y * P.row_c_u32 + id.x] = cr_w;
}
