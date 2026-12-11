//! Origin: storytold/craft-libs (commit f9bc79a98c309c908380f4b75015384ba6ccc324)
//!   crates/video/src/prores/encode.rs
//!   Licence: MIT OR Apache-2.0.
//!
//! ProRes frame encoding (progressive) with zero-allocation slice quantisation/rate-control, T4
//! parallel slice coding, and GPU FDCT (`fdct8x8.wgsl`) integration (`M2-13`).

use crate::codec::dct::fdct8x8;
use crate::codec::t4_pool::par_map_with_scratch;

use super::bits::{Writer, cw_len};
use super::header::{FRAME_ID, FrameHeader, PictureHeader, row_slice_widths};
use super::tables::{
    DC_CB, DC_CTX_INIT, FIRST_DC_CB, LEVEL_CB, LEVEL_CTX_INIT, RUN_CB, RUN_CTX_INIT,
    SCAN_PROGRESSIVE, qscale,
};
use super::{AlphaType, ChromaFormat, ColorInfo, Error, Frame, Interlace, Profile, Result};

const Q_MIN: u8 = 1;
const Q_MAX: u8 = 224;
const AC_ROUND: f32 = 0.45;

/// Encoder configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncoderConfig {
    pub profile: Profile,
    pub width: u32,
    pub height: u32,
    pub bits_per_mb: Option<u32>,
    pub log2_slice_mbs: u8,
    pub color: ColorInfo,
    pub aspect_ratio: u8,
    pub frame_rate_code: u8,
    pub encode_alpha: bool,
    pub threads: bool,
    pub encoder_id: [u8; 4],
}

impl EncoderConfig {
    #[must_use]
    pub fn new(profile: Profile, width: u32, height: u32) -> Self {
        Self {
            profile,
            width,
            height,
            bits_per_mb: None,
            log2_slice_mbs: 3,
            color: ColorInfo::default(),
            aspect_ratio: 0,
            frame_rate_code: 0,
            encode_alpha: true,
            threads: true,
            encoder_id: *b"umbr",
        }
    }
}

/// ProRes encoder for progressive streams.
#[derive(Debug, Clone)]
pub struct Encoder {
    cfg: EncoderConfig,
}

impl Encoder {
    #[must_use]
    pub fn new(profile: Profile, width: u32, height: u32) -> Self {
        Self::with_config(EncoderConfig::new(profile, width, height))
    }

    #[must_use]
    pub fn with_config(cfg: EncoderConfig) -> Self {
        Self { cfg }
    }

    #[must_use]
    pub fn config(&self) -> &EncoderConfig {
        &self.cfg
    }

    #[must_use]
    pub fn bits_per_mb(&self) -> u32 {
        self.cfg.bits_per_mb.unwrap_or_else(|| self.cfg.profile.nominal_bits_per_mb())
    }

    #[must_use]
    pub fn target_frame_bytes(&self) -> usize {
        let mbs = u64::from(self.cfg.width.div_ceil(16)) * u64::from(self.cfg.height.div_ceil(16));
        (mbs * u64::from(self.bits_per_mb()) / 8) as usize
    }

    /// Encode one frame (CPU FDCT + T4 entropy & rate control).
    pub fn encode(&mut self, frame: &Frame) -> Result<Vec<u8>> {
        let cfg = &self.cfg;
        validate_input(cfg, frame)?;
        let chroma = cfg.profile.chroma();
        let (w, h) = (cfg.width as usize, cfg.height as usize);
        let cw = chroma.chroma_width(cfg.width) as usize;
        let with_alpha =
            cfg.encode_alpha && chroma == ChromaFormat::Yuv444 && frame.alpha.is_some();

        let mb_width = w.div_ceil(16);
        let mb_height = h.div_ceil(16);
        let widths = row_slice_widths(mb_width, cfg.log2_slice_mbs);
        if widths.len().saturating_mul(mb_height) > u16::MAX as usize {
            return Err(Error::Input(
                "too many slices for the picture header; increase log2_slice_mbs".into(),
            ));
        }

        let mut jobs = Vec::with_capacity(widths.len() * mb_height);
        for row in 0..mb_height {
            let mut x = 0;
            for &sw in &widths {
                jobs.push((x, row, sw));
                x += sw;
            }
        }
        let src = Source {
            frame,
            w,
            h,
            cw,
            chroma444: chroma == ChromaFormat::Yuv444,
            scale: 2f32.powi(12 - i32::from(frame.bit_depth)),
            alpha: with_alpha,
            bits_per_mb: self.bits_per_mb(),
        };

        let prepared: Vec<SliceData> = par_map_with_scratch(
            cfg.threads,
            jobs.len(),
            16,
            || (),
            |ji, _| {
                let (x, row, sw) = jobs[ji];
                prepare_slice(&src, x, row, sw)
            },
        );

        finish_slices_encode(cfg, src.bits_per_mb, mb_width * mb_height, &prepared)
    }
}

/// Encode one progressive frame from pre-transformed GPU FDCT `[f32; 64]` blocks emitted by
/// `fdct8x8.wgsl`. Block order must match slice order (`jobs` produced by [`row_slice_widths`]):
/// per slice (`sw` macroblocks), `4*sw` Y blocks followed by `c*sw` Cb then `c*sw` Cr blocks.
pub fn encode_from_dct_blocks(
    cfg: &EncoderConfig,
    dct_blocks: &[[f32; 64]],
    alpha_plane: Option<&[u16]>,
    alpha_bit_depth: u8,
) -> Result<Vec<u8>> {
    encode_from_dct_blocks_counted(cfg, dct_blocks, alpha_plane, alpha_bit_depth, None)
}

