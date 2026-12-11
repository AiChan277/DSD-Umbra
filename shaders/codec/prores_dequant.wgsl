// ProRes (SMPTE RDD 36) GPU dequantisation compute shader (M2-13).
// Decodes packed signed i16 DCT levels emitted by T4 entropy threads using slice qscale and
// frame-header 8x8 quantisation matrices into scene-order f32 coefficients for idct8x8.wgsl.

struct ProResDequantParams {
    block_count: u32,
    block_offset: u32,
    grid_stride: u32,
    _pad0: u32,
    // 64 u8 qmat entries packed 4 bytes per u32 (little-endian), 4 vec4<u32> = 64 bytes.
    qmat_luma: array<vec4<u32>, 4>,
    qmat_chroma: array<vec4<u32>, 4>,
}

struct ProResBlockMeta {
    // Low bits: slice qscale(qidx); bit 31: is_chroma (0 = Y, 1 = Cb/Cr).
    qscale_and_chroma: u32,
    plane_and_il: u32,
    x0: u32,
    y0: u32,
}

@group(0) @binding(0) var<uniform> params: ProResDequantParams;
@group(0) @binding(1) var<storage, read> packed_levels: array<u32>;
@group(0) @binding(2) var<storage, read> block_metas: array<ProResBlockMeta>;
@group(0) @binding(3) var<storage, read_write> coeffs_out: array<f32>;

fn read_qmat(is_chroma: bool, idx: u32) -> u32 {
    let vec_i = idx >> 4u;
    let lane = (idx >> 2u) & 3u;
    let byte_shift = (idx & 3u) * 8u;
    let word = select(params.qmat_luma[vec_i][lane], params.qmat_chroma[vec_i][lane], is_chroma);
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
    let is_chroma = (binfo.qscale_and_chroma & 0x80000000u) != 0u;
    let qs = binfo.qscale_and_chroma & 0x7fffffffu;

    let coeff = local_id.x;
    let packed = packed_levels[global_blk * 32u + (coeff >> 1u)];
    let raw_u16 = (packed >> ((coeff & 1u) * 16u)) & 0xffffu;
    let level = select(i32(raw_u16), i32(raw_u16) - 65536, (raw_u16 & 0x8000u) != 0u);
    let qm = read_qmat(is_chroma, coeff);

    coeffs_out[local_blk * 64u + coeff] = f32(level) * f32(qm * qs);
}
