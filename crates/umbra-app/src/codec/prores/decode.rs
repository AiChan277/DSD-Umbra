//! Origin: storytold/craft-libs (commit f9bc79a98c309c908380f4b75015384ba6ccc324)
//!   crates/video/src/prores/decode.rs
//!   Licence: MIT OR Apache-2.0.
//!
//! ProRes frame decoding (progressive and interlaced) with CPU IDCT twin and T4 entropy-only
//! stage feeding GPU `prores_dequant.wgsl` + `idct8x8.wgsl` (`M2-13`).

use crate::codec::dct::idct8x8;
use crate::codec::t4_pool::par_for_each_mut_with_scratch;

use super::bits::Reader;
use super::header::{FrameHeader, PictureHeader, row_slice_widths};
use super::tables::{
    DC_CB, DC_CTX_INIT, FIRST_DC_CB, LEVEL_CB, LEVEL_CTX_INIT, RUN_CB, RUN_CTX_INIT,
    SCAN_INTERLACED, SCAN_PROGRESSIVE, qscale,
};
use super::{AlphaType, ChromaFormat, Error, Frame, Interlace, Result};

/// Maximum aggregate decoded plane storage for one ProRes frame (300 MiB).
const MAX_FRAME_BYTES: usize = 300 * 1024 * 1024;

/// Resource limits for decoding one ProRes frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeLimits {
    pub max_pixels: u64,
    pub max_frame_bytes: usize,
}

impl Default for DecodeLimits {
    fn default() -> Self {
        Self { max_pixels: u64::MAX, max_frame_bytes: MAX_FRAME_BYTES }
    }
}

/// Decoder options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeOptions {
    /// Output bit depth (8..=16). `None`: 10 for 4:2:2, 12 for 4:4:4.
    pub bit_depth: Option<u8>,
    /// Decode slices in parallel across T4 workers.
    pub threads: bool,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        Self { bit_depth: None, threads: true }
    }
}

/// Per-block destination metadata emitted by [`decode_frame_entropy`] for `prores_dequant.wgsl` and
/// `idct8x8.wgsl`. Must stay `#[repr(C)]` layout-compatible with WGSL `BlockOutDesc`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ProResGpuBlockMeta {
    /// Slice qscale factor (`qscale(slice_qidx)`), bit 31 = `is_chroma` (`0` = Y, `1` = Cb/Cr).
    pub qscale_and_chroma: u32,
    /// Plane index (`0` = Y, `1` = Cb, `2` = Cr) | (`step` << 8) | (`parity` << 16).
    pub plane_and_il: u32,
    /// Top-left pixel X coordinate inside the destination plane (always a multiple of 8).
    pub x0: u32,
    /// Top-left pixel Y coordinate inside the coded picture (in field lines if interlaced).
    pub y0: u32,
}

/// Entropy-decoded ProRes frame ready for GPU `prores_dequant.wgsl` + `idct8x8.wgsl`.
#[derive(Debug)]
pub struct ProResEntropyData {
    pub header: FrameHeader,
    pub depth: u8,
    pub interlaced: bool,
    pub total_blocks: usize,
    /// Two signed `i16` levels packed per `u32` (little-endian pair: `[c0, c1]`), `32` `u32`s per
    /// 8x8 block in raster order.
    pub packed_levels: Vec<u32>,
    /// One [`ProResGpuBlockMeta`] per block matching `packed_levels` order.
    pub blocks: Vec<ProResGpuBlockMeta>,
    /// Optional CPU-decoded alpha plane (width * height samples at `depth`), when present.
    pub alpha: Option<Vec<u16>>,
    /// True if any coefficient exceeded signed `i16` range so caller should run the CPU twin.
    pub needs_cpu_fallback: bool,
}

/// Parse only the frame header.
pub fn probe(data: &[u8]) -> Result<FrameHeader> {
    FrameHeader::parse(data).map(|(h, _, _)| h)
}

/// Decode one ProRes frame (CPU reference twin) with default options.
pub fn decode_frame(data: &[u8]) -> Result<Frame> {
    decode_frame_with(data, &DecodeOptions::default())
}

#[derive(Clone, Copy)]
struct OutConv {
    scale: f32,
    bias: f32,
    min: i32,
    max: i32,
}

impl OutConv {
    fn new(depth: u8) -> Self {
        let scale = 2f32.powi(i32::from(depth) - 12);
        let reserved = if depth >= 10 { 4 } else { 1 };
        Self {
            scale,
            bias: (1u32 << (depth - 1)) as f32 + 0.5,
            min: reserved,
            max: (1i32 << depth) - 1 - reserved,
        }
    }

    #[inline(always)]
    fn conv(&self, v: f32) -> u16 {
        ((v * self.scale + self.bias) as i32).clamp(self.min, self.max) as u16
    }
}

struct Ctx {
    width: usize,
    cwidth: usize,
    chroma444: bool,
    qmat_luma: [u8; 64],
    qmat_chroma: [u8; 64],
    scan: &'static [u8; 64],
    alpha: AlphaType,
    conv: OutConv,
    depth: u8,
}

struct Band<'a> {
    y: &'a mut [u16],
    cb: &'a mut [u16],
    cr: &'a mut [u16],
    a: Option<&'a mut [u16]>,
    rows: usize,
}

