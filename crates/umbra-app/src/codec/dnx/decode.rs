//! Origin: storytold/craft-libs (commit f9bc79a98c309c908380f4b75015384ba6ccc324)
//!   crates/video/src/dnx/decode.rs
//!   Licence: MIT OR Apache-2.0.
//!
//! VC-3 (DNxHD / DNxHR) decoding with CPU IDCT twin and T4 entropy-only stage feeding GPU
//! `dnx_dequant.wgsl` + `idct8x8.wgsl` (`M2-13`).

use crate::codec::dct::idct8x8;
use crate::codec::t4_pool::{join_result, par_for_each_mut_with_scratch};

use super::bits::Reader;
use super::header::{self, FieldCode, FrameHeader, SCAN_INDEX_OFFSET};
use super::tables::{AMP_EOB, AMP_FINDEX, AMP_FRUN, CidInfo, VlcSet, ZIGZAG, cid_info, vlc};
use super::{ChromaFormat, ColorInterpretation, ColorVolume, Error, Frame, Interlace, Result};

const DEFAULT_MAX_DECODED_PLANE_BYTES: usize = 256 * 1024 * 1024;

fn check_decoded_plane_budget(total_samples: usize, maximum_bytes: usize) -> Result<()> {
    let bytes = total_samples
        .checked_mul(std::mem::size_of::<u16>())
        .ok_or(Error::Invalid("plane size overflow"))?;
    if bytes > maximum_bytes {
        return Err(Error::Invalid("frame exceeds decoded memory budget"));
    }
    Ok(())
}

/// Decoder options.
#[derive(Debug, Clone, Copy)]
pub struct DecodeOptions {
    pub threads: bool,
    pub spec_dequant: bool,
    pub color_interpretation: ColorInterpretation,
    pub max_decoded_plane_bytes: usize,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        Self {
            threads: true,
            spec_dequant: false,
            color_interpretation: ColorInterpretation::FfmpegCompatible,
            max_decoded_plane_bytes: DEFAULT_MAX_DECODED_PLANE_BYTES,
        }
    }
}

/// Per-block destination + dequant metadata emitted by [`decode_frame_entropy`].
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct DnxGpuBlockMeta {
    /// `qsf` in `[0..11]`, `is_chroma` in bit `16`, `cid_weight_set_and_p` metadata in `[17..31]`.
    pub qsf_and_flags: u32,
    /// `plane` (`0..=2`) in `[0..7]`, `row_step` in `[8..15]`, `chroma_and_flags` in `[16..23]`.
    pub plane_and_il: u32,
    /// Top-left pixel X in the destination plane (multiple of 8).
    pub x0: u32,
    /// Top-left frame row Y for pixel line `y = 0` of this block.
    pub y0: u32,
}

/// Entropy-decoded VC-3 coding unit(s) ready for GPU `dnx_dequant.wgsl` + `idct8x8.wgsl`.
#[derive(Debug)]
pub struct DnxEntropyData {
    pub header: FrameHeader,
    pub width: u32,
    pub height: u32,
    pub chroma: ChromaFormat,
    pub rgb: bool,
    pub ycbcr_all_acf: bool,
    pub bit_depth: u8,
    pub p: u32,
    pub spec_dequant: bool,
    pub weights: [[u32; 64]; 2],
    pub total_blocks: usize,
    /// Two signed `i16` raster-order levels packed per `u32`, `32` `u32` words per block.
    pub packed_levels: Vec<u32>,
    pub blocks: Vec<DnxGpuBlockMeta>,
    /// Optional lossless/DCT alpha decoded on T4 when present (`None` when `header.alpha == false`).
    pub alpha: Option<Vec<u16>>,
    /// Per-macroblock ACF flags for mixed RGB frames that need post-IDCT Y'CbCr->RGB conversion.
    pub mixed_acf: Option<Vec<bool>>,
    pub needs_cpu_fallback: bool,
}

pub fn probe(data: &[u8]) -> Result<FrameHeader> {
    header::parse(data)
}

pub fn decode_frame(data: &[u8]) -> Result<Frame> {
    decode_frame_with(data, &DecodeOptions::default())
}

