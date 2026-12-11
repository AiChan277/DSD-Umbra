//! Origin: storytold/craft-libs (commit f9bc79a98c309c908380f4b75015384ba6ccc324)
//!   crates/video/src/prores/mod.rs
//!   Licence: MIT OR Apache-2.0.
//!
//! Clean-room Apple ProRes codec (SMPTE RDD 36) with CPU twins and T4/GPU split hooks (`M2-13`).

pub mod bits;
pub mod decode;
pub mod encode;
pub mod header;
pub mod tables;

pub use decode::{
    DecodeLimits, DecodeOptions, ProResEntropyData, decode_frame, decode_frame_entropy,
    decode_frame_into, decode_frame_into_with_limits, decode_frame_with, decode_frame_with_limits,
    probe,
};
pub use encode::{
    COUNTER_MAX_CANDIDATES, Encoder, EncoderConfig, SliceBitCounter, SlicePlan,
    counted_rate_control_fallbacks, encode_from_dct_blocks, encode_from_dct_blocks_counted,
    first_counter_candidates, plan_from_dct_blocks, quantiser_reciprocal, slice_bits_cpu,
    slice_block_ranges, write_from_dct_blocks,
};
pub use header::{FrameHeader, PictureHeader};

/// Codec errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Truncated,
    Invalid(&'static str),
    Unsupported(&'static str),
    Slice { picture: usize, slice: usize },
    Input(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated => f.write_str("truncated ProRes data"),
            Self::Invalid(msg) => write!(f, "invalid ProRes data: {msg}"),
            Self::Unsupported(msg) => write!(f, "unsupported ProRes feature: {msg}"),
            Self::Slice { picture, slice } => {
                write!(f, "corrupt slice {slice} in picture {picture}")
            }
            Self::Input(msg) => write!(f, "invalid encoder input: {msg}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Chroma subsampling of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChromaFormat {
    /// Chroma planes are half width, full height.
    Yuv422,
    /// Chroma planes are full size.
    Yuv444,
}

impl ChromaFormat {
    /// Width of a chroma plane for a luma width.
    #[must_use]
    pub fn chroma_width(self, width: u32) -> u32 {
        match self {
            Self::Yuv422 => width.div_ceil(2),
            Self::Yuv444 => width,
        }
    }
}

/// Frame scan structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Interlace {
    #[default]
    Progressive,
    /// Two fields; the first coded picture is the top field (even lines).
    TopFieldFirst,
    /// Two fields; the first coded picture is the bottom field (odd lines).
    BottomFieldFirst,
}

/// Alpha channel coding in the bitstream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AlphaType {
    #[default]
    None,
    Bits8,
    Bits16,
}

/// Colour description codes from the frame header (ITU-T H.273 / ISO 23091-2 code points).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ColorInfo {
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
}

impl Default for ColorInfo {
    /// BT.709 primaries, transfer and matrix.
    fn default() -> Self {
        Self { primaries: 1, transfer: 1, matrix: 1 }
    }
}

/// ProRes profiles (flavours).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Profile {
    /// `apco`
    Proxy,
    /// `apcs`
    Lt,
    /// `apcn`
    Standard,
    /// `apch`
    Hq,
    /// `ap4h`
    P4444,
    /// `ap4x`
    P4444Xq,
}

impl Profile {
    pub const ALL: [Profile; 6] = [
        Profile::Proxy,
        Profile::Lt,
        Profile::Standard,
        Profile::Hq,
        Profile::P4444,
        Profile::P4444Xq,
    ];

    /// The QuickTime sample-entry four-character code.
    #[must_use]
    pub fn fourcc(self) -> [u8; 4] {
        *match self {
            Self::Proxy => b"apco",
            Self::Lt => b"apcs",
            Self::Standard => b"apcn",
            Self::Hq => b"apch",
            Self::P4444 => b"ap4h",
            Self::P4444Xq => b"ap4x",
        }
    }

