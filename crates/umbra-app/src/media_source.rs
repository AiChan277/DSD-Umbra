//! Shared timeline media frame loader for CPU reference (`render_ref`) and GPU (`render_gpu`)
//! pipelines (`M2-09`, `SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §7.3, `ARCHITECTURE.md` §11.2).

use std::fmt;
use std::path::{Path, PathBuf};

use umbra_color::gamut::{self, DMat3, DVec3, Primaries};
use umbra_color::ycbcr::{
    InputTransfer, StreamColorTags, YuvFrameDesc, cpu_yuv_to_working_rgba32f,
    is_analytic_color_space,
};
use umbra_core::ids::MediaId;
use umbra_core::project::{ColorScience, MediaItem, MediaKind, Project};
use umbra_core::sequence::{resolve_sequence_files, resolve_sequence_pattern};
use umbra_core::timeline::Clip;
use umbra_ffi::{
    DecodeOptions, DecodePreference, DecodedVideoFrame, FfiError, GpuDecodedVideoFrame,
    MediaReader, SharedHwDevice, Status,
};

use crate::image_seq::{ExrChromaticities, PngPixels, SequenceFrameImage, read_image_frame};
use crate::media_color::{WorkingColorTarget, describe_decoded_frame, extract_decoded_planes};

/// Errors produced when resolving or decoding a timeline clip's `ClipSource::Media`.
#[derive(Debug)]
pub enum MediaLoadError {
    Unsupported(String),
    Failed(String),
}

