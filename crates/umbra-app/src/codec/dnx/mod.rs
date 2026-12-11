//! Origin: storytold/craft-libs (commit f9bc79a98c309c908380f4b75015384ba6ccc324)
//!   crates/video/src/dnx/mod.rs
//!   Licence: MIT OR Apache-2.0.
//!
//! Clean-room Avid DNxHD / DNxHR codec (SMPTE ST 2019-1 VC-3) with CPU twins and T4/GPU split
//! hooks (`M2-13`).

pub mod bits;
pub mod decode;
pub mod encode;
pub mod header;
pub mod spec_tables;
pub mod tables;

pub use decode::{
    DecodeOptions, DnxEntropyData, DnxGpuBlockMeta, decode_frame, decode_frame_entropy,
    decode_frame_entropy_into, decode_frame_with, probe,
};
pub use encode::{Encoder, EncoderConfig, encode_from_dct_blocks};
pub use header::{FieldCode, FrameHeader};
pub use tables::ri_frame_size;

/// Interpretation of the `CLF` color flag for 4:4:4 streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorInterpretation {
    #[default]
    FfmpegCompatible,
    Standard,
}

/// Codec errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Truncated,
    Invalid(&'static str),
    UnknownCid(u32),
    Row(usize),
    Input(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated => f.write_str("truncated VC-3 data"),
            Self::Invalid(msg) => write!(f, "invalid VC-3 data: {msg}"),
            Self::UnknownCid(cid) => write!(f, "unknown VC-3 compression ID {cid}"),
            Self::Row(row) => write!(f, "corrupt macroblock scan line {row}"),
            Self::Input(msg) => write!(f, "invalid encoder input: {msg}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Chroma subsampling (`SSC`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChromaFormat {
    Yuv420,
    Yuv422,
    Yuv444,
}

impl ChromaFormat {
    #[must_use]
    pub fn chroma_width(self, width: u32) -> u32 {
        match self {
            Self::Yuv444 => width,
            _ => width.div_ceil(2),
        }
    }

    #[must_use]
    pub fn chroma_height(self, height: u32) -> u32 {
        match self {
            Self::Yuv420 => height.div_ceil(2),
            _ => height,
        }
    }
}

/// Colour volume (`CLV`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ColorVolume {
    #[default]
    Bt709,
    Bt2020Ncl,
    Bt2020Cl,
    OutOfBand,
}

/// Frame scan structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Interlace {
    #[default]
    Progressive,
    TopFieldFirst,
    BottomFieldFirst,
}

/// DNxHR profiles (resolution-independent compression IDs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Profile {
    /// DNxHR LB (CID 1274), 8-bit.
    Lb,
    /// DNxHR SQ (CID 1273), 8-bit.
    Sq,
    /// DNxHR HQ (CID 1272), 8-bit.
    Hq,
    /// DNxHR HQX (CID 1271), 10- or 12-bit.
    Hqx,
    /// DNxHR 444 (CID 1270), 10- or 12-bit 4:4:4.
    R444,
}

impl Profile {
    #[must_use]
    pub fn cid(self) -> u32 {
        match self {
            Self::Lb => 1274,
            Self::Sq => 1273,
            Self::Hq => 1272,
            Self::Hqx => 1271,
            Self::R444 => 1270,
        }
    }

    #[must_use]
    pub fn from_cid(cid: u32) -> Option<Profile> {
        [Self::Lb, Self::Sq, Self::Hq, Self::Hqx, Self::R444].into_iter().find(|p| p.cid() == cid)
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Lb => "DNxHR LB",
            Self::Sq => "DNxHR SQ",
            Self::Hq => "DNxHR HQ",
            Self::Hqx => "DNxHR HQX",
            Self::R444 => "DNxHR 444",
        }
    }

    /// CBR frame size for a raster (equation 7.1).
    #[must_use]
    pub fn frame_size(self, width: u32, height: u32) -> u32 {
        let c0 = match self {
            Self::Lb => 188_416,
            Self::Sq => 606_208,
            Self::Hq | Self::Hqx => 917_504,
            Self::R444 => 1_835_008,
        };
        ri_frame_size(width, height, c0, false)
    }
}

