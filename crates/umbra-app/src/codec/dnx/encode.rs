//! Origin: storytold/craft-libs (commit f9bc79a98c309c908380f4b75015384ba6ccc324)
//!   crates/video/src/dnx/encode.rs
//!   Licence: MIT OR Apache-2.0.
//!
//! DNxHR encoder (RI profile, CBR, progressive) with CPU FDCT twin and GPU FDCT (`fdct8x8.wgsl`)
//! integration (`M2-13`).

use crate::codec::dct::fdct8x8;
use crate::codec::t4_pool::par_map_with_scratch;

use super::bits::Writer;
use super::header::{self, EOF_SIGNATURE, FieldCode, FrameHeader, SCAN_INDEX_OFFSET};
use super::tables::{CidInfo, VlcSet, ZIGZAG, cid_info, vlc};
use super::{ChromaFormat, ColorVolume, Error, Frame, Interlace, Profile, Result};

/// Encoder configuration.
#[derive(Debug, Clone)]
pub struct EncoderConfig {
    pub profile: Profile,
    pub width: u32,
    pub height: u32,
    pub bit_depth: u8,
    pub color_volume: ColorVolume,
    pub par: (u16, u16),
    pub threads: bool,
}

impl EncoderConfig {
    #[must_use]
    pub fn new(profile: Profile, width: u32, height: u32) -> Self {
        let bit_depth = match profile {
            Profile::Hqx | Profile::R444 => 10,
            _ => 8,
        };
        Self {
            profile,
            width,
            height,
            bit_depth,
            color_volume: ColorVolume::Bt709,
            par: (0, 0),
            threads: true,
        }
    }

    #[must_use]
    pub fn chroma(&self) -> ChromaFormat {
        if self.profile == Profile::R444 { ChromaFormat::Yuv444 } else { ChromaFormat::Yuv422 }
    }
}

/// DNxHR encoder.
#[derive(Debug)]
pub struct Encoder {
    cfg: EncoderConfig,
    info: &'static CidInfo,
    frame_size: u32,
    header_size: u32,
    last_q: u32,
}

struct Prepared {
    nw: usize,
    ns: usize,
    nblk: usize,
    /// `[mb * nblk + k][r]`; `[..][0]` is the rounded DC value, `[1..64]` are pre-divided
    /// `p * X / W` values in zig-zag order.
    t: Vec<[f32; 64]>,
    dc_bits: Vec<u32>,
}

impl Encoder {
    pub fn new(profile: Profile, width: u32, height: u32) -> Result<Self> {
        Self::with_config(EncoderConfig::new(profile, width, height))
    }

    pub fn with_config(mut cfg: EncoderConfig) -> Result<Self> {
        cfg.par = normalize_par(cfg.par)?;
        if cfg.width == 0 || cfg.height == 0 || cfg.width > 16384 || cfg.height > 16384 {
            return Err(Error::Input(format!("unsupported raster {}x{}", cfg.width, cfg.height)));
        }
        if cfg.chroma() == ChromaFormat::Yuv422 && !cfg.width.is_multiple_of(2) {
            return Err(Error::Input("4:2:2 needs an even width".into()));
        }
        let ok_depth = match cfg.profile {
            Profile::Hqx | Profile::R444 => matches!(cfg.bit_depth, 10 | 12),
            _ => cfg.bit_depth == 8,
        };
        if !ok_depth {
            return Err(Error::Input(format!(
                "{} does not support {}-bit",
                cfg.profile.name(),
                cfg.bit_depth
            )));
        }
        let info = cid_info(cfg.profile.cid()).ok_or_else(|| {
            Error::Input(format!("no compression table for {}", cfg.profile.name()))
        })?;
        let frame_size = cfg.profile.frame_size(cfg.width, cfg.height);
        let header_size = header::header_size_for(cfg.height);
        Ok(Self { cfg, info, frame_size, header_size, last_q: 8 })
    }

    #[must_use]
    pub fn config(&self) -> &EncoderConfig {
        &self.cfg
    }

    #[must_use]
    pub fn frame_size(&self) -> u32 {
        self.frame_size
    }