struct Picture {
    parity: usize,
    slices: Vec<(usize, usize)>,
}

struct Scratch {
    coeffs: Vec<[f32; 64]>,
    alpha: Vec<u16>,
}

impl Scratch {
    fn new() -> Self {
        Self { coeffs: vec![[0f32; 64]; 32], alpha: vec![0; 16 * 128] }
    }
}

pub fn decode_frame_with(data: &[u8], opts: &DecodeOptions) -> Result<Frame> {
    decode_frame_with_limits(data, opts, &DecodeLimits::default())
}

pub fn decode_frame_with_limits(
    data: &[u8],
    opts: &DecodeOptions,
    limits: &DecodeLimits,
) -> Result<Frame> {
    let mut f = Frame::new(0, 0, ChromaFormat::Yuv422, 10, false)?;
    decode_frame_into_with_limits(data, opts, limits, &mut f)?;
    Ok(f)
}

pub fn decode_frame_into(data: &[u8], opts: &DecodeOptions, out: &mut Frame) -> Result<()> {
    decode_frame_into_with_limits(data, opts, &DecodeLimits::default(), out)
}

struct ParsedPicture<'a> {
    hdr: FrameHeader,
    data: &'a [u8],
    depth: u8,
    interlaced: bool,
    mb_height: usize,
    cwidth: usize,
    pics: Vec<(Picture, Vec<usize>)>,
}

fn validate_and_parse_pictures<'a>(
    data: &'a [u8],
    opts: &DecodeOptions,
    limits: &DecodeLimits,
) -> Result<ParsedPicture<'a>> {
    let (hdr, mut off, frame_size) = FrameHeader::parse(data)?;
    if u64::from(hdr.width) * u64::from(hdr.height) > limits.max_pixels {
        return Err(Error::Unsupported("frame size"));
    }
    let data = &data[..frame_size];
    let depth = opts.bit_depth.unwrap_or(match hdr.chroma {
        ChromaFormat::Yuv422 => 10,
        ChromaFormat::Yuv444 => 12,
    });
    if !(8..=16).contains(&depth) {
        return Err(Error::Unsupported("output bit depth"));
    }
    let width = hdr.width as usize;
    let height = hdr.height as usize;
    let cwidth = hdr.chroma.chroma_width(u32::from(hdr.width)) as usize;
    let luma = width.checked_mul(height).ok_or(Error::Invalid("frame dimensions overflow"))?;
    let chroma = cwidth.checked_mul(height).ok_or(Error::Invalid("chroma dimensions overflow"))?;
    let samples = luma
        .checked_add(chroma.checked_mul(2).ok_or(Error::Invalid("chroma plane count overflows"))?)
        .and_then(|n| if hdr.alpha == AlphaType::None { Some(n) } else { n.checked_add(luma) })
        .ok_or(Error::Invalid("frame plane count overflows"))?;
    if samples.checked_mul(std::mem::size_of::<u16>()).is_none_or(|n| n > limits.max_frame_bytes) {
        return Err(Error::Invalid("frame dimensions exceed the decoder memory limit"));
    }

    let interlaced = hdr.interlace != Interlace::Progressive;
    let mb_width = width.div_ceil(16);
    let mb_height = if interlaced { height.div_ceil(32) } else { height.div_ceil(16) };
    let npics = if interlaced { 2 } else { 1 };
    let mut pics = Vec::with_capacity(npics);
    for p in 0..npics {
        let ph = PictureHeader::parse(data.get(off..).ok_or(Error::Truncated)?)?;
        let pic_end = off.checked_add(ph.picture_size).ok_or(Error::Truncated)?;
        if pic_end > data.len() || ph.picture_size < ph.header_size {
            return Err(Error::Truncated);
        }
        let widths = row_slice_widths(mb_width, ph.log2_slice_mbs);
        let nslices = widths.len() * mb_height;
        if ph.num_slices != 0 && ph.num_slices != nslices {
            return Err(Error::Invalid("slice count does not match frame geometry"));
        }
        let table = off + ph.header_size;
        let mut pos = table + 2 * nslices;
        if pos > pic_end {
            return Err(Error::Truncated);
        }
        let mut slices = Vec::with_capacity(nslices);
        for i in 0..nslices {
            let sz = u16::from_be_bytes([data[table + 2 * i], data[table + 2 * i + 1]]) as usize;
            if sz < 6 || pos + sz > pic_end {
                return Err(Error::Truncated);
            }
            slices.push((pos, sz));
            pos += sz;
        }
        let parity = match (hdr.interlace, p) {
            (Interlace::BottomFieldFirst, 0) | (Interlace::TopFieldFirst, 1) => 1,
            _ => 0,
        };
        pics.push((Picture { parity, slices }, widths));
        off = pic_end;
    }
    Ok(ParsedPicture { hdr, data, depth, interlaced, mb_height, cwidth, pics })
}

