//! T6 background I/O worker for asynchronous proxy transcoding, thumbnail extraction,
//! and audio waveform peak caching (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §8, `ARCHITECTURE.md` §4).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use image::imageops::FilterType;
use umbra_color::ycbcr::InputTransfer;
use umbra_core::cache::{
    CacheLayout, ProxyPresetKind, ThumbnailCacheEntry, WaveformPeaks, compute_media_fingerprint,
};
use umbra_core::ids::MediaId;
use umbra_core::project::{MediaFingerprint, MediaItem};
use umbra_ffi::{
    AudioReader, DecodeOptions, DecodePreference, MediaReader, ProxyCodec, ProxyTranscodeResult,
    probe_media, transcode_proxy,
};

use crate::media_color::{
    WorkingColorTarget, convert_planes_cpu_working, describe_decoded_frame, extract_decoded_planes,
    uwg_linear_to_rec709_png,
};

/// Map a [`ProxyPresetKind`] to its FFmpeg C++ proxy encoder selector.
#[must_use]
pub const fn proxy_preset_to_ffi(preset: ProxyPresetKind) -> ProxyCodec {
    match preset {
        ProxyPresetKind::ProResProxyHalf => ProxyCodec::ProResProxy,
        ProxyPresetKind::H264HwQuarter => ProxyCodec::H264Hw,
    }
}

/// Result summary for generating or reusing a cached proxy on disk.
#[derive(Debug, Clone)]
pub struct ProxyBuildOutcome {
    pub fingerprint: MediaFingerprint,
    pub proxy_path: PathBuf,
    pub reused_existing: bool,
    pub width: u32,
    pub height: u32,
    pub frames_encoded: i64,
    pub codec: String,
    pub profile: String,
}

/// Synchronously generate (or reuse) `<cache>/proxies/<sha256>.mov` for `item` and attach its
/// computed `fingerprint` and `proxy_path`.
pub fn generate_proxy_for_item(
    item: &mut MediaItem,
    cache: &CacheLayout,
    preset: ProxyPresetKind,
) -> Result<ProxyBuildOutcome, String> {
    let outcome = generate_proxy_at_path(Path::new(&item.path), cache, preset)?;
    item.fingerprint = Some(outcome.fingerprint.clone());
    item.proxy_path = Some(outcome.proxy_path.to_string_lossy().into_owned());
    Ok(outcome)
}

/// Synchronously generate (or reuse) `<cache>/proxies/<sha256>.mov` for `source_path`.
pub fn generate_proxy_at_path(
    source_path: &Path,
    cache: &CacheLayout,
    preset: ProxyPresetKind,
) -> Result<ProxyBuildOutcome, String> {
    cache.ensure_dirs().map_err(|e| e.to_string())?;
    let fingerprint = compute_media_fingerprint(source_path).map_err(|e| e.to_string())?;
    let out_path = cache.proxy_path(&fingerprint.sha256);

    if out_path.is_file()
        && let Ok(probe) = probe_media(&out_path.to_string_lossy())
        && probe.duration_frames > 0
    {
        return Ok(ProxyBuildOutcome {
            fingerprint,
            proxy_path: out_path,
            reused_existing: true,
            width: probe.width,
            height: probe.height,
            frames_encoded: probe.duration_frames,
            codec: probe.codec,
            profile: probe.profile,
        });
    }

    let res: ProxyTranscodeResult = transcode_proxy(
        &source_path.to_string_lossy(),
        &out_path.to_string_lossy(),
        proxy_preset_to_ffi(preset),
        0,
        0,
        true,
    )
    .map_err(|e| e.to_string())?;

    Ok(ProxyBuildOutcome {
        fingerprint,
        proxy_path: out_path,
        reused_existing: false,
        width: res.width,
        height: res.height,
        frames_encoded: res.frames_encoded,
        codec: res.codec,
        profile: res.profile,
    })
}

