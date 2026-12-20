//! CPU reference Y'CbCr / planar media decoding, 4-tap Catmull-Rom chroma
//! upsampling with siting, and analytic input colour space conversion
//! (`docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §7.3, `docs/SPEC_COLOR_PAGE.md` §3-4).

use crate::gamut::{self, BT470_BG, DMat3, DVec3, Primaries, SMPTE_170M};
use crate::luma::{BT601, BT709, BT2020, LumaWeights};
use crate::transfer::{acescct, bt1886, gamma22, hlg, pq, srgb, umbra_intermediate};

/// Y'CbCr luma/chroma matrix standard (NCL).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YuvMatrix {
    Bt601,
    Bt709,
    Bt2020Ncl,
    IdentityRgb,
}

impl YuvMatrix {
    /// Parse an FFmpeg `colorspace` string, falling back to resolution (`<720` -> BT.601 else BT.709).
    #[must_use]
    pub fn from_ffmpeg(color_matrix: &str, pixel_format: &str, height: u32) -> Self {
        let fmt = pixel_format.to_ascii_lowercase();
        if fmt.starts_with("rgb") || fmt.starts_with("bgr") || fmt.starts_with("gbr") {
            return Self::IdentityRgb;
        }
        let m = color_matrix.trim().to_ascii_lowercase();
        if m.contains("2020") {
            Self::Bt2020Ncl
        } else if m.contains("470") || m.contains("170") || m.contains("601") || m.contains("fcc") {
            Self::Bt601
        } else if m.contains("709") {
            Self::Bt709
        } else if m == "gbr" || m == "rgb" {
            Self::IdentityRgb
        } else if height > 0 && height < 720 {
            Self::Bt601
        } else {
            Self::Bt709
        }
    }

    /// Luma weights `(Kr, Kg, Kb)` for this matrix.
    #[must_use]
    pub const fn luma_weights(self) -> LumaWeights {
        match self {
            Self::Bt601 => BT601,
            Self::Bt709 | Self::IdentityRgb => BT709,
            Self::Bt2020Ncl => BT2020,
        }
    }
}

/// Code-value quantization range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorRange {
    Video,
    Full,
}

impl ColorRange {
    /// Parse an FFmpeg `color_range` string (`tv`/`pc`, including `yuvj*` legacy MJPEG full range).
    #[must_use]
    pub fn from_ffmpeg(color_range: &str, pixel_format: &str, is_rgb: bool) -> Self {
        let r = color_range.trim().to_ascii_lowercase();
        if r == "pc" || r == "jpeg" || r == "full" {
            Self::Full
        } else if r == "tv" || r == "mpeg" || r == "limited" {
            Self::Video
        } else if is_rgb || pixel_format.to_ascii_lowercase().starts_with("yuvj") {
            Self::Full
        } else {
            Self::Video
        }
    }
}

/// Subsampled chroma sample placement relative to luma sample centers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromaSiting {
    Left,
    Center,
    TopLeft,
    Top,
    BottomLeft,
    Bottom,
}

impl ChromaSiting {
    /// Parse an FFmpeg `chroma_location` name (`left`, `center`, `topleft`, etc.).
    #[must_use]
    pub fn from_ffmpeg(chroma_location: &str) -> Self {
        match chroma_location.trim().to_ascii_lowercase().as_str() {
            "center" => Self::Center,
            "topleft" => Self::TopLeft,
            "top" => Self::Top,
            "bottomleft" => Self::BottomLeft,
            "bottom" => Self::Bottom,
            _ => Self::Left,
        }
    }

    /// Return `(step, origin)` such that `chroma_coord = luma_px * step + origin` for subsampling `(sub_x, sub_y)`.
    #[must_use]
    pub const fn step_and_origin(self, sub_x: u8, sub_y: u8) -> ([f32; 2], [f32; 2]) {
        let (step_x, origin_x) = if sub_x <= 1 {
            (1.0_f32, 0.0_f32)
        } else {
            match self {
                Self::Left | Self::TopLeft | Self::BottomLeft => (0.5, 0.0),
                Self::Center | Self::Top | Self::Bottom => (0.5, -0.25),
            }
        };
        let (step_y, origin_y) = if sub_y <= 1 {
            (1.0_f32, 0.0_f32)
        } else {
            match self {
                Self::Left | Self::Center => (0.5, -0.25),
                Self::TopLeft | Self::Top => (0.5, 0.0),
                Self::BottomLeft | Self::Bottom => (0.5, -0.5),
            }
        };
        ([step_x, step_y], [origin_x, origin_y])
    }
}

/// Physical plane arrangement from FFmpeg pixel formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaneLayoutKind {
    Planar3,
    SemiPlanar2,
    PlanarGbr,
    PackedRgb3,
    PackedRgba4,
}

/// Decoded pixel format attributes required for both CPU reference & GPU upload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelFormatSpec {
    pub layout: PlaneLayoutKind,
    pub bit_depth: u8,
    pub msb_aligned: bool,
    pub sub_x: u8,
    pub sub_y: u8,
    pub is_rgb: bool,
    pub swap_rb: bool,
}

