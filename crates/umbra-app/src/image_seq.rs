//! PNG 8/16-bit and OpenEXR half/float RGBA image sequence I/O (`EMAD §2.3`, `§6.3`, `M2-08`),
//! and the Cineon reader (`EMAD 7.3`, `M3-19`).
//!
//! Pure-Rust encoders/decoders using the `png` (`0.18`) and `exr` (`1.74`) crates so
//! frame sequences work uniformly across platforms with atomic temp writes, full 16-bit PNG
//! big-endian normalization, EXR `f16`/`f32` (`PIZ`, `ZIP16`, `DWAA`), and CIE `chromaticities`.

use std::fmt;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};

use exr::image::read::read_first_rgba_layer_from_file;
use exr::image::write::WritableImage;
use exr::image::{Blocks, Encoding, Image, Layer, SpecificChannels};
use exr::math::Vec2;
use exr::meta::MetaData;
use exr::meta::attribute::{
    Chromaticities as ExrAttrChromaticities, Compression, IntegerBounds, LineOrder, SampleType,
};
use exr::meta::header::{ImageAttributes, LayerAttributes};
use half::f16;
use png::{BitDepth, ColorType, Decoder, Encoder, Transformations};
use umbra_color::gamut::{self, Primaries};
use umbra_core::sequence::{ImageSequenceSpec, detect_sequence_from_path};

/// Errors returned while reading, validating, or writing PNG/EXR image-sequence frames.
#[derive(Debug)]
pub enum ImageSeqError {
    Io(std::io::Error),
    Exr(exr::error::Error),
    PngDecode(png::DecodingError),
    PngEncode(png::EncodingError),
    InvalidDimensions { width: usize, height: usize },
    BufferLengthMismatch { expected: usize, actual: usize },
    UnsupportedFormat(String),
}

impl fmt::Display for ImageSeqError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "image-sequence I/O error: {e}"),
            Self::Exr(e) => write!(f, "OpenEXR error: {e}"),
            Self::PngDecode(e) => write!(f, "PNG decode error: {e}"),
            Self::PngEncode(e) => write!(f, "PNG encode error: {e}"),
            Self::InvalidDimensions { width, height } => {
                write!(f, "invalid image dimensions {width}x{height}: must be non-zero")
            }
            Self::BufferLengthMismatch { expected, actual } => {
                write!(f, "sample buffer length mismatch: expected {expected}, got {actual}")
            }
            Self::UnsupportedFormat(msg) => write!(f, "unsupported image-sequence format: {msg}"),
        }
    }
}

impl std::error::Error for ImageSeqError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Exr(e) => Some(e),
            Self::PngDecode(e) => Some(e),
            Self::PngEncode(e) => Some(e),
            Self::InvalidDimensions { .. }
            | Self::BufferLengthMismatch { .. }
            | Self::UnsupportedFormat(_) => None,
        }
    }
}

impl From<std::io::Error> for ImageSeqError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<exr::error::Error> for ImageSeqError {
    fn from(e: exr::error::Error) -> Self {
        Self::Exr(e)
    }
}

impl From<png::DecodingError> for ImageSeqError {
    fn from(e: png::DecodingError) -> Self {
        Self::PngDecode(e)
    }
}

impl From<png::EncodingError> for ImageSeqError {
    fn from(e: png::EncodingError) -> Self {
        Self::PngEncode(e)
    }
}

/// Supported OpenEXR sample storage precisions (`M2-08`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExrPixelFormat {
    Half,
    Float,
}

/// OpenEXR compression codecs supported on read and write.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExrCompression {
    Uncompressed,
    Rle,
    Zip1,
    Zip16,
    Piz,
    Pxr24,
    B44,
    B44a,
    Dwaa(Option<f32>),
    Dwab(Option<f32>),
    Htj2k32,
    Htj2k256,
}