    #[must_use]
    pub fn from_fourcc(f: &[u8; 4]) -> Option<Profile> {
        Self::ALL.into_iter().find(|p| &p.fourcc() == f)
    }

    #[must_use]
    pub fn chroma(self) -> ChromaFormat {
        match self {
            Self::P4444 | Self::P4444Xq => ChromaFormat::Yuv444,
            _ => ChromaFormat::Yuv422,
        }
    }

    /// Apple's published nominal data rate at 1920x1080, 29.97 fps, in Mbit/s.
    #[must_use]
    pub fn nominal_mbps_1080p30(self) -> f64 {
        match self {
            Self::Proxy => 45.0,
            Self::Lt => 102.0,
            Self::Standard => 147.0,
            Self::Hq => 220.0,
            Self::P4444 => 330.0,
            Self::P4444Xq => 500.0,
        }
    }

    /// Nominal coded bits per 16x16 macroblock (nominal rate over 8160 MBs at 30000/1001 fps).
    #[must_use]
    pub fn nominal_bits_per_mb(self) -> u32 {
        (self.nominal_mbps_1080p30() * 1e6 * 1001.0 / 30000.0 / 8160.0).round() as u32
    }
}

/// A decoded (or to-be-encoded) picture: planar `u16` samples packed without padding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub chroma: ChromaFormat,
    /// Significant bits per sample of every plane (including alpha).
    pub bit_depth: u8,
    /// `width * height`
    pub y: Vec<u16>,
    /// `chroma_width * height`
    pub cb: Vec<u16>,
    /// `chroma_width * height`
    pub cr: Vec<u16>,
    /// `width * height` (full range: 0 = transparent, max = opaque)
    pub alpha: Option<Vec<u16>>,
    pub interlace: Interlace,
    pub color: ColorInfo,
    /// `aspect_ratio_information` from the frame header.
    pub aspect_ratio: u8,
    /// `frame_rate_code` from the frame header.
    pub frame_rate_code: u8,
}

impl Frame {
    /// A black (video-range) frame with the given geometry and 8..=16-bit depth.
    pub fn new(
        width: u32,
        height: u32,
        chroma: ChromaFormat,
        bit_depth: u8,
        with_alpha: bool,
    ) -> Result<Frame> {
        if !(8..=16).contains(&bit_depth) {
            return Err(Error::Input("bit depth must be 8..=16".into()));
        }
        let chroma_width = usize::try_from(chroma.chroma_width(width))
            .map_err(|_| Error::Input("frame dimensions overflow".into()))?;
        let width_usize =
            usize::try_from(width).map_err(|_| Error::Input("frame dimensions overflow".into()))?;
        let height_usize = usize::try_from(height)
            .map_err(|_| Error::Input("frame dimensions overflow".into()))?;
        let n = width_usize
            .checked_mul(height_usize)
            .ok_or_else(|| Error::Input("frame dimensions overflow".into()))?;
        let cn = chroma_width
            .checked_mul(height_usize)
            .ok_or_else(|| Error::Input("frame dimensions overflow".into()))?;
        let s = bit_depth.saturating_sub(8) as u32;
        Ok(Frame {
            width,
            height,
            chroma,
            bit_depth,
            y: vec![(16u32 << s) as u16; n],
            cb: vec![(128u32 << s) as u16; cn],
            cr: vec![(128u32 << s) as u16; cn],
            alpha: with_alpha.then(|| vec![((1u32 << bit_depth) - 1) as u16; n]),
            interlace: Interlace::Progressive,
            color: ColorInfo::default(),
            aspect_ratio: 0,
            frame_rate_code: 0,
        })
    }

    #[must_use]
    pub fn chroma_width(&self) -> u32 {
        self.chroma.chroma_width(self.width)
    }

    #[must_use]
    pub fn is_interlaced(&self) -> bool {
        self.interlace != Interlace::Progressive
    }
}