pub fn decode_frame_into_with_limits(
    data: &[u8],
    opts: &DecodeOptions,
    limits: &DecodeLimits,
    out: &mut Frame,
) -> Result<()> {
    let ParsedPicture { hdr, data, depth, interlaced, mb_height, cwidth, pics } =
        validate_and_parse_pictures(data, opts, limits)?;
    let width = hdr.width as usize;
    let height = hdr.height as usize;

    let ctx = Ctx {
        width,
        cwidth,
        chroma444: hdr.chroma == ChromaFormat::Yuv444,
        qmat_luma: hdr.qmat_luma,
        qmat_chroma: hdr.qmat_chroma,
        scan: if interlaced { &SCAN_INTERLACED } else { &SCAN_PROGRESSIVE },
        alpha: hdr.alpha,
        conv: OutConv::new(depth),
        depth,
    };

    let take = |v: &mut Vec<u16>, n: usize| {
        let mut v = std::mem::take(v);
        v.resize(n, 0);
        v
    };
    let mut y = take(&mut out.y, width * height);
    let mut cb = take(&mut out.cb, cwidth * height);
    let mut cr = take(&mut out.cr, cwidth * height);
    let mut alpha = match (hdr.alpha, out.alpha.take()) {
        (AlphaType::None, _) => None,
        (_, a) => Some(take(&mut a.unwrap_or_default(), width * height)),
    };

    let band_h = if interlaced { 32 } else { 16 };
    let mut bands: Vec<Band<'_>> = Vec::with_capacity(mb_height);
    {
        let mut yc = y.chunks_mut(band_h * width);
        let mut cbc = cb.chunks_mut(band_h * cwidth);
        let mut crc = cr.chunks_mut(band_h * cwidth);
        let mut ac = alpha.as_mut().map(|a| a.chunks_mut(band_h * width));
        while let (Some(yb), Some(cbb), Some(crb)) = (yc.next(), cbc.next(), crc.next()) {
            let rows = yb.len() / width;
            let a = ac.as_mut().and_then(|it| it.next());
            bands.push(Band { y: yb, cb: cbb, cr: crb, a, rows });
        }
    }

    let step = if interlaced { 2 } else { 1 };
    par_for_each_mut_with_scratch(opts.threads, &mut bands, Scratch::new, |row, band, scratch| {
        for (pi, (pic, widths)) in pics.iter().enumerate() {
            let mut mb_x = 0;
            for (k, &w) in widths.iter().enumerate() {
                let si = row * widths.len() + k;
                let (start, len) = pic.slices[si];
                decode_slice(
                    &ctx,
                    &data[start..start + len],
                    mb_x,
                    w,
                    band,
                    Lines { step, parity: pic.parity },
                    scratch,
                )
                .map_err(|()| Error::Slice { picture: pi, slice: si })?;
                mb_x += w;
            }
        }
        Ok(())
    })?;
    drop(bands);

    *out = Frame {
        width: u32::from(hdr.width),
        height: u32::from(hdr.height),
        chroma: hdr.chroma,
        bit_depth: depth,
        y,
        cb,
        cr,
        alpha,
        interlace: hdr.interlace,
        color: hdr.color,
        aspect_ratio: hdr.aspect_ratio,
        frame_rate_code: hdr.frame_rate_code,
    };
    Ok(())
}

/// T4 entropy-only ProRes decoder for split GPU (`prores_dequant.wgsl` + `idct8x8.wgsl`) playback
/// and parity. Decodes all slices in parallel into packed signed `i16` DCT levels.
pub fn decode_frame_entropy(data: &[u8], opts: &DecodeOptions) -> Result<ProResEntropyData> {
    decode_frame_entropy_with_limits(data, opts, &DecodeLimits::default())
}

/// Same as [`decode_frame_entropy`], reusing buffers inside `out` to avoid per-frame allocations on
/// the playback hot path (`R-10`, `ME-8`).
pub fn decode_frame_entropy_into(
    data: &[u8],
    opts: &DecodeOptions,
    out: &mut ProResEntropyData,
) -> Result<()> {
    decode_frame_entropy_into_with_limits(data, opts, &DecodeLimits::default(), out)
}

pub fn decode_frame_entropy_with_limits(
    data: &[u8],
    opts: &DecodeOptions,
    limits: &DecodeLimits,
) -> Result<ProResEntropyData> {
    let mut out = ProResEntropyData {
        header: FrameHeader {
            header_size: 20,
            bitstream_version: 0,
            encoder_id: *b"umbr",
            width: 0,
            height: 0,
            chroma: ChromaFormat::Yuv422,
            interlace: Interlace::Progressive,
            aspect_ratio: 0,
            frame_rate_code: 0,
            color: Default::default(),
            alpha: AlphaType::None,
            qmat_luma: [4; 64],
            qmat_chroma: [4; 64],
            luma_matrix_present: false,
            chroma_matrix_present: false,
        },
        depth: 10,
        interlaced: false,
        total_blocks: 0,
        packed_levels: Vec::new(),
        blocks: Vec::new(),
        alpha: None,
        needs_cpu_fallback: false,
    };
    decode_frame_entropy_into_with_limits(data, opts, limits, &mut out)?;
    Ok(out)
}

