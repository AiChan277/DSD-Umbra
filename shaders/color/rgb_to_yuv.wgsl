// DSD Umbra — Signal / Working R'G'B' Rgba32Float to packed Y'CbCr GPU buffer (8/10/12-bit, 4:2:0/4:2:2/4:4:4).
// Spec: docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md §7.5, docs/ARCHITECTURE.md §9.2.
// Packs 256-byte aligned rows into `array<u32>` staging buffers with zero CPU readback so
// `copy_buffer_to_texture` or `vkCmdCopyBufferToImage` feeds hardware encoders directly.
//!include "common/color.wgsl"

@group(0) @binding(0) var src_rgb: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> y_out: array<u32>;
@group(0) @binding(2) var<storage, read_write> uv_out: array<u32>;
@group(0) @binding(3) var<storage, read_write> v_out: array<u32>;

struct RgbToYuvParams {
    // (width, height, chroma_width, chroma_height)
    dims: vec4u,
    // (y_stride_u32, uv_stride_u32, v_stride_u32, bit_depth)
    layout_stride: vec4u,
    // (sub_x, sub_y, layout_mode: 0=Planar3 1=SemiPlanar2, msb_shift)
    mode: vec4u,
    // (y_black, y_scale, c_mid, c_scale)
    quant: vec4f,
    // (kr, kg, kb, code_max)
    luma_k: vec4f,
};

@group(1) @binding(0) var<uniform> P: RgbToYuvParams;

fn quantize_code(val_unorm: f32, bias: f32, scale: f32) -> u32 {
    let q = floor(bias + scale * val_unorm + 0.5);
    let clamped = clamp(q, 0.0, P.luma_k.w);
    return u32(clamped) << P.mode.w;
}

fn load_rgb_clamped(x: u32, y: u32) -> vec3f {
    let max_x = P.dims.x - 1u;
    let max_y = P.dims.y - 1u;
    let p = textureLoad(src_rgb, vec2i(i32(min(x, max_x)), i32(min(y, max_y))), 0).rgb;
    return clamp(p, vec3f(0.0), vec3f(1.0));
}

fn sample_ycc_luma_block(cx: u32, cy: u32) -> vec3f {
    let bx = cx * P.mode.x;
    let by = cy * P.mode.y;
    var acc = vec3f(0.0);
    var count = 0.0;
    for (var dy = 0u; dy < P.mode.y; dy += 1u) {
        for (var dx = 0u; dx < P.mode.x; dx += 1u) {
            let rgb = load_rgb_clamped(bx + dx, by + dy);
            acc += to_ycbcr(rgb, P.luma_k.xyz);
            count += 1.0;
        }
    }
    return acc / max(count, 1.0);
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    let wx = id.x;
    let y = id.y;
    let w = P.dims.x;
    let h = P.dims.y;
    if (y >= h) {
        return;
    }

    let is_8bit = P.layout_stride.w <= 8u;
    // 1. Pack Luma (`y_out`): 4 pixels/word in 8-bit, 2 pixels/word in 10/12/16-bit.
    let y_px_per_word = select(2u, 4u, is_8bit);
    let max_y_words = (w + y_px_per_word - 1u) / y_px_per_word;
    if (wx < max_y_words) {
        var packed_y = 0u;
        let base_x = wx * y_px_per_word;
        for (var k = 0u; k < y_px_per_word; k += 1u) {
            let px = base_x + k;
            let rgb = load_rgb_clamped(px, y);
            let ycc = to_ycbcr(rgb, P.luma_k.xyz);
            let qy = quantize_code(ycc.x, P.quant.x, P.quant.y);
            let shift = select(k * 16u, k * 8u, is_8bit);
            packed_y |= (qy << shift);
        }
        y_out[y * P.layout_stride.x + wx] = packed_y;
    }

    // 2. Pack Chroma only on primary subsampled rows `(y % sub_y) == 0`.
    let sub_y = max(P.mode.y, 1u);
    if ((y % sub_y) != 0u) {
        return;
    }
    let cy = y / sub_y;
    let cw = P.dims.z;
    let ch = P.dims.w;
    if (cy >= ch) {
        return;
    }

    if (P.mode.z == 1u) {
        // Semi-planar 2 (NV12 / P010 / NV16 / P210): interleaved (U, V) per chroma texel.
        if (is_8bit) {
            // 2 chroma pairs = 4 bytes = 1 u32
            let max_uv_words = (cw + 1u) / 2u;
            if (wx < max_uv_words) {
                let cx0 = wx * 2u;
                let cx1 = min(cx0 + 1u, cw - 1u);
                let ycc0 = sample_ycc_luma_block(cx0, cy);
                let ycc1 = sample_ycc_luma_block(cx1, cy);
                let u0 = quantize_code(ycc0.y, P.quant.z, P.quant.w);
                let v0 = quantize_code(ycc0.z, P.quant.z, P.quant.w);
                let u1 = quantize_code(ycc1.y, P.quant.z, P.quant.w);
                let v1 = quantize_code(ycc1.z, P.quant.z, P.quant.w);
                uv_out[cy * P.layout_stride.y + wx] =
                    u0 | (v0 << 8u) | (u1 << 16u) | (v1 << 24u);
            }
        } else {
            // 1 chroma pair (U16, V16) = 4 bytes = 1 u32
            if (wx < cw) {
                let ycc = sample_ycc_luma_block(wx, cy);
                let qu = quantize_code(ycc.y, P.quant.z, P.quant.w);
                let qv = quantize_code(ycc.z, P.quant.z, P.quant.w);
                uv_out[cy * P.layout_stride.y + wx] = qu | (qv << 16u);
            }
        }
    } else {
        // Planar 3 (`uv_out` = U plane, `v_out` = V plane).
        let c_px_per_word = select(2u, 4u, is_8bit);
        let max_c_words = (cw + c_px_per_word - 1u) / c_px_per_word;
        if (wx < max_c_words) {
            var packed_u = 0u;
            var packed_v = 0u;
            let base_cx = wx * c_px_per_word;
            for (var k = 0u; k < c_px_per_word; k += 1u) {
                let cx = min(base_cx + k, cw - 1u);
                let ycc = sample_ycc_luma_block(cx, cy);
                let qu = quantize_code(ycc.y, P.quant.z, P.quant.w);
                let qv = quantize_code(ycc.z, P.quant.z, P.quant.w);
                let shift = select(k * 16u, k * 8u, is_8bit);
                packed_u |= (qu << shift);
                packed_v |= (qv << shift);
            }
            uv_out[cy * P.layout_stride.y + wx] = packed_u;
            v_out[cy * P.layout_stride.z + wx] = packed_v;
        }
    }
}
