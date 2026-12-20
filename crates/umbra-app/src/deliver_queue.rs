//! Deliver page presets, token expansion, snapshot render queue, and frame packing (`EMAD 6`; M7-15).
//!
//! Renders go through `MediaWriter` (atomic `<out>.part` -> rename), `image_seq` (EXR half / PNG),
//! or atomic 24-bit PCM WAV writer.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use umbra_ffi::{
    AudioEncodeCodec, ContainerFormat, EncodeChromaSubsampling, EncodeJobSpec, EncoderHwPreference,
    FramePlane, VideoEncodeCodec,
};

/// Built-in or user Deliver preset loaded from `assets/render_presets/*.toml` (`EMAD 6.4`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderPreset {
    pub id: String,
    pub name: String,
    pub container: String,
    pub video_codec: String,
    pub profile: String,
    pub bit_depth: u8,
    pub chroma: String,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub bitrate_kbps: u32,
    pub audio_codec: String,
    pub audio_sample_rate: u32,
    pub audio_channels: u16,
    #[serde(default)]
    pub audio_bitrate_kbps: u32,
    #[serde(default)]
    pub loudness_target_lufs: Option<f64>,
}

impl RenderPreset {
    /// Convert this preset into a [`EncodeJobSpec`] for FFmpeg/hardware `MediaWriter`.
    pub fn to_encode_spec(
        &self,
        out_path: &Path,
        width: u32,
        height: u32,
        fps_num: i64,
        fps_den: i64,
    ) -> Result<EncodeJobSpec, String> {
        let container = match self.container.as_str() {
            "mp4" => ContainerFormat::Mp4,
            "mov" => ContainerFormat::Mov,
            "mkv" => ContainerFormat::Mkv,
            "mxf" => ContainerFormat::Mxf,
            other => {
                return Err(format!(
                    "preset '{}': container '{other}' is not a muxed video",
                    self.id
                ));
            }
        };
        let video_codec = match self.video_codec.as_str() {
            "h264" => VideoEncodeCodec::H264,
            "hevc" => VideoEncodeCodec::Hevc,
            "av1" => VideoEncodeCodec::Av1,
            "prores" => VideoEncodeCodec::ProRes,
            "dnxhr" => VideoEncodeCodec::Dnxhr,
            "ffv1" => VideoEncodeCodec::Ffv1,
            "vp9" => VideoEncodeCodec::Vp9,
            other => {
                return Err(format!("preset '{}': unsupported video codec '{other}'", self.id));
            }
        };
        let chroma_subsampling = match self.chroma.as_str() {
            "422" => EncodeChromaSubsampling::Chroma422,
            "444" => EncodeChromaSubsampling::Chroma444,
            _ => EncodeChromaSubsampling::Chroma420,
        };
        let audio_codec = match self.audio_codec.as_str() {
            "aac" => AudioEncodeCodec::Aac,
            "pcm16" => AudioEncodeCodec::Pcm16,
            "pcm24" => AudioEncodeCodec::Pcm24,
            "flac" => AudioEncodeCodec::Flac,
            "opus" => AudioEncodeCodec::Opus,
            _ => AudioEncodeCodec::None,
        };
        let hw_preference = match video_codec {
            VideoEncodeCodec::ProRes | VideoEncodeCodec::Dnxhr | VideoEncodeCodec::Ffv1 => {
                EncoderHwPreference::SoftwareOnly
            }
            _ => EncoderHwPreference::AutoHardwareFirst,
        };
        Ok(EncodeJobSpec {
            output_path: out_path.to_string_lossy().into_owned(),
            container,
            width,
            height,
            fps_num,
            fps_den,
            video_codec,
            video_profile: match self.profile.as_str() {
                "hq" if video_codec == VideoEncodeCodec::ProRes => "prores_hq".into(),
                "4444" if video_codec == VideoEncodeCodec::ProRes => "prores_4444".into(),
                "hqx" if video_codec == VideoEncodeCodec::Dnxhr => "dnxhr_hqx".into(),
                other => other.to_owned(),
            },
            hw_preference,
            allow_sw_fallback: true,
            bit_depth: self.bit_depth,
            bitrate_kbps: self.bitrate_kbps,
            chroma_subsampling,
            audio_codec,
            audio_sample_rate: self.audio_sample_rate.max(48_000),
            audio_channels: self.audio_channels.max(2),
            audio_bitrate_kbps: self.audio_bitrate_kbps,
            ..EncodeJobSpec::default()
        })
    }
}

