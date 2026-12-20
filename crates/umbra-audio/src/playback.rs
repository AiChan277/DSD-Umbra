//! Audio playback (EMAD 10, ARCHITECTURE 4): the T4 prepare thread mixes the timeline ahead of
//! the playhead into a [`SampleRing`]; the device callback (T3) copies it out and advances the
//! [`MasterClock`], which is the master clock of video playback.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use umbra_core::time::Rational;

use crate::mixer::{MixPlan, RATE, sample_to_frame};
use crate::ring::SampleRing;

/// Samples (stereo pairs) mixed per T4 block.
pub const BLOCK: usize = 512;
/// Ring capacity: 200 ms of stereo audio ahead of the device.
const RING_SAMPLES: usize = (RATE as usize / 5) * 2;

/// Audio device clock shared by T3 (writer) and the UI (reader).
#[derive(Debug, Default)]
pub struct MasterClock {
    /// Timeline sample of the first sample handed to the device.
    start: AtomicI64,
    /// Stereo frames handed to the device since the start.
    written: AtomicU64,
    /// Output latency in frames (callback to speaker), from the device timestamps.
    latency: AtomicU64,
    /// Frames the callback had to fill with silence (ring underruns).
    underruns: AtomicU64,
}

impl MasterClock {
    #[must_use]
    pub fn new(start_sample: i64) -> Self {
        let c = Self::default();
        c.start.store(start_sample, Ordering::Relaxed);
        c
    }

    /// Timeline sample now leaving the speaker.
    #[must_use]
    pub fn sample(&self) -> i64 {
        let w = self.written.load(Ordering::Acquire) as i64;
        let l = self.latency.load(Ordering::Relaxed) as i64;
        self.start.load(Ordering::Relaxed) + (w - l).max(0)
    }

    /// Timeline frame to display: `floor(audio_samples * fps / rate)` (EMAD 10).
    #[must_use]
    pub fn frame(&self, fps: Rational) -> i64 {
        sample_to_frame(self.sample(), fps)
    }

    #[must_use]
    pub fn underruns(&self) -> u64 {
        self.underruns.load(Ordering::Relaxed)
    }

    pub fn set_latency_frames(&self, frames: u64) {
        self.latency.store(frames, Ordering::Relaxed);
    }
}

/// The device callback body (T3): fill `data` (`channels` interleaved) from the ring, stereo to
/// the first two channels and silence on the others, and advance the clock. Never allocates,
/// locks or logs (HR-02, VG-AUD-003).
pub fn fill_output(ring: &SampleRing, clock: &MasterClock, data: &mut [f32], channels: usize) {
    let mut pair = [0.0_f32; 2];
    let ch = channels.max(1);
    for frame in data.chunks_mut(ch) {
        if ring.pop(&mut pair) < 2 {
            pair = [0.0; 2];
            clock.underruns.fetch_add(1, Ordering::Relaxed);
        }
        for (k, s) in frame.iter_mut().enumerate() {
            *s = match (k, ch) {
                (0, _) => pair[0],
                (_, 1) => 0.0,
                (1, _) => pair[1],
                _ => 0.0,
            };
        }
        if ch == 1 {
            frame[0] = 0.5 * (pair[0] + pair[1]);
        }
    }
    clock.written.fetch_add((data.len() / ch) as u64, Ordering::Release);
}

/// The T4 body: keep the ring filled from `plan` starting at timeline sample `pos`.
pub fn prepare_ahead(plan: &MixPlan, ring: &SampleRing, pos: &mut i64, block: &mut [f32]) {
    while ring.free() >= block.len() {
        plan.render(*pos, block);
        ring.push(block);
        *pos += (block.len() / 2) as i64;
    }
}

/// Why the audio device could not be opened; the caller falls back to a visible wall clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybackError {
    NoDevice(String),
    Device(String),
}

impl std::fmt::Display for PlaybackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoDevice(n) if n.is_empty() => {
                write!(f, "audio output: no default output device")
            }
            Self::NoDevice(n) => write!(f, "audio output: device '{n}' not found"),
            Self::Device(e) => write!(f, "audio output: {e}"),
        }
    }
}

impl std::error::Error for PlaybackError {}

fn dev_err(e: impl std::fmt::Display) -> PlaybackError {
    PlaybackError::Device(e.to_string())
}

