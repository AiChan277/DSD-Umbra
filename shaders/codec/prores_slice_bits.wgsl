// ProRes slice bit counter for GPU rate control (M2-13, ARCH 9.1).
//
// One workgroup per slice counts every candidate quantiser. It quantises the slice's forward-DCT blocks
// left in the coefficient buffer by fdct8x8.wgsl and counts the entropy-coded bits exactly as the
// CPU writer emits them (crates/umbra-app/src/codec/prores/encode.rs `component_bits_fast`):
// Golomb-Rice / Exp-Golomb codeword lengths of SMPTE RDD 36 with the DC, run and level contexts.
// The CPU checks every written slice against these counts and falls back to its own rate
// control on any mismatch, so the budget never depends on this shader alone.

struct BitsParams {
    slice_count: u32,
    cand_count: u32,
    _pad0: u32,
    _pad1: u32,
    // Reciprocal quantiser step 1 / (4 * qscale(q)) per candidate, computed on the CPU.
    q_inv: array<vec4<f32>, 4>,
}

@group(0) @binding(0) var<uniform> params: BitsParams;
@group(0) @binding(1) var<storage, read> coeffs: array<f32>;
// Per slice: first luma block, first Cb block, first Cr block, one past the last Cr block.
@group(0) @binding(2) var<storage, read> slice_ranges: array<vec4<u32>>;
@group(0) @binding(3) var<storage, read_write> out_bits: array<u32>;

// Codebooks packed as rice | exp << 8 | rice_q_max << 16.
const FIRST_DC_CB: u32 = 0x0605u;
var<private> DC_CB: array<u32, 7> = array<u32, 7>(
    0x0100u, 0x0201u, 0x0201u, 0x10302u, 0x10302u, 0x0403u, 0x0403u
);
var<private> RUN_CB: array<u32, 16> = array<u32, 16>(
    0x20100u, 0x20100u, 0x10100u, 0x10100u, 0x0100u, 0x10201u, 0x10201u, 0x10201u,
    0x10201u, 0x0201u, 0x0201u, 0x0201u, 0x0201u, 0x0201u, 0x0201u, 0x0302u
);
var<private> LEVEL_CB: array<u32, 10> = array<u32, 10>(
    0x0100u, 0x20200u, 0x10100u, 0x20100u, 0x0100u, 0x0201u, 0x0201u, 0x0201u, 0x0201u, 0x0302u
);
var<private> SCAN: array<u32, 64> = array<u32, 64>(
    0u, 1u, 8u, 9u, 2u, 3u, 10u, 11u, 16u, 17u, 24u, 25u, 18u, 19u, 26u, 27u, 4u, 5u, 12u, 20u,
    13u, 6u, 7u, 14u, 21u, 28u, 29u, 22u, 15u, 23u, 30u, 31u, 32u, 33u, 40u, 48u, 41u, 34u, 35u,
    42u, 49u, 56u, 57u, 50u, 43u, 36u, 37u, 44u, 51u, 58u, 59u, 52u, 45u, 38u, 39u, 46u, 53u,
    60u, 61u, 54u, 47u, 55u, 62u, 63u
);

fn cw_len(cb: u32, val: u32) -> u32 {
    let rice = cb & 0xffu;
    let ex = (cb >> 8u) & 0xffu;
    let rq = (cb >> 16u) & 0xffu;
    let span = (rq + 1u) << rice;
    if (val < span) {
        return (val >> rice) + 1u + rice;
    }
    let v = (val - span) + (1u << ex);
    let nbits = 32u - countLeadingZeros(v);
    let n = nbits - ex - 1u;
    return (rq + 1u + n) + nbits;
}

// Round half away from zero, as Rust's f32::round (WGSL round() is half to even).
fn quant_dc(c: f32, q_inv: f32) -> i32 {
    let x = c * q_inv;
    let t = trunc(x);
    var r = t;
    if (abs(x - t) >= 0.5) {
        r = t + sign(x);
    }
    return i32(r);
}

fn quant_ac(c: f32, q_inv: f32) -> i32 {
    let v = c * q_inv;
    let a = i32(abs(v) + 0.45);
    return select(a, -a, v < 0.0);
}

fn component_bits(start: u32, count: u32, q_inv: f32) -> u32 {
    if (count == 0u) {
        return 0u;
    }
    var bits = 0u;
    let first = quant_dc(coeffs[start * 64u], q_inv);
    var zz = u32(first) << 1u;
    if (first < 0) {
        zz = u32(-first) * 2u - 1u;
    }
    bits = bits + cw_len(FIRST_DC_CB, zz);
    var prev = first;
    var ctx = 5u;
    var sgn = false;
    for (var b = 1u; b < count; b = b + 1u) {
        let dc = quant_dc(coeffs[(start + b) * 64u], q_inv);
        let delta = dc - prev;
        prev = dc;
        var code = 0u;
        if (delta == 0) {
            sgn = false;
        } else {
            let neg = delta < 0;
            let mag = u32(abs(delta));
            code = select(2u * mag, 2u * mag - 1u, neg != sgn);
            sgn = neg;
        }
        bits = bits + cw_len(DC_CB[min(ctx, 6u)], code);
        ctx = code;
    }

    var run = 0u;
    var run_ctx = 4u;
    var lev_ctx = 2u;
    for (var s = 1u; s < 64u; s = s + 1u) {
        let nat = SCAN[s];
        for (var b = 0u; b < count; b = b + 1u) {
            let l = quant_ac(coeffs[(start + b) * 64u + nat], q_inv);
            if (l == 0) {
                run = run + 1u;
            } else {
                bits = bits + cw_len(RUN_CB[min(run_ctx, 15u)], run);
                run_ctx = run;
                let a = u32(abs(l));
                bits = bits + cw_len(LEVEL_CB[min(lev_ctx, 9u)], a - 1u) + 1u;
                lev_ctx = a;
                run = 0u;
            }
        }
    }
    return ((bits + 7u) / 8u) * 8u;
}

var<workgroup> wg_bits: array<u32, 48>;

// One workgroup per slice; invocation `local = comp * 16 + k` counts component `comp` at
// candidate `k`. Invocations of one component read the same coefficients, so the slice stays in
// cache while all candidates are counted.
@compute @workgroup_size(48, 1, 1)
fn main(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
) {
    let slice = wg_id.x;
    let comp = local / 16u;
    let k = local % 16u;
    var bits = 0u;
    if (slice < params.slice_count && k < params.cand_count) {
        let q_inv = params.q_inv[k / 4u][k % 4u];
        let r = slice_ranges[slice];
        var start = r.x;
        var end = r.y;
        if (comp == 1u) {
            start = r.y;
            end = r.z;
        } else if (comp == 2u) {
            start = r.z;
            end = r.w;
        }
        bits = component_bits(start, end - start, q_inv);
    }
    wg_bits[local] = bits;
    workgroupBarrier();
    if (local < 16u && slice < params.slice_count && local < params.cand_count) {
        let total = wg_bits[local] + wg_bits[16u + local] + wg_bits[32u + local];
        out_bits[local * params.slice_count + slice] = total;
    }
}