pub fn decode_frame_entropy_into_with_limits(
    data: &[u8],
    opts: &DecodeOptions,
    limits: &DecodeLimits,
    out: &mut ProResEntropyData,
) -> Result<()> {
    let ParsedPicture { hdr, data, depth, interlaced, mb_height, cwidth: _cwidth, pics } =
        validate_and_parse_pictures(data, opts, limits)?;
    let chroma444 = hdr.chroma == ChromaFormat::Yuv444;
    let blocks_per_mb = if chroma444 { 12usize } else { 8usize };
    let scan = if interlaced { &SCAN_INTERLACED } else { &SCAN_PROGRESSIVE };
    let step = if interlaced { 2usize } else { 1usize };
    let mb_width = (hdr.width as usize).div_ceil(16);
    let blocks_per_row_pic = mb_width * blocks_per_mb;
    let pics_count = pics.len();
    let total_blocks = pics_count * mb_height * blocks_per_row_pic;

    out.packed_levels.resize(total_blocks * 32, 0u32);
    out.blocks.resize(total_blocks, ProResGpuBlockMeta::default());
    out.needs_cpu_fallback = false;
    out.header = hdr.clone();
    out.depth = depth;
    out.interlaced = interlaced;
    out.total_blocks = total_blocks;

    let alpha_enabled = hdr.alpha != AlphaType::None;
    let width = hdr.width as usize;
    let height = hdr.height as usize;

    let mut alpha_buf = if alpha_enabled {
        let mut buf = out.alpha.take().unwrap_or_default();
        buf.resize(width * height, 0u16);
        Some(buf)
    } else {
        out.alpha = None;
        None
    };

    let mut band_tasks: Vec<BandEntropyTarget<'_>> = Vec::with_capacity(mb_height);
    {
        let mut lvl_chunks = out.packed_levels.chunks_mut(pics_count * blocks_per_row_pic * 32);
        let mut meta_chunks = out.blocks.chunks_mut(pics_count * blocks_per_row_pic);
        let mut alpha_chunks =
            alpha_buf.as_mut().map(|a| a.chunks_mut((if interlaced { 32 } else { 16 }) * width));
        while let (Some(lvl_row), Some(meta_row)) = (lvl_chunks.next(), meta_chunks.next()) {
            let alpha_row = alpha_chunks.as_mut().and_then(|c| c.next());
            band_tasks.push(BandEntropyTarget {
                levels: lvl_row,
                metas: meta_row,
                alpha: alpha_row,
                overflow: false,
            });
        }
    }

    par_for_each_mut_with_scratch(
        opts.threads,
        &mut band_tasks,
        Scratch::new,
        |row, band, scratch| {
            band.levels.fill(0);
            for (pi, (pic, widths)) in pics.iter().enumerate() {
                let pic_lvl_base = pi * blocks_per_row_pic * 32;
                let pic_meta_base = pi * blocks_per_row_pic;
                let mut mb_x = 0usize;
                let mut blk_in_pic_row = 0usize;
                for (k, &sw) in widths.iter().enumerate() {
                    let si = row * widths.len() + k;
                    let (start, len) = pic.slices[si];
                    let slice_blocks = sw * blocks_per_mb;
                    let job =
                        EntropySliceJob { mb_x, mb_y: row, mbs: sw, step, parity: pic.parity };
                    let info = decode_slice_entropy_only(
                        &hdr,
                        chroma444,
                        scan,
                        &data[start..start + len],
                        &job,
                        &mut band.levels[pic_lvl_base + blk_in_pic_row * 32
                            ..pic_lvl_base + (blk_in_pic_row + slice_blocks) * 32],
                        &mut band.metas[pic_meta_base + blk_in_pic_row
                            ..pic_meta_base + blk_in_pic_row + slice_blocks],
                        scratch,
                    )
                    .map_err(|()| Error::Slice { picture: pi, slice: si })?;
                    if info.overflow {
                        band.overflow = true;
                    }
                    if let (Some(a_row), Some(adata)) =
                        (band.alpha.as_deref_mut(), info.alpha_slice)
                    {
                        let row_lines = a_row.len() / width;
                        write_decoded_alpha_band(
                            adata,
                            hdr.alpha,
                            depth,
                            width,
                            row_lines,
                            mb_x * 16,
                            sw * 16,
                            step,
                            pic.parity,
                            a_row,
                            scratch,
                        )?;
                    }
                    mb_x += sw;
                    blk_in_pic_row += slice_blocks;
                }
            }
            Ok(())
        },
    )?;

    out.needs_cpu_fallback = band_tasks.iter().any(|b| b.overflow);
    drop(band_tasks);
    out.alpha = alpha_buf;
    Ok(())
}

struct BandEntropyTarget<'a> {
    levels: &'a mut [u32],
    metas: &'a mut [ProResGpuBlockMeta],
    alpha: Option<&'a mut [u16]>,
    overflow: bool,
}

struct EntropySliceJob {
    mb_x: usize,
    mb_y: usize,
    mbs: usize,
    step: usize,
    parity: usize,
}

struct EntropySliceInfo<'a> {
    overflow: bool,
    alpha_slice: Option<&'a [u8]>,
}

type SliceResult<'a> = std::result::Result<EntropySliceInfo<'a>, ()>;