pub fn decode_frame_with(data: &[u8], opts: &DecodeOptions) -> Result<Frame> {
    let h1 = header::parse(data)?;
    let field_coded = h1.interlaced && !h1.frame_encoding;
    if !field_coded {
        let planes = decode_unit(&h1, data, opts)?;
        let mut f = Frame::new_like(&h1, h1.width, h1.lines);
        f.rgb = h1.rgb_planes_with(opts.color_interpretation);
        f.interlace = if h1.interlaced { Interlace::TopFieldFirst } else { Interlace::Progressive };
        planes.copy_into(&mut f, 0, 1);
        return Ok(f);
    }
    let off = second_unit_offset(&h1, data)?;
    let h2 = header::parse(&data[off..])?;
    if h2.cid != h1.cid
        || h2.width != h1.width
        || h2.lines != h1.lines
        || h2.chroma != h1.chroma
        || h2.alpha != h1.alpha
        || h2.bit_depth != h1.bit_depth
        || h2.rgb != h1.rgb
        || h2.frame_encoding != h1.frame_encoding
        || h2.interlaced != h1.interlaced
        || !matches!(
            (h1.field, h2.field),
            (FieldCode::Field1, FieldCode::Field2) | (FieldCode::Field2, FieldCode::Field1)
        )
    {
        return Err(Error::Invalid("field coding units differ"));
    }
    let (p1, p2) = join_result(
        opts.threads,
        || decode_unit(&h1, &data[..off], opts),
        || decode_unit(&h2, &data[off..], opts),
    )?;
    let (mut top, mut bottom) = if h1.field == FieldCode::Field2 { (p2, p1) } else { (p1, p2) };
    unify_field_color(&mut top, &mut bottom, h1.color_volume == ColorVolume::OutOfBand)?;
    let mut f = Frame::new_like(&h1, h1.width, h1.lines * 2);
    f.rgb = h1.rgb_planes_with(opts.color_interpretation);
    f.interlace = field_interlace(h1.field);
    top.copy_into(&mut f, 0, 2);
    bottom.copy_into(&mut f, 1, 2);
    Ok(f)
}

/// T4 entropy-only DNxHD/DNxHR decode for GPU `dnx_dequant.wgsl` + `idct8x8.wgsl`.
pub fn decode_frame_entropy(data: &[u8], opts: &DecodeOptions) -> Result<DnxEntropyData> {
    let h1 = header::parse(data)?;
    let field_coded = h1.interlaced && !h1.frame_encoding;
    let info = cid_info(h1.cid).ok_or(Error::UnknownCid(h1.cid))?;
    let mut out = DnxEntropyData {
        header: h1.clone(),
        width: h1.width,
        height: if field_coded { h1.lines * 2 } else { h1.lines },
        chroma: h1.chroma,
        rgb: h1.rgb_planes_with(opts.color_interpretation),
        ycbcr_all_acf: false,
        bit_depth: h1.bit_depth,
        p: info.p,
        spec_dequant: opts.spec_dequant,
        weights: pack_weights_u32(info.weights),
        total_blocks: 0,
        packed_levels: Vec::new(),
        blocks: Vec::new(),
        alpha: None,
        mixed_acf: None,
        needs_cpu_fallback: field_coded
            || h1.alpha
            || h1.rgb_planes_with(opts.color_interpretation),
    };
    decode_frame_entropy_into(data, opts, &mut out)?;
    Ok(out)
}

struct EntropyRowSlice<'a> {
    row: usize,
    st: usize,
    end: usize,
    levels: &'a mut [u32],
    metas: &'a mut [DnxGpuBlockMeta],
    overflow: bool,
}