/// Generate or load `<cache>/thumbs/<sha256>_f<frame>_<w>x<h>.uthumb` in Rec.709 RGBA8 display space.
pub fn generate_thumbnail_at_path(
    source_path: &Path,
    cache: &CacheLayout,
    fingerprint_sha256: &str,
    frame: i64,
    width: u32,
    height: u32,
    input_color_space: &str,
) -> Result<PathBuf, String> {
    if width == 0 || height == 0 {
        return Err("thumbnail dimensions must be non-zero".to_owned());
    }
    cache.ensure_dirs().map_err(|e| e.to_string())?;
    let out_path = cache.thumbnail_path(fingerprint_sha256, frame, width, height);
    if out_path.is_file() && ThumbnailCacheEntry::load(&out_path).is_ok() {
        return Ok(out_path);
    }

    let opts =
        DecodeOptions { preference: DecodePreference::SoftwareOnly, ..DecodeOptions::default() };
    let mut reader = MediaReader::open_with_options(&source_path.to_string_lossy(), opts)
        .map_err(|e| e.to_string())?;
    let decoded = reader.read_frame(frame).map_err(|e| e.to_string())?;
    let desc = describe_decoded_frame(&decoded, input_color_space)?;
    let planes = extract_decoded_planes(&decoded)?;
    let target = WorkingColorTarget {
        dst_primaries: None,
        out_transfer: InputTransfer::Linear,
        ref_white_nits: 100.0,
    };
    let linear = convert_planes_cpu_working(&desc, &planes, &target)?;
    let display_full = uwg_linear_to_rec709_png(decoded.width, decoded.height, &linear);
    let thumb_img = image::imageops::resize(&display_full, width, height, FilterType::Triangle);

    let entry = ThumbnailCacheEntry { width, height, rgba8: thumb_img.into_raw() };
    entry.save_atomic(&out_path).map_err(|e| e.to_string())?;
    Ok(out_path)
}

/// Generate or load `<cache>/waveforms/<sha256>_b<block>.peak` from the first audio stream.
pub fn generate_waveform_at_path(
    source_path: &Path,
    cache: &CacheLayout,
    fingerprint_sha256: &str,
    block_frames: u32,
) -> Result<PathBuf, String> {
    cache.ensure_dirs().map_err(|e| e.to_string())?;
    let out_path = cache.waveform_path(fingerprint_sha256, block_frames.max(1));
    if out_path.is_file() && WaveformPeaks::load(&out_path).is_ok() {
        return Ok(out_path);
    }

    let mut reader =
        AudioReader::open(&source_path.to_string_lossy()).map_err(|e| e.to_string())?;
    let info = reader.info();
    let ch = usize::from(info.channels);
    if ch == 0 {
        return Err("audio stream has 0 channels".to_owned());
    }

    let mut per_channel = vec![Vec::new(); ch];
    let mut cursor = 0i64;
    let step = 4096u32;
    loop {
        let block = reader.read_frames(cursor, step).map_err(|e| e.to_string())?;
        let n = block.frames as usize;
        if n == 0 {
            break;
        }
        for (c, chan_vec) in per_channel.iter_mut().enumerate() {
            chan_vec.extend_from_slice(&block.planar_data[c * n..(c + 1) * n]);
        }
        cursor += i64::from(block.frames);
    }

    let total_frames = per_channel.first().map_or(0, Vec::len);
    let mut planar = Vec::with_capacity(ch * total_frames);
    for chan_vec in per_channel {
        planar.extend_from_slice(&chan_vec);
    }

    let peaks = WaveformPeaks::compute_from_planar(
        &planar,
        total_frames,
        info.channels,
        info.sample_rate,
        block_frames.max(1),
    )
    .map_err(|e| e.to_string())?;
    peaks.save_atomic(&out_path).map_err(|e| e.to_string())?;
    Ok(out_path)
}

