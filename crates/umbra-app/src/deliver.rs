//! Deliver page hardware codec bridge and GOP-aligned parallel split encoder (`EMAD §7.5`,
//! `§7.6`, `M2-11`).

use std::fs;
use std::path::{Path, PathBuf};

use umbra_ffi::{
    AudioEncodeCodec, ContainerFormat, DecodedVideoFrame, EncodeChromaSubsampling, EncodeJobSpec,
    EncoderHwPreference, HdrMetadataSpec, MediaWriter, RateControlMode, VideoEncodeCodec,
    remux_segments_idr_join,
};
use umbra_ui::deliver::{
    DeliverAdapterProbeSnapshot, DeliverChroma, DeliverCodecCapabilities, DeliverContainer,
    DeliverProbedCodecRow, DeliverRateControl, DeliverRenderSettings, DeliverVideoCodec,
};

use crate::codec_matrix::AdapterCodecReportJson;

/// Convert a persisted `M2-10` JSON adapter probe report into the UI capability snapshot.
#[must_use]
pub fn deliver_snapshot_from_report(
    report: &AdapterCodecReportJson,
) -> DeliverAdapterProbeSnapshot {
    DeliverAdapterProbeSnapshot {
        adapter_name: report.name.clone(),
        vendor_id: report.vendor_id,
        backend: report.backend.clone(),
        is_warp: report.is_warp,
        entries: report
            .entries
            .iter()
            .map(|e| DeliverProbedCodecRow {
                codec_key: e.codec_key.clone(),
                codec: e.codec.clone(),
                profile: e.profile.clone(),
                bit_depth: e.bit_depth,
                chroma: e.chroma.clone(),
                encode_supported: e.encode_supported,
                encode_backend: e.encode_backend.clone(),
                encode_max_width: e.encode_max_width,
                encode_max_height: e.encode_max_height,
                session_limit: e.session_limit,
                session_limit_open_ended: e.session_limit_open_ended,
            })
            .collect(),
    }
}

/// Map UI container selector to FFI container format.
#[must_use]
pub const fn deliver_container_to_ffi(container: DeliverContainer) -> ContainerFormat {
    match container {
        DeliverContainer::Mp4 => ContainerFormat::Mp4,
        DeliverContainer::Mov => ContainerFormat::Mov,
        DeliverContainer::Mkv => ContainerFormat::Mkv,
        DeliverContainer::Mxf => ContainerFormat::Mxf,
    }
}

/// Map UI video codec selector to FFI codec identifier.
#[must_use]
pub const fn deliver_codec_to_ffi(codec: DeliverVideoCodec) -> VideoEncodeCodec {
    match codec {
        DeliverVideoCodec::H264 => VideoEncodeCodec::H264,
        DeliverVideoCodec::Hevc => VideoEncodeCodec::Hevc,
        DeliverVideoCodec::Av1 => VideoEncodeCodec::Av1,
        DeliverVideoCodec::Vp9 => VideoEncodeCodec::Vp9,
        DeliverVideoCodec::ProRes => VideoEncodeCodec::ProRes,
        DeliverVideoCodec::Dnxhr => VideoEncodeCodec::Dnxhr,
        DeliverVideoCodec::Ffv1 => VideoEncodeCodec::Ffv1,
    }
}

/// Destination stream parameters passed to [`encode_job_from_deliver_settings`].
#[derive(Debug, Clone)]
pub struct DeliverJobTarget {
    pub output_path: String,
    pub width: u32,
    pub height: u32,
    pub fps_num: i64,
    pub fps_den: i64,
    pub encoder_device_index: u32,
}

