// Shared orthonormal 8x8 DCT-III (IDCT) compute shader for ProRes and DNxHD/DNxHR (M2-13).
// Evaluates separable 2-D IDCT using the IEEE-exact single-precision cosine basis and packs
// adjacent horizontal u16 output samples into 256-byte-aligned planar output buffers.

struct IdctParams {
    block_count: u32,
    block_offset: u32,
    grid_stride: u32,
    // 0 = ProRes (truncate cast clamp), 1 = DNxHR (floor clamp).
    mode_flags: u32,
    scale: f32,
    bias: f32,
    clamp_min: f32,
    clamp_max: f32,
    // Per plane (0=Y, 1=Cb, 2=Cr).
    plane_w: vec4<u32>,
    plane_h: vec4<u32>,
    plane_row_u32: vec4<u32>,
    plane_base_u32: vec4<u32>,
}

struct BlockOutMeta {
    _codec_data: u32,
    // [0..7]: plane index (0..2); [8..15]: y step (1 progressive, 2 interlaced/field).
    plane_and_il: u32,
    x0: u32,
    // Frame-space Y coordinate of sample line y = 0 of this block.
    y0: u32,
}

@group(0) @binding(0) var<uniform> params: IdctParams;
@group(0) @binding(1) var<storage, read> coeffs: array<f32>;
@group(0) @binding(2) var<storage, read> block_metas: array<BlockOutMeta>;
@group(0) @binding(3) var<storage, read_write> out_packed: array<u32>;

var<workgroup> wg_tmp: array<f32, 64>;
var<workgroup> wg_samples: array<u32, 64>;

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
    let blk = min(local_blk, params.block_count - 1u);

    let x = local_id.x;
    let r = local_id.y;
    let c_base = blk * 64u + r * 8u;

    // 1-D Horizontal IDCT: t[r][x] = sum_u F[r][u] * B[u][x]
    var h_sum = 0.0;
    for (var u = 0u; u < 8u; u = u + 1u) {
        h_sum = h_sum + coeffs[c_base + u] * dct_basis(u, x);
    }
    wg_tmp[r * 8u + x] = h_sum;
    workgroupBarrier();

    // 1-D Vertical IDCT: f[y][x] = sum_v t[v][x] * B[v][y]
    let y = local_id.y;
    var v_sum = 0.0;
    for (var v = 0u; v < 8u; v = v + 1u) {
        v_sum = v_sum + wg_tmp[v * 8u + x] * dct_basis(v, y);
    }

    let scaled = v_sum * params.scale + params.bias;
    var q = 0u;
    if ((params.mode_flags & 1u) != 0u) {
        q = u32(clamp(floor(scaled), params.clamp_min, params.clamp_max));
    } else {
        let truncated = i32(scaled);
        q = u32(clamp(truncated, i32(params.clamp_min), i32(params.clamp_max)));
    }
    if ((params.mode_flags & 2u) != 0u) {
        q = (q & 0xffu) * 257u;
    }
    wg_samples[y * 8u + x] = q & 0xffffu;
    workgroupBarrier();

    if (in_range && (x & 1u) == 0u) {
        let global_blk = params.block_offset + local_blk;
        let binfo = block_metas[global_blk];
        let plane = binfo.plane_and_il & 0xffu;
        let step = (binfo.plane_and_il >> 8u) & 0xffu;
        let pw = plane_dim(params.plane_w, plane);
        let ph = plane_dim(params.plane_h, plane);
        let gx = binfo.x0 + x;
        let gy = binfo.y0 + y * step;
        if (gy < ph && gx < pw) {
            let row_u32 = plane_dim(params.plane_row_u32, plane);
            let base_u32 = plane_dim(params.plane_base_u32, plane);
            let s0 = wg_samples[y * 8u + x];
            let s1 = select(0u, wg_samples[y * 8u + x + 1u], gx + 1u < pw);
            out_packed[base_u32 + gy * row_u32 + (gx >> 1u)] = s0 | (s1 << 16u);
        }
    }
}