/// Reuse `out` buffers for zero-per-frame-allocation progressive YCbCr DNx entropy decode.
pub fn decode_frame_entropy_into(
    data: &[u8],
    opts: &DecodeOptions,
    out: &mut DnxEntropyData,
) -> Result<()> {
    let h1 = header::parse(data)?;
    let field_coded = h1.interlaced && !h1.frame_encoding;
    let info = cid_info(h1.cid).ok_or(Error::UnknownCid(h1.cid))?;
    let rgb = h1.rgb_planes_with(opts.color_interpretation);

    out.header = h1.clone();
    out.width = h1.width;
    out.height = if field_coded { h1.lines * 2 } else { h1.lines };
    out.chroma = h1.chroma;
    out.rgb = rgb;
    out.ycbcr_all_acf = false;
    out.bit_depth = h1.bit_depth;
    out.p = info.p;
    out.spec_dequant = opts.spec_dequant;
    out.weights = pack_weights_u32(info.weights);
    out.alpha = None;
    out.mixed_acf = None;

    if field_coded || h1.alpha || rgb {
        out.needs_cpu_fallback = true;
        out.total_blocks = 0;
        out.packed_levels.clear();
        out.blocks.clear();
        return Ok(());
    }

    if let Some(sz) = h1.coding_unit_size() {
        let sz = sz as usize;
        if data.len() < sz {
            return Err(Error::Truncated);
        }
        if !h1.crc && data[sz - 4..sz] != header::EOF_SIGNATURE {
            return Err(Error::Invalid("invalid EOF signature"));
        }
    }

    let nw = h1.mb_width() as usize;
    let ns = h1.mb_rows as usize;
    let (layout, cmb): (&'static [BlockPos], (usize, usize)) = match h1.chroma {
        ChromaFormat::Yuv422 => (&LAYOUT_422, (8, 16)),
        ChromaFormat::Yuv420 => (&LAYOUT_420, (8, 8)),
        ChromaFormat::Yuv444 => (&LAYOUT_444, (16, 16)),
    };
    let nblk = layout.len();
    let total_blocks = ns * nw * nblk;
    let strides = [nw * 16, nw * cmb.0, nw * cmb.0, nw * 16];
    let total_samples = strides[0] * 16 * ns + strides[1] * cmb.1 * ns * 2;
    check_decoded_plane_budget(total_samples, opts.max_decoded_plane_bytes)?;

    let hs = h1.header_size as usize;
    let mut starts = Vec::with_capacity(ns);
    for s in 0..ns {
        let o = SCAN_INDEX_OFFSET + 4 * s;
        let idx = u32::from_be_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]) as usize;
        let st = hs.checked_add(idx).filter(|&v| v < data.len()).ok_or(Error::Truncated)?;
        starts.push(st);
    }
    if starts.windows(2).any(|w| w[1] <= w[0]) {
        return Err(Error::Invalid("macroblock scan line offsets are not increasing"));
    }

    let p_bits = if h1.bit_depth == 8 { 4 } else { 6 };
    let row_blocks = nw * nblk;
    out.total_blocks = total_blocks;
    out.packed_levels.resize(total_blocks * 32, 0u32);
    out.blocks.resize(total_blocks, DnxGpuBlockMeta::default());
    out.needs_cpu_fallback = false;

    let vlc_set = vlc(info.vlc);
    let mff_cid = info.cid == 1260;
    let mb_size = [(16usize, 16usize), cmb, cmb];

    let row_len = row_blocks * 32;
    let mut row_slices: Vec<EntropyRowSlice<'_>> = out
        .packed_levels
        .chunks_mut(row_len)
        .zip(out.blocks.chunks_mut(row_blocks))
        .enumerate()
        .map(|(s, (lv, mt))| {
            let st = starts[s];
            let end = starts.get(s + 1).copied().unwrap_or(data.len());
            EntropyRowSlice { row: s, st, end, levels: lv, metas: mt, overflow: false }
        })
        .collect();

    par_for_each_mut_with_scratch(
        opts.threads,
        &mut row_slices,
        || (),
        |row_idx, item, _| {
            item.levels.fill(0);
            let row_data = &data[item.st..item.end];
            let mut r = Reader::new(row_data);
            let mut pred = [0i32; 3];
            let mut blk_cursor = 0usize;
            for mb in 0..nw {
                let (qsf, _flag, mff) = if mff_cid {
                    let m = r.read(1) == 1;
                    (r.read(10), r.read(1) == 1, m)
                } else {
                    (r.read(11), r.read(1) == 1, false)
                };
                if mff && h1.chroma == ChromaFormat::Yuv420 {
                    return Err(Error::Invalid("MFF field coding is invalid for 4:2:0"));
                }
                for &(plane, xo, yo) in layout {
                    let comp = plane as usize;
                    let woff = blk_cursor * 32;
                    let ov = decode_block_packed_i16(
                        vlc_set,
                        p_bits,
                        &mut r,
                        &mut pred[comp],
                        &mut item.levels[woff..woff + 32],
                    )?;
                    item.overflow |= ov;
                    let is_chroma = u32::from(comp != 0);
                    let row_step = if mff { 2u32 } else { 1u32 };
                    let y_in_mb = if mff { u32::from(yo / 8) } else { u32::from(yo) };
                    item.metas[blk_cursor] = DnxGpuBlockMeta {
                        qsf_and_flags: (qsf & 0x7ff) | (is_chroma << 16),
                        plane_and_il: (comp as u32) | (row_step << 8),
                        x0: (mb * mb_size[comp].0 + xo as usize) as u32,
                        y0: (item.row * mb_size[comp].1) as u32 + y_in_mb,
                    };
                    blk_cursor += 1;
                }
                if r.overrun() {
                    return Err(Error::Row(row_idx));
                }
            }
            Ok(())
        },
    )?;

    if row_slices.iter().any(|r| r.overflow) {
        out.needs_cpu_fallback = true;
    }
    Ok(())
}

fn pack_weights_u32(w: &[[u8; 63]; 2]) -> [[u32; 64]; 2] {
    let mut out = [[0u32; 64]; 2];
    for c in 0..2 {
        for i in 0..63 {
            out[c][i + 1] = u32::from(w[c][i]);
        }
    }
    out
}

#[inline]
fn set_dnx_packed_coeff(block_words: &mut [u32], raster_idx: usize, val: i32) -> bool {
    let Ok(v16) = i16::try_from(val) else {
        return true;
    };
    let w_idx = raster_idx >> 1;
    let shift = (raster_idx & 1) * 16;
    let mask = 0xffffu32 << shift;
    block_words[w_idx] = (block_words[w_idx] & !mask) | (u32::from(v16 as u16) << shift);
    false
}