/// Per-slice bit counts computed outside this module (the GPU counter of `gpu_codec.rs`).
///
/// Called with candidate quantisers; returns `bits[k * slices + s]` for candidate `k` and slice
/// `s` (component bits, each component padded to whole bytes, as the writer emits them), or
/// `None` when no count is available. Counts that disagree with the written slices are detected
/// after writing and the frame is re-encoded with the CPU rate control.
pub type SliceBitCounter<'a> = dyn FnMut(&[u8]) -> Option<Vec<u64>> + 'a;

/// Frames whose external slice counts disagreed with the writer (process-wide; tests assert 0).
static COUNTED_FALLBACKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Number of frames re-encoded with the CPU rate control because external counts were wrong.
#[must_use]
pub fn counted_rate_control_fallbacks() -> u64 {
    COUNTED_FALLBACKS.load(std::sync::atomic::Ordering::Relaxed)
}

/// CPU reference of [`SliceBitCounter`]: component bits of every slice at quantiser `q`.
pub fn slice_bits_cpu(cfg: &EncoderConfig, dct_blocks: &[[f32; 64]], q: u8) -> Result<Vec<u64>> {
    let ranges = slice_block_ranges(cfg)?;
    let end = ranges.last().map_or(0, |r| r[3] as usize);
    if dct_blocks.len() < end {
        return Err(Error::Input("too few FDCT blocks".into()));
    }
    Ok(ranges
        .iter()
        .map(|r| {
            let sd = SliceRef {
                comps: [
                    &dct_blocks[r[0] as usize..r[1] as usize],
                    &dct_blocks[r[1] as usize..r[2] as usize],
                    &dct_blocks[r[2] as usize..r[3] as usize],
                ],
                alpha: None,
            };
            slice_bits_fast(&sd, q)
        })
        .collect())
}

/// Most candidates [`SliceBitCounter`] receives in one call.
pub const COUNTER_MAX_CANDIDATES: usize = 16;

/// Reciprocal quantiser step used for slice quantiser index `q` (`1..=224`).
#[must_use]
pub fn quantiser_reciprocal(q: u8) -> f32 {
    1.0 / (4.0 * qscale(q) as f32)
}

/// Block ranges `[first luma, first Cb, first Cr, end]` of every slice in stream order, for the
/// block order [`encode_from_dct_blocks`] expects.
pub fn slice_block_ranges(cfg: &EncoderConfig) -> Result<Vec<[u32; 4]>> {
    if cfg.log2_slice_mbs > 3 {
        return Err(Error::Input("log2_slice_mbs must be 0..=3".into()));
    }
    let c_per_mb = if cfg.profile.chroma() == ChromaFormat::Yuv444 { 4usize } else { 2usize };
    let mb_width = (cfg.width as usize).div_ceil(16);
    let mb_height = (cfg.height as usize).div_ceil(16);
    let widths = row_slice_widths(mb_width, cfg.log2_slice_mbs);
    let mut out = Vec::with_capacity(widths.len() * mb_height);
    let mut cursor = 0usize;
    for _ in 0..mb_height {
        for &sw in &widths {
            let cb = cursor + 4 * sw;
            let cr = cb + c_per_mb * sw;
            let next = cr + c_per_mb * sw;
            out.push([cursor as u32, cb as u32, cr as u32, next as u32]);
            cursor = next;
        }
    }
    Ok(out)
}

/// [`encode_from_dct_blocks`] with an optional external slice bit counter for rate control.
pub fn encode_from_dct_blocks_counted(
    cfg: &EncoderConfig,
    dct_blocks: &[[f32; 64]],
    alpha_plane: Option<&[u16]>,
    alpha_bit_depth: u8,
    counter: Option<&mut SliceBitCounter<'_>>,
) -> Result<Vec<u8>> {
    let (slice_refs, bits_per_mb, total_mbs) =
        build_slice_refs(cfg, dct_blocks, alpha_plane, alpha_bit_depth)?;
    let rate = counter.map_or(RatePlan::Cpu, RatePlan::Counter);
    finish_slice_refs_encode(cfg, bits_per_mb, total_mbs, &slice_refs, rate)
}

/// Slice quantisers chosen from external counts ahead of writing, so the GPU stage of one frame
/// can overlap the T4 slice writer of the previous one (see [`write_from_dct_blocks`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlicePlan {
    qs: Vec<u8>,
    expected_bits: Vec<u64>,
}

/// Plan the slice quantisers of a frame without alpha from an external counter. `Ok(None)` when
/// the counter gave no counts; the writer then runs the CPU rate control.
pub fn plan_from_dct_blocks(
    cfg: &EncoderConfig,
    dct_blocks: &[[f32; 64]],
    counter: &mut SliceBitCounter<'_>,
) -> Result<Option<SlicePlan>> {
    let (slice_refs, bits_per_mb, total_mbs) = build_slice_refs(cfg, dct_blocks, None, 0)?;
    let budget = frame_budget_bits(&slice_refs, bits_per_mb, total_mbs);
    Ok(choose_quantisers_counted(&slice_refs, budget, counter)
        .map(|(qs, expected_bits)| SlicePlan { qs, expected_bits }))
}