#[allow(clippy::too_many_arguments)]
fn decode_slice_entropy_only<'a>(
    hdr: &FrameHeader,
    chroma444: bool,
    scan: &'static [u8; 64],
    d: &'a [u8],
    job: &EntropySliceJob,
    levels_out: &mut [u32],
    metas_out: &mut [ProResGpuBlockMeta],
    _scratch: &mut Scratch,
) -> SliceResult<'a> {
    if d.len() < 6 {
        return Err(());
    }
    let hsize = (d[0] >> 3) as usize;
    let has_alpha = hdr.alpha != AlphaType::None;
    if hsize < if has_alpha { 8 } else { 6 } || hsize > d.len() {
        return Err(());
    }
    let qs = slice_quantiser(d[1])?;
    let ysize = be16(d, 2);
    let cbsize = be16(d, 4);
    let body = d.len() - hsize;
    let crsize = if has_alpha { be16(d, 6) } else { body.checked_sub(ysize + cbsize).ok_or(())? };
    if ysize + cbsize + crsize > body {
        return Err(());
    }
    let mut p = hsize;
    let ydata = &d[p..p + ysize];
    p += ysize;
    let cbdata = &d[p..p + cbsize];
    p += cbsize;
    let crdata = &d[p..p + crsize];
    p += crsize;
    let adata = &d[p..];

    let log2_mbs = job.mbs.trailing_zeros();
    let x0 = (job.mb_x * 16) as u32;
    let step_u = job.step as u32;
    let parity_u = job.parity as u32;
    let band_base_y = (job.mb_y * 16 * job.step + job.parity) as u32;
    let mut overflow = false;

    let nb = 4 * job.mbs;
    if decode_component_packed_i16(ydata, log2_mbs + 2, scan, &mut levels_out[..nb * 32])? {
        overflow = true;
    }
    let step_flags = (step_u << 8) | (parity_u << 16);
    for (b, meta) in metas_out[..nb].iter_mut().enumerate() {
        let (mb, i) = ((b >> 2) as u32, (b & 3) as u32);
        *meta = ProResGpuBlockMeta {
            qscale_and_chroma: qs,
            plane_and_il: step_flags,
            x0: x0 + mb * 16 + (i & 1) * 8,
            y0: band_base_y + ((i >> 1) * 8) * step_u,
        };
    }

    let (cnb, clog2) =
        if chroma444 { (4 * job.mbs, log2_mbs + 2) } else { (2 * job.mbs, log2_mbs + 1) };
    let mut blk_cursor = nb;
    for (plane_idx, cdata) in [(1u32, cbdata), (2u32, crdata)] {
        if decode_component_packed_i16(
            cdata,
            clog2,
            scan,
            &mut levels_out[blk_cursor * 32..(blk_cursor + cnb) * 32],
        )? {
            overflow = true;
        }
        for (b, meta) in metas_out[blk_cursor..blk_cursor + cnb].iter_mut().enumerate() {
            let (bx, by_in_band) = if chroma444 {
                let (mb, i) = ((b >> 2) as u32, (b & 3) as u32);
                (x0 + mb * 16 + (i >> 1) * 8, (i & 1) * 8)
            } else {
                let (mb, i) = ((b >> 1) as u32, (b & 1) as u32);
                ((job.mb_x * 8) as u32 + mb * 8, i * 8)
            };
            *meta = ProResGpuBlockMeta {
                qscale_and_chroma: qs | (1u32 << 31),
                plane_and_il: plane_idx | step_flags,
                x0: bx,
                y0: band_base_y + by_in_band * step_u,
            };
        }
        blk_cursor += cnb;
    }

    Ok(EntropySliceInfo { overflow, alpha_slice: has_alpha.then_some(adata) })
}

#[allow(clippy::too_many_arguments)]
fn write_decoded_alpha_band(
    adata: &[u8],
    ty: AlphaType,
    depth: u8,
    width: usize,
    row_lines: usize,
    x0: usize,
    w: usize,
    step: usize,
    parity: usize,
    out: &mut [u16],
    scratch: &mut Scratch,
) -> Result<()> {
    let n = w * 16;
    if scratch.alpha.len() < n {
        scratch.alpha.resize(n, 0);
    }
    let buf = &mut scratch.alpha[..n];
    decode_alpha(adata, ty, buf).map_err(|()| Error::Invalid("corrupt alpha slice"))?;
    let d = u32::from(depth);
    let conv = |v: u16| -> u16 {
        let v = u32::from(v);
        (match ty {
            AlphaType::Bits8 => {
                if d >= 8 {
                    let r = (v << (d - 8)) | (v >> (16 - d).min(8));
                    r & ((1 << d) - 1)
                } else {
                    v
                }
            }
            _ => v >> (16 - d),
        }) as u16
    };
    for py in 0..16 {
        let line = py * step + parity;
        if line >= row_lines {
            break;
        }
        let row = &mut out[line * width..(line + 1) * width];
        let xe = (x0 + w).min(width);
        if x0 >= xe {
            continue;
        }
        for (o, &v) in row[x0..xe].iter_mut().zip(&buf[py * w..py * w + (xe - x0)]) {
            *o = conv(v);
        }
    }
    Ok(())
}