/// Load all `*.toml` presets from `dir` sorted by `id`.
pub fn load_presets_from_dir(dir: &Path) -> Result<Vec<RenderPreset>, String> {
    let mut out = Vec::new();
    let entries =
        fs::read_dir(dir).map_err(|e| format!("read presets '{}': {e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) == Some("toml") {
            let text =
                fs::read_to_string(&path).map_err(|e| format!("read '{}': {e}", path.display()))?;
            let p: RenderPreset =
                toml::from_str(&text).map_err(|e| format!("parse '{}': {e}", path.display()))?;
            out.push(p);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// Resolve built-in `assets/render_presets/` relative to exe, cwd, or crate manifest.
#[must_use]
pub fn default_presets_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors().skip(1) {
            let cand = anc.join("assets/render_presets");
            if cand.is_dir() {
                return cand;
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        let cand = cwd.join("assets/render_presets");
        if cand.is_dir() {
            return cand;
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/render_presets")
}

/// Expand `%{Timeline}`, `%{Date}`, `%{Version}`, `%{Clip}` tokens in Deliver output names (`EMAD 6.2`).
#[must_use]
pub fn expand_tokens(
    pattern: &str,
    timeline: &str,
    date: &str,
    version: &str,
    clip: &str,
) -> String {
    pattern
        .replace("%{Timeline}", timeline)
        .replace("%{Date}", date)
        .replace("%{Version}", version)
        .replace("%{Clip}", clip)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Pending,
    Running,
    Done,
    Stopped,
    Failed,
}

/// Immutable snapshot queued for Deliver execution (`EMAD 6.5`).
#[derive(Debug, Clone)]
pub struct RenderJob {
    pub id: u64,
    pub timeline_name: String,
    pub timeline_snapshot_ron: String,
    pub preset: RenderPreset,
    pub output_path: PathBuf,
    pub status: JobStatus,
    pub frames_done: i64,
    pub frames_total: i64,
    pub error: Option<String>,
}

/// In-process Deliver render queue supporting add, remove, reorder, duplicate, stop (`EMAD 6.5`).
#[derive(Debug, Default)]
pub struct RenderQueue {
    next_id: u64,
    pub jobs: Vec<RenderJob>,
}

impl RenderQueue {
    pub fn add_snapshot(
        &mut self,
        timeline_name: impl Into<String>,
        timeline_snapshot_ron: impl Into<String>,
        preset: RenderPreset,
        output_path: PathBuf,
        frames_total: i64,
    ) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.jobs.push(RenderJob {
            id,
            timeline_name: timeline_name.into(),
            timeline_snapshot_ron: timeline_snapshot_ron.into(),
            preset,
            output_path,
            status: JobStatus::Pending,
            frames_done: 0,
            frames_total,
            error: None,
        });
        id
    }

    pub fn duplicate(&mut self, job_id: u64) -> Option<u64> {
        let src = self.jobs.iter().find(|j| j.id == job_id)?.clone();
        self.next_id += 1;
        let id = self.next_id;
        self.jobs.push(RenderJob {
            id,
            status: JobStatus::Pending,
            frames_done: 0,
            error: None,
            ..src
        });
        Some(id)
    }

    pub fn remove(&mut self, job_id: u64) {
        self.jobs.retain(|j| j.id != job_id);
    }

    pub fn reorder(&mut self, from: usize, to: usize) {
        if from < self.jobs.len() && to < self.jobs.len() {
            let job = self.jobs.remove(from);
            self.jobs.insert(to, job);
        }
    }

    pub fn stop(&mut self, job_id: u64) {
        if let Some(j) = self.jobs.iter_mut().find(|j| j.id == job_id)
            && matches!(j.status, JobStatus::Pending | JobStatus::Running)
        {
            j.status = JobStatus::Stopped;
        }
    }
}

/// Pack 8-bit display RGBA pixels to BT.709 video-range `yuv422p10le` (LSB 10-bit in `u16`)
/// for ProRes 422 HQ (`apch`) and DNxHR HQX.
#[must_use]
pub fn pack_rgba8_to_yuv422p10le(
    rgba: &[u8],
    width: u32,
    height: u32,
) -> (Vec<FramePlane>, Vec<u8>) {
    let w = width as usize;
    let h = height as usize;
    let cw = w.div_ceil(2);
    let y_bytes = w * h * 2;
    let c_bytes = cw * h * 2;
    let mut data = vec![0u8; y_bytes + c_bytes * 2];
    let (y_dst, uv_dst) = data.split_at_mut(y_bytes);
    let (u_dst, v_dst) = uv_dst.split_at_mut(c_bytes);

    let to_yuv = |px: &[u8]| -> (f32, f32, f32) {
        let r = f32::from(px[0]) / 255.0;
        let g = f32::from(px[1]) / 255.0;
        let b = f32::from(px[2]) / 255.0;
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let cb = (b - y) / 1.8556;
        let cr = (r - y) / 1.5748;
        (y, cb, cr)
    };

    for row in 0..h {
        for col in 0..w {
            let si = (row * w + col) * 4;
            let (y, _, _) = to_yuv(&rgba[si..si + 4]);
            let y10 = (64.0 + 876.0 * y).round().clamp(64.0, 940.0) as u16;
            let yi = (row * w + col) * 2;
            y_dst[yi..yi + 2].copy_from_slice(&y10.to_le_bytes());
        }
        for ccol in 0..cw {
            let col0 = (ccol * 2).min(w - 1);
            let col1 = (ccol * 2 + 1).min(w - 1);
            let (_, cb0, cr0) = to_yuv(&rgba[(row * w + col0) * 4..][..4]);
            let (_, cb1, cr1) = to_yuv(&rgba[(row * w + col1) * 4..][..4]);
            let u10 = (512.0 + 448.0 * (cb0 + cb1)).round().clamp(64.0, 960.0) as u16;
            let v10 = (512.0 + 448.0 * (cr0 + cr1)).round().clamp(64.0, 960.0) as u16;
            let ci = (row * cw + ccol) * 2;
            u_dst[ci..ci + 2].copy_from_slice(&u10.to_le_bytes());
            v_dst[ci..ci + 2].copy_from_slice(&v10.to_le_bytes());
        }
    }
    let planes = vec![
        FramePlane { offset: 0, row_bytes: (w * 2) as u32, width, height },
        FramePlane { offset: y_bytes as u32, row_bytes: (cw * 2) as u32, width: cw as u32, height },
        FramePlane {
            offset: (y_bytes + c_bytes) as u32,
            row_bytes: (cw * 2) as u32,
            width: cw as u32,
            height,
        },
    ];
    (planes, data)
}

/// Pack 8-bit display RGBA pixels to BT.709 video-range `yuv420p` (H.264 / HEVC / AV1).
#[must_use]
pub fn pack_rgba8_to_yuv420p(rgba: &[u8], width: u32, height: u32) -> (Vec<FramePlane>, Vec<u8>) {
    let w = width as usize;
    let h = height as usize;
    let cw = w.div_ceil(2);
    let ch = h.div_ceil(2);
    let y_bytes = w * h;
    let c_bytes = cw * ch;
    let mut data = vec![0u8; y_bytes + c_bytes * 2];
    let (y_dst, uv_dst) = data.split_at_mut(y_bytes);
    let (u_dst, v_dst) = uv_dst.split_at_mut(c_bytes);

    let to_yuv = |px: &[u8]| -> (f32, f32, f32) {
        let r = f32::from(px[0]) / 255.0;
        let g = f32::from(px[1]) / 255.0;
        let b = f32::from(px[2]) / 255.0;
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        (y, (b - y) / 1.8556, (r - y) / 1.5748)
    };

    for row in 0..h {
        for col in 0..w {
            let (y, _, _) = to_yuv(&rgba[(row * w + col) * 4..][..4]);
            y_dst[row * w + col] = (16.0 + 219.0 * y).round().clamp(16.0, 235.0) as u8;
        }
    }
    for cy in 0..ch {
        for cx in 0..cw {
            let mut u_sum = 0.0_f32;
            let mut v_sum = 0.0_f32;
            for dy in 0..2 {
                for dx in 0..2 {
                    let x = (cx * 2 + dx).min(w - 1);
                    let y = (cy * 2 + dy).min(h - 1);
                    let (_, cb, cr) = to_yuv(&rgba[(y * w + x) * 4..][..4]);
                    u_sum += cb;
                    v_sum += cr;
                }
            }
            u_dst[cy * cw + cx] = (128.0 + 56.0 * u_sum).round().clamp(16.0, 240.0) as u8;
            v_dst[cy * cw + cx] = (128.0 + 56.0 * v_sum).round().clamp(16.0, 240.0) as u8;
        }
    }
    let planes = vec![
        FramePlane { offset: 0, row_bytes: w as u32, width, height },
        FramePlane {
            offset: y_bytes as u32,
            row_bytes: cw as u32,
            width: cw as u32,
            height: ch as u32,
        },
        FramePlane {
            offset: (y_bytes + c_bytes) as u32,
            row_bytes: cw as u32,
            width: cw as u32,
            height: ch as u32,
        },
    ];
    (planes, data)
}

/// Write a 24-bit PCM WAV file atomically via `<out>.part` rename (`EMAD 6.4`, `audio-wav`).
pub fn write_wav_pcm24_atomic(
    out_path: &Path,
    sample_rate: u32,
    channels: u16,
    interleaved: &[f32],
) -> Result<(), String> {
    let ch = channels.max(1) as u32;
    let frames = (interleaved.len() / ch as usize) as u32;
    let data_bytes = frames * ch * 3;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&channels.max(1).to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * ch * 3).to_le_bytes());
    wav.extend_from_slice(&((ch * 3) as u16).to_le_bytes());
    wav.extend_from_slice(&24u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in interleaved {
        let q = (s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
        let b = q.to_le_bytes();
        wav.extend_from_slice(&b[..3]);
    }
    let part = out_path.with_extension("wav.part");
    if let Some(p) = out_path.parent() {
        let _ = fs::create_dir_all(p);
    }
    fs::write(&part, wav).map_err(|e| format!("write '{}': {e}", part.display()))?;
    fs::rename(&part, out_path).map_err(|e| {
        let _ = fs::remove_file(&part);
        format!("rename '{}' -> '{}': {e}", part.display(), out_path.display())
    })
}