impl ExrCompression {
    #[must_use]
    const fn into_exr(self) -> Compression {
        match self {
            Self::Uncompressed => Compression::Uncompressed,
            Self::Rle => Compression::RLE,
            Self::Zip1 => Compression::ZIP1,
            Self::Zip16 => Compression::ZIP16,
            Self::Piz => Compression::PIZ,
            Self::Pxr24 => Compression::PXR24,
            Self::B44 => Compression::B44,
            Self::B44a => Compression::B44A,
            Self::Dwaa(q) => Compression::DWAA(q),
            Self::Dwab(q) => Compression::DWAB(q),
            Self::Htj2k32 => Compression::HTJ2K32,
            Self::Htj2k256 => Compression::HTJ2K256,
        }
    }
}

impl From<Compression> for ExrCompression {
    fn from(c: Compression) -> Self {
        match c {
            Compression::Uncompressed => Self::Uncompressed,
            Compression::RLE => Self::Rle,
            Compression::ZIP1 => Self::Zip1,
            Compression::ZIP16 => Self::Zip16,
            Compression::PIZ => Self::Piz,
            Compression::PXR24 => Self::Pxr24,
            Compression::B44 => Self::B44,
            Compression::B44A => Self::B44a,
            Compression::DWAA(q) => Self::Dwaa(q),
            Compression::DWAB(q) => Self::Dwab(q),
            Compression::HTJ2K32 => Self::Htj2k32,
            Compression::HTJ2K256 => Self::Htj2k256,
        }
    }
}

/// CIE 1931 xy primary + white-point chromaticities carried by OpenEXR `chromaticities` (`EMAD §6.3`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExrChromaticities {
    pub red: [f32; 2],
    pub green: [f32; 2],
    pub blue: [f32; 2],
    pub white: [f32; 2],
}

impl ExrChromaticities {
    /// Derive EXR chromaticities directly from a canonical `umbra-color` gamut specification.
    #[must_use]
    pub const fn from_gamut(p: &Primaries) -> Self {
        Self {
            red: [p.r[0] as f32, p.r[1] as f32],
            green: [p.g[0] as f32, p.g[1] as f32],
            blue: [p.b[0] as f32, p.b[1] as f32],
            white: [p.w[0] as f32, p.w[1] as f32],
        }
    }

    /// Umbra Wide Gamut / DaVinci Wide Gamut primaries.
    #[must_use]
    pub const fn uwg() -> Self {
        Self::from_gamut(&gamut::UMBRA_WIDE_GAMUT)
    }

    /// Rec.709 / sRGB primaries (D65).
    #[must_use]
    pub const fn rec709() -> Self {
        Self::from_gamut(&gamut::REC709)
    }

    /// Rec.2020 / UHDTV primaries (D65).
    #[must_use]
    pub const fn rec2020() -> Self {
        Self::from_gamut(&gamut::REC2020)
    }

    /// ACEScg / AP1 primaries (D60).
    #[must_use]
    pub const fn aces_ap1() -> Self {
        Self::from_gamut(&gamut::ACES_AP1)
    }

    /// DCI-P3 D65 primaries.
    #[must_use]
    pub const fn p3_d65() -> Self {
        Self::from_gamut(&gamut::P3_D65)
    }

    /// Compare all 8 CIE xy coordinates within `tol`.
    #[must_use]
    pub fn approx_eq(&self, other: &Self, tol: f32) -> bool {
        (self.red[0] - other.red[0]).abs() <= tol
            && (self.red[1] - other.red[1]).abs() <= tol
            && (self.green[0] - other.green[0]).abs() <= tol
            && (self.green[1] - other.green[1]).abs() <= tol
            && (self.blue[0] - other.blue[0]).abs() <= tol
            && (self.blue[1] - other.blue[1]).abs() <= tol
            && (self.white[0] - other.white[0]).abs() <= tol
            && (self.white[1] - other.white[1]).abs() <= tol
    }

    const fn into_exr(self) -> ExrAttrChromaticities {
        ExrAttrChromaticities {
            red: Vec2(self.red[0], self.red[1]),
            green: Vec2(self.green[0], self.green[1]),
            blue: Vec2(self.blue[0], self.blue[1]),
            white: Vec2(self.white[0], self.white[1]),
        }
    }