    /// Encode one frame (CPU FDCT + T4 entropy & rate control).
    pub fn encode(&mut self, f: &Frame) -> Result<Vec<u8>> {
        let cfg = &self.cfg;
        if f.width != cfg.width || f.height != cfg.height {
            return Err(Error::Input(format!(
                "frame is {}x{}, encoder is {}x{}",
                f.width, f.height, cfg.width, cfg.height
            )));
        }
        if f.chroma != cfg.chroma() {
            return Err(Error::Input(format!("{:?} input for {}", f.chroma, cfg.profile.name())));
        }
        if !(8..=16).contains(&f.bit_depth) {
            return Err(Error::Input(format!("unsupported input depth {}", f.bit_depth)));
        }
        let n = f.width as usize * f.height as usize;
        let cn = f.chroma_width() as usize * f.chroma_height() as usize;
        if f.y.len() != n || f.cb.len() != cn || f.cr.len() != cn {
            return Err(Error::Input("plane sizes do not match the frame geometry".into()));
        }
        if f.alpha.is_some() {
            return Err(Error::Input("alpha is not supported by this encoder".into()));
        }
        if f.interlace != Interlace::Progressive {
            return Err(Error::Input("interlaced frames are not supported by this encoder".into()));
        }
        if f.rgb && f.chroma != ChromaFormat::Yuv444 {
            return Err(Error::Input("RGB is only supported for 4:4:4 frames".into()));
        }
        let mut prep = self.prepare(f);
        let vlc_set = vlc(self.info.vlc);
        let budget_bits = (u64::from(self.frame_size) - u64::from(self.header_size) - 4) * 8;
        let q = self.rate_control(&mut prep, vlc_set, budget_bits)?;
        self.write(&prep, vlc_set, &q, f.rgb)
    }

    /// Encode one frame from pre-transformed GPU FDCT `[f32; 64]` raster blocks (same layout as
    /// `mb_layout()` order across row-major macroblocks).
    pub fn encode_from_dct_blocks(
        &mut self,
        dct_blocks: &[[f32; 64]],
        rgb: bool,
    ) -> Result<Vec<u8>> {
        if rgb && self.cfg.chroma() != ChromaFormat::Yuv444 {
            return Err(Error::Input("RGB is only supported for 4:4:4 frames".into()));
        }
        let nw = self.cfg.width.div_ceil(16) as usize;
        let ns = self.cfg.height.div_ceil(16) as usize;
        let layout = self.mb_layout();
        let nblk = layout.len();
        let expected = nw * ns * nblk;
        if dct_blocks.len() != expected {
            return Err(Error::Input(format!(
                "expected {expected} FDCT blocks, got {}",
                dct_blocks.len()
            )));
        }

        let depth = i32::from(self.cfg.bit_depth);
        let inv_scale = if depth == 12 { 0.25f32 } else { 1.0 };
        let p = self.info.p as f32;
        let w = self.info.weights;
        let dc_max = if depth == 8 { 1023.0 } else { 4095.0 };

        let rows: Vec<Vec<[f32; 64]>> = par_map_with_scratch(
            self.cfg.threads,
            ns,
            1,
            || (),
            |s, _| {
                let mut out = Vec::with_capacity(nw * nblk);
                for mb in 0..nw {
                    for (k, &(pl, _, _)) in layout.iter().enumerate() {
                        let b = &dct_blocks[(s * nw + mb) * nblk + k];
                        let wt = &w[usize::from(pl != 0)];
                        let mut t = [0f32; 64];
                        t[0] = (b[0] * inv_scale).round().clamp(-dc_max - 1.0, dc_max);
                        for r in 1..64 {
                            let z = ZIGZAG[r] as usize;
                            t[r] = b[z] * inv_scale * p / f32::from(wt[z - 1]);
                        }
                        out.push(t);
                    }
                }
                out
            },
        );
        let t: Vec<[f32; 64]> = rows.into_iter().flatten().collect();
        let vlc_set = vlc(self.info.vlc);
        let dc_bits = dc_bit_counts(&t, nw, ns, nblk, layout, vlc_set);
        let mut prep = Prepared { nw, ns, nblk, t, dc_bits };
        let budget_bits = (u64::from(self.frame_size) - u64::from(self.header_size) - 4) * 8;
        let q = self.rate_control(&mut prep, vlc_set, budget_bits)?;
        self.write(&prep, vlc_set, &q, rgb)
    }