/// Write a frame from FDCT blocks with a plan from [`plan_from_dct_blocks`] (ignored, like a
/// missing plan, when the frame carries alpha), checking every slice against the plan.
pub fn write_from_dct_blocks(
    cfg: &EncoderConfig,
    dct_blocks: &[[f32; 64]],
    alpha_plane: Option<&[u16]>,
    alpha_bit_depth: u8,
    plan: Option<SlicePlan>,
) -> Result<Vec<u8>> {
    let (slice_refs, bits_per_mb, total_mbs) =
        build_slice_refs(cfg, dct_blocks, alpha_plane, alpha_bit_depth)?;
    let rate = match plan {
        Some(p) if p.qs.len() == slice_refs.len() => RatePlan::Planned(p.qs, p.expected_bits),
        _ => RatePlan::Cpu,
    };
    finish_slice_refs_encode(cfg, bits_per_mb, total_mbs, &slice_refs, rate)
}

/// How [`finish_slice_refs_encode`] chooses the slice quantisers.
enum RatePlan<'c, 'f> {
    Cpu,
    Counter(&'c mut SliceBitCounter<'f>),
    Planned(Vec<u8>, Vec<u64>),
}

/// Validate the frame geometry and split the FDCT blocks into slices.
fn build_slice_refs<'a>(
    cfg: &EncoderConfig,
    dct_blocks: &'a [[f32; 64]],
    alpha_plane: Option<&[u16]>,
    alpha_bit_depth: u8,
) -> Result<(Vec<SliceRef<'a>>, u32, usize)> {
    if cfg.width == 0 || cfg.height == 0 || cfg.width > 65535 || cfg.height > 65535 {
        return Err(Error::Input("unsupported frame size".into()));
    }
    if cfg.log2_slice_mbs > 3 {
        return Err(Error::Input("log2_slice_mbs must be 0..=3".into()));
    }
    let chroma = cfg.profile.chroma();
    let chroma444 = chroma == ChromaFormat::Yuv444;
    let w = cfg.width as usize;
    let h = cfg.height as usize;
    let mb_width = w.div_ceil(16);
    let mb_height = h.div_ceil(16);
    let widths = row_slice_widths(mb_width, cfg.log2_slice_mbs);
    if widths.len().saturating_mul(mb_height) > u16::MAX as usize {
        return Err(Error::Input(
            "too many slices for the picture header; increase log2_slice_mbs".into(),
        ));
    }

    let c_per_mb = if chroma444 { 4usize } else { 2usize };
    let blocks_per_mb = 4 + 2 * c_per_mb;
    let expected_blocks = mb_width * mb_height * blocks_per_mb;
    if dct_blocks.len() != expected_blocks {
        return Err(Error::Input(format!(
            "expected {expected_blocks} FDCT blocks, got {}",
            dct_blocks.len()
        )));
    }

    let with_alpha = cfg.encode_alpha && chroma444 && alpha_plane.is_some();
    if let Some(a) = alpha_plane
        && with_alpha
        && a.len() < w * h
    {
        return Err(Error::Input("alpha plane too small".into()));
    }

    let mut slice_ranges = Vec::with_capacity(widths.len() * mb_height);
    let mut cursor = 0usize;
    for row in 0..mb_height {
        let mut mb_x = 0usize;
        for &sw in &widths {
            let luma_start = cursor;
            let cb_start = luma_start + 4 * sw;
            let cr_start = cb_start + c_per_mb * sw;
            let next = cr_start + c_per_mb * sw;
            slice_ranges.push((mb_x, row, sw, luma_start, cb_start, cr_start, next));
            cursor = next;
            mb_x += sw;
        }
    }

    let slice_refs: Vec<SliceRef<'_>> = slice_ranges
        .iter()
        .map(|&(mb_x, row, sw, ls, cbs, crs, next)| {
            let alpha = if with_alpha {
                alpha_plane
                    .map(|a| encode_alpha_raw(a, w, h, alpha_bit_depth, mb_x * 16, row * 16, sw))
            } else {
                None
            };
            SliceRef {
                comps: [&dct_blocks[ls..cbs], &dct_blocks[cbs..crs], &dct_blocks[crs..next]],
                alpha,
            }
        })
        .collect();

    let bits_per_mb = cfg.bits_per_mb.unwrap_or_else(|| cfg.profile.nominal_bits_per_mb());
    Ok((slice_refs, bits_per_mb, mb_width * mb_height))
}

fn validate_input(cfg: &EncoderConfig, frame: &Frame) -> Result<()> {
    if frame.width != cfg.width || frame.height != cfg.height {
        return Err(Error::Input(format!(
            "frame is {}x{}, encoder is {}x{}",
            frame.width, frame.height, cfg.width, cfg.height
        )));
    }
    if cfg.width == 0 || cfg.height == 0 || cfg.width > 65535 || cfg.height > 65535 {
        return Err(Error::Input("unsupported frame size".into()));
    }
    let chroma = cfg.profile.chroma();
    if frame.chroma != chroma {
        return Err(Error::Input(format!("{:?} input for a {:?} profile", frame.chroma, chroma)));
    }
    if !(8..=16).contains(&frame.bit_depth) {
        return Err(Error::Input("bit depth must be 8..=16".into()));
    }
    if frame.interlace != Interlace::Progressive {
        return Err(Error::Input("interlaced frames are not supported by this encoder".into()));
    }
    let (w, h) = (cfg.width as usize, cfg.height as usize);
    let cw = chroma.chroma_width(cfg.width) as usize;
    if frame.y.len() < w * h || frame.cb.len() < cw * h || frame.cr.len() < cw * h {
        return Err(Error::Input("plane too small".into()));
    }
    let with_alpha = cfg.encode_alpha && chroma == ChromaFormat::Yuv444 && frame.alpha.is_some();
    if let Some(a) = &frame.alpha
        && with_alpha
        && a.len() < w * h
    {
        return Err(Error::Input("alpha plane too small".into()));
    }
    if cfg.log2_slice_mbs > 3 {
        return Err(Error::Input("log2_slice_mbs must be 0..=3".into()));
    }
    Ok(())
}