impl PixelFormatSpec {
    /// Resolve FFmpeg pixel format name (plus probed `bit_depth`) into upload & decode attributes.
    pub fn from_ffmpeg(pixel_format: &str, bit_depth_hint: u8) -> Result<Self, String> {
        let fmt = pixel_format.trim().to_ascii_lowercase();
        let spec = match fmt.as_str() {
            "yuv420p" | "yuvj420p" => Self {
                layout: PlaneLayoutKind::Planar3,
                bit_depth: 8,
                msb_aligned: false,
                sub_x: 2,
                sub_y: 2,
                is_rgb: false,
                swap_rb: false,
            },
            "yuv422p" | "yuvj422p" => Self {
                layout: PlaneLayoutKind::Planar3,
                bit_depth: 8,
                msb_aligned: false,
                sub_x: 2,
                sub_y: 1,
                is_rgb: false,
                swap_rb: false,
            },
            "yuv444p" | "yuvj444p" => Self {
                layout: PlaneLayoutKind::Planar3,
                bit_depth: 8,
                msb_aligned: false,
                sub_x: 1,
                sub_y: 1,
                is_rgb: false,
                swap_rb: false,
            },
            "nv12" => Self {
                layout: PlaneLayoutKind::SemiPlanar2,
                bit_depth: 8,
                msb_aligned: false,
                sub_x: 2,
                sub_y: 2,
                is_rgb: false,
                swap_rb: false,
            },
            "nv16" => Self {
                layout: PlaneLayoutKind::SemiPlanar2,
                bit_depth: 8,
                msb_aligned: false,
                sub_x: 2,
                sub_y: 1,
                is_rgb: false,
                swap_rb: false,
            },
            "yuv420p10le" => Self {
                layout: PlaneLayoutKind::Planar3,
                bit_depth: 10,
                msb_aligned: false,
                sub_x: 2,
                sub_y: 2,
                is_rgb: false,
                swap_rb: false,
            },
            "yuv422p10le" => Self {
                layout: PlaneLayoutKind::Planar3,
                bit_depth: 10,
                msb_aligned: false,
                sub_x: 2,
                sub_y: 1,
                is_rgb: false,
                swap_rb: false,
            },
            "yuv444p10le" => Self {
                layout: PlaneLayoutKind::Planar3,
                bit_depth: 10,
                msb_aligned: false,
                sub_x: 1,
                sub_y: 1,
                is_rgb: false,
                swap_rb: false,
            },
            "yuv420p12le" => Self {
                layout: PlaneLayoutKind::Planar3,
                bit_depth: 12,
                msb_aligned: false,
                sub_x: 2,
                sub_y: 2,
                is_rgb: false,
                swap_rb: false,
            },
            "yuv422p12le" => Self {
                layout: PlaneLayoutKind::Planar3,
                bit_depth: 12,
                msb_aligned: false,
                sub_x: 2,
                sub_y: 1,
                is_rgb: false,
                swap_rb: false,
            },
            "yuv444p12le" => Self {
                layout: PlaneLayoutKind::Planar3,
                bit_depth: 12,
                msb_aligned: false,
                sub_x: 1,
                sub_y: 1,
                is_rgb: false,
                swap_rb: false,
            },
            "yuv420p16le" => Self {
                layout: PlaneLayoutKind::Planar3,
                bit_depth: 16,
                msb_aligned: false,
                sub_x: 2,
                sub_y: 2,
                is_rgb: false,
                swap_rb: false,
            },
            "yuv422p16le" => Self {
                layout: PlaneLayoutKind::Planar3,
                bit_depth: 16,
                msb_aligned: false,
                sub_x: 2,
                sub_y: 1,
                is_rgb: false,
                swap_rb: false,
            },
            "yuv444p16le" => Self {
                layout: PlaneLayoutKind::Planar3,
                bit_depth: 16,
                msb_aligned: false,
                sub_x: 1,
                sub_y: 1,
                is_rgb: false,
                swap_rb: false,
            },
            "p010le" => Self {
                layout: PlaneLayoutKind::SemiPlanar2,
                bit_depth: 10,
                msb_aligned: true,
                sub_x: 2,
                sub_y: 2,
                is_rgb: false,
                swap_rb: false,
            },
            "p210le" => Self {
                layout: PlaneLayoutKind::SemiPlanar2,
                bit_depth: 10,
                msb_aligned: true,
                sub_x: 2,
                sub_y: 1,
                is_rgb: false,
                swap_rb: false,
            },
            "p016le" => Self {
                layout: PlaneLayoutKind::SemiPlanar2,
                bit_depth: 16,
                msb_aligned: false,
                sub_x: 2,
                sub_y: 2,
                is_rgb: false,
                swap_rb: false,
            },
            "p216le" => Self {
                layout: PlaneLayoutKind::SemiPlanar2,
                bit_depth: 16,
                msb_aligned: false,
                sub_x: 2,
                sub_y: 1,
                is_rgb: false,
                swap_rb: false,
            },
            "gbrp" => Self {
                layout: PlaneLayoutKind::PlanarGbr,
                bit_depth: 8,
                msb_aligned: false,
                sub_x: 1,
                sub_y: 1,
                is_rgb: true,
                swap_rb: false,
            },
            "gbrp10le" | "gbrp12le" | "gbrp16le" => Self {
                layout: PlaneLayoutKind::PlanarGbr,
                bit_depth: if bit_depth_hint > 8 { bit_depth_hint } else { 10 },
                msb_aligned: false,
                sub_x: 1,
                sub_y: 1,
                is_rgb: true,
                swap_rb: false,
            },
            "rgb24" => Self {
                layout: PlaneLayoutKind::PackedRgb3,
                bit_depth: 8,
                msb_aligned: false,
                sub_x: 1,
                sub_y: 1,
                is_rgb: true,
                swap_rb: false,
            },
            "bgr24" => Self {
                layout: PlaneLayoutKind::PackedRgb3,
                bit_depth: 8,
                msb_aligned: false,
                sub_x: 1,
                sub_y: 1,
                is_rgb: true,
                swap_rb: true,
            },
            "rgba" => Self {
                layout: PlaneLayoutKind::PackedRgba4,
                bit_depth: 8,
                msb_aligned: false,
                sub_x: 1,
                sub_y: 1,
                is_rgb: true,
                swap_rb: false,
            },
            "bgra" => Self {
                layout: PlaneLayoutKind::PackedRgba4,
                bit_depth: 8,
                msb_aligned: false,
                sub_x: 1,
                sub_y: 1,
                is_rgb: true,
                swap_rb: true,
            },
            "rgb48le" => Self {
                layout: PlaneLayoutKind::PackedRgb3,
                bit_depth: 16,
                msb_aligned: false,
                sub_x: 1,
                sub_y: 1,
                is_rgb: true,
                swap_rb: false,
            },
            "rgba64le" => Self {
                layout: PlaneLayoutKind::PackedRgba4,
                bit_depth: 16,
                msb_aligned: false,
                sub_x: 1,
                sub_y: 1,
                is_rgb: true,
                swap_rb: false,
            },
            _ => return Err(format!("unsupported pixel format '{pixel_format}'")),
        };
        Ok(spec)
    }
}