/// Translate [`DeliverRenderSettings`] and probed [`DeliverCodecCapabilities`] into a validated
/// [`EncodeJobSpec`]. Missing required hardware encoders return an explicit error rather than
/// falling back silently (`EMAD §7.5`, `§7.6`).
pub fn encode_job_from_deliver_settings(
    settings: &DeliverRenderSettings,
    cap: &DeliverCodecCapabilities,
    target: &DeliverJobTarget,
) -> Result<EncodeJobSpec, String> {
    if !cap.container_compatible {
        return Err(cap
            .disabled_reason
            .clone()
            .unwrap_or_else(|| "selected codec is incompatible with container".to_owned()));
    }
    if !cap.encode_supported {
        return Err(cap
            .disabled_reason
            .clone()
            .unwrap_or_else(|| "selected encoder is unsupported on this adapter".to_owned()));
    }

    let forced_encoder_name = if cap.hardware_backed
        && !cap.encoder_label.contains(' ')
        && !cap.encoder_label.eq_ignore_ascii_case("none")
    {
        cap.encoder_label.clone()
    } else {
        String::new()
    };

    let hw_preference = match settings.codec {
        DeliverVideoCodec::Hevc => EncoderHwPreference::RequireHardware,
        DeliverVideoCodec::ProRes | DeliverVideoCodec::Dnxhr | DeliverVideoCodec::Ffv1 => {
            EncoderHwPreference::SoftwareOnly
        }
        DeliverVideoCodec::H264 | DeliverVideoCodec::Av1 | DeliverVideoCodec::Vp9 => {
            if cap.hardware_backed {
                EncoderHwPreference::RequireHardware
            } else {
                EncoderHwPreference::SoftwareOnly
            }
        }
    };

    let rate_control = match settings.rate_control {
        DeliverRateControl::ConstantQuality => RateControlMode::ConstantQuality,
        DeliverRateControl::Vbr => RateControlMode::Vbr,
        DeliverRateControl::Cbr => RateControlMode::Cbr,
    };

    let chroma_subsampling = match settings.chroma {
        DeliverChroma::Chroma420 => EncodeChromaSubsampling::Chroma420,
        DeliverChroma::Chroma422 => EncodeChromaSubsampling::Chroma422,
        DeliverChroma::Chroma444 => EncodeChromaSubsampling::Chroma444,
    };

    let video_level = if settings.level == "auto" { String::new() } else { settings.level.clone() };
    let hdr_active = settings.hdr10_sei && settings.bit_depth >= 10 && cap.supports_hdr10_sei;
    let defaults = EncodeJobSpec::default();

    Ok(EncodeJobSpec {
        output_path: target.output_path.clone(),
        container: deliver_container_to_ffi(settings.container),
        width: target.width,
        height: target.height,
        fps_num: target.fps_num,
        fps_den: target.fps_den,
        video_codec: deliver_codec_to_ffi(settings.codec),
        video_profile: settings.profile.clone(),
        forced_encoder_name,
        hw_preference,
        allow_sw_fallback: false,
        bit_depth: settings.bit_depth,
        bitrate_kbps: settings.bitrate_kbps,
        quality_crf: settings.quality_cq,
        gop_size: settings.gop_size,
        rate_control,
        preset_step: settings.preset_step,
        chroma_subsampling,
        b_frames: settings.b_frames,
        look_ahead_frames: settings.look_ahead_frames,
        video_level,
        closed_gop: settings.closed_gop,
        encoder_device_index: target.encoder_device_index,
        color_primaries: if hdr_active { "bt2020".to_owned() } else { defaults.color_primaries },
        color_transfer: if hdr_active { "smpte2084".to_owned() } else { defaults.color_transfer },
        color_matrix: if hdr_active { "bt2020nc".to_owned() } else { defaults.color_matrix },
        hdr: if hdr_active {
            HdrMetadataSpec {
                has_mastering_display: true,
                max_cll: 1000,
                max_fall: 400,
                ..HdrMetadataSpec::default()
            }
        } else {
            defaults.hdr
        },
        audio_codec: AudioEncodeCodec::None,
        ..defaults
    })
}

/// Thread-safe source supplying raw frames to concurrent split-encode workers without duplicating
/// full frame buffers in memory (`M2-11`).
pub trait SplitEncodeFrameSource: Sync {
    /// Submit frame `frame_index` (`0..total_frames`) into `writer`.
    fn write_frame(&self, writer: &mut MediaWriter, frame_index: usize) -> Result<(), String>;
}

/// Zero-copy [`SplitEncodeFrameSource`] backed by a slice of pre-decoded CPU planar frames.
#[derive(Debug)]
pub struct SliceFrameSource<'a>(pub &'a [DecodedVideoFrame]);

impl SplitEncodeFrameSource for SliceFrameSource<'_> {
    fn write_frame(&self, writer: &mut MediaWriter, frame_index: usize) -> Result<(), String> {
        let f = self
            .0
            .get(frame_index)
            .ok_or_else(|| format!("split encode frame index {frame_index} out of range"))?;
        let nplanes = usize::from(f.num_planes).min(f.planes.len());
        writer
            .write_video_frame(f.width, f.height, &f.pixel_format, &f.planes[..nplanes], &f.data)
            .map_err(|e| format!("write_video_frame({frame_index}): {e}"))
    }
}

/// Result returned by [`split_encode_across_engines`].
#[derive(Debug, Clone)]
pub struct SplitEncodeResult {
    pub output_path: String,
    pub total_frames: usize,
    pub segments_joined: u32,
    pub decode_verified: bool,
    pub video_encoder: String,
    pub used_hardware: bool,
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn container_ext(container: ContainerFormat) -> &'static str {
    match container {
        ContainerFormat::Mp4 => "mp4",
        ContainerFormat::Mov => "mov",
        ContainerFormat::Mkv => "mkv",
        ContainerFormat::Mxf => "mxf",
    }
}