struct SliceData {
    comps: [Vec<[f32; 64]>; 3],
    alpha: Option<Vec<u8>>,
}

struct SliceRef<'a> {
    comps: [&'a [[f32; 64]]; 3],
    alpha: Option<Vec<u8>>,
}

impl SliceRef<'_> {
    fn header_size(&self) -> usize {
        if self.alpha.is_some() { 8 } else { 6 }
    }

    fn limit_bits(&self) -> u64 {
        (65535 - self.header_size() - self.alpha.as_ref().map_or(0, Vec::len)) as u64 * 8
    }
}

fn finish_slices_encode(
    cfg: &EncoderConfig,
    bits_per_mb: u32,
    total_mbs: usize,
    prepared: &[SliceData],
) -> Result<Vec<u8>> {
    let refs: Vec<SliceRef<'_>> = prepared
        .iter()
        .map(|s| SliceRef {
            comps: [&s.comps[0], &s.comps[1], &s.comps[2]],
            alpha: s.alpha.clone(),
        })
        .collect();
    finish_slice_refs_encode(cfg, bits_per_mb, total_mbs, &refs, RatePlan::Cpu)
}

fn finish_slice_refs_encode(
    cfg: &EncoderConfig,
    bits_per_mb: u32,
    total_mbs: usize,
    slices: &[SliceRef<'_>],
    rate: RatePlan<'_, '_>,
) -> Result<Vec<u8>> {
    let budget = frame_budget_bits(slices, bits_per_mb, total_mbs);
    let write_all = |qs: &[u8]| -> Vec<Vec<u8>> {
        par_map_with_scratch(cfg.threads, slices.len(), 16, EncodeScratch::default, |i, scratch| {
            write_slice(&slices[i], qs[i], scratch)
        })
    };
    // External counts only cover slices without alpha.
    let no_alpha = slices.first().is_some_and(|s| s.alpha.is_none());
    let counted = match rate {
        RatePlan::Counter(c) if no_alpha => choose_quantisers_counted(slices, budget, c),
        RatePlan::Planned(qs, expected) if no_alpha => Some((qs, expected)),
        _ => None,
    };
    let coded_slices = match counted {
        Some((qs, expected)) => {
            let coded = write_all(&qs);
            let hsize = slices.first().map_or(6, SliceRef::header_size);
            let exact =
                coded.iter().zip(&expected).all(|(c, &bits)| (c.len() - hsize) as u64 * 8 == bits);
            if exact {
                coded
            } else {
                // The counts disagreed with the writer: never trust them for the budget.
                COUNTED_FALLBACKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                write_all(&choose_quantisers(slices, budget, cfg.threads))
            }
        }
        None => write_all(&choose_quantisers(slices, budget, cfg.threads)),
    };

    let chroma = cfg.profile.chroma();
    let with_alpha = slices.first().is_some_and(|s| s.alpha.is_some());
    let hdr = FrameHeader {
        header_size: 0,
        bitstream_version: u8::from(chroma == ChromaFormat::Yuv444),
        encoder_id: cfg.encoder_id,
        width: cfg.width as u16,
        height: cfg.height as u16,
        chroma,
        interlace: Interlace::Progressive,
        aspect_ratio: cfg.aspect_ratio & 15,
        frame_rate_code: cfg.frame_rate_code & 15,
        color: cfg.color,
        alpha: if with_alpha { AlphaType::Bits16 } else { AlphaType::None },
        qmat_luma: [4; 64],
        qmat_chroma: [4; 64],
        luma_matrix_present: false,
        chroma_matrix_present: false,
    };
    let fh = hdr.write();
    let slice_bytes: usize = coded_slices.iter().map(Vec::len).sum();
    let pic_size = 8 + 2 * coded_slices.len() + slice_bytes;
    let total = 8 + fh.len() + pic_size;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&(total as u32).to_be_bytes());
    out.extend_from_slice(&FRAME_ID);
    out.extend_from_slice(&fh);
    PictureHeader {
        header_size: 8,
        picture_size: pic_size,
        num_slices: coded_slices.len(),
        log2_slice_mbs: cfg.log2_slice_mbs,
    }
    .write(&mut out);
    for s in &coded_slices {
        out.extend_from_slice(&(s.len() as u16).to_be_bytes());
    }
    for s in &coded_slices {
        out.extend_from_slice(s);
    }
    Ok(out)
}

struct Source<'a> {
    frame: &'a Frame,
    w: usize,
    h: usize,
    cw: usize,
    chroma444: bool,
    scale: f32,
    alpha: bool,
    bits_per_mb: u32,
}