fn decode_block_packed_i16(
    v: &VlcSet,
    p_bits: u32,
    r: &mut Reader<'_>,
    pred: &mut i32,
    block_words: &mut [u32],
) -> Result<bool> {
    let mut overflow = false;
    let eta = r.vlc(&v.dc);
    let eps = if eta == 0 {
        0
    } else {
        let rho = r.read(eta) as i32;
        if rho >= (1 << (eta - 1)) { rho } else { rho + 1 - (1 << eta) }
    };
    let dc = pred.wrapping_add(eps);
    *pred = dc;
    overflow |= set_dnx_packed_coeff(block_words, 0, dc);

    let mut pos = 0usize;
    loop {
        let s = r.vlc(&v.amp);
        if s & AMP_EOB != 0 {
            break;
        }
        let neg = r.read(1) == 1;
        let mut a = (s & 0xff) as i32;
        if s & AMP_FINDEX != 0 {
            a += (r.read(p_bits) * 64) as i32;
        }
        pos += 1;
        if s & AMP_FRUN != 0 {
            pos += r.vlc(&v.run) as usize;
        }
        if pos > 63 {
            return Err(Error::Row(0));
        }
        let z = ZIGZAG[pos] as usize;
        let signed_amp = if neg { -a } else { a };
        overflow |= set_dnx_packed_coeff(block_words, z, signed_amp);
    }
    Ok(overflow)
}

fn unify_field_color(
    top: &mut CodedPlanes,
    bottom: &mut CodedPlanes,
    out_of_band: bool,
) -> Result<()> {
    if top.ycbcr == bottom.ycbcr {
        return Ok(());
    }
    if out_of_band {
        return Err(Error::Invalid(
            "mixed-ACF frames with OutOfBand color volume are not supported",
        ));
    }
    top.convert_to_rgb();
    bottom.convert_to_rgb();
    Ok(())
}

fn second_unit_offset(h: &FrameHeader, data: &[u8]) -> Result<usize> {
    if let Some(sz) = h.coding_unit_size() {
        let sz = sz as usize;
        if data.len() >= sz + 0x280 && data[sz..sz + 4] == data[0..4] && data[sz + 4] == data[4] {
            return Ok(sz);
        }
    }
    let prefix = &data[0..5];
    let mut start = h.header_size as usize;
    while let Some(relative) =
        data.get(start..).and_then(|tail| tail.windows(5).position(|w| w == prefix))
    {
        let candidate = start + relative;
        if header::parse(&data[candidate..]).is_ok() {
            return Ok(candidate);
        }
        start = candidate + 1;
    }
    Err(Error::Invalid("second field coding unit not found"))
}

fn field_interlace(first: FieldCode) -> Interlace {
    if first == FieldCode::Field2 { Interlace::BottomFieldFirst } else { Interlace::TopFieldFirst }
}

struct CodedPlanes {
    planes: [Vec<u16>; 4],
    strides: [usize; 4],
    ycbcr: bool,
    color: ColorCtx,
}

impl CodedPlanes {
    fn convert_to_rgb(&mut self) {
        if !self.ycbcr {
            return;
        }
        let band = self.strides[0] * 16;
        let mbs = self.strides[0] / 16;
        let [py, pcb, pcr, _] = &mut self.planes;
        for ((y, cb), cr) in py.chunks_mut(band).zip(pcb.chunks_mut(band)).zip(pcr.chunks_mut(band))
        {
            for mb in 0..mbs {
                convert_mb_to_rgb(self.color, [&mut *y, &mut *cb, &mut *cr], mb);
            }
        }
        self.ycbcr = false;
    }

    fn copy_into(&self, f: &mut Frame, first: usize, step: usize) {
        if self.ycbcr {
            f.rgb = false;
        }
        let cw = f.chroma_width() as usize;
        let w = f.width as usize;
        let ch = f.chroma_height() as usize;
        let h = f.height as usize;
        let mut targets: Vec<(&mut Vec<u16>, usize, usize, usize, usize)> = vec![
            (&mut f.y, w, h, first, 0),
            (&mut f.cb, cw, ch, first, 1),
            (&mut f.cr, cw, ch, first, 2),
        ];
        if let Some(a) = f.alpha.as_mut() {
            targets.push((a, w, h, first, 3));
        }
        for (dst, pw, ph, first, pi) in targets {
            let src = &self.planes[pi];
            let ss = self.strides[pi];
            let mut line = 0;
            let mut y = first;
            while y < ph {
                let s = &src[line * ss..line * ss + pw];
                dst[y * pw..y * pw + pw].copy_from_slice(s);
                line += 1;
                y += step;
            }
        }
    }
}

type BlockPos = (u8, u8, u8);