impl fmt::Display for MediaLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(s) | Self::Failed(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for MediaLoadError {}

/// Decoded frame data ready for CPU reference or GPU working-space conversion.
#[derive(Debug)]
pub enum LoadedMediaFrame {
    Video {
        decoded: Box<DecodedVideoFrame>,
        desc: YuvFrameDesc,
    },
    VideoGpu {
        decoded: Box<GpuDecodedVideoFrame>,
        desc: YuvFrameDesc,
    },
    PngRgba {
        width: u32,
        height: u32,
        bit_depth: u8,
        /// Row-major `RGBA8` (`u8`) or little-endian `RGBA16` (`u16::to_le_bytes`).
        bytes: Vec<u8>,
        src_primaries: Primaries,
        in_transfer: InputTransfer,
    },
    ExrLinearRgba {
        width: u32,
        height: u32,
        pixels: Vec<f32>,
        src_primaries: Primaries,
        in_transfer: InputTransfer,
    },
}

/// Resolve a project `MediaItem::path` (absolute, project-relative, or repo-root relative).
#[must_use]
pub fn resolve_media_path(raw: &str, base_dir: Option<&Path>) -> PathBuf {
    let candidate = PathBuf::from(raw);
    if candidate.is_absolute() {
        return candidate;
    }

    if let Some(dir) = base_dir {
        let direct = dir.join(&candidate);
        if media_target_exists(&direct) {
            return direct;
        }
        for anc in dir.ancestors().skip(1) {
            let p = anc.join(&candidate);
            if media_target_exists(&p) {
                return p;
            }
        }
    }

    if media_target_exists(&candidate) {
        return candidate;
    }

    let manifest_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let from_repo = manifest_root.join(&candidate);
    if media_target_exists(&from_repo) {
        return from_repo;
    }

    base_dir.map_or(candidate, |d| d.join(raw))
}

fn media_target_exists(path: &Path) -> bool {
    if path.exists() {
        return true;
    }
    resolve_sequence_files(path).ok().flatten().is_some_and(|v| !v.is_empty())
}

/// Map `timeline_frame` into `clip`'s media frame coordinate (Nearest retime, M3-15).
pub fn clip_source_frame(clip: &Clip, timeline_frame: i64) -> Result<i64, MediaLoadError> {
    Ok(umbra_core::retime::source_frame(clip, timeline_frame))
}

/// Decode one timeline clip frame (`Video`, `ImageSequence`, or still `.png`/`.exr`).
pub fn load_clip_media_frame(
    project: &Project,
    clip: &Clip,
    media_id: MediaId,
    timeline_frame: i64,
    base_dir: Option<&Path>,
    prefer_hardware: bool,
) -> Result<LoadedMediaFrame, MediaLoadError> {
    load_clip_media_frame_with_shared(
        project,
        clip,
        media_id,
        timeline_frame,
        base_dir,
        prefer_hardware,
        None,
    )
}

/// Decode one timeline clip frame, preferring zero-copy Path A via `shared_hw` when provided.
pub fn load_clip_media_frame_with_shared(
    project: &Project,
    clip: &Clip,
    media_id: MediaId,
    timeline_frame: i64,
    base_dir: Option<&Path>,
    prefer_hardware: bool,
    shared_hw: Option<&SharedHwDevice>,
) -> Result<LoadedMediaFrame, MediaLoadError> {
    let src_frame = clip_source_frame(clip, timeline_frame)?;
    load_media_source_frame(
        project,
        clip,
        media_id,
        src_frame,
        base_dir,
        prefer_hardware,
        shared_hw,
    )
}

/// Decode source frame `src_frame` of a clip's media (Frame Blend reads two of them).
pub fn load_media_source_frame(
    project: &Project,
    clip: &Clip,
    media_id: MediaId,
    src_frame: i64,
    base_dir: Option<&Path>,
    prefer_hardware: bool,
    shared_hw: Option<&SharedHwDevice>,
) -> Result<LoadedMediaFrame, MediaLoadError> {
    let item = project.media_pool.item(media_id).ok_or_else(|| {
        MediaLoadError::Failed(format!(
            "clip '{}' references missing media item {}",
            clip.name, media_id
        ))
    })?;
    let resolved = resolve_media_path(&item.path, base_dir);

    let ext = resolved
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let is_image_seq_pattern =
        item.kind == MediaKind::ImageSequence || item.path.contains('%') || item.path.contains('#');
    let is_still_raster =
        item.kind == MediaKind::Image && matches!(ext.as_str(), "png" | "exr" | "cin");

    if is_image_seq_pattern {
        return load_sequence_frame(&resolved, item, src_frame);
    }
    if is_still_raster {
        return load_raster_image_frame(&resolved, item, None);
    }

    load_ffmpeg_video_frame(project, item, &resolved, src_frame, prefer_hardware, shared_hw)
}

fn load_sequence_frame(
    resolved_pattern: &Path,
    item: &MediaItem,
    src_frame: i64,
) -> Result<LoadedMediaFrame, MediaLoadError> {
    if src_frame < 0 {
        return Err(MediaLoadError::Failed(format!(
            "negative source frame {src_frame} for sequence '{}'",
            item.path
        )));
    }
    let spec = resolve_sequence_pattern(resolved_pattern)
        .map_err(|e| {
            MediaLoadError::Failed(format!(
                "sequence lookup failed for '{}': {e}",
                resolved_pattern.display()
            ))
        })?
        .ok_or_else(|| {
            MediaLoadError::Failed(format!(
                "'{}' is not a valid image-sequence pattern",
                resolved_pattern.display()
            ))
        })?;
    if spec.frames.is_empty() {
        return Err(MediaLoadError::Failed(format!(
            "image sequence '{}' has no frames on disk",
            resolved_pattern.display()
        )));
    }
    let target_num = spec.start_frame.saturating_add(src_frame as u64);
    let frame_path = spec.existing_frame_path(target_num).ok_or_else(|| {
        MediaLoadError::Failed(format!(
            "image sequence '{}' missing frame {target_num} ({})",
            item.path,
            spec.gap_report()
        ))
    })?;
    load_raster_image_frame(frame_path, item, None)
}

fn load_raster_image_frame(
    path: &Path,
    item: &MediaItem,
    explicit_primaries: Option<Primaries>,
) -> Result<LoadedMediaFrame, MediaLoadError> {
    let frame = read_image_frame(path).map_err(|e| {
        MediaLoadError::Failed(format!("failed to read image frame '{}': {e}", path.display()))
    })?;
    let tags = YuvFrameDesc::from_stream_tags(StreamColorTags {
        width: 1,
        height: 1,
        pixel_format: "rgba",
        bit_depth: 8,
        color_matrix: "rgb",
        color_range: "pc",
        color_primaries: "",
        color_transfer: "srgb",
        chroma_location: "",
        input_color_space: &item.metadata.input_color_space,
    })
    .map_err(MediaLoadError::Failed)?;
    let has_override = !item.metadata.input_color_space.trim().is_empty();

    match frame {
        SequenceFrameImage::Png(png) => {
            let src_primaries = if has_override {
                tags.src_primaries
            } else {
                explicit_primaries.unwrap_or(gamut::REC709)
            };
            let in_transfer = tags.in_transfer;
            let (bit_depth, bytes) = normalize_png_to_rgba_bytes(&png.pixels);
            Ok(LoadedMediaFrame::PngRgba {
                width: png.width,
                height: png.height,
                bit_depth,
                bytes,
                src_primaries,
                in_transfer,
            })
        }
        SequenceFrameImage::Exr(exr) => {
            let chrom_primaries = exr.chromaticities.map(chromaticities_to_primaries);
            let src_primaries = if has_override {
                tags.src_primaries
            } else {
                chrom_primaries.or(explicit_primaries).unwrap_or(gamut::REC709)
            };
            let in_transfer = if has_override { tags.in_transfer } else { InputTransfer::Linear };
            Ok(LoadedMediaFrame::ExrLinearRgba {
                width: exr.width as u32,
                height: exr.height as u32,
                pixels: exr.to_rgba32f(),
                src_primaries,
                in_transfer,
            })
        }
    }
}

fn normalize_png_to_rgba_bytes(pixels: &PngPixels) -> (u8, Vec<u8>) {
    match pixels {
        PngPixels::Rgb8(rgb) => {
            let mut out = Vec::with_capacity((rgb.len() / 3) * 4);
            for c in rgb.as_chunks::<3>().0 {
                out.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
            (8, out)
        }
        PngPixels::Rgba8(rgba) => (8, rgba.clone()),
        PngPixels::Rgb16(rgb) => {
            let mut out = Vec::with_capacity((rgb.len() / 3) * 8);
            for c in rgb.as_chunks::<3>().0 {
                out.extend_from_slice(&c[0].to_le_bytes());
                out.extend_from_slice(&c[1].to_le_bytes());
                out.extend_from_slice(&c[2].to_le_bytes());
                out.extend_from_slice(&u16::MAX.to_le_bytes());
            }
            (16, out)
        }
        PngPixels::Rgba16(rgba) => {
            let mut out = Vec::with_capacity(rgba.len() * 2);
            for &s in rgba {
                out.extend_from_slice(&s.to_le_bytes());
            }
            (16, out)
        }
    }
}

fn chromaticities_to_primaries(c: ExrChromaticities) -> Primaries {
    Primaries {
        r: [f64::from(c.red[0]), f64::from(c.red[1])],
        g: [f64::from(c.green[0]), f64::from(c.green[1])],
        b: [f64::from(c.blue[0]), f64::from(c.blue[1])],
        w: [f64::from(c.white[0]), f64::from(c.white[1])],
    }
}

fn load_ffmpeg_video_frame(
    project: &Project,
    item: &MediaItem,
    resolved: &Path,
    src_frame: i64,
    prefer_hardware: bool,
    shared_hw: Option<&SharedHwDevice>,
) -> Result<LoadedMediaFrame, MediaLoadError> {
    let opts = DecodeOptions {
        target_fps_num: project.settings.frame_rate.num,
        target_fps_den: project.settings.frame_rate.den,
        preference: if prefer_hardware {
            DecodePreference::HardwareAuto
        } else {
            DecodePreference::SoftwareOnly
        },
        prefer_vulkan_video: false,
        force_hw_failure_after_frames: -1,
    };
    let path_str = resolved.to_string_lossy();
    let mut reader = if let (true, Some(hw)) = (prefer_hardware, shared_hw) {
        MediaReader::open_with_shared_device(&path_str, opts, hw).map_err(map_ffi_err)?
    } else {
        MediaReader::open_with_options(&path_str, opts).map_err(map_ffi_err)?
    };

    let total = reader.info().duration_frames;
    let clamped = if total > 0 { src_frame.clamp(0, total - 1) } else { src_frame.max(0) };
    if prefer_hardware && shared_hw.is_some() {
        let gpu_frame = reader.read_frame_gpu(clamped).map_err(map_ffi_err)?;
        let desc = describe_decoded_frame(&gpu_frame.cpu_frame, &item.metadata.input_color_space)
            .map_err(MediaLoadError::Failed)?;
        return Ok(LoadedMediaFrame::VideoGpu { decoded: Box::new(gpu_frame), desc });
    }
    let decoded = reader.read_frame(clamped).map_err(map_ffi_err)?;
    let desc = describe_decoded_frame(&decoded, &item.metadata.input_color_space)
        .map_err(MediaLoadError::Failed)?;
    Ok(LoadedMediaFrame::Video { decoded: Box::new(decoded), desc })
}

fn map_ffi_err(err: FfiError) -> MediaLoadError {
    match err {
        FfiError::Native { status: Status::Unsupported, message } => {
            MediaLoadError::Unsupported(message)
        }
        other => MediaLoadError::Failed(other.to_string()),
    }
}

/// Return the clip's explicit OCIO input color space name when it is not handled analytically.
#[must_use]
pub fn ocio_input_color_space(project: &Project, media_id: MediaId) -> Option<&str> {
    let item = project.media_pool.item(media_id)?;
    let name = item.metadata.input_color_space.trim();
    if name.is_empty() || is_analytic_color_space(name) { None } else { Some(name) }
}

/// Canonical OCIO working linear space name for a project colour science.
#[must_use]
pub const fn ocio_working_linear_space(color_science: ColorScience) -> &'static str {
    match color_science {
        ColorScience::UmbraManaged => "Umbra Wide Gamut Linear",
        ColorScience::AcesCct => "ACEScg",
        ColorScience::Unmanaged => "Rec.709 Linear",
    }
}

/// CPU conversion of any [`LoadedMediaFrame`] into `(width, height, working_rgba32f)`.
pub fn loaded_frame_to_cpu_working_rgba32f(
    frame: &LoadedMediaFrame,
    color_science: ColorScience,
) -> Result<(u32, u32, Vec<[f32; 4]>), MediaLoadError> {
    loaded_frame_to_cpu_working_rgba32f_with_ocio(
        frame,
        color_science,
        "builtin://umbra-studio-v1",
        None,
    )
}

/// CPU conversion of any [`LoadedMediaFrame`] into `(width, height, working_rgba32f)`,
/// applying an OCIO camera-space input transform when `ocio_input_space` is `Some`.
pub fn loaded_frame_to_cpu_working_rgba32f_with_ocio(
    frame: &LoadedMediaFrame,
    color_science: ColorScience,
    ocio_config: &str,
    ocio_input_space: Option<&str>,
) -> Result<(u32, u32, Vec<[f32; 4]>), MediaLoadError> {
    let use_ocio = ocio_input_space.is_some() && color_science != ColorScience::Unmanaged;
    let dst_primaries = if use_ocio {
        None
    } else {
        match color_science {
            ColorScience::UmbraManaged => Some(&gamut::UMBRA_WIDE_GAMUT),
            ColorScience::AcesCct => Some(&gamut::ACES_AP1),
            ColorScience::Unmanaged => None,
        }
    };
    let target = WorkingColorTarget {
        dst_primaries,
        out_transfer: InputTransfer::Linear,
        ref_white_nits: 100.0,
    };

    let (w, h, mut rgba) = match frame {
        LoadedMediaFrame::Video { decoded, desc } => {
            let mut effective_desc = *desc;
            if use_ocio {
                effective_desc.in_transfer = InputTransfer::Linear;
            }
            let planes = extract_decoded_planes(decoded).map_err(MediaLoadError::Failed)?;
            let rgba = cpu_yuv_to_working_rgba32f(
                &effective_desc,
                &planes,
                target.dst_primaries,
                target.out_transfer,
                target.ref_white_nits,
            )
            .map_err(MediaLoadError::Failed)?;
            (desc.width, desc.height, rgba)
        }
        LoadedMediaFrame::VideoGpu { decoded, desc } => {
            if decoded.is_gpu_surface {
                return Err(MediaLoadError::Failed(
                    "GPU surface frame cannot be converted by CPU reference path".to_owned(),
                ));
            }
            let mut effective_desc = *desc;
            if use_ocio {
                effective_desc.in_transfer = InputTransfer::Linear;
            }
            let planes =
                extract_decoded_planes(&decoded.cpu_frame).map_err(MediaLoadError::Failed)?;
            let rgba = cpu_yuv_to_working_rgba32f(
                &effective_desc,
                &planes,
                target.dst_primaries,
                target.out_transfer,
                target.ref_white_nits,
            )
            .map_err(MediaLoadError::Failed)?;
            (desc.width, desc.height, rgba)
        }
        LoadedMediaFrame::PngRgba {
            width,
            height,
            bit_depth,
            bytes,
            src_primaries,
            in_transfer,
        } => {
            let mat = target
                .dst_primaries
                .map_or(DMat3::IDENTITY, |dst| gamut::conversion(src_primaries, dst));
            let eff_tf = if use_ocio { InputTransfer::Linear } else { *in_transfer };
            let px_count = (*width as usize) * (*height as usize);
            let mut out = Vec::with_capacity(px_count);
            if *bit_depth > 8 {
                for px in bytes.as_chunks::<8>().0 {
                    let r = f64::from(u16::from_le_bytes([px[0], px[1]])) / 65535.0;
                    let g = f64::from(u16::from_le_bytes([px[2], px[3]])) / 65535.0;
                    let b = f64::from(u16::from_le_bytes([px[4], px[5]])) / 65535.0;
                    let a = f64::from(u16::from_le_bytes([px[6], px[7]])) / 65535.0;
                    out.push(apply_csc_pixel(r, g, b, a, eff_tf, mat));
                }
            } else {
                for px in bytes.as_chunks::<4>().0 {
                    let r = f64::from(px[0]) / 255.0;
                    let g = f64::from(px[1]) / 255.0;
                    let b = f64::from(px[2]) / 255.0;
                    let a = f64::from(px[3]) / 255.0;
                    out.push(apply_csc_pixel(r, g, b, a, eff_tf, mat));
                }
            }
            (*width, *height, out)
        }
        LoadedMediaFrame::ExrLinearRgba { width, height, pixels, src_primaries, in_transfer } => {
            let mat = target
                .dst_primaries
                .map_or(DMat3::IDENTITY, |dst| gamut::conversion(src_primaries, dst));
            let eff_tf = if use_ocio { InputTransfer::Linear } else { *in_transfer };
            let mut out = Vec::with_capacity((*width as usize) * (*height as usize));
            for px in pixels.as_chunks::<4>().0 {
                out.push(apply_csc_pixel(
                    f64::from(px[0]),
                    f64::from(px[1]),
                    f64::from(px[2]),
                    f64::from(px[3]),
                    eff_tf,
                    mat,
                ));
            }
            (*width, *height, out)
        }
    };

    if use_ocio && let Some(src_space) = ocio_input_space {
        let dst_space = ocio_working_linear_space(color_science);
        let mut rgb_in = Vec::with_capacity(rgba.len() * 3);
        for px in &rgba {
            rgb_in.push(px[0]);
            rgb_in.push(px[1]);
            rgb_in.push(px[2]);
        }
        let rgb_out = umbra_ffi::ocio_eval_cpu(ocio_config, src_space, dst_space, &rgb_in)
            .map_err(map_ffi_err)?;
        for (i, px) in rgba.iter_mut().enumerate() {
            px[0] = rgb_out[i * 3];
            px[1] = rgb_out[i * 3 + 1];
            px[2] = rgb_out[i * 3 + 2];
        }
    }
    Ok((w, h, rgba))
}

fn apply_csc_pixel(
    r: f64,
    g: f64,
    b: f64,
    a: f64,
    in_transfer: InputTransfer,
    mat: DMat3,
) -> [f32; 4] {
    let lin = DVec3::new(
        in_transfer.decode_f64(r, 100.0),
        in_transfer.decode_f64(g, 100.0),
        in_transfer.decode_f64(b, 100.0),
    );
    let conv = mat * lin;
    [conv.x as f32, conv.y as f32, conv.z as f32, a as f32]
}