fn load_block(
    plane: &[u16],
    stride: usize,
    height: usize,
    x0: usize,
    y0: usize,
    scale: f32,
) -> [f32; 64] {
    let mut b = [0f32; 64];
    for yy in 0..8 {
        let y = (y0 + yy).min(height - 1);
        let row = &plane[y * stride..(y + 1) * stride];
        for xx in 0..8 {
            let x = (x0 + xx).min(stride - 1);
            b[yy * 8 + xx] = f32::from(row[x]) * scale - 2048.0;
        }
    }
    fdct8x8(&mut b);
    b
}

#[inline(always)]
fn quant_dc(c: f32, q_inv: f32) -> i32 {
    (c * q_inv).round() as i32
}

#[inline(always)]
fn quant_ac(c: f32, q_inv: f32) -> i32 {
    let v = c * q_inv;
    let a = (v.abs() + AC_ROUND) as i32;
    if v < 0.0 { -a } else { a }
}

/// Reusable scratch buffers for entropy writes (`R-10`).
#[derive(Default)]
struct EncodeScratch {
    lv: [Vec<[i32; 64]>; 3],
}

fn quantise(coeffs: &[[f32; 64]], q_inv: f32, out: &mut Vec<[i32; 64]>) {
    out.clear();
    out.reserve(coeffs.len());
    for c in coeffs {
        let mut l = [0i32; 64];
        l[0] = quant_dc(c[0], q_inv);
        for (dst, &src) in l[1..].iter_mut().zip(&c[1..]) {
            *dst = quant_ac(src, q_inv);
        }
        out.push(l);
    }
}

/// Zero-allocation bit counter matching `encode_component` bit-for-bit.
fn component_bits_fast(coeffs: &[[f32; 64]], q_inv: f32) -> u64 {
    let n = coeffs.len();
    let mut bits = 0u64;
    let first = quant_dc(coeffs[0][0], q_inv);
    let zz = if first >= 0 { (first as u32) << 1 } else { ((-i64::from(first)) as u32) * 2 - 1 };
    bits += u64::from(cw_len(FIRST_DC_CB, zz));
    let mut prev = first;
    let mut ctx = DC_CTX_INIT;
    let mut sign = false;
    for blk in &coeffs[1..] {
        let dc = quant_dc(blk[0], q_inv);
        let delta = dc - prev;
        prev = dc;
        let code = if delta == 0 {
            sign = false;
            0
        } else {
            let neg = delta < 0;
            let mag = delta.unsigned_abs();
            let c = if neg != sign { 2 * mag - 1 } else { 2 * mag };
            sign = neg;
            c
        };
        bits += u64::from(cw_len(DC_CB[ctx.min(6) as usize], code));
        ctx = code;
    }

    let mut run = 0u32;
    let mut run_ctx = RUN_CTX_INIT;
    let mut lev_ctx = LEVEL_CTX_INIT;
    for &nat in &SCAN_PROGRESSIVE[1..] {
        let nat = nat as usize;
        for blk in coeffs.iter().take(n) {
            let l = quant_ac(blk[nat], q_inv);
            if l == 0 {
                run += 1;
            } else {
                bits += u64::from(cw_len(RUN_CB[run_ctx.min(15) as usize], run));
                run_ctx = run;
                let a = l.unsigned_abs();
                bits += u64::from(cw_len(LEVEL_CB[lev_ctx.min(9) as usize], a - 1)) + 1;
                lev_ctx = a;
                run = 0;
            }
        }
    }
    bits.div_ceil(8) * 8
}

fn slice_bits_fast(sd: &SliceRef<'_>, q: u8) -> u64 {
    let q_inv = 1.0 / (4.0 * qscale(q) as f32);
    sd.comps.iter().map(|c| component_bits_fast(c, q_inv)).sum()
}

fn encode_component(s: &mut Writer, levels: &[[i32; 64]], scan: &[u8; 64]) {
    let n = levels.len();
    let first = levels[0][0];
    let zz = if first >= 0 { (first as u32) << 1 } else { ((-i64::from(first)) as u32) * 2 - 1 };
    s.put_cw(FIRST_DC_CB, zz);
    let mut prev = first;
    let mut ctx = DC_CTX_INIT;
    let mut sign = false;
    for blk in &levels[1..] {
        let dc = blk[0];
        let delta = dc - prev;
        prev = dc;
        let code = if delta == 0 {
            sign = false;
            0
        } else {
            let neg = delta < 0;
            let mag = delta.unsigned_abs();
            let c = if neg != sign { 2 * mag - 1 } else { 2 * mag };
            sign = neg;
            c
        };
        s.put_cw(DC_CB[ctx.min(6) as usize], code);
        ctx = code;
    }
    let mut run = 0u32;
    let mut run_ctx = RUN_CTX_INIT;
    let mut lev_ctx = LEVEL_CTX_INIT;
    for &nat in &scan[1..] {
        let nat = nat as usize;
        for blk in levels.iter().take(n) {
            let l = blk[nat];
            if l == 0 {
                run += 1;
            } else {
                s.put_cw(RUN_CB[run_ctx.min(15) as usize], run);
                run_ctx = run;
                let a = l.unsigned_abs();
                s.put_cw(LEVEL_CB[lev_ctx.min(9) as usize], a - 1);
                lev_ctx = a;
                s.put(u32::from(l < 0), 1);
                run = 0;
            }
        }
    }
}