const LAYOUT_422: [BlockPos; 8] =
    [(0, 0, 0), (0, 8, 0), (1, 0, 0), (2, 0, 0), (0, 0, 8), (0, 8, 8), (1, 0, 8), (2, 0, 8)];
const LAYOUT_420: [BlockPos; 6] =
    [(0, 0, 0), (0, 8, 0), (1, 0, 0), (2, 0, 0), (0, 0, 8), (0, 8, 8)];
const LAYOUT_444: [BlockPos; 12] = [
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
];
const LAYOUT_ALPHA: [BlockPos; 4] = [(3, 0, 0), (3, 8, 0), (3, 0, 8), (3, 8, 8)];

struct Ctx<'a> {
    h: &'a FrameHeader,
    info: &'static CidInfo,
    vlc: &'static VlcSet,
    nw: usize,
    layout: &'static [BlockPos],
    mb_size: [(usize, usize); 4],
    strides: [usize; 4],
    p_bits: u32,
    p_shift: u32,
    p_half: u32,
    spec_dequant: bool,
    inv_4p: f32,
    scale: f32,
    mid: f32,
    max: f32,
}

fn decode_unit(h: &FrameHeader, data: &[u8], opts: &DecodeOptions) -> Result<CodedPlanes> {
    if let Some(sz) = h.coding_unit_size() {
        let sz = sz as usize;
        if data.len() < sz {
            return Err(Error::Truncated);
        }
        if !h.crc && data[sz - 4..sz] != header::EOF_SIGNATURE {
            return Err(Error::Invalid("invalid EOF signature"));
        }
    }
    let info = cid_info(h.cid).ok_or(Error::UnknownCid(h.cid))?;
    let nw = h.mb_width() as usize;
    let ns = h.mb_rows as usize;
    let rgb = h.rgb_planes_with(opts.color_interpretation);
    let (layout, cmb): (&'static [BlockPos], (usize, usize)) = match h.chroma {
        ChromaFormat::Yuv422 => (&LAYOUT_422, (8, 16)),
        ChromaFormat::Yuv420 => (&LAYOUT_420, (8, 8)),
        ChromaFormat::Yuv444 => (&LAYOUT_444, (16, 16)),
    };
    let mb_size = [(16, 16), cmb, cmb, (16, 16)];
    let strides = [nw * 16, nw * cmb.0, nw * cmb.0, nw * 16];
    let ctx = Ctx {
        h,
        info,
        vlc: vlc(info.vlc),
        nw,
        layout,
        mb_size,
        strides,
        p_bits: if h.bit_depth == 8 { 4 } else { 6 },
        p_shift: info.p.trailing_zeros(),
        p_half: info.p / 2,
        spec_dequant: opts.spec_dequant,
        inv_4p: 1.0 / (4 * info.p) as f32,
        scale: if h.bit_depth == 12 { 4.0 } else { 1.0 },
        mid: (1u32 << (h.bit_depth - 1)) as f32,
        max: ((1u32 << h.bit_depth) - 1) as f32,
    };
    let hs = h.header_size as usize;
    let mut starts = Vec::with_capacity(ns);
    for s in 0..ns {
        let o = SCAN_INDEX_OFFSET + 4 * s;
        let idx = u32::from_be_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]) as usize;
        let st = hs.checked_add(idx).filter(|&v| v < data.len()).ok_or(Error::Truncated)?;
        starts.push(st);
    }
    if starts.windows(2).any(|w| w[1] <= w[0]) {
        return Err(Error::Invalid("macroblock scan line offsets are not increasing"));
    }
    let ranges: Vec<(usize, usize)> = (0..ns)
        .map(|s| {
            let st = starts[s];
            let end = starts.get(s + 1).copied().unwrap_or(data.len());
            (st, end)
        })
        .collect();

    let alpha = h.alpha;
    let y_len = strides[0]
        .checked_mul(16)
        .and_then(|v| v.checked_mul(ns))
        .ok_or(Error::Invalid("plane dimension overflow"))?;
    let cb_len = strides[1]
        .checked_mul(cmb.1)
        .and_then(|v| v.checked_mul(ns))
        .ok_or(Error::Invalid("plane dimension overflow"))?;
    let cr_len = strides[2]
        .checked_mul(cmb.1)
        .and_then(|v| v.checked_mul(ns))
        .ok_or(Error::Invalid("plane dimension overflow"))?;
    let a_len = if alpha {
        strides[3]
            .checked_mul(16)
            .and_then(|v| v.checked_mul(ns))
            .ok_or(Error::Invalid("plane dimension overflow"))?
    } else {
        0
    };
    let total_samples = y_len
        .checked_add(cb_len)
        .and_then(|v| v.checked_add(cr_len))
        .and_then(|v| v.checked_add(a_len))
        .ok_or(Error::Invalid("plane size overflow"))?;
    check_decoded_plane_budget(total_samples, opts.max_decoded_plane_bytes)?;
    let mut planes: [Vec<u16>; 4] = [
        vec![0; y_len],
        vec![0; cb_len],
        vec![0; cr_len],
        if alpha { vec![0; a_len] } else { Vec::new() },
    ];
    let [py, pcb, pcr, pa] = &mut planes;
    let band = [strides[0] * 16, strides[1] * cmb.1, strides[2] * cmb.1, strides[3] * 16];
    let mut alpha_bands: Vec<&mut [u16]> = if alpha {
        pa.chunks_mut(band[3]).collect()
    } else {
        (0..ns).map(|_| &mut [][..]).collect()
    };
    struct DecodeRowTarget<'a> {
        row: usize,
        y: &'a mut [u16],
        cb: &'a mut [u16],
        cr: &'a mut [u16],
        a: &'a mut [u16],
        acf: &'a mut Vec<bool>,
    }

    let mut acf: Vec<Vec<bool>> = vec![Vec::new(); ns];
    let mut row_jobs: Vec<DecodeRowTarget<'_>> = py
        .chunks_mut(band[0])
        .zip(pcb.chunks_mut(band[1]))
        .zip(pcr.chunks_mut(band[2]))
        .zip(alpha_bands.drain(..))
        .zip(acf.iter_mut())
        .enumerate()
        .map(|(i, ((((y, cb), cr), a), acf_slot))| DecodeRowTarget {
            row: i,
            y,
            cb,
            cr,
            a,
            acf: acf_slot,
        })
        .collect();

    par_for_each_mut_with_scratch(
        opts.threads,
        &mut row_jobs,
        || (),
        |_, job, _| {
            let (st, end) = ranges[job.row];
            *job.acf = decode_row(&ctx, &data[st..end], [job.y, job.cb, job.cr, job.a], rgb)
                .map_err(|e| match e {
                    Error::Row(_) => Error::Row(job.row),
                    other => other,
                })?;
            Ok(())
        },
    )?;

    let n_acf: usize = acf.iter().map(|r| r.iter().filter(|&&a| a).count()).sum();
    let ycbcr = rgb && n_acf == nw * ns;
    if rgb && n_acf > 0 && !ycbcr {
        if h.color_volume == ColorVolume::OutOfBand {
            return Err(Error::Invalid(
                "mixed-ACF frames with OutOfBand color volume are not supported",
            ));
        }
        let [py, pcb, pcr, _] = &mut planes;
        for (s, row) in acf.iter().enumerate() {
            for (mb, &a) in row.iter().enumerate() {
                if a {
                    let o = s * band[0];
                    convert_mb_to_rgb(
                        ColorCtx::of(&ctx),
                        [
                            &mut py[o..o + band[0]],
                            &mut pcb[o..o + band[0]],
                            &mut pcr[o..o + band[0]],
                        ],
                        mb,
                    );
                }
            }
        }
    }
    Ok(CodedPlanes { planes, strides, ycbcr, color: ColorCtx::of(&ctx) })
}