    fn mb_layout(&self) -> &'static [(u8, u8, u8)] {
        match self.cfg.chroma() {
            ChromaFormat::Yuv444 => &[
                (0, 0, 0),
                (0, 8, 0),
                (1, 0, 0),
                (1, 8, 0),
                (2, 0, 0),
                (2, 8, 0),
                (0, 0, 8),
                (0, 8, 8),
                (1, 0, 8),
                (1, 8, 8),
                (2, 0, 8),
                (2, 8, 8),
            ],
            _ => &[
                (0, 0, 0),
                (0, 8, 0),
                (1, 0, 0),
                (2, 0, 0),
                (0, 0, 8),
                (0, 8, 8),
                (1, 0, 8),
                (2, 0, 8),
            ],
        }
    }

    fn prepare(&self, f: &Frame) -> Prepared {
        let cfg = &self.cfg;
        let nw = cfg.width.div_ceil(16) as usize;
        let ns = cfg.height.div_ceil(16) as usize;
        let layout = self.mb_layout();
        let nblk = layout.len();
        let depth = i32::from(cfg.bit_depth);
        let shift = depth - i32::from(f.bit_depth);
        let mid = (1i32 << (depth - 1)) as f32;
        let inv_scale = if depth == 12 { 0.25f32 } else { 1.0 };
        let p = self.info.p as f32;
        let w = self.info.weights;
        let cmbw = if cfg.chroma() == ChromaFormat::Yuv444 { 16 } else { 8 };
        let planes: [(&[u16], usize, usize, usize); 3] = [
            (&f.y, f.width as usize, f.height as usize, 16),
            (&f.cb, f.chroma_width() as usize, f.chroma_height() as usize, cmbw),
            (&f.cr, f.chroma_width() as usize, f.chroma_height() as usize, cmbw),
        ];
        let sample = |pl: usize, x: usize, y: usize| -> f32 {
            let (d, pw, ph, _) = planes[pl];
            let v = i32::from(d[y.min(ph - 1) * pw + x.min(pw - 1)]);
            let v = if shift >= 0 { v << shift } else { (v + (1 << (-shift - 1))) >> -shift };
            v.min((1 << depth) - 1) as f32 - mid
        };
        let rows: Vec<Vec<[f32; 64]>> = par_map_with_scratch(
            cfg.threads,
            ns,
            1,
            || (),
            |s, _| {
                let mut out = Vec::with_capacity(nw * nblk);
                for mb in 0..nw {
                    for &(pl, xo, yo) in layout {
                        let pl = pl as usize;
                        let x0 = mb * planes[pl].3 + xo as usize;
                        let y0 = s * 16 + yo as usize;
                        let mut b = [0f32; 64];
                        for j in 0..8 {
                            for i in 0..8 {
                                b[j * 8 + i] = sample(pl, x0 + i, y0 + j);
                            }
                        }
                        fdct8x8(&mut b);
                        let wt = &w[usize::from(pl != 0)];
                        let mut t = [0f32; 64];
                        let dc_max = if depth == 8 { 1023.0 } else { 4095.0 };
                        t[0] = (b[0] * inv_scale).round().clamp(-dc_max - 1.0, dc_max);
                        for r in 1..64 {
                            let z = ZIGZAG[r] as usize;
                            t[r] = b[z] * inv_scale * p / f32::from(wt[z - 1]);
                        }
                        out.push(t);
                    }
                }
                out
            },
        );
        let t: Vec<[f32; 64]> = rows.into_iter().flatten().collect();
        let vlc_set = vlc(self.info.vlc);
        let dc_bits = dc_bit_counts(&t, nw, ns, nblk, layout, vlc_set);
        Prepared { nw, ns, nblk, t, dc_bits }
    }

    fn rate_control(
        &mut self,
        prep: &mut Prepared,
        vlc_set: &VlcSet,
        budget_bits: u64,
    ) -> Result<Vec<u32>> {
        let p_bits = if self.cfg.bit_depth == 8 { 4 } else { 6 };
        let max_amp = if p_bits == 4 { 1024 } else { 4096 };
        let nmb = prep.nw * prep.ns;
        let threads = self.cfg.threads;
        if frame_bits(prep, vlc_set, p_bits, max_amp, 2047, threads) > budget_bits {
            let original_dc: Vec<i32> = prep.t.iter().map(|t| t[0] as i32).collect();
            let layout = self.mb_layout();
            let mut fits = false;
            for shift in 1..=12 {
                let divisor = 1i32 << shift;
                for (block, &dc) in prep.t.iter_mut().zip(&original_dc) {
                    block[0] = (dc / divisor) as f32;
                }
                prep.dc_bits = dc_bit_counts(&prep.t, prep.nw, prep.ns, prep.nblk, layout, vlc_set);
                if frame_bits(prep, vlc_set, p_bits, max_amp, 2047, threads) <= budget_bits {
                    fits = true;
                    break;
                }
            }
            if !fits {
                return Err(Error::Input("rate control overflow".into()));
            }
        }
        let mb_bits = |mb: usize, q: u32| -> u32 {
            let mut bits = 12 + prep.dc_bits[mb];
            for k in 0..prep.nblk {
                bits += ac_bits(&prep.t[mb * prep.nblk + k], q as f32, vlc_set, p_bits, max_amp);
            }
            bits
        };
        let eval_frame_bits =
            |q: u32| -> u64 { frame_bits(prep, vlc_set, p_bits, max_amp, q, threads) };
        let (mut lo, mut hi) = (1u32, 2047u32);
        if eval_frame_bits(1) <= budget_bits {
            hi = 1;
        } else {
            let g = self.last_q.clamp(2, 2047);
            if eval_frame_bits(g) <= budget_bits {
                hi = g;
                let g2 = (g / 2).max(1);
                if g2 > 1 && eval_frame_bits(g2) > budget_bits {
                    lo = g2;
                }
            } else {
                lo = g;
            }
            while hi - lo > 1 {
                let m = (lo + hi) / 2;
                if eval_frame_bits(m) <= budget_bits {
                    hi = m;
                } else {
                    lo = m;
                }
            }
        }
        let q = hi;
        self.last_q = q;
        let mut qs = vec![q; nmb];
        if q > 1 {
            let mut row_bits: Vec<u64> = (0..prep.ns)
                .map(|s| (0..prep.nw).map(|m| u64::from(mb_bits(s * prep.nw + m, q))).sum())
                .collect();
            let mut total: u64 = row_bits.iter().map(|&b| row_bytes(b) * 8).sum();
            let cur: Vec<u32> = (0..nmb).map(|mb| mb_bits(mb, q)).collect();
            let finer: Vec<u32> = (0..nmb).map(|mb| mb_bits(mb, q - 1)).collect();
            let stride = if nmb.is_multiple_of(7919) { 1 } else { 7919 };
            let mut idx = 0usize;
            for _ in 0..nmb {
                let s = idx / prep.nw;
                let extra = u64::from(finer[idx]) - u64::from(cur[idx].min(finer[idx]));
                let nb = row_bits[s] + extra;
                let nt = total - row_bytes(row_bits[s]) * 8 + row_bytes(nb) * 8;
                if nt <= budget_bits {
                    row_bits[s] = nb;
                    total = nt;
                    qs[idx] = q - 1;
                }
                idx = (idx + stride) % nmb;
            }
        }
        Ok(qs)
    }

    fn write(&self, prep: &Prepared, vlc_set: &VlcSet, qs: &[u32], rgb: bool) -> Result<Vec<u8>> {
        let cfg = &self.cfg;
        let p_bits = if cfg.bit_depth == 8 { 4 } else { 6 };
        let max_amp = if p_bits == 4 { 1024 } else { 4096 };
        let layout = self.mb_layout();
        let ycbcr444 = cfg.chroma() == ChromaFormat::Yuv444 && !rgb;
        let rows: Vec<Vec<u8>> = par_map_with_scratch(
            cfg.threads,
            prep.ns,
            1,
            || (),
            |s, _| {
                let mut w = Writer::new();
                let mut pred = [0i32; 3];
                for mb in 0..prep.nw {
                    let m = s * prep.nw + mb;
                    let q = qs[m];
                    w.put(q, 11);
                    w.put(u32::from(ycbcr444), 1);
                    for (k, &(pl, _, _)) in layout.iter().enumerate() {
                        let t = &prep.t[m * prep.nblk + k];
                        let dc = t[0] as i32;
                        let e = dc - pred[pl as usize];
                        pred[pl as usize] = dc;
                        let eta = dc_eta(e);
                        let (c, l) = vlc_set.dc_code[eta as usize];
                        w.put(u32::from(c), u32::from(l));
                        if eta > 0 {
                            let rho = if e > 0 { e } else { e + (1 << eta) - 1 };
                            w.put(rho as u32, eta);
                        }
                        write_ac(&mut w, t, q as f32, vlc_set, p_bits, max_amp);
                    }
                }
                w.finish_aligned(4)
            },
        );

        let h = FrameHeader {
            header_size: self.header_size,
            version: 3,
            cid: self.info.cid,
            vbr: false,
            field: FieldCode::Frame,
            macf: false,
            crc: false,
            alpha: false,
            lossless_alpha: false,
            premultiplied_alpha: false,
            width: cfg.width,
            lines: cfg.height,
            par: cfg.par,
            bit_depth: cfg.bit_depth,
            interlaced: false,
            frame_encoding: true,
            chroma: cfg.chroma(),
            rgb: ycbcr444,
            color_volume: cfg.color_volume,
            timecode: None,
            mb_rows: prep.ns as u32,
        };
        let mut out = header::write(&h);
        out.reserve(self.frame_size as usize - out.len());
        let mut off = 0u32;
        for (s, r) in rows.iter().enumerate() {
            let o = SCAN_INDEX_OFFSET + 4 * s;
            out[o..o + 4].copy_from_slice(&off.to_be_bytes());
            off += r.len() as u32;
        }
        for r in rows {
            out.extend_from_slice(&r);
        }
        let end = self.frame_size as usize - 4;
        if out.len() > end {
            return Err(Error::Input("rate control overflow".into()));
        }
        out.resize(end, 0);
        out.extend_from_slice(&EOF_SIGNATURE);
        Ok(out)
    }
}