    const fn from_exr(c: ExrAttrChromaticities) -> Self {
        Self {
            red: [c.red.0, c.red.1],
            green: [c.green.0, c.green.1],
            blue: [c.blue.0, c.blue.1],
            white: [c.white.0, c.white.1],
        }
    }
}

/// Typed RGBA OpenEXR pixel storage (`width * height * 4` samples, row-major).
#[derive(Debug, Clone, PartialEq)]
pub enum ExrPixels {
    Half(Vec<f16>),
    Float(Vec<f32>),
}

impl ExrPixels {
    /// Storage precision of this pixel buffer.
    #[must_use]
    pub const fn format(&self) -> ExrPixelFormat {
        match self {
            Self::Half(_) => ExrPixelFormat::Half,
            Self::Float(_) => ExrPixelFormat::Float,
        }
    }

    /// Number of scalar channel samples (`width * height * 4`).
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Half(v) => v.len(),
            Self::Float(v) => v.len(),
        }
    }

    /// True if empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Expand/return RGBA32F linear pixel data (`width * height * 4` floats).
    #[must_use]
    pub fn to_rgba32f(&self) -> Vec<f32> {
        match self {
            Self::Half(v) => v.iter().map(|&h| h.to_f32()).collect(),
            Self::Float(v) => v.clone(),
        }
    }

    /// Convert any RGBA32F slice into half-float pixels (`half::f16::from_f32`).
    #[must_use]
    pub fn half_from_rgba32f(samples: &[f32]) -> Self {
        Self::Half(samples.iter().copied().map(f16::from_f32).collect())
    }
}

/// Decoded OpenEXR RGBA frame with compression and colour chromaticity metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct ExrImage {
    pub width: usize,
    pub height: usize,
    pub compression: ExrCompression,
    pub chromaticities: Option<ExrChromaticities>,
    pub pixels: ExrPixels,
}

impl ExrImage {
    /// Expand or borrow pixels as row-major RGBA32F samples.
    #[must_use]
    pub fn to_rgba32f(&self) -> Vec<f32> {
        self.pixels.to_rgba32f()
    }

    /// Raw IEEE binary16 bit patterns when stored as `ExrPixels::Half`.
    #[must_use]
    pub fn half_bits(&self) -> Option<Vec<u16>> {
        match &self.pixels {
            ExrPixels::Half(v) => Some(v.iter().map(|h| h.to_bits()).collect()),
            ExrPixels::Float(_) => None,
        }
    }

    /// Raw IEEE binary32 bit patterns when stored as `ExrPixels::Float`.
    #[must_use]
    pub fn float_bits(&self) -> Option<Vec<u32>> {
        match &self.pixels {
            ExrPixels::Float(v) => Some(v.iter().map(|f| f.to_bits()).collect()),
            ExrPixels::Half(_) => None,
        }
    }
}

/// Supported PNG bit depths (`M2-08`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PngBitDepth {
    Eight,
    Sixteen,
}

/// Supported PNG colour channel layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PngColorMode {
    Rgb,
    Rgba,
}

/// Decoded or ready-to-encode PNG sample payload (16-bit samples are always host-endian `u16`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PngPixels {
    Rgb8(Vec<u8>),
    Rgba8(Vec<u8>),
    Rgb16(Vec<u16>),
    Rgba16(Vec<u16>),
}

impl PngPixels {
    /// Bit depth (`8` or `16`).
    #[must_use]
    pub const fn bit_depth(&self) -> PngBitDepth {
        match self {
            Self::Rgb8(_) | Self::Rgba8(_) => PngBitDepth::Eight,
            Self::Rgb16(_) | Self::Rgba16(_) => PngBitDepth::Sixteen,
        }
    }