fn decode_row(ctx: &Ctx<'_>, data: &[u8], bands: [&mut [u16]; 4], rgb: bool) -> Result<Vec<bool>> {
    let h = ctx.h;
    let mut r = Reader::new(data);
    let mut pred = [0i32; 7];
    let mff_cid = ctx.info.cid == 1260;
    let mut block = [0f32; 64];
    let mut acfs = Vec::new();
    for mb in 0..ctx.nw {
        let (qsf, flag, mff) = if mff_cid {
            let mff = r.read(1) == 1;
            (r.read(10), r.read(1) == 1, mff)
        } else {
            (r.read(11), r.read(1) == 1, false)
        };
        if mff && h.chroma == ChromaFormat::Yuv420 {
            return Err(Error::Invalid("MFF field coding is invalid for 4:2:0"));
        }
        let acf = rgb && flag;
        let wq = scaled_weights(ctx.info.weights, qsf);
        for &(plane, xo, yo) in ctx.layout {
            let comp = plane as usize;
            let slot = if rgb && !acf { 3 + comp } else { comp };
            let w = &wq[usize::from(comp != 0)];
            decode_block(ctx, &mut r, &mut pred[slot], w, &mut block)?;
            store(
                ctx,
                bands[comp],
                BlockPosition {
                    plane: comp,
                    macroblock: mb,
                    x_offset: xo as usize,
                    y_offset: yo as usize,
                    field: mff,
                },
                &mut block,
            );
        }
        if rgb {
            acfs.push(acf);
        }
        if r.overrun() {
            return Err(Error::Row(0));
        }
    }
    if h.alpha {
        if h.lossless_alpha {
            for mb in 0..ctx.nw {
                decode_rle_alpha(ctx, &mut r, bands[3], mb)?;
            }
        } else {
            for mb in 0..ctx.nw {
                let qsf = if mff_cid {
                    r.read(1);
                    let q = r.read(10);
                    r.read(1);
                    q
                } else {
                    let q = r.read(11);
                    r.read(1);
                    q
                };
                let wq = scaled_weights(ctx.info.weights, qsf);
                for &(plane, xo, yo) in &LAYOUT_ALPHA {
                    decode_block(ctx, &mut r, &mut pred[6], &wq[0], &mut block)?;
                    store(
                        ctx,
                        bands[3],
                        BlockPosition {
                            plane: plane as usize,
                            macroblock: mb,
                            x_offset: xo as usize,
                            y_offset: yo as usize,
                            field: false,
                        },
                        &mut block,
                    );
                }
            }
        }
        if r.overrun() {
            return Err(Error::Row(0));
        }
    }
    Ok(acfs)
}