/// Compute GOP-aligned inclusive-exclusive `[start, end)` frame ranges across at most `workers`
/// segments so every segment starts on an exact IDR boundary (`gop` > 0).
#[must_use]
pub fn plan_gop_segments(
    total_frames: usize,
    gop_size: u32,
    workers: usize,
) -> Vec<(usize, usize)> {
    if total_frames == 0 {
        return Vec::new();
    }
    let gop = (gop_size as usize).max(2);
    let total_gops = total_frames.div_ceil(gop);
    let seg_count = workers.clamp(1, 8).min(total_gops).max(1);
    let base_gops = total_gops / seg_count;
    let extra_gops = total_gops % seg_count;

    let mut ranges = Vec::with_capacity(seg_count);
    let mut cursor = 0usize;
    for i in 0..seg_count {
        let gops_here = base_gops + usize::from(i < extra_gops);
        let next = (cursor + gops_here * gop).min(total_frames);
        if cursor < next {
            ranges.push((cursor, next));
            cursor = next;
        }
    }
    ranges
}

/// Encode `[0..total_frames)` concurrently across `workers` parallel encoder sessions on the
/// target hardware engine, verify IDR boundaries at every segment join, remux into
/// `base_spec.output_path`, and run the C++ decode verification pass (`EMAD §7.5`, `M2-11`).
pub fn split_encode_across_engines(
    base_spec: &EncodeJobSpec,
    total_frames: usize,
    workers: usize,
    source: &dyn SplitEncodeFrameSource,
) -> Result<SplitEncodeResult, String> {
    if total_frames == 0 {
        return Err("split_encode_across_engines: total_frames must be > 0".to_owned());
    }
    if workers == 0 {
        return Err("split_encode_across_engines: workers must be >= 1".to_owned());
    }

    let gop = base_spec.gop_size.max(2);
    let ranges = plan_gop_segments(total_frames, gop, workers);

    let out_path = Path::new(&base_spec.output_path);
    let parent = out_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = out_path.file_stem().and_then(|s| s.to_str()).unwrap_or("split");
    let pid = std::process::id();
    let seg_dir = parent.join(format!(".{stem}_split_tmp_{pid}"));
    if seg_dir.exists() {
        let _ = fs::remove_dir_all(&seg_dir);
    }
    fs::create_dir_all(&seg_dir)
        .map_err(|e| format!("create split segment dir '{}': {e}", seg_dir.display()))?;
    let _guard = TempDirGuard(seg_dir.clone());

    let ext = container_ext(base_spec.container);
    let segment_specs: Vec<(usize, usize, EncodeJobSpec)> = ranges
        .iter()
        .enumerate()
        .map(|(idx, &(start, end))| {
            let mut seg = base_spec.clone();
            seg.output_path =
                seg_dir.join(format!("seg_{idx:03}.{ext}")).to_string_lossy().into_owned();
            seg.gop_size = gop;
            seg.closed_gop = true;
            seg.audio_codec = AudioEncodeCodec::None;
            (start, end, seg)
        })
        .collect();

    let results: Vec<Result<umbra_ffi::FfiEncodeSummary, String>> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(segment_specs.len());
        for (start, end, spec) in &segment_specs {
            let start = *start;
            let end = *end;
            handles.push(scope.spawn(move || -> Result<umbra_ffi::FfiEncodeSummary, String> {
                let mut writer = MediaWriter::open(spec).map_err(|e| {
                    format!("split worker MediaWriter::open('{}'): {e}", spec.output_path)
                })?;
                for frame_idx in start..end {
                    source.write_frame(&mut writer, frame_idx)?;
                }
                writer
                    .finish()
                    .map_err(|e| format!("split worker finish('{}'): {e}", spec.output_path))
            }));
        }
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|_| Err("split encode worker panicked".to_owned())))
            .collect()
    });

    let mut video_encoder = String::new();
    let mut used_hardware = false;
    let mut seg_paths = Vec::with_capacity(segment_specs.len());
    for (idx, res) in results.into_iter().enumerate() {
        let sum = res?;
        if idx == 0 {
            video_encoder = sum.video_encoder;
            used_hardware = sum.used_hardware;
        }
        seg_paths.push(sum.output_path);
    }

    let join = remux_segments_idr_join(
        &seg_paths,
        "",
        &base_spec.output_path,
        base_spec.container,
        &base_spec.start_timecode,
    )
    .map_err(|e| format!("remux_segments_idr_join failed: {e}"))?;

    if !join.decode_verified {
        return Err("joined split-encode stream failed decode verification".to_owned());
    }
    if join.total_frames != total_frames as i64 {
        return Err(format!(
            "joined frame count mismatch: expected {total_frames}, got {}",
            join.total_frames
        ));
    }

    Ok(SplitEncodeResult {
        output_path: join.output_path,
        total_frames,
        segments_joined: join.segments_joined,
        decode_verified: join.decode_verified,
        video_encoder,
        used_hardware,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gop_segment_plan_covers_all_frames_on_idr_boundaries() {
        let segs = plan_gop_segments(96, 24, 2);
        assert_eq!(segs, vec![(0, 48), (48, 96)]);
        let segs3 = plan_gop_segments(100, 24, 3);
        assert_eq!(segs3.first().map(|s| s.0), Some(0));
        assert_eq!(segs3.last().map(|s| s.1), Some(100));
        for w in segs3.windows(2) {
            assert_eq!(w[0].1, w[1].0);
            assert_eq!(w[1].0 % 24, 0);
        }
    }
}