    /// Colour channel mode (`Rgb` or `Rgba`).
    #[must_use]
    pub const fn color_mode(&self) -> PngColorMode {
        match self {
            Self::Rgb8(_) | Self::Rgb16(_) => PngColorMode::Rgb,
            Self::Rgba8(_) | Self::Rgba16(_) => PngColorMode::Rgba,
        }
    }

    const fn channels_per_pixel(&self) -> usize {
        match self.color_mode() {
            PngColorMode::Rgb => 3,
            PngColorMode::Rgba => 4,
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Rgb8(v) | Self::Rgba8(v) => v.len(),
            Self::Rgb16(v) | Self::Rgba16(v) => v.len(),
        }
    }

    /// Normalize decoded PNG pixels into `[0.0, 1.0]` RGBA32F (`alpha = 1.0` when RGB).
    #[must_use]
    pub fn to_rgba32f(&self) -> Vec<f32> {
        match self {
            Self::Rgb8(v) => {
                let mut out = Vec::with_capacity((v.len() / 3) * 4);
                for c in v.as_chunks::<3>().0 {
                    out.push(f32::from(c[0]) / 255.0);
                    out.push(f32::from(c[1]) / 255.0);
                    out.push(f32::from(c[2]) / 255.0);
                    out.push(1.0);
                }
                out
            }
            Self::Rgba8(v) => v.iter().map(|&s| f32::from(s) / 255.0).collect(),
            Self::Rgb16(v) => {
                let mut out = Vec::with_capacity((v.len() / 3) * 4);
                for c in v.as_chunks::<3>().0 {
                    out.push(f32::from(c[0]) / 65535.0);
                    out.push(f32::from(c[1]) / 65535.0);
                    out.push(f32::from(c[2]) / 65535.0);
                    out.push(1.0);
                }
                out
            }
            Self::Rgba16(v) => v.iter().map(|&s| f32::from(s) / 65535.0).collect(),
        }
    }
}

/// Decoded or encoded PNG image with 8/16-bit RGB or RGBA pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PngImage {
    pub width: u32,
    pub height: u32,
    pub pixels: PngPixels,
}

/// Write an OpenEXR half (`f16`) or float (`f32`) RGBA image atomically (`<path>.part` -> rename).
pub fn write_exr_rgba(
    path: &Path,
    width: usize,
    height: usize,
    compression: ExrCompression,
    chromaticities: Option<ExrChromaticities>,
    pixels: &ExrPixels,
) -> Result<(), ImageSeqError> {
    validate_dimensions(width, height)?;
    let expected = width
        .checked_mul(height)
        .and_then(|px| px.checked_mul(4))
        .ok_or(ImageSeqError::InvalidDimensions { width, height })?;
    if pixels.len() != expected {
        return Err(ImageSeqError::BufferLengthMismatch { expected, actual: pixels.len() });
    }

    let encoding = Encoding {
        compression: compression.into_exr(),
        blocks: Blocks::ScanLines,
        line_order: LineOrder::Increasing,
    };
    let mut attributes = ImageAttributes::new(IntegerBounds::from_dimensions((width, height)));
    attributes.chromaticities = chromaticities.map(ExrChromaticities::into_exr);

    write_atomic_via_part(path, |file| {
        let writer = BufWriter::new(file);
        match pixels {
            ExrPixels::Half(samples) => {
                let channels = SpecificChannels::rgba(|Vec2(x, y)| {
                    let i = (y * width + x) * 4;
                    (samples[i], samples[i + 1], samples[i + 2], samples[i + 3])
                });
                let layer =
                    Layer::new((width, height), LayerAttributes::default(), encoding, channels);
                Image::new(attributes.clone(), layer).write().to_buffered(writer)?;
            }
            ExrPixels::Float(samples) => {
                let channels = SpecificChannels::rgba(|Vec2(x, y)| {
                    let i = (y * width + x) * 4;
                    (samples[i], samples[i + 1], samples[i + 2], samples[i + 3])
                });
                let layer =
                    Layer::new((width, height), LayerAttributes::default(), encoding, channels);
                Image::new(attributes.clone(), layer).write().to_buffered(writer)?;
            }
        }
        Ok(())
    })
}