/// Analytic input transfer functions supported by `csc.wgsl` and CPU reference (`M2-04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputTransfer {
    Linear,
    UmbraIntermediate,
    AcesCct,
    Srgb,
    Bt1886,
    Pq100,
    Hlg,
    Gamma22,
}

impl InputTransfer {
    /// Shader transfer identifier matching `shaders/color/csc.wgsl`.
    #[must_use]
    pub const fn shader_id(self) -> i32 {
        match self {
            Self::Linear => 0,
            Self::UmbraIntermediate => 1,
            Self::AcesCct => 2,
            Self::Srgb => 3,
            Self::Bt1886 => 4,
            Self::Pq100 => 5,
            Self::Hlg => 6,
            Self::Gamma22 => 7,
        }
    }

    /// Resolve FFmpeg `color_transfer` tag + optional clip `input_color_space` override.
    #[must_use]
    pub fn from_ffmpeg_and_override(
        color_transfer: &str,
        input_color_space: &str,
        is_rgb: bool,
    ) -> Self {
        let ov = input_color_space.trim().to_ascii_lowercase();
        if !ov.is_empty() {
            if ov.contains("linear") {
                return Self::Linear;
            }
            if ov.contains("intermediate") {
                return Self::UmbraIntermediate;
            }
            if ov.contains("acescct") {
                return Self::AcesCct;
            }
            if ov.contains("srgb") {
                return Self::Srgb;
            }
            if ov.contains("pq") || ov.contains("2084") {
                return Self::Pq100;
            }
            if ov.contains("hlg") || ov.contains("b67") {
                return Self::Hlg;
            }
            if ov.contains("2.2") || ov.contains("gamma22") {
                return Self::Gamma22;
            }
            if ov.contains("709") || ov.contains("1886") || ov.contains("2.4") {
                return Self::Bt1886;
            }
        }
        let trc = color_transfer.trim().to_ascii_lowercase();
        if trc.contains("2084") || trc.contains("pq") {
            Self::Pq100
        } else if trc.contains("b67") || trc.contains("hlg") {
            Self::Hlg
        } else if trc.contains("61966") || trc.contains("srgb") {
            Self::Srgb
        } else if trc == "linear" {
            Self::Linear
        } else if is_rgb && trc.is_empty() {
            Self::Srgb
        } else {
            // Resolve "Rec.709 Gamma 2.4" default (SPEC_COLOR_PAGE §3.3, §4.1).
            Self::Bt1886
        }
    }

    /// Decode a signal-referred channel value to scene-linear (`1.0 = 100 nits` for PQ).
    #[must_use]
    pub fn decode_f64(self, v: f64, ref_white_nits: f64) -> f64 {
        match self {
            Self::Linear => v,
            Self::UmbraIntermediate => umbra_intermediate::decode(v),
            Self::AcesCct => acescct::decode(v),
            Self::Srgb => srgb::decode(v),
            Self::Bt1886 => bt1886::decode(v),
            Self::Pq100 => pq::decode(v) * (10_000.0 / ref_white_nits.max(1.0)),
            Self::Hlg => hlg::decode(v),
            Self::Gamma22 => gamma22::decode(v),
        }
    }