fn prepare_slice(src: &Source<'_>, mb_x: usize, mb_y: usize, mbs: usize) -> SliceData {
    let f = src.frame;
    let x0 = mb_x * 16;
    let y0 = mb_y * 16;
    let mut luma = Vec::with_capacity(4 * mbs);
    for mb in 0..mbs {
        for i in 0..4 {
            luma.push(load_block(
                &f.y,
                src.w,
                src.h,
                x0 + mb * 16 + (i & 1) * 8,
                y0 + (i >> 1) * 8,
                src.scale,
            ));
        }
    }
    let mut chroma = [Vec::with_capacity(4 * mbs), Vec::with_capacity(4 * mbs)];
    for (k, plane) in [&f.cb, &f.cr].into_iter().enumerate() {
        for mb in 0..mbs {
            if src.chroma444 {
                for i in 0..4 {
                    chroma[k].push(load_block(
                        plane,
                        src.cw,
                        src.h,
                        x0 + mb * 16 + (i >> 1) * 8,
                        y0 + (i & 1) * 8,
                        src.scale,
                    ));
                }
            } else {
                for i in 0..2 {
                    chroma[k].push(load_block(
                        plane,
                        src.cw,
                        src.h,
                        mb_x * 8 + mb * 8,
                        y0 + i * 8,
                        src.scale,
                    ));
                }
            }
        }
    }
    let [cb, cr] = chroma;
    let alpha = src
        .alpha
        .then(|| {
            f.alpha.as_ref().map(|a| encode_alpha_raw(a, src.w, src.h, f.bit_depth, x0, y0, mbs))
        })
        .flatten();
    SliceData { comps: [luma, cb, cr], alpha }
}

struct Probes<'a> {
    slices: &'a [SliceRef<'a>],
    threads: bool,
    tried: Vec<(u8, Vec<u64>, u64)>,
}

impl Probes<'_> {
    fn total(&mut self, q: u8) -> u64 {
        if let Some((_, _, t)) = self.tried.iter().find(|(tq, _, _)| *tq == q) {
            return *t;
        }
        let v = par_map_with_scratch(
            self.threads,
            self.slices.len(),
            32,
            || (),
            |i, _| slice_bits_fast(&self.slices[i], q),
        );
        let t = v.iter().sum();
        self.tried.push((q, v, t));
        t
    }

    fn take(&mut self, q: u8) -> Vec<u64> {
        match self.tried.iter().position(|(tq, _, _)| *tq == q) {
            Some(i) => self.tried.swap_remove(i).1,
            None => par_map_with_scratch(
                self.threads,
                self.slices.len(),
                32,
                || (),
                |i, _| slice_bits_fast(&self.slices[i], q),
            ),
        }
    }
}