/// Read the first RGBA-capable layer of an OpenEXR file, preserving `f16` vs `f32`, compression, and `chromaticities`.
pub fn read_exr_rgba(path: &Path) -> Result<ExrImage, ImageSeqError> {
    let meta = MetaData::read_from_file(path, false)?;
    let first_header = meta
        .headers
        .first()
        .ok_or_else(|| ImageSeqError::UnsupportedFormat("EXR has no image headers".to_owned()))?;
    let use_half = first_header_prefers_half(first_header);

    #[derive(Clone)]
    struct Grid<T> {
        width: usize,
        data: Vec<T>,
    }

    if use_half {
        let img = read_first_rgba_layer_from_file(
            path,
            |Vec2(w, h), _| Grid { width: w, data: vec![f16::ZERO; w * h * 4] },
            |grid, Vec2(x, y), (r, g, b, a): (f16, f16, f16, f16)| {
                let idx = (y * grid.width + x) * 4;
                grid.data[idx] = r;
                grid.data[idx + 1] = g;
                grid.data[idx + 2] = b;
                grid.data[idx + 3] = a;
            },
        )?;
        let Vec2(width, height) = img.layer_data.size;
        return Ok(ExrImage {
            width,
            height,
            compression: img.layer_data.encoding.compression.into(),
            chromaticities: img.attributes.chromaticities.map(ExrChromaticities::from_exr),
            pixels: ExrPixels::Half(img.layer_data.channel_data.pixels.data),
        });
    }

    let img = read_first_rgba_layer_from_file(
        path,
        |Vec2(w, h), _| Grid { width: w, data: vec![0.0f32; w * h * 4] },
        |grid, Vec2(x, y), (r, g, b, a): (f32, f32, f32, f32)| {
            let idx = (y * grid.width + x) * 4;
            grid.data[idx] = r;
            grid.data[idx + 1] = g;
            grid.data[idx + 2] = b;
            grid.data[idx + 3] = a;
        },
    )?;
    let Vec2(width, height) = img.layer_data.size;
    Ok(ExrImage {
        width,
        height,
        compression: img.layer_data.encoding.compression.into(),
        chromaticities: img.attributes.chromaticities.map(ExrChromaticities::from_exr),
        pixels: ExrPixels::Float(img.layer_data.channel_data.pixels.data),
    })
}

/// Write an 8-bit or 16-bit RGB/RGBA PNG atomically (`<path>.part` -> rename).
pub fn write_png(path: &Path, image: &PngImage) -> Result<(), ImageSeqError> {
    let width = image.width as usize;
    let height = image.height as usize;
    validate_dimensions(width, height)?;

    let expected = width
        .checked_mul(height)
        .and_then(|px| px.checked_mul(image.pixels.channels_per_pixel()))
        .ok_or(ImageSeqError::InvalidDimensions { width, height })?;
    if image.pixels.len() != expected {
        return Err(ImageSeqError::BufferLengthMismatch { expected, actual: image.pixels.len() });
    }

    let color_type = match image.pixels.color_mode() {
        PngColorMode::Rgb => ColorType::Rgb,
        PngColorMode::Rgba => ColorType::Rgba,
    };
    let bit_depth = match image.pixels.bit_depth() {
        PngBitDepth::Eight => BitDepth::Eight,
        PngBitDepth::Sixteen => BitDepth::Sixteen,
    };

    let raw_bytes: Vec<u8> = match &image.pixels {
        PngPixels::Rgb8(v) | PngPixels::Rgba8(v) => v.clone(),
        PngPixels::Rgb16(v) | PngPixels::Rgba16(v) => {
            let mut be = Vec::with_capacity(v.len() * 2);
            for &sample in v {
                be.extend_from_slice(&sample.to_be_bytes());
            }
            be
        }
    };

    write_atomic_via_part(path, |file| {
        let mut encoder = Encoder::new(BufWriter::new(file), image.width, image.height);
        encoder.set_color(color_type);
        encoder.set_depth(bit_depth);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&raw_bytes)?;
        writer.finish()?;
        Ok(())
    })
}

