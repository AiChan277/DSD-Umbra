// Shared orthonormal 8x8 DCT-II (FDCT) compute shader for ProRes and DNxHR encoding (M2-13).
// Reads packed u16 Y/Cb/Cr plane buffers (edge-replicated), centers by bit-depth bias/scale,
// evaluates separable 2-D FDCT, and outputs raster-order [f32; 64] coefficient blocks.

struct FdctParams {
    block_count: u32,
    block_offset: u32,
    grid_stride: u32,
    // Signed shift (encoded depth - input depth) as u32 bits; 0 uses in_scale directly.
    bit_shift: u32,
    in_scale: f32,
    in_bias: f32,
    // (1 << encoded_depth) - 1 when bit_shift != 0.
    max_code: u32,
    _pad0: u32,
    plane_w: vec4<u32>,
    plane_h: vec4<u32>,
    plane_row_u32: vec4<u32>,
    plane_base_u32: vec4<u32>,
}

struct BlockInMeta {
    _unused: u32,
    plane_and_flags: u32,
    x0: u32,
    y0: u32,
}

@group(0) @binding(0) var<uniform> params: FdctParams;
@group(0) @binding(1) var<storage, read> in_packed: array<u32>;
@group(0) @binding(2) var<storage, read> block_metas: array<BlockInMeta>;
@group(0) @binding(3) var<storage, read_write> coeffs_out: array<f32>;

var<workgroup> wg_tmp: array<f32, 64>;

fn dct_basis(u: u32, x: u32) -> f32 {
    switch (u) {
        case 0u: { return 0.35355339; }
        case 1u: {
            let row = array<f32, 8>(
                0.49039264, 0.4157348, 0.27778512, 0.09754516,
                -0.09754516, -0.27778512, -0.4157348, -0.49039264
            );
            return row[x];
        }
        case 2u: {
            let row = array<f32, 8>(
                0.46193977, 0.19134172, -0.19134172, -0.46193977,
                -0.46193977, -0.19134172, 0.19134172, 0.46193977
            );
            return row[x];
        }
        case 3u: {
            let row = array<f32, 8>(
                0.4157348, -0.09754516, -0.49039264, -0.27778512,
                0.27778512, 0.49039264, 0.09754516, -0.4157348
            );
            return row[x];
        }
        case 4u: {
            let row = array<f32, 8>(
                0.35355339, -0.35355339, -0.35355339, 0.35355339,
                0.35355339, -0.35355339, -0.35355339, 0.35355339
            );
            return row[x];
        }
        case 5u: {
            let row = array<f32, 8>(
                0.27778512, -0.49039264, 0.09754516, 0.4157348,
                -0.4157348, -0.09754516, 0.49039264, -0.27778512
            );
            return row[x];
        }
        case 6u: {
            let row = array<f32, 8>(
                0.19134172, -0.46193977, 0.46193977, -0.19134172,
                -0.19134172, 0.46193977, -0.46193977, 0.19134172
            );
            return row[x];
        }
        default: {
            let row = array<f32, 8>(
                0.09754516, -0.27778512, 0.4157348, -0.49039264,
                0.49039264, -0.4157348, 0.27778512, -0.09754516
            );
            return row[x];
        }
    }
}

fn plane_dim(v: vec4<u32>, idx: u32) -> u32 {
    switch (idx) {
        case 0u: { return v.x; }
        case 1u: { return v.y; }
        case 2u: { return v.z; }
        default: { return v.w; }
    }
}

@compute @workgroup_size(8, 8, 1)
fn main(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_id) local_id: vec3<u32>,
) {
    let local_blk = wg_id.y * params.grid_stride + wg_id.x;
    // Workgroups past the last block run through the barriers and skip only the store: an early
    // return before workgroupBarrier() faults the WARP JIT of Windows 11 build 26300.
    let in_range = local_blk < params.block_count;

    let global_blk = params.block_offset + min(local_blk, params.block_count - 1u);
    let binfo = block_metas[global_blk];
    let plane = binfo.plane_and_flags & 0xffu;
    let pw = plane_dim(params.plane_w, plane);
    let ph = plane_dim(params.plane_h, plane);
    let row_u32 = plane_dim(params.plane_row_u32, plane);
    let base_u32 = plane_dim(params.plane_base_u32, plane);

    // Phase 1: thread (x, y) loads sample f(y, x) and stores into wg_tmp for horizontal FDCT.
    let x = local_id.x;
    let y = local_id.y;
    let sx = min(binfo.x0 + x, pw - 1u);
    let sy = min(binfo.y0 + y, ph - 1u);
    let packed = in_packed[base_u32 + sy * row_u32 + (sx >> 1u)];
    let sample_u = (packed >> ((sx & 1u) * 16u)) & 0xffffu;

    let shift = bitcast<i32>(params.bit_shift);
    var sample_f = 0.0;
    if (params.max_code != 0u) {
        var sv = i32(sample_u);
        if (shift >= 0) {
            sv = sv << u32(shift);
        } else {
            let s = u32(-shift);
            sv = (sv + (1 << (s - 1u))) >> s;
        }
        sv = min(sv, i32(params.max_code));
        sample_f = f32(sv) - params.in_bias;
    } else {
        sample_f = f32(sample_u) * params.in_scale - params.in_bias;
    }

    wg_tmp[y * 8u + x] = sample_f;
    workgroupBarrier();

    // 1-D Horizontal FDCT: t[y][u] = sum_x f[y][x] * B[u][x].
    // Reuse wg_tmp after a barrier; compute t[y][u] at (u = local_id.x, y = local_id.y).
    let u = local_id.x;
    var h_sum = 0.0;
    for (var ix = 0u; ix < 8u; ix = ix + 1u) {
        h_sum = h_sum + wg_tmp[y * 8u + ix] * dct_basis(u, ix);
    }
    workgroupBarrier();
    wg_tmp[y * 8u + u] = h_sum;
    workgroupBarrier();

    // 1-D Vertical FDCT: F[v][u] = sum_y t[y][u] * B[v][y].
    let v = local_id.y;
    var v_sum = 0.0;
    for (var iy = 0u; iy < 8u; iy = iy + 1u) {
        v_sum = v_sum + wg_tmp[iy * 8u + u] * dct_basis(v, iy);
    }

    if (in_range) {
        coeffs_out[local_blk * 64u + v * 8u + u] = v_sum;
    }
}
