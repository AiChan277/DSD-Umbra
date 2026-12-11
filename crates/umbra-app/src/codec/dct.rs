//! Origin: storytold/craft-libs (commit f9bc79a98c309c908380f4b75015384ba6ccc324)
//!   crates/video/src/prores/dct.rs and crates/video/src/dnx/dct.rs
//!   Licence: MIT OR Apache-2.0.
//!
//! Shared 8x8 orthonormal DCT-II / DCT-III (IDCT) in single precision for ProRes and DNxHR CPU
//! reference twins (`M2-13`).

/// Orthonormal 1-D DCT-II basis: `BASIS[u][x] = C(u)/2 * cos((2x+1)u*pi/16)`, `C(0) = 1/sqrt(2)`.
pub(crate) const BASIS: [[f32; 8]; 8] = [
    [
        0.353_553_39,
        0.353_553_39,
        0.353_553_39,
        0.353_553_39,
        0.353_553_39,
        0.353_553_39,
        0.353_553_39,
        0.353_553_39,
    ],
    [
        0.49039264,
        0.415_734_8,
        0.277_785_12,
        0.097_545_16,
        -0.097_545_16,
        -0.277_785_12,
        -0.415_734_8,
        -0.49039264,
    ],
    [
        0.461_939_77,
        0.191_341_72,
        -0.191_341_72,
        -0.461_939_77,
        -0.461_939_77,
        -0.191_341_72,
        0.191_341_72,
        0.461_939_77,
    ],
    [
        0.415_734_8,
        -0.097_545_16,
        -0.49039264,
        -0.277_785_12,
        0.277_785_12,
        0.49039264,
        0.097_545_16,
        -0.415_734_8,
    ],
    [
        0.353_553_39,
        -0.353_553_39,
        -0.353_553_39,
        0.353_553_39,
        0.353_553_39,
        -0.353_553_39,
        -0.353_553_39,
        0.353_553_39,
    ],
    [
        0.277_785_12,
        -0.49039264,
        0.097_545_16,
        0.415_734_8,
        -0.415_734_8,
        -0.097_545_16,
        0.49039264,
        -0.277_785_12,
    ],
    [
        0.191_341_72,
        -0.461_939_77,
        0.461_939_77,
        -0.191_341_72,
        -0.191_341_72,
        0.461_939_77,
        -0.461_939_77,
        0.191_341_72,
    ],
    [
        0.097_545_16,
        -0.277_785_12,
        0.415_734_8,
        -0.49039264,
        0.49039264,
        -0.415_734_8,
        0.277_785_12,
        -0.097_545_16,
    ],
];

/// In-place 8x8 inverse DCT. `block` holds dequantised coefficients in raster order
/// (`block[v * 8 + u]`, `v` = vertical frequency) and receives samples (`block[y * 8 + x]`).
#[inline]
pub fn idct8x8(block: &mut [f32; 64]) {
    let mut t = [[0f32; 8]; 8];
    let mut nz = [false; 8];
    let mut dc_only = true;
    for (r, c) in block.as_chunks::<8>().0.iter().enumerate() {
        if c[1..].iter().all(|&v| v == 0.0) {
            if c[0] != 0.0 {
                t[r] = [c[0] * BASIS[0][0]; 8];
                nz[r] = true;
                dc_only &= r == 0;
            }
            continue;
        }
        dc_only = false;
        nz[r] = true;
        let mut out = [0f32; 8];
        for x in 0..4 {
            let e =
                c[0] * BASIS[0][x] + c[2] * BASIS[2][x] + c[4] * BASIS[4][x] + c[6] * BASIS[6][x];
            let o =
                c[1] * BASIS[1][x] + c[3] * BASIS[3][x] + c[5] * BASIS[5][x] + c[7] * BASIS[7][x];
            out[x] = e + o;
            out[7 - x] = e - o;
        }
        t[r] = out;
    }
    if dc_only {
        *block = [t[0][0] * BASIS[0][0]; 64];
        return;
    }
    for y in 0..4 {
        let mut e = [0f32; 8];
        let mut o = [0f32; 8];
        for v in [0usize, 2, 4, 6] {
            if nz[v] {
                let b = BASIS[v][y];
                for (ex, &tvx) in e.iter_mut().zip(t[v].iter()) {
                    *ex += tvx * b;
                }
            }
        }
        for v in [1usize, 3, 5, 7] {
            if nz[v] {
                let b = BASIS[v][y];
                for (ox, &tvx) in o.iter_mut().zip(t[v].iter()) {
                    *ox += tvx * b;
                }
            }
        }
        for x in 0..8 {
            block[y * 8 + x] = e[x] + o[x];
            block[(7 - y) * 8 + x] = e[x] - o[x];
        }
    }
}

/// In-place 8x8 forward DCT (samples in, coefficients out; same layout as [`idct8x8`]).
pub fn fdct8x8(block: &mut [f32; 64]) {
    let mut t = [[0f32; 8]; 8];
    for (y, ty) in t.iter_mut().enumerate() {
        let row = &block[y * 8..y * 8 + 8];
        for (u, tu) in ty.iter_mut().enumerate() {
            let mut s = 0f32;
            for (&sample, &basis) in row.iter().zip(BASIS[u].iter()) {
                s += sample * basis;
            }
            *tu = s;
        }
    }
    for v in 0..8 {
        let mut acc = [0f32; 8];
        for (y, ty) in t.iter().enumerate() {
            let b = BASIS[v][y];
            for (au, &tyu) in acc.iter_mut().zip(ty.iter()) {
                *au += tyu * b;
            }
        }
        block[v * 8..v * 8 + 8].copy_from_slice(&acc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fdct_idct_roundtrip_12bit() {
        let mut blk = [0f32; 64];
        for (i, v) in blk.iter_mut().enumerate() {
            *v = ((i * 37) % 251) as f32 * 16.0 - 2048.0;
        }
        let orig = blk;
        fdct8x8(&mut blk);
        idct8x8(&mut blk);
        for (a, b) in orig.iter().zip(blk.iter()) {
            assert!((a - b).abs() < 1e-3, "orig={a} rec={b}");
        }
    }
}
