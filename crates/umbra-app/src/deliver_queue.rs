//! Deliver page presets, token expansion, snapshot render queue, and frame packing (`EMAD 6`; M7-15).
//!
//! Renders go through `MediaWriter` (atomic `<out>.part` -> rename), `image_seq` (EXR half / PNG),
//! or atomic 24-bit PCM WAV writer.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use umbra_audio::mixer::{MixPlan, RATE, Source};
use umbra_audio::resample::SincResampler;
use umbra_core::ids::{MediaId, TimelineId};
use umbra_core::project::Project;
use umbra_core::timeline::{ClipSource, Timeline};
use umbra_ffi::{
    AudioEncodeCodec, AudioReader, ContainerFormat, EncodeChromaSubsampling, EncodeJobSpec,
    EncoderHwPreference, FramePlane, VideoEncodeCodec,
};

use crate::codec::prores::{ChromaFormat, Frame as ProresFrame, Profile as ProresProfile};
use crate::media_source::resolve_media_path;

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
            video_profile: self.profile.clone(),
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

#[inline]
fn rgb_to_bt709_yuv(px: [f32; 4]) -> (f32, f32, f32) {
    let r = px[0].clamp(0.0, 1.0);
    let g = px[1].clamp(0.0, 1.0);
    let b = px[2].clamp(0.0, 1.0);
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    (y, (b - y) / 1.8556, (r - y) / 1.5748)
}