/// Names of the output devices of the default host (Preferences > Audio I/O list).
#[must_use]
pub fn output_device_names() -> Vec<String> {
    cpal::default_host()
        .output_devices()
        .map(|d| d.map(|d| d.to_string()).collect())
        .unwrap_or_default()
}

/// A running playback: the cpal output stream (T3) plus the T4 mixing thread. Dropping it stops
/// both.
pub struct Player {
    clock: Arc<MasterClock>,
    stop: Arc<AtomicBool>,
    t4: Option<JoinHandle<()>>,
    _stream: cpal::Stream,
    device: String,
    stream_error: Arc<Mutex<Option<String>>>,
    error_flag: Arc<AtomicBool>,
}

impl std::fmt::Debug for Player {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Player").field("device", &self.device).finish_non_exhaustive()
    }
}

impl Player {
    /// Open `device` (empty = system default) at 48 kHz stereo-or-more `f32` with
    /// `buffer_frames` (0 = device default) and play `plan` from timeline sample `start`.
    pub fn start(
        plan: MixPlan,
        start: i64,
        device: &str,
        buffer_frames: u32,
    ) -> Result<Self, PlaybackError> {
        let host = cpal::default_host();
        let dev = if device.is_empty() {
            host.default_output_device()
        } else {
            host.output_devices().map_err(dev_err)?.find(|d| d.to_string() == device)
        }
        .ok_or_else(|| PlaybackError::NoDevice(device.to_owned()))?;
        let name = dev.to_string();
        let channels = dev.default_output_config().map_err(dev_err)?.channels().max(1);
        let config = cpal::StreamConfig {
            channels,
            sample_rate: RATE as u32,
            buffer_size: if buffer_frames == 0 {
                cpal::BufferSize::Default
            } else {
                cpal::BufferSize::Fixed(buffer_frames)
            },
        };
        let ring = Arc::new(SampleRing::new(RING_SAMPLES));
        let clock = Arc::new(MasterClock::new(start));
        let stop = Arc::new(AtomicBool::new(false));
        // Prime the ring before the device starts pulling.
        let mut block = vec![0.0_f32; BLOCK * 2];
        let mut pos = start;
        prepare_ahead(&plan, &ring, &mut pos, &mut block);
        let (r, c) = (Arc::clone(&ring), Arc::clone(&clock));
        let stream_error = Arc::new(Mutex::new(None));
        let error_flag = Arc::new(AtomicBool::new(false));
        let (se_cb, ef_cb) = (Arc::clone(&stream_error), Arc::clone(&error_flag));
        let ch = usize::from(channels);
        let stream = dev
            .build_output_stream(
                config,
                move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
                    let ts = info.timestamp();
                    let lat = ts.playback.saturating_duration_since(ts.callback);
                    c.set_latency_frames((lat.as_secs_f64() * RATE as f64) as u64);
                    fill_output(&r, &c, data, ch);
                },
                move |e| {
                    if let Ok(mut g) = se_cb.lock() {
                        *g = Some(e.to_string());
                    }
                    ef_cb.store(true, Ordering::Release);
                },
                None,
            )
            .map_err(dev_err)?;
        stream.play().map_err(dev_err)?;
        let (r, s) = (Arc::clone(&ring), Arc::clone(&stop));
        let t4 = std::thread::Builder::new()
            .name("umbra-t4-audio".into())
            .spawn(move || {
                while !s.load(Ordering::Relaxed) {
                    prepare_ahead(&plan, &r, &mut pos, &mut block);
                    std::thread::sleep(Duration::from_millis(2));
                }
            })
            .map_err(dev_err)?;
        Ok(Self {
            clock,
            stop,
            t4: Some(t4),
            _stream: stream,
            device: name,
            stream_error,
            error_flag,
        })
    }

    /// Consume any asynchronous audio device error reported after stream start.
    #[must_use]
    pub fn take_error(&self) -> Option<String> {
        if !self.error_flag.load(Ordering::Acquire) {
            return None;
        }
        let mut guard = self.stream_error.lock().ok()?;
        self.error_flag.store(false, Ordering::Release);
        guard.take()
    }

    #[must_use]
    pub fn clock(&self) -> &MasterClock {
        &self.clock
    }

    #[must_use]
    pub fn device(&self) -> &str {
        &self.device
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.t4.take() {
            let _ = t.join();
        }
    }
}
