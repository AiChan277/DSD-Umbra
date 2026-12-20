//! Overlap-and-feather 2D tiling engine (`ARCH ME-9`, `UMBRA-SPEC-STUDIO` §3; M9-04).
//!
//! Splits arbitrarily large frames (4K / 8K / 32K) into overlapping tiles and accumulates
//! weighted outputs so tiled execution matches untiled pointwise/local processing within `1e-3`.

/// Run `op(tile_pixels, tw, th)` over overlapping tiles with linear feather weights.
#[must_use]
pub fn run_tiled_rgba(
    src: &[[f32; 4]],
    w: usize,
    h: usize,
    tile_size: usize,
    overlap: usize,
    mut op: impl FnMut(&[[f32; 4]], usize, usize) -> Vec<[f32; 4]>,
) -> Vec<[f32; 4]> {
    let ts = tile_size.max(8);
    let ov = overlap.min(ts / 4);
    let step = (ts - ov).max(1);
    let mut acc = vec![[0.0_f32; 4]; w * h];
    let mut wsum = vec![0.0_f32; w * h];

    let mut y0 = 0usize;
    while y0 < h {
        let y1 = (y0 + ts).min(h);
        let th = y1 - y0;
        let mut x0 = 0usize;
        while x0 < w {
            let x1 = (x0 + ts).min(w);
            let tw = x1 - x0;
            let mut tile = Vec::with_capacity(tw * th);
            for y in y0..y1 {
                tile.extend_from_slice(&src[y * w + x0..y * w + x1]);
            }
            let out_t = op(&tile, tw, th);
            for ty in 0..th {
                let wy = if ov == 0 {
                    1.0
                } else {
                    let top = if y0 == 0 { 1.0 } else { (ty as f32 + 0.5) / ov as f32 };
                    let bot = if y1 == h { 1.0 } else { ((th - ty) as f32 - 0.5) / ov as f32 };
                    top.min(bot).clamp(0.01, 1.0)
                };
                for tx in 0..tw {
                    let wx = if ov == 0 {
                        1.0
                    } else {
                        let left = if x0 == 0 { 1.0 } else { (tx as f32 + 0.5) / ov as f32 };
                        let right =
                            if x1 == w { 1.0 } else { ((tw - tx) as f32 - 0.5) / ov as f32 };
                        left.min(right).clamp(0.01, 1.0)
                    };
                    let weight = wx * wy;
                    let dst = (y0 + ty) * w + (x0 + tx);
                    let s = out_t[ty * tw + tx];
                    for c in 0..4 {
                        acc[dst][c] += s[c] * weight;
                    }
                    wsum[dst] += weight;
                }
            }
            if x1 == w {
                break;
            }
            x0 += step;
        }
        if y1 == h {
            break;
        }
        y0 += step;
    }

    for (px, &ws) in acc.iter_mut().zip(wsum.iter()) {
        let inv = 1.0 / ws.max(1e-6);
        for c in px.iter_mut() {
            *c *= inv;
        }
    }
    acc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m9_04_tiled_matches_untiled_within_1e_3() {
        let w = 65;
        let h = 49;
        let src: Vec<[f32; 4]> = (0..w * h)
            .map(|i| [(i % 251) as f32 / 250.0, (i % 137) as f32 / 136.0, 0.4, 1.0])
            .collect();
        let gain_op = |buf: &[[f32; 4]], _tw: usize, _th: usize| -> Vec<[f32; 4]> {
            buf.iter().map(|p| [p[0] * 1.2, p[1] * 0.8, p[2], p[3]]).collect()
        };
        let untiled = gain_op(&src, w, h);
        let tiled = run_tiled_rgba(&src, w, h, 24, 6, gain_op);
        let max_err = untiled
            .iter()
            .zip(tiled.iter())
            .flat_map(|(a, b)| (0..4).map(move |c| (a[c] - b[c]).abs()))
            .fold(0.0_f32, f32::max);
        assert!(max_err <= 1e-3, "tiled vs untiled max_err={max_err}");
    }
}
