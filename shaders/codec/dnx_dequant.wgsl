// VC-3 / DNxHD / DNxHR (SMPTE ST 2019-1) GPU dequantisation compute shader (M2-13).
// Reconstructs raster-order f32 DCT coefficients from packed signed i16 entropy levels.

struct DnxDequantParams {
    block_count: u32,
    block_offset: u32,
    grid_stride: u32,
    // Low 8 bits: cid.p; bits [8..15]: p_shift; bit 16: spec_dequant (0 = FFmpeg-compatible).
    flags: u32,
    inv_4p: f32,
    p_half: u32,
    _pad0: u32,
    _pad1: u32,
    // 64 u8 weights packed 4 bytes per u32 (index 0 unused for DC).
    weight_luma: array<vec4<u32>, 4>,
    weight_chroma: array<vec4<u32>, 4>,
}

struct DnxBlockMeta {
    // [0..10]: qsf; bit 16: is_chroma.
    qsf_and_flags: u32,
    plane_and_il: u32,
    x0: u32,
    y0: u32,
}

@group(0) @binding(0) var<uniform> params: DnxDequantParams;
@group(0) @binding(1) var<storage, read> packed_levels: array<u32>;
@group(0) @binding(2) var<storage, read> block_metas: array<DnxBlockMeta>;
@group(0) @binding(3) var<storage, read_write> coeffs_out: array<f32>;

fn read_weight(is_chroma: bool, idx: u32) -> u32 {
    let vec_i = idx >> 4u;
    let lane = (idx >> 2u) & 3u;
    let byte_shift = (idx & 3u) * 8u;
    let word = select(params.weight_luma[vec_i][lane], params.weight_chroma[vec_i][lane], is_chroma);
    return (word >> byte_shift) & 0xffu;
}

@compute @workgroup_size(64, 1, 1)
fn main(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_id) local_id: vec3<u32>,
) {
    let local_blk = wg_id.y * params.grid_stride + wg_id.x;
    if (local_blk >= params.block_count) {
        return;
    }
    let global_blk = params.block_offset + local_blk;
    let binfo = block_metas[global_blk];
    let qsf = binfo.qsf_and_flags & 0x7ffu;
    let is_chroma = (binfo.qsf_and_flags & 0x10000u) != 0u;

    let coeff = local_id.x;
    let packed = packed_levels[global_blk * 32u + (coeff >> 1u)];
    let raw_u16 = (packed >> ((coeff & 1u) * 16u)) & 0xffffu;
    let level = select(i32(raw_u16), i32(raw_u16) - 65536, (raw_u16 & 0x8000u) != 0u);

    let out_idx = local_blk * 64u + coeff;
    if (coeff == 0u) {
        coeffs_out[out_idx] = f32(level);
        return;
    }
    if (level == 0) {
        coeffs_out[out_idx] = 0.0;
        return;
    }

    let w = read_weight(is_chroma, coeff);
    let wqs = w * qsf;
    let mag_u = u32(abs(level));
    let spec_dequant = (params.flags & 0x10000u) != 0u;

    var mag = 0.0;
    if (spec_dequant) {
        let p = params.flags & 0xffu;
        let p_shift = (params.flags >> 8u) & 0xffu;
        let add_term = select(0u, params.p_half, w != p);
        let qval = (mag_u * wqs + (wqs >> 1u) + add_term) >> p_shift;
        mag = f32(qval);
    } else {
        mag = (4.0 * f32(mag_u) + 3.0) * f32(wqs) * params.inv_4p;
    }

    coeffs_out[out_idx] = select(mag, -mag, level < 0);
}