#[inline]
fn scaled_weights(w: &[[u8; 63]; 2], qsf: u32) -> [[(u32, u32); 64]; 2] {
    let mut out = [[(0u32, 0u32); 64]; 2];
    for c in 0..2 {
        for i in 0..63 {
            let wi = u32::from(w[c][i]);
            out[c][i + 1] = (wi * qsf, wi);
        }
    }
    out
}

#[inline]
fn decode_block(
    ctx: &Ctx<'_>,
    r: &mut Reader<'_>,
    pred: &mut i32,
    wq: &[(u32, u32); 64],
    block: &mut [f32; 64],
) -> Result<()> {
    let v = ctx.vlc;
    *block = [0.0; 64];
    let eta = r.vlc(&v.dc);
    let eps = if eta == 0 {
        0
    } else {
        let rho = r.read(eta) as i32;
        if rho >= (1 << (eta - 1)) { rho } else { rho + 1 - (1 << eta) }
    };
    let dc = pred.wrapping_add(eps);
    *pred = dc;
    block[0] = dc as f32;
    let mut pos = 0usize;
    loop {
        let s = r.vlc(&v.amp);
        if s & AMP_EOB != 0 {
            break;
        }
        let neg = r.read(1) == 1;
        let mut a = s & 0xff;
        if s & AMP_FINDEX != 0 {
            a += r.read(ctx.p_bits) * 64;
        }
        pos += 1;
        if s & AMP_FRUN != 0 {
            pos += r.vlc(&v.run) as usize;
        }
        if pos > 63 {
            return Err(Error::Row(0));
        }
        let z = ZIGZAG[pos] as usize;
        let (wqs, w) = wq[z];
        let mag = if ctx.spec_dequant {
            let add = if w != ctx.info.p { ctx.p_half } else { 0 };
            ((u64::from(a) * u64::from(wqs) + u64::from(wqs >> 1) + u64::from(add)) >> ctx.p_shift)
                as f32
        } else {
            ((4 * u64::from(a) + 3) * u64::from(wqs)) as f32 * ctx.inv_4p
        };
        block[z] = if neg { -mag } else { mag };
    }
    Ok(())
}

struct BlockPosition {
    plane: usize,
    macroblock: usize,
    x_offset: usize,
    y_offset: usize,
    field: bool,
}

#[inline]
fn store(ctx: &Ctx<'_>, band: &mut [u16], position: BlockPosition, block: &mut [f32; 64]) {
    idct8x8(block);
    let BlockPosition { plane, macroblock, x_offset, y_offset, field } = position;
    let stride = ctx.strides[plane];
    let x0 = macroblock * ctx.mb_size[plane].0 + x_offset;
    let (first, step) = if field { (y_offset / 8, 2) } else { (y_offset, 1) };
    let (scale, mid, max) = (ctx.scale, ctx.mid + 0.5, ctx.max);
    for j in 0..8 {
        let row = &mut band[(first + j * step) * stride + x0..][..8];
        let src = &block[j * 8..j * 8 + 8];
        for (dst, &s) in row.iter_mut().zip(src.iter()) {
            *dst = (s * scale + mid).floor().clamp(0.0, max) as u16;
        }
    }
}

#[derive(Clone, Copy)]
struct ColorCtx {
    stride: usize,
    bit_depth: u8,
    max: f32,
}

impl ColorCtx {
    fn of(ctx: &Ctx<'_>) -> Self {
        Self { stride: ctx.strides[0], bit_depth: ctx.h.bit_depth, max: ctx.max }
    }
}