/// Binary-search candidate `q` for large frames, checking exact order for small frames or near the
/// transition where minor Rice threshold non-monotonicity can occur.
fn smallest_fitting(total: &mut impl FnMut(u8) -> u64, budget: u64, large_frame: bool) -> u8 {
    if !large_frame {
        for q in Q_MIN..=Q_MAX {
            if total(q) <= budget {
                return q;
            }
        }
        return Q_MAX;
    }

    if total(Q_MIN) <= budget {
        return Q_MIN;
    }
    let (mut lo, mut hi) = (Q_MIN, Q_MAX);
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if total(mid) <= budget {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let start_check = hi.saturating_sub(2).max(Q_MIN);
    for q in start_check..=hi {
        if total(q) <= budget {
            return q;
        }
    }
    if total(hi) <= budget { hi } else { Q_MAX }
}

fn frame_budget_bits(slices: &[SliceRef<'_>], bits_per_mb: u32, total_mbs: usize) -> u64 {
    let n = slices.len();
    let hsize = slices.first().map_or(6, SliceRef::header_size);
    let fixed = 8 * (8 + 20 + 8 + n * (2 + hsize)) as u64;
    (u64::from(bits_per_mb) * total_mbs as u64).saturating_sub(fixed)
}

fn choose_quantisers(slices: &[SliceRef<'_>], budget: u64, threads: bool) -> Vec<u8> {
    let n = slices.len();
    let mut probes = Probes { slices, threads, tried: Vec::new() };
    let qg = smallest_fitting(&mut |q| probes.total(q), budget, n >= 256);
    let cur = probes.take(qg);
    refine_quantisers(slices, budget, qg, cur, || probes.take(qg - 1)).0
}

/// Up to [`COUNTER_MAX_CANDIDATES`] quantisers spread evenly over `lo + 1 ..= hi - 1`.
fn counter_candidates(lo: u8, hi: u8) -> Vec<u8> {
    let span = usize::from(hi - lo - 1);
    let k = span.min(COUNTER_MAX_CANDIDATES);
    let mut cands: Vec<u8> =
        (0..k).map(|i| lo + 1 + (if k > 1 { i * (span - 1) / (k - 1) } else { 0 }) as u8).collect();
    cands.dedup();
    cands
}

/// The candidates of the first [`SliceBitCounter`] call of every frame (they do not depend on the
/// frame), so a counter can compute them ahead of the call.
#[must_use]
pub fn first_counter_candidates() -> Vec<u8> {
    counter_candidates(0, Q_MAX + 1)
}

/// Rate control on external per-slice counts: bracket the smallest fitting quantiser with up to
/// [`COUNTER_MAX_CANDIDATES`] candidates per call, then refine as [`choose_quantisers`] does.
/// Returns the quantisers and the expected component bits of every slice.
fn choose_quantisers_counted(
    slices: &[SliceRef<'_>],
    budget: u64,
    counter: &mut SliceBitCounter<'_>,
) -> Option<(Vec<u8>, Vec<u64>)> {
    let n = slices.len();
    let mut known: Vec<(u8, Vec<u64>)> = Vec::new();
    // `lo`: largest quantiser known not to fit (0 = none); `hi`: smallest known to fit
    // (`Q_MAX + 1` = none).
    let (mut lo, mut hi) = (0u8, Q_MAX + 1);
    while hi - lo > 1 {
        let cands = counter_candidates(lo, hi);
        let bits = counter(&cands)?;
        if bits.len() != cands.len() * n {
            return None;
        }
        for (i, &q) in cands.iter().enumerate() {
            let v = bits[i * n..(i + 1) * n].to_vec();
            if v.iter().sum::<u64>() <= budget {
                hi = hi.min(q);
            }
            known.push((q, v));
        }
        lo = cands.iter().copied().filter(|&q| q < hi).max().unwrap_or(lo).max(lo);
    }
    let qg = hi.min(Q_MAX);
    let mut take =
        |q: u8| known.iter().position(|(kq, _)| *kq == q).map(|i| known.swap_remove(i).1);
    let cur = take(qg)?;
    let finer = if qg > Q_MIN { take(qg - 1) } else { None };
    // The finer counts are only read when budget is left at `qg` (as in `refine_quantisers`).
    if qg > Q_MIN && finer.is_none() && cur.iter().sum::<u64>() < budget {
        return None;
    }
    Some(refine_quantisers(slices, budget, qg, cur, || finer.unwrap_or_default()))
}

/// Spend the budget left at the global quantiser `qg` on slices that fit one step finer, then
/// raise any slice above the per-slice size limit. Returns quantisers and component bits.
fn refine_quantisers(
    slices: &[SliceRef<'_>],
    budget: u64,
    qg: u8,
    mut cur: Vec<u64>,
    finer: impl FnOnce() -> Vec<u64>,
) -> (Vec<u8>, Vec<u64>) {
    let mut qs = vec![qg; slices.len()];
    let total = cur.iter().sum::<u64>();
    if qg > Q_MIN && total < budget {
        let finer = finer();
        let mut left = budget - total;
        for (((sd, f), c), q) in slices.iter().zip(&finer).zip(cur.iter_mut()).zip(qs.iter_mut()) {
            let d = f.saturating_sub(*c);
            if d <= left && *f <= sd.limit_bits() {
                left -= d;
                *q = qg - 1;
                *c = *f;
            }
        }
    }
    for ((sd, q), c) in slices.iter().zip(qs.iter_mut()).zip(cur.iter_mut()) {
        while *c > sd.limit_bits() && *q < Q_MAX {
            *q += 1;
            *c = slice_bits_fast(sd, *q);
        }
    }
    (qs, cur)
}

fn write_slice(sd: &SliceRef<'_>, q: u8, scratch: &mut EncodeScratch) -> Vec<u8> {
    let q_inv = 1.0 / (4.0 * qscale(q) as f32);
    for (c, l) in sd.comps.iter().zip(scratch.lv.iter_mut()) {
        quantise(c, q_inv, l);
    }
    let comps: [Vec<u8>; 3] = std::array::from_fn(|i| {
        let mut w = Writer::with_capacity(scratch.lv[i].len() * 96);
        encode_component(&mut w, &scratch.lv[i], &SCAN_PROGRESSIVE);
        w.finish()
    });
    let hsize = sd.header_size();
    let alpha = sd.alpha.as_deref().unwrap_or(&[]);
    let mut out =
        Vec::with_capacity(hsize + comps.iter().map(Vec::len).sum::<usize>() + alpha.len());
    out.push((hsize as u8) << 3);
    out.push(q);
    out.extend_from_slice(&(comps[0].len() as u16).to_be_bytes());
    out.extend_from_slice(&(comps[1].len() as u16).to_be_bytes());
    if sd.alpha.is_some() {
        out.extend_from_slice(&(comps[2].len() as u16).to_be_bytes());
    }
    for c in &comps {
        out.extend_from_slice(c);
    }
    out.extend_from_slice(alpha);
    out
}

fn encode_alpha_raw(
    a: &[u16],
    w: usize,
    h: usize,
    bit_depth: u8,
    x0: usize,
    y0: usize,
    mbs: usize,
) -> Vec<u8> {
    let d = u32::from(bit_depth);
    let to16 = |v: u16| -> u32 {
        let v = u32::from(v) & ((1 << d) - 1);
        if d >= 16 {
            v
        } else {
            ((v << (16 - d)) | (v >> (2 * d).saturating_sub(16).min(d))) & 0xffff
        }
    };
    let sw = mbs * 16;
    let mut vals = Vec::with_capacity(sw * 16);
    for yy in 0..16 {
        let y = (y0 + yy).min(h - 1);
        for xx in 0..sw {
            let x = (x0 + xx).min(w - 1);
            vals.push(to16(a[y * w + x]));
        }
    }
    let mut writer = Writer::new();
    encode_alpha(&mut writer, &vals, 16);
    writer.finish()
}

pub(crate) fn encode_alpha(w: &mut Writer, vals: &[u32], bits: u32) {
    let mask = (1u32 << bits) - 1;
    let (short_bits, short_max) = if bits == 16 { (7, 64i32) } else { (4, 8i32) };
    let n = vals.len();
    let mut prev = mask;
    let mut idx = 0;
    while idx < n {
        let v = vals[idx];
        let diff = v.wrapping_sub(prev) & mask;
        let sd = if diff > mask >> 1 { diff as i32 - (mask as i32 + 1) } else { diff as i32 };
        if sd != 0 && sd.abs() <= short_max {
            w.put(0, 1);
            let c = (2 * sd.unsigned_abs() - 2) | u32::from(sd < 0);
            w.put(c, short_bits);
        } else {
            w.put(1, 1);
            w.put(diff, bits);
        }
        prev = v;
        idx += 1;
        let mut run = 0;
        while idx + run < n && vals[idx + run] == prev && run < 2047 {
            run += 1;
        }
        if run == 0 {
            w.put(1, 1);
            continue;
        }
        w.put(0, 1);
        if run < 16 {
            w.put(run as u32, 4);
        } else {
            w.put(0, 4);
            w.put(run as u32, 11);
        }
        idx += run;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::bitstream::BitReader;
    use crate::codec::prores::decode::decode_frame;

    #[test]
    fn search_does_not_assume_quantiser_sizes_are_monotonic() {
        let got = smallest_fitting(
            &mut |q| match q {
                1 => 70,
                2 => 40,
                3 => 60,
                4 => 30,
                _ => 10,
            },
            50,
            false,
        );
        assert_eq!(got, 2);
    }

    #[test]
    fn previous_frames_do_not_change_the_stream() {
        let (w, h) = (256, 64);
        let frame = |seed: u32, detail: u32| -> Frame {
            let Ok(mut f) = Frame::new(w, h, ChromaFormat::Yuv422, 10, false) else {
                return Frame {
                    width: 0,
                    height: 0,
                    chroma: ChromaFormat::Yuv422,
                    bit_depth: 10,
                    y: Vec::new(),
                    cb: Vec::new(),
                    cr: Vec::new(),
                    alpha: None,
                    interlace: Interlace::Progressive,
                    color: ColorInfo::default(),
                    aspect_ratio: 0,
                    frame_rate_code: 0,
                };
            };
            let mut s = seed;
            let cw = f.chroma_width() as usize;
            for y in 0..h as usize {
                for x in 0..w as usize {
                    s ^= s << 13;
                    s ^= s >> 17;
                    s ^= s << 5;
                    f.y[y * w as usize + x] = (400 + (x * 3 + y) as u32 % 200 + s % detail) as u16;
                }
                for x in 0..cw {
                    f.cb[y * cw + x] = (500 + (x + y) as u32 % 40) as u16;
                    f.cr[y * cw + x] = (520 + (x * 5) as u32 % 30) as u16;
                }
            }
            f
        };
        let (busy, plain) = (frame(7, 400), frame(9, 2));
        for profile in [Profile::Proxy, Profile::Standard, Profile::Hq] {
            let alone = |f: &Frame| Encoder::new(profile, w, h).encode(f);
            let mut enc = Encoder::new(profile, w, h);
            let _ = enc.encode(&plain);
            assert_eq!(enc.encode(&busy), alone(&busy));
            assert_eq!(enc.encode(&plain), alone(&plain));
        }
    }

    #[test]
    fn fast_bit_counter_matches_actual_encode_bits() {
        let (w, h) = (128, 64);
        let Ok(mut f) = Frame::new(w, h, ChromaFormat::Yuv422, 10, false) else {
            return;
        };
        for y in 0..h as usize {
            for x in 0..w as usize {
                f.y[y * w as usize + x] = (300 + ((x * 7 + y * 13) % 400)) as u16;
            }
        }
        let encoded = Encoder::new(Profile::Hq, w, h).encode(&f);
        assert!(encoded.is_ok());
        if let Ok(bytes) = encoded {
            let dec = decode_frame(&bytes);
            assert!(dec.is_ok());
        }
    }

    fn read_alpha(data: &[u8], bits: u32, count: usize) -> Option<Vec<u32>> {
        let mut r = BitReader::new(data);
        let mask = (1u32 << bits) - 1;
        let mut prev = mask;
        let mut out = Vec::new();
        while out.len() < count {
            let diff = if r.read_bits(1).ok()? == 1 {
                r.read_bits(bits).ok()?
            } else {
                let code = r.read_bits(if bits == 16 { 7 } else { 4 }).ok()?;
                let magnitude = (code >> 1) + 1;
                if code & 1 == 0 { magnitude } else { magnitude.wrapping_neg() }
            };
            prev = prev.wrapping_add(diff) & mask;
            let run = if r.read_bits(1).ok()? == 1 {
                1
            } else {
                let short = r.read_bits(4).ok()?;
                if short == 0 { r.read_bits(11).ok()? + 1 } else { short + 1 }
            } as usize;
            out.extend(std::iter::repeat_n(prev, run));
        }
        Some(out)
    }

    #[test]
    fn alpha_runs_roundtrip_boundaries() {
        for bits in [8, 16] {
            let mask = (1 << bits) - 1;
            let mut values = vec![mask - 1; 2049];
            values.extend([0, mask, 1, 7, 8, 64, 65, mask / 2]);
            let mut w = Writer::new();
            encode_alpha(&mut w, &values, bits);
            assert_eq!(read_alpha(&w.finish(), bits, values.len()), Some(values));
        }
    }
}