/// Bilinearly resample float RGBA32F pixels from `(src_w, src_h)` to `(dst_w, dst_h)`.
#[must_use]
pub fn resize_rgba32f_bilinear(
    src: &[[f32; 4]],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> Vec<[f32; 4]> {
    if src_w == dst_w && src_h == dst_h {
        return src.to_vec();
    }
    let sw = src_w.max(1) as usize;
    let sh = src_h.max(1) as usize;
    let dw = dst_w.max(1) as usize;
    let dh = dst_h.max(1) as usize;
    let mut out = vec![[0.0_f32; 4]; dw * dh];
    let x_map: Vec<(usize, usize, f32)> = (0..dw)
        .map(|dx| {
            let fx = ((dx as f32 + 0.5) * sw as f32 / dw as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = fx.floor() as usize;
            (x0, (x0 + 1).min(sw - 1), fx - x0 as f32)
        })
        .collect();
    let workers = if dw * dh >= 262_144 {
        std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get).min(dh).max(1)
    } else {
        1
    };
    let rows_per_band = dh.div_ceil(workers);
    std::thread::scope(|s| {
        for (bi, out_band) in out.chunks_mut(rows_per_band * dw).enumerate() {
            let y_start = bi * rows_per_band;
            let x_map = &x_map;
            s.spawn(move || {
                for (ly, dst_row) in out_band.chunks_exact_mut(dw).enumerate() {
                    let dy = y_start + ly;
                    let fy = ((dy as f32 + 0.5) * sh as f32 / dh as f32 - 0.5)
                        .clamp(0.0, (sh - 1) as f32);
                    let y0 = fy.floor() as usize;
                    let y1 = (y0 + 1).min(sh - 1);
                    let wy = fy - y0 as f32;
                    let r0 = &src[y0 * sw..(y0 + 1) * sw];
                    let r1 = &src[y1 * sw..(y1 + 1) * sw];
                    for (dst_px, &(x0, x1, wx)) in dst_row.iter_mut().zip(x_map) {
                        let p00 = r0[x0];
                        let p10 = r0[x1];
                        let p01 = r1[x0];
                        let p11 = r1[x1];
                        for c in 0..4 {
                            let top = p00[c] + (p10[c] - p00[c]) * wx;
                            let bot = p01[c] + (p11[c] - p01[c]) * wx;
                            dst_px[c] = top + (bot - top) * wy;
                        }
                    }
                }
            });
        }
    });
    out
}

/// Pack float display RGBA32F pixels directly to BT.709 video-range `yuv422p10le` without 8-bit
/// intermediate quantization (`A7-03`).
#[must_use]
pub fn pack_rgba32f_to_yuv422p10le(
    rgba: &[[f32; 4]],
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
    let workers = if w * h >= 262_144 {
        std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get).min(h).max(1)
    } else {
        1
    };
    let rows_per = h.div_ceil(workers);
    std::thread::scope(|s| {
        for (bi, ((yb, ub), vb)) in y_dst
            .chunks_mut(rows_per * w * 2)
            .zip(u_dst.chunks_mut(rows_per * cw * 2))
            .zip(v_dst.chunks_mut(rows_per * cw * 2))
            .enumerate()
        {
            let r_start = bi * rows_per;
            let row_cnt = yb.len() / (w * 2);
            let src_slice = &rgba[r_start * w..(r_start + row_cnt) * w];
            s.spawn(move || {
                for ((src_r, yr), (ur, vr)) in src_slice
                    .chunks_exact(w)
                    .zip(yb.chunks_exact_mut(w * 2))
                    .zip(ub.chunks_exact_mut(cw * 2).zip(vb.chunks_exact_mut(cw * 2)))
                {
                    for (&px, y_out) in src_r.iter().zip(yr.as_chunks_mut::<2>().0) {
                        let (y, _, _) = rgb_to_bt709_yuv(px);
                        let y10 = (64.0 + 876.0 * y).round().clamp(64.0, 940.0) as u16;
                        *y_out = y10.to_le_bytes();
                    }
                    for ccol in 0..cw {
                        let col0 = (ccol * 2).min(w - 1);
                        let col1 = (ccol * 2 + 1).min(w - 1);
                        let (_, cb0, cr0) = rgb_to_bt709_yuv(src_r[col0]);
                        let (_, cb1, cr1) = rgb_to_bt709_yuv(src_r[col1]);
                        let u10 = (512.0 + 448.0 * (cb0 + cb1)).round().clamp(64.0, 960.0) as u16;
                        let v10 = (512.0 + 448.0 * (cr0 + cr1)).round().clamp(64.0, 960.0) as u16;
                        ur[ccol * 2..ccol * 2 + 2].copy_from_slice(&u10.to_le_bytes());
                        vr[ccol * 2..ccol * 2 + 2].copy_from_slice(&v10.to_le_bytes());
                    }
                }
            });
        }
    });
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

/// Pack float display RGBA32F pixels directly to BT.709 video-range `yuv420p` (`A7-03`).
#[must_use]
pub fn pack_rgba32f_to_yuv420p(
    rgba: &[[f32; 4]],
    width: u32,
    height: u32,
) -> (Vec<FramePlane>, Vec<u8>) {
    let w = width as usize;
    let h = height as usize;
    let cw = w.div_ceil(2);
    let ch = h.div_ceil(2);
    let y_bytes = w * h;
    let c_bytes = cw * ch;
    let mut data = vec![0u8; y_bytes + c_bytes * 2];
    let (y_dst, uv_dst) = data.split_at_mut(y_bytes);
    let (u_dst, v_dst) = uv_dst.split_at_mut(c_bytes);
    let workers = if w * h >= 262_144 {
        std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get).min(ch).max(1)
    } else {
        1
    };
    let c_rows_per = ch.div_ceil(workers);
    std::thread::scope(|s| {
        for (bi, ((yb, ub), vb)) in y_dst
            .chunks_mut(c_rows_per * 2 * w)
            .zip(u_dst.chunks_mut(c_rows_per * cw))
            .zip(v_dst.chunks_mut(c_rows_per * cw))
            .enumerate()
        {
            let cy_start = bi * c_rows_per;
            let row_cnt = yb.len() / w;
            let y0 = cy_start * 2;
            let src_slice = &rgba[y0 * w..(y0 + row_cnt) * w];
            s.spawn(move || {
                for (src_r, y_out) in src_slice.chunks_exact(w).zip(yb.chunks_exact_mut(w)) {
                    for (&px, dst_y) in src_r.iter().zip(y_out) {
                        let (y, _, _) = rgb_to_bt709_yuv(px);
                        *dst_y = (16.0 + 219.0 * y).round().clamp(16.0, 235.0) as u8;
                    }
                }
                for (lcy, (uo, vo)) in
                    ub.chunks_exact_mut(cw).zip(vb.chunks_exact_mut(cw)).enumerate()
                {
                    let sy0 = lcy * 2;
                    let sy1 = (sy0 + 1).min(row_cnt - 1);
                    let r0 = &src_slice[sy0 * w..(sy0 + 1) * w];
                    let r1 = &src_slice[sy1 * w..(sy1 + 1) * w];
                    for cx in 0..cw {
                        let x0 = (cx * 2).min(w - 1);
                        let x1 = (cx * 2 + 1).min(w - 1);
                        let (_, cb00, cr00) = rgb_to_bt709_yuv(r0[x0]);
                        let (_, cb10, cr10) = rgb_to_bt709_yuv(r0[x1]);
                        let (_, cb01, cr01) = rgb_to_bt709_yuv(r1[x0]);
                        let (_, cb11, cr11) = rgb_to_bt709_yuv(r1[x1]);
                        uo[cx] = (128.0 + 56.0 * (cb00 + cb10 + cb01 + cb11))
                            .round()
                            .clamp(16.0, 240.0) as u8;
                        vo[cx] = (128.0 + 56.0 * (cr00 + cr10 + cr01 + cr11))
                            .round()
                            .clamp(16.0, 240.0) as u8;
                    }
                }
            });
        }
    });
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

/// Convert float display RGBA32F pixels into a planar 10-bit ProRes `Frame` (4:2:2 or 4:4:4 +
/// optional 10-bit alpha) without 8-bit loss (`A7-03`, `M7-15`).
pub fn rgba32f_to_prores_frame(
    rgba: &[[f32; 4]],
    width: u32,
    height: u32,
    profile: ProresProfile,
    with_alpha: bool,
) -> Result<ProresFrame, String> {
    let w = width as usize;
    let h = height as usize;
    if rgba.len() < w * h {
        return Err(format!("rgba32f buffer too small: {} < {}", rgba.len(), w * h));
    }
    let chroma = profile.chroma();
    let mut frame = ProresFrame::new(width, height, chroma, 10, with_alpha)
        .map_err(|e| format!("alloc prores frame: {e}"))?;
    let cw = frame.chroma_width() as usize;
    let workers = if w * h >= 262_144 {
        std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get).min(h).max(1)
    } else {
        1
    };
    let rows_per = h.div_ceil(workers);
    if chroma == ChromaFormat::Yuv444 {
        let mut a_opt = frame.alpha.take();
        std::thread::scope(|s| {
            for (bi, ((yb, cbb), crb)) in frame
                .y
                .chunks_mut(rows_per * w)
                .zip(frame.cb.chunks_mut(rows_per * w))
                .zip(frame.cr.chunks_mut(rows_per * w))
                .enumerate()
            {
                let off = bi * rows_per * w;
                let src_band = &rgba[off..off + yb.len()];
                s.spawn(move || {
                    for (((&px, yo), cbo), cro) in
                        src_band.iter().zip(yb.iter_mut()).zip(cbb.iter_mut()).zip(crb.iter_mut())
                    {
                        let (y, cb, cr) = rgb_to_bt709_yuv(px);
                        *yo = (64.0 + 876.0 * y).round().clamp(64.0, 940.0) as u16;
                        *cbo = (512.0 + 896.0 * cb).round().clamp(64.0, 960.0) as u16;
                        *cro = (512.0 + 896.0 * cr).round().clamp(64.0, 960.0) as u16;
                    }
                });
            }
            if let Some(ref mut a) = a_opt {
                for (bi, ab) in a.chunks_mut(rows_per * w).enumerate() {
                    let off = bi * rows_per * w;
                    let src_band = &rgba[off..off + ab.len()];
                    s.spawn(move || {
                        for (&px, ao) in src_band.iter().zip(ab.iter_mut()) {
                            *ao = (px[3].clamp(0.0, 1.0) * 1023.0).round() as u16;
                        }
                    });
                }
            }
        });
        frame.alpha = a_opt;
    } else {
        let mut a_opt = frame.alpha.take();
        std::thread::scope(|s| {
            for (bi, ((yb, cbb), crb)) in frame
                .y
                .chunks_mut(rows_per * w)
                .zip(frame.cb.chunks_mut(rows_per * cw))
                .zip(frame.cr.chunks_mut(rows_per * cw))
                .enumerate()
            {
                let off = bi * rows_per * w;
                let src_band = &rgba[off..off + yb.len()];
                s.spawn(move || {
                    for ((src_r, yr), (cbr, crr)) in src_band
                        .chunks_exact(w)
                        .zip(yb.chunks_exact_mut(w))
                        .zip(cbb.chunks_exact_mut(cw).zip(crb.chunks_exact_mut(cw)))
                    {
                        for (&px, yo) in src_r.iter().zip(yr.iter_mut()) {
                            let (y, _, _) = rgb_to_bt709_yuv(px);
                            *yo = (64.0 + 876.0 * y).round().clamp(64.0, 940.0) as u16;
                        }
                        for ccol in 0..cw {
                            let col0 = (ccol * 2).min(w - 1);
                            let col1 = (ccol * 2 + 1).min(w - 1);
                            let (_, cb0, cr0) = rgb_to_bt709_yuv(src_r[col0]);
                            let (_, cb1, cr1) = rgb_to_bt709_yuv(src_r[col1]);
                            cbr[ccol] =
                                (512.0 + 448.0 * (cb0 + cb1)).round().clamp(64.0, 960.0) as u16;
                            crr[ccol] =
                                (512.0 + 448.0 * (cr0 + cr1)).round().clamp(64.0, 960.0) as u16;
                        }
                    }
                });
            }
            if let Some(ref mut a) = a_opt {
                for (bi, ab) in a.chunks_mut(rows_per * w).enumerate() {
                    let off = bi * rows_per * w;
                    let src_band = &rgba[off..off + ab.len()];
                    s.spawn(move || {
                        for (&px, ao) in src_band.iter().zip(ab.iter_mut()) {
                            *ao = (px[3].clamp(0.0, 1.0) * 1023.0).round() as u16;
                        }
                    });
                }
            }
        });
        frame.alpha = a_opt;
    }
    Ok(frame)
}