    /// Encode a scene-linear channel value (`1.0 = 100 nits` for PQ) to signal space.
    #[must_use]
    pub fn encode_f64(self, l: f64, ref_white_nits: f64) -> f64 {
        match self {
            Self::Linear => l,
            Self::UmbraIntermediate => umbra_intermediate::encode(l),
            Self::AcesCct => acescct::encode(l),
            Self::Srgb => srgb::encode(l.clamp(0.0, 1.0)),
            Self::Bt1886 => bt1886::encode(l.clamp(0.0, 1.0)),
            Self::Pq100 => pq::encode(l * ref_white_nits / 10_000.0),
            Self::Hlg => hlg::encode(l),
            Self::Gamma22 => gamma22::encode(l.clamp(0.0, 1.0)),
        }
    }
}

/// Returns `true` when `input_color_space` is empty or handled by analytic `csc.wgsl` math.
/// Returns `false` for camera logs / named OCIO spaces (`ARRI LogC4`, `Sony S-Log3 ...`, etc.).
#[must_use]
pub fn is_analytic_color_space(input_color_space: &str) -> bool {
    let ov = input_color_space.trim().to_ascii_lowercase();
    if ov.is_empty() {
        return true;
    }
    const ANALYTIC_TOKENS: &[&str] = &[
        "linear",
        "rec.709",
        "rec709",
        "bt.709",
        "bt709",
        "1886",
        "srgb",
        "gamma 2.4",
        "gamma24",
        "gamma 2.2",
        "gamma22",
        "rec.2020",
        "rec2020",
        "rec.2100",
        "rec2100",
        "pq",
        "2084",
        "hlg",
        "b67",
        "p3",
        "uwg",
        "umbra wide gamut",
        "umbra intermediate",
        "acescct",
        "acescg",
        "aces2065",
        "ap0",
        "ap1",
        "raw",
    ];
    // Explicitly exclude camera log names that also mention Rec.2020 / BT.2020 (e.g. Nikon N-Log BT.2020).
    const OCIO_ONLY_TOKENS: &[&str] = &[
        "logc",
        "s-log",
        "slog",
        "c-log",
        "canon log",
        "v-log",
        "vlog",
        "log3g10",
        "film gen",
        "f-log",
        "flog",
        "n-log",
        "nlog",
        "d-log",
        "dlog",
        "cineon",
    ];
    if OCIO_ONLY_TOKENS.iter().any(|t| ov.contains(t)) {
        return false;
    }
    ANALYTIC_TOKENS.iter().any(|t| ov.contains(t))
}

/// Resolve CIE 1931 chromaticities from FFmpeg `color_primaries` or `input_color_space` override.
#[must_use]
pub fn resolve_src_primaries(color_primaries: &str, input_color_space: &str) -> Primaries {
    let ov = input_color_space.trim().to_ascii_lowercase();
    if ov.contains("2020") || ov.contains("2100") {
        return gamut::REC2020;
    }
    if ov.contains("p3") {
        return gamut::P3_D65;
    }
    if ov.contains("ap1") || ov.contains("acescct") {
        return gamut::ACES_AP1;
    }
    if ov.contains("ap0") {
        return gamut::ACES_AP0;
    }
    if ov.contains("uwg") || ov.contains("wide gamut") {
        return gamut::UMBRA_WIDE_GAMUT;
    }
    if ov.contains("709") || ov.contains("srgb") {
        return gamut::REC709;
    }

    let p = color_primaries.trim().to_ascii_lowercase();
    if p.contains("2020") {
        gamut::REC2020
    } else if p.contains("432") || p.contains("p3") {
        gamut::P3_D65
    } else if p.contains("170") || p.contains("smpte240") {
        SMPTE_170M
    } else if p.contains("470bg") {
        BT470_BG
    } else {
        gamut::REC709
    }
}

/// Full frame colour/layout description for YUV->RGB and input CSC.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct YuvFrameDesc {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormatSpec,
    pub matrix: YuvMatrix,
    pub range: ColorRange,
    pub siting: ChromaSiting,
    pub in_transfer: InputTransfer,
    pub src_primaries: Primaries,
}

/// Input container/stream metadata tags for building a [`YuvFrameDesc`].
#[derive(Debug, Clone, Copy, Default)]
pub struct StreamColorTags<'a> {
    pub width: u32,
    pub height: u32,
    pub pixel_format: &'a str,
    pub bit_depth: u8,
    pub color_matrix: &'a str,
    pub color_range: &'a str,
    pub color_primaries: &'a str,
    pub color_transfer: &'a str,
    pub chroma_location: &'a str,
    pub input_color_space: &'a str,
}