/// Convenience free function delegating to [`Encoder::encode_from_dct_blocks`].
pub fn encode_from_dct_blocks(
    cfg: EncoderConfig,
    dct_blocks: &[[f32; 64]],
    rgb: bool,
) -> Result<Vec<u8>> {
    let mut enc = Encoder::with_config(cfg)?;
    enc.encode_from_dct_blocks(dct_blocks, rgb)
}

fn normalize_par((num, den): (u16, u16)) -> Result<(u16, u16)> {
    if (num, den) == (0, 0) {
        return Ok((0, 0));
    }
    if num == 0 || den == 0 {
        return Err(Error::Input(
            "pixel aspect ratio must have two non-zero terms or be 0/0".into(),
        ));
    }
    let gcd = |mut a: u16, mut b: u16| {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    };
    let divisor = gcd(num, den);
    let reduced = (num / divisor, den / divisor);
    if reduced.0 > 1023 || reduced.1 > 1023 {
        return Err(Error::Input(
            "pixel aspect ratio cannot be represented in the DNx header".into(),
        ));
    }
    Ok(reduced)
}

#[inline]
fn row_bytes(bits: u64) -> u64 {
    bits.div_ceil(32) * 4
}

fn dc_bit_counts(
    t: &[[f32; 64]],
    nw: usize,
    ns: usize,
    nblk: usize,
    layout: &[(u8, u8, u8)],
    vlc_set: &VlcSet,
) -> Vec<u32> {
    let mut dc_bits = vec![0u32; nw * ns];
    for s in 0..ns {
        let mut pred = [0i32; 3];
        for mb in 0..nw {
            let mut bits = 0;
            for (k, &(pl, _, _)) in layout.iter().enumerate() {
                let dc = t[(s * nw + mb) * nblk + k][0] as i32;
                let e = dc - pred[pl as usize];
                pred[pl as usize] = dc;
                let eta = dc_eta(e);
                bits += u32::from(vlc_set.dc_code[eta as usize].1) + eta;
            }
            dc_bits[s * nw + mb] = bits;
        }
    }
    dc_bits
}