/// Read an 8-bit or 16-bit PNG file into [`PngImage`].
///
/// Sub-8-bit/indexed formats are expanded to 8-bit RGB(A); grayscale images are expanded cleanly
/// to 8/16-bit RGB or RGBA so downstream processing sees uniform RGB(A) layouts.
pub fn read_png(path: &Path) -> Result<PngImage, ImageSeqError> {
    let file = File::open(path)?;
    let mut decoder = Decoder::new(BufReader::new(file));
    decoder.set_transformations(Transformations::EXPAND);
    let mut reader = decoder.read_info()?;
    let buf_size = reader.output_buffer_size().ok_or_else(|| {
        ImageSeqError::UnsupportedFormat(
            "PNG frame dimensions exceed addressable memory".to_owned(),
        )
    })?;
    let mut raw = vec![0u8; buf_size];
    let info = reader.next_frame(&mut raw)?;
    let bytes = &raw[..info.buffer_size()];

    let pixels = match (info.bit_depth, info.color_type) {
        (BitDepth::Eight, ColorType::Rgb) => PngPixels::Rgb8(bytes.to_vec()),
        (BitDepth::Eight, ColorType::Rgba) => PngPixels::Rgba8(bytes.to_vec()),
        (BitDepth::Eight, ColorType::Grayscale) => {
            let mut rgb = Vec::with_capacity(bytes.len() * 3);
            for &g in bytes {
                rgb.extend_from_slice(&[g, g, g]);
            }
            PngPixels::Rgb8(rgb)
        }
        (BitDepth::Eight, ColorType::GrayscaleAlpha) => {
            let mut rgba = Vec::with_capacity(bytes.len() * 2);
            for chunk in bytes.as_chunks::<2>().0 {
                rgba.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            PngPixels::Rgba8(rgba)
        }
        (BitDepth::Sixteen, ColorType::Rgb) => {
            let samples = decode_be_u16_samples(bytes)?;
            PngPixels::Rgb16(samples)
        }
        (BitDepth::Sixteen, ColorType::Rgba) => {
            let samples = decode_be_u16_samples(bytes)?;
            PngPixels::Rgba16(samples)
        }
        (BitDepth::Sixteen, ColorType::Grayscale) => {
            let gray = decode_be_u16_samples(bytes)?;
            let mut rgb = Vec::with_capacity(gray.len() * 3);
            for g in gray {
                rgb.extend_from_slice(&[g, g, g]);
            }
            PngPixels::Rgb16(rgb)
        }
        (BitDepth::Sixteen, ColorType::GrayscaleAlpha) => {
            let ga = decode_be_u16_samples(bytes)?;
            let mut rgba = Vec::with_capacity(ga.len() * 2);
            for c in ga.as_chunks::<2>().0 {
                rgba.extend_from_slice(&[c[0], c[0], c[0], c[1]]);
            }
            PngPixels::Rgba16(rgba)
        }
        (depth, color) => {
            return Err(ImageSeqError::UnsupportedFormat(format!(
                "unsupported PNG decoded layout {depth:?} / {color:?}"
            )));
        }
    };

    Ok(PngImage { width: info.width, height: info.height, pixels })
}

/// Header fields of a Cineon frame that Umbra reads (Kodak Cineon 4.5 draft [CIN45], EMAD 7.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CineonHeader {
    pub width: u32,
    pub height: u32,
    /// Bits per sample (always 10: the only depth Umbra reads).
    pub bit_depth: u8,
    data_offset: usize,
    line_padding: usize,
    big_endian: bool,
}

/// Size of the Cineon generic header section, which holds every field [`CineonHeader`] reads.
const CINEON_GENERIC: usize = 1024;