/// Resolve and select `project.active_timeline` from an optional `--timeline` name, returning an
/// explicit error on unknown names (`A7-02`).
pub fn select_project_timeline(
    project: &mut Project,
    timeline_name: Option<&str>,
) -> Result<TimelineId, String> {
    let id = match timeline_name {
        Some(name) => project
            .timelines
            .iter()
            .find(|t| t.name == name)
            .map(|t| t.id)
            .ok_or_else(|| format!("unknown timeline '{name}'"))?,
        None => project
            .active_timeline
            .filter(|id| project.timeline(*id).is_some())
            .or_else(|| project.timelines.first().map(|t| t.id))
            .ok_or_else(|| "project has no timeline".to_owned())?,
    };
    project.active_timeline = Some(id);
    Ok(id)
}

/// Decode the first audio stream of `path` to interleaved stereo at [`RATE`] (mono duplicated,
/// channels beyond two dropped). Shared by GUI playback (`M3-10`) and Deliver (`M7-15`).
pub fn decode_audio_to_stereo_48k(path: &str) -> Result<Source, String> {
    let mut r = AudioReader::open(path).map_err(|e| e.to_string())?;
    let info = r.info();
    let ch = usize::from(info.channels);
    if ch == 0 {
        return Err("audio stream has 0 channels".into());
    }
    let mut planes = vec![Vec::new(); 2];
    let mut cursor = 0_i64;
    loop {
        let b = r.read_frames(cursor, 8192).map_err(|e| e.to_string())?;
        let n = b.frames as usize;
        if n == 0 {
            break;
        }
        for (k, plane) in planes.iter_mut().enumerate() {
            let c = k.min(ch - 1);
            plane.extend_from_slice(&b.planar_data[c * n..(c + 1) * n]);
        }
        cursor += i64::from(b.frames);
    }
    let frames = planes[0].len();
    let planar: Vec<f32> = planes.concat();
    let (out, n) = SincResampler::new(info.sample_rate, RATE as u32, 2)
        .and_then(|mut s| s.resample_all_planar(&planar, frames))
        .map_err(|e| e.to_string())?;
    Ok((0..n).flat_map(|i| [out[i], out[n + i]]).collect::<Vec<_>>().into())
}