/// Human-readable name for a VC-3 compression ID.
#[must_use]
pub fn cid_name(cid: u32) -> String {
    if let Some(p) = Profile::from_cid(cid) {
        return p.name().into();
    }
    match cid {
        1235 => "DNxHD 1080p 10-bit (CID 1235)".into(),
        1237 => "DNxHD 1080p 8-bit (CID 1237)".into(),
        1238 => "DNxHD 1080p 8-bit (CID 1238)".into(),
        1241 => "DNxHD 1080i 10-bit (CID 1241)".into(),
        1242 => "DNxHD 1080i 8-bit (CID 1242)".into(),
        1243 => "DNxHD 1080i 8-bit (CID 1243)".into(),
        1244 => "DNxHD 1080i thin raster (CID 1244)".into(),
        1250 => "DNxHD 720p 10-bit (CID 1250)".into(),
        1251 => "DNxHD 720p 8-bit (CID 1251)".into(),
        1252 => "DNxHD 720p 8-bit (CID 1252)".into(),
        1253 => "DNxHD 1080p 36 (CID 1253)".into(),
        1256 => "DNxHD 444 10-bit (CID 1256)".into(),
        1258 => "DNxHD 720p thin raster (CID 1258)".into(),
        1259 => "DNxHD 1080p thin raster (CID 1259)".into(),
        1260 => "DNxHD 1080i thin raster (CID 1260)".into(),
        _ => format!("VC-3 (CID {cid})"),
    }
}

/// Decoded (or to-be-encoded) picture: planar `u16` samples, rows packed without padding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub chroma: ChromaFormat,
    pub rgb: bool,
    pub bit_depth: u8,
    pub y: Vec<u16>,
    pub cb: Vec<u16>,
    pub cr: Vec<u16>,
    pub alpha: Option<Vec<u16>>,
    pub interlace: Interlace,
    pub color_volume: ColorVolume,
    pub cid: u32,
    pub par: (u16, u16),
}

impl Frame {
    /// A black (video-range) frame.
    #[must_use]
    pub fn new(
        width: u32,
        height: u32,
        chroma: ChromaFormat,
        bit_depth: u8,
        with_alpha: bool,
    ) -> Frame {
        let bit_depth = bit_depth.clamp(8, 16);
        let n = (width as usize).saturating_mul(height as usize);
        let cw = chroma.chroma_width(width) as usize;
        let ch = chroma.chroma_height(height) as usize;
        let cn = cw.saturating_mul(ch);
        let s = u32::from(bit_depth - 8);
        let alpha_max = if bit_depth >= 16 { 0xffff } else { ((1u32 << bit_depth) - 1) as u16 };
        Frame {
            width,
            height,
            chroma,
            rgb: false,
            bit_depth,
            y: vec![(16u32 << s) as u16; n],
            cb: vec![(128u32 << s) as u16; cn],
            cr: vec![(128u32 << s) as u16; cn],
            alpha: with_alpha.then(|| vec![alpha_max; n]),
            interlace: Interlace::Progressive,
            color_volume: ColorVolume::Bt709,
            cid: 0,
            par: (0, 0),
        }
    }

    pub(crate) fn new_like(h: &FrameHeader, width: u32, height: u32) -> Frame {
        let mut f = Frame::new(width, height, h.chroma, h.bit_depth, h.alpha);
        f.rgb = h.rgb_planes();
        f.color_volume = h.color_volume;
        f.cid = h.cid;
        f.par = h.par;
        f
    }

    #[must_use]
    pub fn chroma_width(&self) -> u32 {
        self.chroma.chroma_width(self.width)
    }

    #[must_use]
    pub fn chroma_height(&self) -> u32 {
        self.chroma.chroma_height(self.height)
    }
}