fn convert_mb_to_rgb(ctx: ColorCtx, bands: [&mut [u16]; 3], mb: usize) {
    let stride = ctx.stride;
    let s = (1u32 << (ctx.bit_depth - 8)) as f32;
    let (kr, kb) = (0.2126f32, 0.0722f32);
    let kg = 1.0 - kr - kb;
    let c = 219.0 / 224.0;
    for y in 0..16 {
        for x in 0..16 {
            let i = y * stride + mb * 16 + x;
            let yy = f32::from(bands[0][i]);
            let cb = f32::from(bands[1][i]) - 128.0 * s;
            let cr = f32::from(bands[2][i]) - 128.0 * s;
            let r = yy + 2.0 * (1.0 - kr) * c * cr;
            let b = yy + 2.0 * (1.0 - kb) * c * cb;
            let g = (yy - kr * r - kb * b) / kg;
            bands[0][i] = (g + 0.5).floor().clamp(0.0, ctx.max) as u16;
            bands[1][i] = (b + 0.5).floor().clamp(0.0, ctx.max) as u16;
            bands[2][i] = (r + 0.5).floor().clamp(0.0, ctx.max) as u16;
        }
    }
}

fn decode_rle_alpha(ctx: &Ctx<'_>, r: &mut Reader<'_>, band: &mut [u16], mb: usize) -> Result<()> {
    let d = u32::from(ctx.h.bit_depth);
    let mask = (1u32 << d) - 1;
    let stride = ctx.strides[3];
    let pos = |count: usize| {
        let y = count / 16;
        let x = if y.is_multiple_of(2) { count % 16 } else { 15 - count % 16 };
        y * stride + mb * 16 + x
    };
    let rl = r.read(4) & 1;
    if rl == 0 {
        for count in 0..256 {
            band[pos(count)] = r.read(d) as u16;
        }
        return Ok(());
    }
    let rice = d / 2 - 2;
    let (mut d1, mut d2) = (mask >> 1, mask >> 1);
    let mut count = 0usize;
    while count < 256 {
        let p = r.read(1);
        let mut n = 0;
        while r.read(1) == 0 {
            n += 1;
            if n > 8 || r.overrun() {
                return Err(Error::Row(0));
            }
        }
        let nrl = (1usize << n) + r.read(n) as usize;
        let dcw = if r.read(1) == 1 {
            let mut q = 0u32;
            while r.read(1) == 1 {
                q += 1;
                if q > (1 << d) || r.overrun() {
                    return Err(Error::Row(0));
                }
            }
            (q << rice) + r.read(rice)
        } else {
            r.read(d)
        };
        let diff = if dcw & 1 == 1 { mask.wrapping_sub(dcw >> 1) } else { dcw >> 1 };
        if count + nrl > 256 {
            return Err(Error::Row(0));
        }
        for _ in 0..nrl {
            let v = if p == 1 {
                (2 * d1).wrapping_sub(d2).wrapping_add(diff) & mask
            } else {
                d1.wrapping_add(diff) & mask
            };
            band[pos(count)] = v as u16;
            d2 = d1;
            d1 = v;
            count += 1;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field_header(field: FieldCode) -> FrameHeader {
        FrameHeader {
            header_size: 0x280,
            version: 3,
            cid: 1271,
            vbr: true,
            field,
            macf: false,
            crc: false,
            alpha: false,
            lossless_alpha: false,
            premultiplied_alpha: false,
            width: 16,
            lines: 16,
            par: (0, 0),
            bit_depth: 10,
            interlaced: true,
            frame_encoding: false,
            chroma: ChromaFormat::Yuv422,
            rgb: false,
            color_volume: ColorVolume::Bt709,
            timecode: None,
            mb_rows: 1,
        }
    }

    #[test]
    fn second_field_search_skips_invalid_header_prefixes() {
        let first = field_header(FieldCode::Field1);
        let second = field_header(FieldCode::Field2);
        let mut data = header::write(&first);
        let prefix = data[..5].to_vec();
        data.extend_from_slice(&prefix);
        let second_offset = data.len();
        data.extend_from_slice(&header::write(&second));

        assert!(header::parse(&data[first.header_size as usize..]).is_err());
        assert_eq!(
            header::parse(&data[second_offset..]).ok().map(|h| h.field),
            Some(FieldCode::Field2)
        );
        assert_eq!(second_unit_offset(&first, &data).ok(), Some(second_offset));
    }

    #[test]
    fn mixed_field_representations_are_normalised_to_rgb() {
        let unit = |v: [u16; 3], ycbcr: bool| CodedPlanes {
            planes: [vec![v[0]; 256], vec![v[1]; 256], vec![v[2]; 256], Vec::new()],
            strides: [16; 4],
            ycbcr,
            color: ColorCtx { stride: 16, bit_depth: 8, max: 255.0 },
        };
        let (mut top, mut bottom) = (unit([100, 128, 128], true), unit([100, 100, 100], false));
        assert!(unify_field_color(&mut top, &mut bottom, false).is_ok());
        assert!(!top.ycbcr && !bottom.ycbcr);
        for p in 0..3 {
            assert!(top.planes[p].iter().all(|&s| s.abs_diff(100) <= 1));
            assert!(bottom.planes[p].iter().all(|&s| s == 100));
        }
    }
}