/// Render `total_frames` of `tl`'s audio tracks at 48 kHz interleaved stereo (`A7-01`).
/// Missing media items or decode errors are propagated instead of silently emitting silence.
pub fn mix_timeline_audio_interleaved_48k(
    project: &Project,
    tl: &Timeline,
    total_frames: i64,
    base_dir: Option<&Path>,
) -> Result<(Vec<f32>, usize), String> {
    let fps = tl.frame_rate;
    let total_samples = (total_frames as f64 * f64::from(RATE as i32) * fps.den as f64
        / fps.num.max(1) as f64)
        .round()
        .max(0.0) as usize;
    let mut sources: HashMap<MediaId, Source> = HashMap::new();
    for track in tl.audio_tracks.iter().filter(|t| t.enabled && !t.muted) {
        for clip in track.clips.iter().filter(|c| c.enabled) {
            if let ClipSource::Media(id) = clip.source
                && !sources.contains_key(&id)
            {
                let item = project
                    .media_pool
                    .item(id)
                    .ok_or_else(|| format!("missing media pool item {id:?} for audio clip"))?;
                let path = resolve_media_path(&item.path, base_dir);
                let src = decode_audio_to_stereo_48k(&path.to_string_lossy())
                    .map_err(|e| format!("audio decode '{}': {e}", path.display()))?;
                sources.insert(id, src);
            }
        }
    }
    let plan = MixPlan::from_timeline(tl, &|id| sources.get(&id).cloned());
    let mut interleaved = vec![0.0_f32; total_samples * 2];
    const CHUNK_SAMPLES: usize = 4096;
    let mut done = 0usize;
    while done < total_samples {
        let take = (total_samples - done).min(CHUNK_SAMPLES);
        plan.render(done as i64, &mut interleaved[done * 2..(done + take) * 2]);
        done += take;
    }
    Ok((interleaved, total_samples))
}

/// De-interleave stereo `[L0, R0, ...]` samples into planar `[L..., R...]` for `MediaWriter`.
#[must_use]
pub fn interleaved_stereo_to_planar(interleaved: &[f32]) -> Vec<f32> {
    let frames = interleaved.len() / 2;
    let mut planar = vec![0.0_f32; frames * 2];
    let (l, r) = planar.split_at_mut(frames);
    for (i, lr) in interleaved.as_chunks::<2>().0.iter().enumerate() {
        l[i] = lr[0];
        r[i] = lr[1];
    }
    planar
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