#[inline]
fn set_packed_coeff(block_words: &mut [u32], raster_idx: usize, val: i32) -> bool {
    let Ok(v16) = i16::try_from(val) else {
        return true;
    };
    let w_idx = raster_idx >> 1;
    let shift = (raster_idx & 1) * 16;
    let mask = 0xffffu32 << shift;
    block_words[w_idx] = (block_words[w_idx] & !mask) | (u32::from(v16 as u16) << shift);
    false
}

fn decode_component_packed_i16(
    data: &[u8],
    log2_blocks: u32,
    scan: &[u8; 64],
    packed: &mut [u32],
) -> std::result::Result<bool, ()> {
    let n = packed.len() / 32;
    let mut r = Reader::new(data);
    let mut overflow = false;

    let code = r.read_cw(FIRST_DC_CB).ok_or(())?;
    let mut dc = to_signed(code) as i32;
    overflow |= set_packed_coeff(&mut packed[0..32], 0, dc);
    let mut code = DC_CTX_INIT;
    let mut sign = 0i64;
    for b in 1..n {
        code = r.read_cw(DC_CB[code.min(6) as usize]).ok_or(())?;
        if code == 0 {
            sign = 0;
        } else {
            sign ^= -i64::from(code & 1);
        }
        let mag = (i64::from(code) + 1) >> 1;
        let next = (i64::from(dc) + ((mag ^ sign) - sign)).clamp(-(1 << 24), 1 << 24);
        dc = next as i32;
        overflow |= set_packed_coeff(&mut packed[b * 32..(b + 1) * 32], 0, dc);
    }

    let mask = n - 1;
    let total = 64 * n;
    let mut pos = mask;
    let mut run_ctx = RUN_CTX_INIT;
    let mut lev_ctx = LEVEL_CTX_INIT;
    while !r.only_padding_left() {
        let run = r.read_cw(RUN_CB[run_ctx.min(15) as usize]).ok_or(())?;
        run_ctx = run;
        pos += run as usize + 1;
        if pos >= total {
            return Err(());
        }
        let lev = r.read_cw(LEVEL_CB[lev_ctx.min(9) as usize]).ok_or(())?.saturating_add(1);
        lev_ctx = lev;
        let neg = r.read_bit();
        let i = scan[pos >> log2_blocks] as usize;
        let blk = pos & mask;
        let signed_lev = if neg { -(lev as i32) } else { lev as i32 };
        overflow |= set_packed_coeff(&mut packed[blk * 32..(blk + 1) * 32], i, signed_lev);
    }
    if r.overrun() {
        return Err(());
    }
    Ok(overflow)
}

#[inline]
fn be16(d: &[u8], i: usize) -> usize {
    u16::from_be_bytes([d[i], d[i + 1]]) as usize
}

fn qfactors(qmat: &[u8; 64], qs: u32) -> [f32; 64] {
    let mut q = [0f32; 64];
    for (qi, &qm) in q.iter_mut().zip(qmat.iter()) {
        *qi = (u32::from(qm) * qs) as f32;
    }
    q
}

fn slice_quantiser(index: u8) -> std::result::Result<u32, ()> {
    if !(1..=224).contains(&index) {
        return Err(());
    }
    Ok(qscale(index))
}

#[derive(Clone, Copy)]
struct Lines {
    step: usize,
    parity: usize,
}