/// Asynchronous jobs dispatched onto the T6 background I/O thread.
#[derive(Debug, Clone)]
pub enum T6Job {
    GenerateProxy {
        item_id: MediaId,
        source_path: PathBuf,
        cache: CacheLayout,
        preset: ProxyPresetKind,
    },
    GenerateThumbnail {
        item_id: MediaId,
        source_path: PathBuf,
        cache: CacheLayout,
        fingerprint_sha256: String,
        frame: i64,
        width: u32,
        height: u32,
        input_color_space: String,
    },
    GenerateWaveform {
        item_id: MediaId,
        source_path: PathBuf,
        cache: CacheLayout,
        fingerprint_sha256: String,
        block_frames: u32,
    },
}

/// Completion notifications emitted by [`T6IoWorker`].
#[derive(Debug, Clone)]
pub enum T6Event {
    ProxyReady { item_id: MediaId, thread_name: String, outcome: Result<ProxyBuildOutcome, String> },
    ThumbnailReady { item_id: MediaId, thread_name: String, outcome: Result<PathBuf, String> },
    WaveformReady { item_id: MediaId, thread_name: String, outcome: Result<PathBuf, String> },
}

/// Background T6 worker thread (`ARCHITECTURE.md` §4: below-normal / off-UI I/O & cache generation).
#[derive(Debug)]
pub struct T6IoWorker {
    tx: Option<Sender<T6Job>>,
    rx: Receiver<T6Event>,
    handle: Option<JoinHandle<()>>,
}

impl T6IoWorker {
    /// Spawn the dedicated `T6-io` background worker thread.
    pub fn spawn() -> Result<Self, std::io::Error> {
        let (job_tx, job_rx) = mpsc::channel::<T6Job>();
        let (ev_tx, ev_rx) = mpsc::channel::<T6Event>();
        let handle = thread::Builder::new().name("T6-io".to_owned()).spawn(move || {
            let thread_name = thread::current().name().unwrap_or("T6-io").to_owned();
            while let Ok(job) = job_rx.recv() {
                let ev = match job {
                    T6Job::GenerateProxy { item_id, source_path, cache, preset } => {
                        T6Event::ProxyReady {
                            item_id,
                            thread_name: thread_name.clone(),
                            outcome: generate_proxy_at_path(&source_path, &cache, preset),
                        }
                    }
                    T6Job::GenerateThumbnail {
                        item_id,
                        source_path,
                        cache,
                        fingerprint_sha256,
                        frame,
                        width,
                        height,
                        input_color_space,
                    } => T6Event::ThumbnailReady {
                        item_id,
                        thread_name: thread_name.clone(),
                        outcome: generate_thumbnail_at_path(
                            &source_path,
                            &cache,
                            &fingerprint_sha256,
                            frame,
                            width,
                            height,
                            &input_color_space,
                        ),
                    },
                    T6Job::GenerateWaveform {
                        item_id,
                        source_path,
                        cache,
                        fingerprint_sha256,
                        block_frames,
                    } => T6Event::WaveformReady {
                        item_id,
                        thread_name: thread_name.clone(),
                        outcome: generate_waveform_at_path(
                            &source_path,
                            &cache,
                            &fingerprint_sha256,
                            block_frames,
                        ),
                    },
                };
                if ev_tx.send(ev).is_err() {
                    break;
                }
            }
        })?;

        Ok(Self { tx: Some(job_tx), rx: ev_rx, handle: Some(handle) })
    }

    /// Submit a job onto T6.
    pub fn submit(&self, job: T6Job) -> Result<(), String> {
        let Some(tx) = &self.tx else {
            return Err("T6IoWorker has already been shut down".to_owned());
        };
        tx.send(job).map_err(|e| format!("T6IoWorker disconnected: {e}"))
    }

    /// Receive the next completed event, blocking up to `timeout` (or non-blocking via `try_recv`).
    pub fn recv_timeout(
        &self,
        timeout: std::time::Duration,
    ) -> Result<T6Event, mpsc::RecvTimeoutError> {
        self.rx.recv_timeout(timeout)
    }

    /// Non-blocking poll for completion events on the UI thread (T0).
    #[must_use]
    pub fn try_recv(&self) -> Option<T6Event> {
        self.rx.try_recv().ok()
    }
}

impl Drop for T6IoWorker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