impl YuvFrameDesc {
    /// Derive [`YuvFrameDesc`] from decoded stream tags and an optional clip `input_color_space` override.
    pub fn from_stream_tags(tags: StreamColorTags<'_>) -> Result<Self, String> {
        if tags.width == 0 || tags.height == 0 {
            return Err(format!("invalid frame dimensions {}x{}", tags.width, tags.height));
        }
        let format = PixelFormatSpec::from_ffmpeg(tags.pixel_format, tags.bit_depth)?;
        let matrix = YuvMatrix::from_ffmpeg(tags.color_matrix, tags.pixel_format, tags.height);
        let range = ColorRange::from_ffmpeg(tags.color_range, tags.pixel_format, format.is_rgb);
        let siting = ChromaSiting::from_ffmpeg(tags.chroma_location);
        let in_transfer = InputTransfer::from_ffmpeg_and_override(
            tags.color_transfer,
            tags.input_color_space,
            format.is_rgb,
        );
        let src_primaries = resolve_src_primaries(tags.color_primaries, tags.input_color_space);
        Ok(Self {
            width: tags.width,
            height: tags.height,
            format,
            matrix,
            range,
            siting,
            in_transfer,
            src_primaries,
        })
    }

    /// Chroma plane `(width, height)`.
    #[must_use]
    pub const fn chroma_dims(self) -> (u32, u32) {
        let sx = self.format.sub_x as u32;
        let sy = self.format.sub_y as u32;
        (self.width.div_ceil(sx), self.height.div_ceil(sy))
    }

    /// Quantization parameters `(tex_to_code_scale, y_black, y_scale, c_mid, c_scale)`.
    #[must_use]
    pub fn quantization_params(self) -> (f64, f64, f64, f64, f64) {
        let b = u32::from(self.format.bit_depth.clamp(8, 16));
        let max_code = f64::from((1_u32 << b) - 1);
        let tex_to_code_scale = if b <= 8 {
            255.0
        } else if self.format.msb_aligned {
            65_535.0 / f64::from(1_u32 << (16 - b))
        } else {
            65_535.0
        };
        let shift = b - 8;
        match self.range {
            ColorRange::Video => {
                let y_black = f64::from(16_u32 << shift);
                let y_scale = f64::from(219_u32 << shift);
                let c_mid = f64::from(1_u32 << (b - 1));
                let c_scale = f64::from(224_u32 << shift);
                (tex_to_code_scale, y_black, y_scale, c_mid, c_scale)
            }
            ColorRange::Full => {
                let c_mid = f64::from(1_u32 << (b - 1));
                (tex_to_code_scale, 0.0, max_code, c_mid, max_code)
            }
        }
    }

    /// Build WGSL `YuvToRgbParams` uniform arrays (`[vec4f; 5]`) matching `yuv_to_rgb.wgsl`.
    #[must_use]
    pub fn to_wgsl_uniforms(self) -> YuvToRgbUniformData {
        let (cw, ch) = self.chroma_dims();
        let (step, origin) = self.siting.step_and_origin(self.format.sub_x, self.format.sub_y);
        let (tex_to_code, y_black, y_scale, c_mid, c_scale) = self.quantization_params();
        let luma = self.matrix.luma_weights();

        let matrix_mode = match self.format.layout {
            PlaneLayoutKind::PackedRgb3 | PlaneLayoutKind::PackedRgba4 => 1.0,
            PlaneLayoutKind::PlanarGbr => 2.0,
            PlaneLayoutKind::Planar3 | PlaneLayoutKind::SemiPlanar2 => {
                if self.matrix == YuvMatrix::IdentityRgb { 2.0 } else { 0.0 }
            }
        };
        let layout_mode = match self.format.layout {
            PlaneLayoutKind::SemiPlanar2 => 1.0,
            _ => 0.0,
        };
        let swap_rb = if self.format.swap_rb { 1.0 } else { 0.0 };

        YuvToRgbUniformData {
            dims: [self.width as f32, self.height as f32, cw as f32, ch as f32],
            chroma: [step[0], step[1], origin[0], origin[1]],
            range_y: [tex_to_code as f32, y_black as f32, y_scale as f32, c_mid as f32],
            mode: [c_scale as f32, matrix_mode, layout_mode, swap_rb],
            luma_k: [luma.kr, luma.kg, luma.kb, 0.0],
        }
    }
}

/// WGSL uniform layout matching `shaders/color/yuv_to_rgb.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct YuvToRgbUniformData {
    pub dims: [f32; 4],
    pub chroma: [f32; 4],
    pub range_y: [f32; 4],
    pub mode: [f32; 4],
    pub luma_k: [f32; 4],
}

/// View over one packed plane buffer in CPU memory.
#[derive(Debug, Clone, Copy)]
pub struct PlaneDataRef<'a> {
    pub width: u32,
    pub height: u32,
    pub row_bytes: usize,
    pub data: &'a [u8],
}

#[inline]
fn catmull_rom_weights(t: f64) -> [f64; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [
        -0.5 * t + t2 - 0.5 * t3,
        1.0 - 2.5 * t2 + 1.5 * t3,
        0.5 * t + 2.0 * t2 - 1.5 * t3,
        -0.5 * t2 + 0.5 * t3,
    ]
}