fn decode_slice(
    ctx: &Ctx,
    d: &[u8],
    mb_x: usize,
    mbs: usize,
    band: &mut Band<'_>,
    il: Lines,
    s: &mut Scratch,
) -> std::result::Result<(), ()> {
    let Lines { step, parity } = il;
    if d.len() < 6 {
        return Err(());
    }
    let hsize = (d[0] >> 3) as usize;
    let has_alpha = ctx.alpha != AlphaType::None;
    if hsize < if has_alpha { 8 } else { 6 } || hsize > d.len() {
        return Err(());
    }
    let qs = slice_quantiser(d[1])?;
    let ysize = be16(d, 2);
    let cbsize = be16(d, 4);
    let body = d.len() - hsize;
    let crsize = if has_alpha { be16(d, 6) } else { body.checked_sub(ysize + cbsize).ok_or(())? };
    if ysize + cbsize + crsize > body {
        return Err(());
    }
    let mut p = hsize;
    let ydata = &d[p..p + ysize];
    p += ysize;
    let cbdata = &d[p..p + cbsize];
    p += cbsize;
    let crdata = &d[p..p + crsize];
    p += crsize;
    let adata = &d[p..];

    let log2_mbs = mbs.trailing_zeros();
    let x0 = mb_x * 16;

    let ql = qfactors(&ctx.qmat_luma, qs);
    let nb = 4 * mbs;
    decode_component(ydata, log2_mbs + 2, ctx.scan, &ql, &mut s.coeffs[..nb])?;
    for (b, blk) in s.coeffs[..nb].iter_mut().enumerate() {
        idct8x8(blk);
        let (mb, i) = (b >> 2, b & 3);
        put_block(
            blk,
            band.y,
            ctx.width,
            (x0 + mb * 16 + (i & 1) * 8, (i >> 1) * 8),
            band.rows,
            il,
            ctx.conv,
        );
    }

    let qc = qfactors(&ctx.qmat_chroma, qs);
    let (cnb, clog2) =
        if ctx.chroma444 { (4 * mbs, log2_mbs + 2) } else { (2 * mbs, log2_mbs + 1) };
    for (data, plane) in [(cbdata, &mut *band.cb), (crdata, &mut *band.cr)] {
        decode_component(data, clog2, ctx.scan, &qc, &mut s.coeffs[..cnb])?;
        for (b, blk) in s.coeffs[..cnb].iter_mut().enumerate() {
            idct8x8(blk);
            let (bx, by) = if ctx.chroma444 {
                let (mb, i) = (b >> 2, b & 3);
                (x0 + mb * 16 + (i >> 1) * 8, (i & 1) * 8)
            } else {
                let (mb, i) = (b >> 1, b & 1);
                (mb_x * 8 + mb * 8, i * 8)
            };
            put_block(blk, plane, ctx.cwidth, (bx, by), band.rows, il, ctx.conv);
        }
    }

    if let Some(a) = band.a.as_deref_mut() {
        let w = mbs * 16;
        let n = w * 16;
        let buf = &mut s.alpha[..n];
        decode_alpha(adata, ctx.alpha, buf)?;
        let depth = u32::from(ctx.depth);
        let conv = |v: u16| -> u16 {
            let v = u32::from(v);
            (match ctx.alpha {
                AlphaType::Bits8 => {
                    if depth >= 8 {
                        let r = (v << (depth - 8)) | (v >> (16 - depth).min(8));
                        r & ((1 << depth) - 1)
                    } else {
                        v
                    }
                }
                _ => v >> (16 - depth),
            }) as u16
        };
        for py in 0..16 {
            let line = py * step + parity;
            if line >= band.rows {
                break;
            }
            let row = &mut a[line * ctx.width..(line + 1) * ctx.width];
            let xe = (x0 + w).min(ctx.width);
            if x0 >= xe {
                continue;
            }
            for (o, &v) in row[x0..xe].iter_mut().zip(&buf[py * w..py * w + (xe - x0)]) {
                *o = conv(v);
            }
        }
    }
    Ok(())
}

#[inline]
fn to_signed(code: u32) -> i64 {
    let c = i64::from(code);
    (c >> 1) ^ -(c & 1)
}

fn decode_component(
    data: &[u8],
    log2_blocks: u32,
    scan: &[u8; 64],
    q: &[f32; 64],
    blocks: &mut [[f32; 64]],
) -> std::result::Result<(), ()> {
    for b in blocks.iter_mut() {
        *b = [0f32; 64];
    }
    let n = blocks.len();
    let mut r = Reader::new(data);

    let code = r.read_cw(FIRST_DC_CB).ok_or(())?;
    let mut dc = to_signed(code);
    blocks[0][0] = dc as f32 * q[0];
    let mut code = DC_CTX_INIT;
    let mut sign = 0i64;
    for blk in blocks.iter_mut().skip(1) {
        code = r.read_cw(DC_CB[code.min(6) as usize]).ok_or(())?;
        if code == 0 {
            sign = 0;
        } else {
            sign ^= -i64::from(code & 1);
        }
        let mag = (i64::from(code) + 1) >> 1;
        dc = (dc + ((mag ^ sign) - sign)).clamp(-(1 << 24), 1 << 24);
        blk[0] = dc as f32 * q[0];
    }

    let mask = n - 1;
    let total = 64 * n;
    let mut pos = mask;
    let mut run_ctx = RUN_CTX_INIT;
    let mut lev_ctx = LEVEL_CTX_INIT;
    while !r.only_padding_left() {
        let run = r.read_cw(RUN_CB[run_ctx.min(15) as usize]).ok_or(())?;
        run_ctx = run;
        pos += run as usize + 1;
        if pos >= total {
            return Err(());
        }
        let lev = r.read_cw(LEVEL_CB[lev_ctx.min(9) as usize]).ok_or(())?.saturating_add(1);
        lev_ctx = lev;
        let neg = r.read_bit();
        let i = scan[pos >> log2_blocks] as usize;
        let v = lev as f32 * q[i];
        blocks[pos & mask][i] = if neg { -v } else { v };
    }
    if r.overrun() {
        return Err(());
    }
    Ok(())
}

fn decode_alpha(data: &[u8], ty: AlphaType, out: &mut [u16]) -> std::result::Result<(), ()> {
    if data.is_empty() || out.is_empty() {
        return Err(());
    }
    let bits = if ty == AlphaType::Bits16 { 16 } else { 8 };
    let short_bits = if bits == 16 { 7 } else { 4 };
    let mask: u32 = (1 << bits) - 1;
    let mut r = Reader::new(data);
    let mut val: u32 = mask;
    let n = out.len();
    let mut idx = 0;
    loop {
        if r.bits_left() < 1 {
            return Err(());
        }
        let full = r.read_bit();
        let delta_bits = if full { bits } else { short_bits };
        if r.bits_left() < delta_bits as isize {
            return Err(());
        }
        let d = if full {
            r.read(bits)
        } else {
            let c = r.read(short_bits);
            let m = (c + 2) >> 1;
            if c & 1 == 1 { m.wrapping_neg() } else { m }
        };
        val = val.wrapping_add(d) & mask;
        out[idx] = val as u16;
        idx += 1;

        if idx == n {
            break;
        }
        if r.bits_left() < 1 {
            return Err(());
        }
        if r.read_bit() {
            continue;
        }
        if r.bits_left() < 4 {
            return Err(());
        }
        let short_run = r.read(4) as usize;
        let run = if short_run == 0 {
            if r.bits_left() < 11 {
                return Err(());
            }
            let long_run = r.read(11) as usize;
            if long_run < 16 {
                return Err(());
            }
            long_run
        } else {
            short_run
        };
        if run == 0 || run > n - idx {
            return Err(());
        }
        out[idx..idx + run].fill(val as u16);
        idx += run;
        if idx == n {
            break;
        }
    }
    if r.bits_left() < -64 {
        return Err(());
    }
    Ok(())
}