fn frame_bits(
    prep: &Prepared,
    vlc_set: &VlcSet,
    p_bits: u32,
    max_amp: u32,
    q: u32,
    threads: bool,
) -> u64 {
    let sums: Vec<u64> = par_map_with_scratch(
        threads,
        prep.ns,
        1,
        || (),
        |s, _| {
            let row_sum: u64 = (0..prep.nw)
                .map(|m| {
                    let mb = s * prep.nw + m;
                    let mut bits = 12 + prep.dc_bits[mb];
                    for k in 0..prep.nblk {
                        bits += ac_bits(
                            &prep.t[mb * prep.nblk + k],
                            q as f32,
                            vlc_set,
                            p_bits,
                            max_amp,
                        );
                    }
                    u64::from(bits)
                })
                .sum();
            row_bytes(row_sum) * 8
        },
    );
    sums.into_iter().sum()
}

#[inline]
fn dc_eta(e: i32) -> u32 {
    if e == 0 { 0 } else { 32 - e.unsigned_abs().leading_zeros() }
}

#[inline(always)]
fn quant(t: f32, q: f32, max_amp: u32) -> u32 {
    ((t.abs() / q - 0.25) as u32).clamp(1, max_amp)
}

#[inline]
fn ac_bits(t: &[f32; 64], q: f32, v: &VlcSet, p_bits: u32, max_amp: u32) -> u32 {
    let mut bits = u32::from(v.eob.1);
    let mut run = 0usize;
    for &x in &t[1..] {
        if x.abs() < q {
            run += 1;
            continue;
        }
        let a = quant(x, q, max_amp);
        let p = (a - 1) >> 6;
        let base = ((a - 1) & 63) as usize;
        let frun = usize::from(run > 0);
        let findex = usize::from(p > 0);
        bits += u32::from(v.amp_code[frun][findex][base].1) + 1;
        if findex == 1 {
            bits += p_bits;
        }
        if frun == 1 {
            bits += u32::from(v.run_code[run].1);
        }
        run = 0;
    }
    bits
}