/// Parse the generic header of a Cineon file; only RGB, 10-bit, packing 5, pixel interleave and
/// orientation 0 are accepted, anything else is `UnsupportedFormat` naming the field.
pub fn parse_cineon_header(b: &[u8]) -> Result<CineonHeader, ImageSeqError> {
    let bad = |what: String| ImageSeqError::UnsupportedFormat(format!("Cineon: {what}"));
    let Some(head) = b.get(..CINEON_GENERIC) else {
        return Err(bad(format!("file shorter than the {CINEON_GENERIC}-byte header")));
    };
    let big_endian = match head[..4] {
        [0x80, 0x2A, 0x5F, 0xD7] => true,
        [0xD7, 0x5F, 0x2A, 0x80] => false,
        _ => return Err(bad("missing magic number 802A5FD7".to_owned())),
    };
    let u32_at = |o: usize| {
        let w = [head[o], head[o + 1], head[o + 2], head[o + 3]];
        if big_endian { u32::from_be_bytes(w) } else { u32::from_le_bytes(w) }
    };
    let field = |name: &str, got: u32, want: u32| {
        if got == want { Ok(()) } else { Err(bad(format!("{name} {got} (Umbra reads {want})"))) }
    };
    field("orientation", u32::from(head[192]), 0)?;
    field("channel count", u32::from(head[193]), 3)?;
    let (width, height) = (u32_at(200), u32_at(204));
    for ch in 0..3 {
        let o = 196 + ch * 28;
        field("bits per pixel", u32::from(head[o + 2]), 10)?;
        if (u32_at(o + 4), u32_at(o + 8)) != (width, height) {
            return Err(bad("channels of different sizes".to_owned()));
        }
    }
    field("interleave", u32::from(head[680]), 0)?;
    field("packing", u32::from(head[681]), 5)?;
    validate_dimensions(width as usize, height as usize)?;
    Ok(CineonHeader {
        width,
        height,
        bit_depth: 10,
        data_offset: u32_at(4) as usize,
        line_padding: u32_at(684) as usize,
        big_endian,
    })
}

/// Read the header of the Cineon file at `path` (import probe; FFmpeg has no Cineon decoder).
pub fn read_cineon_header(path: &Path) -> Result<CineonHeader, ImageSeqError> {
    use std::io::Read;
    let mut head = vec![0u8; CINEON_GENERIC];
    File::open(path)?.read_exact(&mut head)?;
    parse_cineon_header(&head)
}

/// Decode a Cineon frame to 16-bit RGB code values (`v << 6 | v >> 4`): printing-density log data
/// takes the same display-referred path as a 16-bit PNG (EMAD 7.3, PAR-CIN-1).
pub fn decode_cineon(b: &[u8]) -> Result<PngImage, ImageSeqError> {
    let h = parse_cineon_header(b)?;
    let (w, rows) = (h.width as usize, h.height as usize);
    let stride = w * 4 + h.line_padding;
    let end = h.data_offset + stride * (rows - 1) + w * 4;
    let data = b
        .get(h.data_offset..end)
        .ok_or(ImageSeqError::BufferLengthMismatch { expected: end, actual: b.len() })?;
    let mut rgb = Vec::with_capacity(w * rows * 3);
    for row in 0..rows {
        for word in data[row * stride..row * stride + w * 4].as_chunks::<4>().0 {
            let v =
                if h.big_endian { u32::from_be_bytes(*word) } else { u32::from_le_bytes(*word) };
            for shift in [22, 12, 2] {
                let c = ((v >> shift) & 0x3FF) as u16;
                rgb.push((c << 6) | (c >> 4));
            }
        }
    }
    Ok(PngImage { width: h.width, height: h.height, pixels: PngPixels::Rgb16(rgb) })
}

/// Read and decode the Cineon frame at `path`.
pub fn read_cineon(path: &Path) -> Result<PngImage, ImageSeqError> {
    decode_cineon(&fs::read(path)?)
}