#[inline]
fn put_block(
    f: &[f32; 64],
    plane: &mut [u16],
    stride: usize,
    (x0, y0): (usize, usize),
    rows: usize,
    il: Lines,
    conv: OutConv,
) {
    let Lines { step, parity } = il;
    if x0 >= stride {
        return;
    }

    let xn = (stride - x0).min(8);
    if xn == 8 && (y0 + 7) * step + parity < rows {
        for yy in 0..8 {
            let o = ((y0 + yy) * step + parity) * stride + x0;
            let (Some(row), Some(src)) = (
                plane.get_mut(o..).and_then(|p| p.first_chunk_mut::<8>()),
                f.as_chunks::<8>().0.get(yy),
            ) else {
                return;
            };
            for (dst, &s) in row.iter_mut().zip(src.iter()) {
                *dst = conv.conv(s);
            }
        }
        return;
    }
    for yy in 0..8 {
        let line = (y0 + yy) * step + parity;
        if line >= rows {
            break;
        }
        let row = &mut plane[line * stride + x0..line * stride + x0 + xn];
        let src = &f[yy * 8..yy * 8 + xn];
        for (o, &v) in row.iter_mut().zip(src) {
            *o = conv.conv(v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::prores::bits::Writer;
    use crate::codec::prores::encode::encode_alpha;

    #[test]
    fn custom_limits_preserve_large_4444_geometry_before_allocating() {
        let hdr = FrameHeader {
            header_size: 20,
            bitstream_version: 1,
            encoder_id: *b"test",
            width: 8192,
            height: 8192,
            chroma: ChromaFormat::Yuv444,
            interlace: Interlace::Progressive,
            aspect_ratio: 0,
            frame_rate_code: 0,
            color: Default::default(),
            alpha: AlphaType::Bits16,
            qmat_luma: [4; 64],
            qmat_chroma: [4; 64],
            luma_matrix_present: false,
            chroma_matrix_present: false,
        };
        let header = hdr.write();
        let frame_size = 8 + header.len();
        let mut data = Vec::with_capacity(frame_size);
        data.extend_from_slice(&(frame_size as u32).to_be_bytes());
        data.extend_from_slice(&super::super::header::FRAME_ID);
        data.extend_from_slice(&header);

        let defaults = DecodeLimits { max_pixels: 8192 * 8192, ..DecodeLimits::default() };
        assert!(matches!(
            decode_frame_with_limits(&data, &DecodeOptions::default(), &defaults),
            Err(Error::Invalid("frame dimensions exceed the decoder memory limit"))
        ));

        let large = DecodeLimits { max_pixels: 8192 * 8192, max_frame_bytes: 512 * 1024 * 1024 };
        assert!(matches!(
            decode_frame_with_limits(&data, &DecodeOptions::default(), &large),
            Err(Error::Truncated)
        ));
    }

    #[test]
    fn alpha_decoder_accepts_a_terminal_difference_without_a_run() {
        for (ty, bits, short_bits) in [(AlphaType::Bits8, 8, 4), (AlphaType::Bits16, 16, 7)] {
            for full in [false, true] {
                for count in [1, 9] {
                    let mut encoded = Writer::new();
                    for index in 0..count {
                        encoded.put(u32::from(full), 1);
                        encoded.put(u32::from(full), if full { bits } else { short_bits });
                        if index + 1 < count {
                            encoded.put(1, 1);
                        }
                    }
                    let mut data = encoded.finish();
                    for padding in [0, 2] {
                        data.resize(data.len() + padding, 0);
                        let mut out = vec![0; count];
                        assert!(decode_alpha(&data, ty, &mut out).is_ok());
                        assert_eq!(out, (0..count as u16).collect::<Vec<_>>());
                    }
                }
            }
        }
    }

    #[test]
    fn alpha_decoder_requires_complete_bounded_runs() {
        let mut out = [0u16; 2];
        assert!(decode_alpha(&[], AlphaType::Bits16, &mut out).is_err());
        assert!(decode_alpha(&[0], AlphaType::Bits16, &mut out).is_err());

        let mut valid = Writer::new();
        encode_alpha(&mut valid, &[u32::from(u16::MAX); 2], 16);
        assert!(decode_alpha(&valid.finish(), AlphaType::Bits16, &mut out).is_ok());
        assert_eq!(out, [u16::MAX; 2]);
    }
}