fn read_plane_sample_norm(
    plane: &PlaneDataRef<'_>,
    x: usize,
    y: usize,
    is_16bit: bool,
    channel: usize,
    stride_elems: usize,
) -> f64 {
    let cx = x.min(plane.width as usize - 1);
    let cy = y.min(plane.height as usize - 1);
    let bpc = if is_16bit { 2 } else { 1 };
    let off = cy * plane.row_bytes + (cx * stride_elems + channel) * bpc;
    if is_16bit {
        let v = u16::from_le_bytes([plane.data[off], plane.data[off + 1]]);
        f64::from(v) / 65_535.0
    } else {
        f64::from(plane.data[off]) / 255.0
    }
}

fn sample_chroma_4tap(
    desc: &YuvFrameDesc,
    planes: &[PlaneDataRef<'_>],
    x: u32,
    y: u32,
) -> Result<(f64, f64), String> {
    let is_16 = desc.format.bit_depth > 8;
    let semi = desc.format.layout == PlaneLayoutKind::SemiPlanar2;
    let u_plane = planes.get(1).ok_or_else(|| "missing chroma plane 1".to_owned())?;
    let v_plane = if semi {
        u_plane
    } else {
        planes.get(2).ok_or_else(|| "missing chroma plane 2".to_owned())?
    };

    let stride = if semi { 2 } else { 1 };
    let v_ch = if semi { 1 } else { 0 };
    let cw = u_plane.width as usize;
    let ch = u_plane.height as usize;

    let read_uv = |cx: usize, cy: usize| -> (f64, f64) {
        let px = cx.min(cw - 1);
        let py = cy.min(ch - 1);
        (
            read_plane_sample_norm(u_plane, px, py, is_16, 0, stride),
            read_plane_sample_norm(v_plane, px, py, is_16, v_ch, stride),
        )
    };

    if desc.format.sub_x <= 1 && desc.format.sub_y <= 1 {
        return Ok(read_uv(x as usize, y as usize));
    }

    let (step, origin) = desc.siting.step_and_origin(desc.format.sub_x, desc.format.sub_y);
    let fx = f64::from(x) * f64::from(step[0]) + f64::from(origin[0]);
    let ix = fx.floor() as isize;
    let wx = catmull_rom_weights(fx - (ix as f64));

    let sample_row = |cy: usize| -> (f64, f64) {
        let mut su = 0.0;
        let mut sv = 0.0;
        for k in 0..4isize {
            let sx = (ix + k - 1).clamp(0, (cw as isize) - 1) as usize;
            let (u, v) = read_uv(sx, cy);
            su += wx[k as usize] * u;
            sv += wx[k as usize] * v;
        }
        (su, sv)
    };

    if desc.format.sub_y <= 1 {
        return Ok(sample_row((y as usize).min(ch - 1)));
    }

    let fy = f64::from(y) * f64::from(step[1]) + f64::from(origin[1]);
    let iy = fy.floor() as isize;
    let wy = catmull_rom_weights(fy - (iy as f64));
    let mut su = 0.0;
    let mut sv = 0.0;
    for k in 0..4isize {
        let sy = (iy + k - 1).clamp(0, (ch as isize) - 1) as usize;
        let (ru, rv) = sample_row(sy);
        su += wy[k as usize] * ru;
        sv += wy[k as usize] * rv;
    }
    Ok((su, sv))
}

/// CPU reference conversion of decoded planes to signal-referred `Rgba32Float` (`yuv_to_rgb.wgsl` oracle).
pub fn cpu_yuv_to_signal_rgba32f(
    desc: &YuvFrameDesc,
    planes: &[PlaneDataRef<'_>],
) -> Result<Vec<[f32; 4]>, String> {
    if planes.is_empty() {
        return Err("empty plane slice".to_owned());
    }
    let w = desc.width as usize;
    let h = desc.height as usize;
    let is_16 = desc.format.bit_depth > 8;
    let (tex_to_code, y_black, y_scale, c_mid, c_scale) = desc.quantization_params();
    let weights = desc.matrix.luma_weights();
    let kr = f64::from(weights.kr);
    let kg = f64::from(weights.kg);
    let kb = f64::from(weights.kb);

    let mut out = Vec::with_capacity(w * h);
    let p0 = &planes[0];

    for y in 0..h {
        for x in 0..w {
            let rgba = match desc.format.layout {
                PlaneLayoutKind::PackedRgb3 => {
                    let r = read_plane_sample_norm(p0, x, y, is_16, 0, 3);
                    let g = read_plane_sample_norm(p0, x, y, is_16, 1, 3);
                    let b = read_plane_sample_norm(p0, x, y, is_16, 2, 3);
                    if desc.format.swap_rb {
                        [b as f32, g as f32, r as f32, 1.0]
                    } else {
                        [r as f32, g as f32, b as f32, 1.0]
                    }
                }
                PlaneLayoutKind::PackedRgba4 => {
                    let r = read_plane_sample_norm(p0, x, y, is_16, 0, 4);
                    let g = read_plane_sample_norm(p0, x, y, is_16, 1, 4);
                    let b = read_plane_sample_norm(p0, x, y, is_16, 2, 4);
                    let a = read_plane_sample_norm(p0, x, y, is_16, 3, 4);
                    if desc.format.swap_rb {
                        [b as f32, g as f32, r as f32, a as f32]
                    } else {
                        [r as f32, g as f32, b as f32, a as f32]
                    }
                }
                PlaneLayoutKind::PlanarGbr => {
                    let p1 = planes.get(1).ok_or_else(|| "missing GBR plane 1".to_owned())?;
                    let p2 = planes.get(2).ok_or_else(|| "missing GBR plane 2".to_owned())?;
                    let g_raw = read_plane_sample_norm(p0, x, y, is_16, 0, 1) * tex_to_code;
                    let b_raw = read_plane_sample_norm(p1, x, y, is_16, 0, 1) * tex_to_code;
                    let r_raw = read_plane_sample_norm(p2, x, y, is_16, 0, 1) * tex_to_code;
                    let r = (r_raw - y_black) / y_scale;
                    let g = (g_raw - y_black) / y_scale;
                    let b = (b_raw - y_black) / y_scale;
                    [r as f32, g as f32, b as f32, 1.0]
                }
                PlaneLayoutKind::Planar3 | PlaneLayoutKind::SemiPlanar2 => {
                    let y_norm = read_plane_sample_norm(p0, x, y, is_16, 0, 1);
                    let (u_norm, v_norm) = sample_chroma_4tap(desc, planes, x as u32, y as u32)?;
                    let y_val = (y_norm * tex_to_code - y_black) / y_scale;
                    let cb = (u_norm * tex_to_code - c_mid) / c_scale;
                    let cr = (v_norm * tex_to_code - c_mid) / c_scale;
                    let r = y_val + 2.0 * (1.0 - kr) * cr;
                    let b = y_val + 2.0 * (1.0 - kb) * cb;
                    let g = (y_val - kr * r - kb * b) / kg;
                    [r as f32, g as f32, b as f32, 1.0]
                }
            };
            out.push(rgba);
        }
    }
    Ok(out)
}

/// CPU reference full conversion: Y'CbCr/RGB planes -> signal RGB -> analytic working space (`Rgba32Float`).
pub fn cpu_yuv_to_working_rgba32f(
    desc: &YuvFrameDesc,
    planes: &[PlaneDataRef<'_>],
    dst_primaries: Option<&Primaries>,
    out_transfer: InputTransfer,
    ref_white_nits: f64,
) -> Result<Vec<[f32; 4]>, String> {
    let mut px = cpu_yuv_to_signal_rgba32f(desc, planes)?;
    let mat = match dst_primaries {
        Some(dst) => gamut::conversion(&desc.src_primaries, dst),
        None => DMat3::IDENTITY,
    };
    for p in &mut px {
        let lin = DVec3::new(
            desc.in_transfer.decode_f64(f64::from(p[0]), ref_white_nits),
            desc.in_transfer.decode_f64(f64::from(p[1]), ref_white_nits),
            desc.in_transfer.decode_f64(f64::from(p[2]), ref_white_nits),
        );
        let converted = mat * lin;
        *p = [
            out_transfer.encode_f64(converted.x, ref_white_nits) as f32,
            out_transfer.encode_f64(converted.y, ref_white_nits) as f32,
            out_transfer.encode_f64(converted.z, ref_white_nits) as f32,
            p[3],
        ];
    }
    Ok(px)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_ycbcr_sample(
        rgb: [f64; 3],
        luma: LumaWeights,
        range: ColorRange,
        bit_depth: u8,
    ) -> (u16, u16, u16) {
        let [y, cb, cr] = luma.to_ycbcr([rgb[0] as f32, rgb[1] as f32, rgb[2] as f32]);
        let sh = u32::from(bit_depth - 8);
        let max_code = f64::from((1_u32 << bit_depth) - 1);
        let (yb, ys, cm, cs) = match range {
            ColorRange::Video => (
                f64::from(16_u32 << sh),
                f64::from(219_u32 << sh),
                f64::from(1_u32 << (bit_depth - 1)),
                f64::from(224_u32 << sh),
            ),
            ColorRange::Full => (0.0, max_code, f64::from(1_u32 << (bit_depth - 1)), max_code),
        };
        let qy = (f64::from(y) * ys + yb).round().clamp(0.0, max_code) as u16;
        let qu = (f64::from(cb) * cs + cm).round().clamp(0.0, max_code) as u16;
        let qv = (f64::from(cr) * cs + cm).round().clamp(0.0, max_code) as u16;
        (qy, qu, qv)
    }

    #[test]
    fn matrices_and_ranges_roundtrip_solid_colors() -> Result<(), String> {
        for (matrix, mat_tag, luma) in [
            (YuvMatrix::Bt601, "smpte170m", BT601),
            (YuvMatrix::Bt709, "bt709", BT709),
            (YuvMatrix::Bt2020Ncl, "bt2020nc", BT2020),
        ] {
            for (range, range_tag) in [(ColorRange::Video, "tv"), (ColorRange::Full, "pc")] {
                for bit_depth in [8_u8, 10_u8] {
                    let fmt = if bit_depth == 8 { "yuv444p" } else { "yuv444p10le" };
                    let desc = YuvFrameDesc::from_stream_tags(StreamColorTags {
                        width: 4,
                        height: 2,
                        pixel_format: fmt,
                        bit_depth,
                        color_matrix: mat_tag,
                        color_range: range_tag,
                        color_primaries: mat_tag,
                        color_transfer: "bt709",
                        chroma_location: "left",
                        input_color_space: "",
                    })?;
                    assert_eq!(desc.matrix, matrix);
                    assert_eq!(desc.range, range);

                    let src = [0.25, 0.72, 0.41];
                    let (qy, qu, qv) = encode_ycbcr_sample(src, luma, range, bit_depth);
                    let mut p0 = Vec::new();
                    let mut p1 = Vec::new();
                    let mut p2 = Vec::new();
                    for _ in 0..8 {
                        if bit_depth == 8 {
                            p0.push(qy as u8);
                            p1.push(qu as u8);
                            p2.push(qv as u8);
                        } else {
                            p0.extend_from_slice(&qy.to_le_bytes());
                            p1.extend_from_slice(&qu.to_le_bytes());
                            p2.extend_from_slice(&qv.to_le_bytes());
                        }
                    }
                    let row_b = if bit_depth == 8 { 4 } else { 8 };
                    let planes = [
                        PlaneDataRef { width: 4, height: 2, row_bytes: row_b, data: &p0 },
                        PlaneDataRef { width: 4, height: 2, row_bytes: row_b, data: &p1 },
                        PlaneDataRef { width: 4, height: 2, row_bytes: row_b, data: &p2 },
                    ];
                    let out = cpu_yuv_to_signal_rgba32f(&desc, &planes)?;
                    let tol = if bit_depth == 8 { 6e-3 } else { 2e-3 };
                    for px in out {
                        for c in 0..3 {
                            assert!(
                                (f64::from(px[c]) - src[c]).abs() < tol,
                                "matrix={matrix:?} range={range:?} b={bit_depth} got {:?} vs {src:?}",
                                px
                            );
                        }
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn catmull_rom_upsampling_respects_left_vs_center_siting() -> Result<(), String> {
        let base = StreamColorTags {
            width: 8,
            height: 1,
            pixel_format: "yuv422p",
            bit_depth: 8,
            color_matrix: "bt709",
            color_range: "tv",
            color_primaries: "bt709",
            color_transfer: "bt709",
            chroma_location: "left",
            input_color_space: "",
        };
        let desc_left = YuvFrameDesc::from_stream_tags(base)?;
        let desc_center =
            YuvFrameDesc::from_stream_tags(StreamColorTags { chroma_location: "center", ..base })?;
        let y = [126_u8; 8];
        let u = [32_u8, 80, 176, 224];
        let v = [128_u8; 4];
        let planes = [
            PlaneDataRef { width: 8, height: 1, row_bytes: 8, data: &y },
            PlaneDataRef { width: 4, height: 1, row_bytes: 4, data: &u },
            PlaneDataRef { width: 4, height: 1, row_bytes: 4, data: &v },
        ];
        let left_px = cpu_yuv_to_signal_rgba32f(&desc_left, &planes)?;
        let center_px = cpu_yuv_to_signal_rgba32f(&desc_center, &planes)?;
        assert!((left_px[2][2] - center_px[2][2]).abs() > 0.02);
        let (u2, _) = sample_chroma_4tap(&desc_left, &planes, 2, 0)?;
        let (u3, _) = sample_chroma_4tap(&desc_left, &planes, 3, 0)?;
        assert!((u2 - 80.0 / 255.0).abs() < 1e-12);
        let expected_mid = (-32.0 + 9.0 * 80.0 + 9.0 * 176.0 - 224.0) / 16.0 / 255.0;
        assert!((u3 - expected_mid).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn pq_bt2020_to_uwg_linear_maps_100_nits_to_one() -> Result<(), String> {
        let desc = YuvFrameDesc::from_stream_tags(StreamColorTags {
            width: 2,
            height: 1,
            pixel_format: "yuv444p10le",
            bit_depth: 10,
            color_matrix: "bt2020nc",
            color_range: "tv",
            color_primaries: "bt2020",
            color_transfer: "smpte2084",
            chroma_location: "topleft",
            input_color_space: "",
        })?;
        let y_100 = (pq::encode(100.0 / 10_000.0) * 876.0 + 64.0).round() as u16;
        let mut p0 = Vec::new();
        let mut p1 = Vec::new();
        let mut p2 = Vec::new();
        for _ in 0..2 {
            p0.extend_from_slice(&y_100.to_le_bytes());
            p1.extend_from_slice(&512_u16.to_le_bytes());
            p2.extend_from_slice(&512_u16.to_le_bytes());
        }
        let planes = [
            PlaneDataRef { width: 2, height: 1, row_bytes: 4, data: &p0 },
            PlaneDataRef { width: 2, height: 1, row_bytes: 4, data: &p1 },
            PlaneDataRef { width: 2, height: 1, row_bytes: 4, data: &p2 },
        ];
        let out = cpu_yuv_to_working_rgba32f(
            &desc,
            &planes,
            Some(&gamut::UMBRA_WIDE_GAMUT),
            InputTransfer::Linear,
            100.0,
        )?;
        for c in 0..3 {
            assert!((out[0][c] - 1.0).abs() < 0.01, "got {:?}", out[0]);
        }
        Ok(())
    }
}