/// Unified decoded frame across PNG and OpenEXR image sequences (`RGBA32F` view available).
#[derive(Debug, Clone, PartialEq)]
pub enum SequenceFrameImage {
    Png(PngImage),
    Exr(ExrImage),
}

impl SequenceFrameImage {
    /// Width in pixels.
    #[must_use]
    pub const fn width(&self) -> usize {
        match self {
            Self::Png(p) => p.width as usize,
            Self::Exr(e) => e.width,
        }
    }

    /// Height in pixels.
    #[must_use]
    pub const fn height(&self) -> usize {
        match self {
            Self::Png(p) => p.height as usize,
            Self::Exr(e) => e.height,
        }
    }

    /// Normalize frame pixels into RGBA32F (`0..1` for PNG, scene-linear for EXR).
    #[must_use]
    pub fn to_rgba32f(&self) -> Vec<f32> {
        match self {
            Self::Png(p) => p.pixels.to_rgba32f(),
            Self::Exr(e) => e.to_rgba32f(),
        }
    }
}

/// Detect and inspect an image sequence from a pattern (`%0Nd`, `####`) or member file path.
pub fn inspect_image_sequence(path: &Path) -> Result<ImageSequenceSpec, ImageSeqError> {
    let spec = detect_sequence_from_path(path).map_err(|e| {
        ImageSeqError::UnsupportedFormat(format!(
            "sequence detection failed for `{}`: {e}",
            path.display()
        ))
    })?;
    spec.ok_or_else(|| {
        ImageSeqError::UnsupportedFormat(format!(
            "`{}` is not a recognized image-sequence pattern or numbered frame",
            path.display()
        ))
    })
}

/// Read an image frame by format extension (`.png`, `.exr` or `.cin`).
pub fn read_image_frame(path: &Path) -> Result<SequenceFrameImage, ImageSeqError> {
    let ext =
        path.extension().and_then(|s| s.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    match ext.as_str() {
        "png" => Ok(SequenceFrameImage::Png(read_png(path)?)),
        "exr" => Ok(SequenceFrameImage::Exr(read_exr_rgba(path)?)),
        "cin" => Ok(SequenceFrameImage::Png(read_cineon(path)?)),
        other => Err(ImageSeqError::UnsupportedFormat(format!(
            "image-sequence reader does not support `.{other}` yet"
        ))),
    }
}

fn first_header_prefers_half(header: &exr::meta::header::Header) -> bool {
    let mut saw_any = false;
    for chan in &header.channels.list {
        let name = chan.name.to_string();
        if matches!(name.as_str(), "R" | "G" | "B" | "A" | "r" | "g" | "b" | "a") {
            saw_any = true;
            if chan.sample_type != SampleType::F16 {
                return false;
            }
        }
    }
    saw_any
}

fn decode_be_u16_samples(bytes: &[u8]) -> Result<Vec<u16>, ImageSeqError> {
    if !bytes.len().is_multiple_of(2) {
        return Err(ImageSeqError::BufferLengthMismatch {
            expected: bytes.len() + 1,
            actual: bytes.len(),
        });
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        out.push(u16::from_be_bytes(*pair));
    }
    Ok(out)
}

fn validate_dimensions(width: usize, height: usize) -> Result<(), ImageSeqError> {
    if width == 0 || height == 0 {
        return Err(ImageSeqError::InvalidDimensions { width, height });
    }
    Ok(())
}

fn temp_part_path(path: &Path) -> PathBuf {
    let file_name = path.file_name().and_then(|s| s.to_str()).unwrap_or("frame");
    path.with_file_name(format!(".{file_name}.{}.part", std::process::id()))
}

fn write_atomic_via_part<F>(path: &Path, write_fn: F) -> Result<(), ImageSeqError>
where
    F: FnOnce(&mut File) -> Result<(), ImageSeqError>,
{
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let tmp = temp_part_path(path);
    let outcome = (|| {
        let mut file = File::create(&tmp)?;
        write_fn(&mut file)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = outcome {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(ImageSeqError::Io(err));
    }
    Ok(())
}