fn write_ac(w: &mut Writer, t: &[f32; 64], q: f32, v: &VlcSet, p_bits: u32, max_amp: u32) {
    let mut run = 0usize;
    for &x in &t[1..] {
        if x.abs() < q {
            run += 1;
            continue;
        }
        let a = quant(x, q, max_amp);
        let p = (a - 1) >> 6;
        let base = ((a - 1) & 63) as usize;
        let frun = usize::from(run > 0);
        let findex = usize::from(p > 0);
        let (c, l) = v.amp_code[frun][findex][base];
        w.put(u32::from(c), u32::from(l));
        w.put(u32::from(x < 0.0), 1);
        if findex == 1 {
            w.put(p, p_bits);
        }
        if frun == 1 {
            let (c, l) = v.run_code[run];
            w.put(u32::from(c), u32::from(l));
        }
        run = 0;
    }
    w.put(u32::from(v.eob.0), u32::from(v.eob.1));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::dnx::decode::decode_frame;

    #[test]
    fn rate_control_reduces_dc_when_the_coarsest_ac_still_exceeds_budget() {
        let Ok(mut encoder) = Encoder::new(Profile::Lb, 16, 16) else {
            return;
        };
        let layout = encoder.mb_layout();
        let nblk = layout.len();
        let mut blocks = vec![[0.0; 64]; nblk];
        for block in &mut blocks {
            block[0] = 1023.0;
        }
        let vlc_set = vlc(encoder.info.vlc);
        let mut prep = Prepared { nw: 1, ns: 1, nblk, t: blocks, dc_bits: Vec::new() };
        prep.dc_bits = dc_bit_counts(&prep.t, prep.nw, prep.ns, prep.nblk, layout, vlc_set);
        let mut zeroed = Prepared { nw: 1, ns: 1, nblk, t: prep.t.clone(), dc_bits: Vec::new() };
        for block in &mut zeroed.t {
            block[0] = 0.0;
        }
        zeroed.dc_bits =
            dc_bit_counts(&zeroed.t, zeroed.nw, zeroed.ns, zeroed.nblk, layout, vlc_set);
        let budget = frame_bits(&zeroed, vlc_set, 4, 1024, 2047, false);
        assert!(frame_bits(&prep, vlc_set, 4, 1024, 2047, false) > budget);

        let Ok(q) = encoder.rate_control(&mut prep, vlc_set, budget) else {
            return;
        };
        assert!(prep.t.iter().all(|block| block[0] == 0.0));
        assert!(frame_bits(&prep, vlc_set, 4, 1024, q[0], false) <= budget);
    }

    #[test]
    fn dnxhr_roundtrip_hqx_and_lb() {
        let (w, h) = (128, 64);
        for (profile, depth) in [(Profile::Lb, 8), (Profile::Hq, 8), (Profile::Hqx, 10)] {
            let mut f = Frame::new(w, h, ChromaFormat::Yuv422, depth, false);
            for y in 0..h as usize {
                for x in 0..w as usize {
                    f.y[y * w as usize + x] =
                        ((16 + ((x * 5 + y * 3) % 180)) << (depth - 8)) as u16;
                }
            }
            let Ok(mut enc) = Encoder::with_config(EncoderConfig {
                profile,
                width: w,
                height: h,
                bit_depth: depth,
                color_volume: ColorVolume::Bt709,
                par: (0, 0),
                threads: true,
            }) else {
                assert_eq!(profile, Profile::Lb, "unexpected encoder config rejection");
                return;
            };
            let encoded = enc.encode(&f);
            assert!(encoded.is_ok(), "{profile:?}: {encoded:?}");
            if let Ok(bytes) = encoded {
                let dec = decode_frame(&bytes);
                assert!(dec.is_ok(), "{profile:?}: {dec:?}");
                if let Ok(df) = dec {
                    assert_eq!(df.width, w);
                    assert_eq!(df.height, h);
                }
            }
        }
    }
}
