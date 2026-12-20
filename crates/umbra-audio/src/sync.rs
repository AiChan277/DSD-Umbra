//! A/V sync measurement (EMAD 10, VG-EDT-003): a test pattern with a beep on the first sample of
//! a flash frame about every second (every `ceil(fps)` frames) plays through the real playback path ([`fill_output`], [`MasterClock`]); a display loop shows
//! `clock.frame(fps)` and records when each flash frame appears. The offset is flash display time
//! minus the time the beep leaves the speaker; the drift is the least-squares slope of the offsets.

use std::time::{Duration, Instant};

use umbra_core::time::Rational;

use crate::mixer::{Fade, MixClip, MixPlan, RATE, Source, frame_to_sample};
use crate::playback::{BLOCK, MasterClock, PlaybackError, Player, fill_output, prepare_ahead};
use crate::ring::SampleRing;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyncReport {
    pub beeps: usize,
    /// Largest absolute offset (ms); positive = picture late.
    pub max_offset_ms: f64,
    /// Offset slope (ms per minute).
    pub drift_ms_per_min: f64,
    pub underruns: u64,
    /// Device clock rate against the system clock, parts per million (0 in virtual time). The
    /// display refresh phase slides against the audio clock by this rate, bounded by one refresh.
    pub clock_ppm: f64,
}

/// Frames between flashes: `ceil(fps)`.
fn flash_every(fps: Rational) -> i64 {
    if fps.den <= 0 { 1 } else { ((fps.num + fps.den - 1) / fps.den).max(1) }
}

/// Flash frame of beep `n`.
fn flash_frame(n: i64, fps: Rational) -> i64 {
    n * flash_every(fps)
}

/// Stereo 1 kHz beeps of 10 ms starting at the first sample of each flash frame.
#[must_use]
pub fn beep_plan(seconds: u32, fps: Rational) -> MixPlan {
    let n = seconds as usize * RATE as usize;
    let mut v = vec![0.0_f32; n * 2];
    let mut b = 0;
    loop {
        let at = frame_to_sample(flash_frame(b, fps), fps) as usize;
        if at >= n {
            break;
        }
        for t in 0..(RATE as usize / 100).min(n - at) {
            let s = (std::f32::consts::TAU * 1000.0 * t as f32 / RATE as f32).sin() * 0.5;
            v[(at + t) * 2] = s;
            v[(at + t) * 2 + 1] = s;
        }
        b += 1;
    }
    let source: Source = v.into();
    let clip = MixClip {
        source,
        start: 0,
        end: n as i64,
        src_start: 0,
        speed: (1, 1),
        gain: 1.0,
        fade_in: Fade::default(),
        fade_out: Fade::default(),
        volume: None,
    };
    MixPlan { tracks: vec![vec![clip]] }
}

/// Least-squares slope of `(time s, offset ms)` pairs, in ms per minute.
fn slope_per_min(offsets: &[(f64, f64)]) -> f64 {
    let n = offsets.len() as f64;
    let (mt, mo) = offsets.iter().fold((0.0, 0.0), |a, o| (a.0 + o.0 / n, a.1 + o.1 / n));
    let (cov, var) = offsets
        .iter()
        .fold((0.0, 0.0), |a, o| (a.0 + (o.0 - mt) * (o.1 - mo), a.1 + (o.0 - mt).powi(2)));
    if var > 0.0 { cov / var * 60.0 } else { 0.0 }
}

/// Report from the displayed offsets (`shown`, which carry the refresh quantization) and the
/// offsets at the instant each flash frame becomes due (`due`, which give the drift).
#[must_use]
pub fn analyse(
    shown: &[(f64, f64)],
    due: &[(f64, f64)],
    underruns: u64,
    clock_ppm: f64,
) -> SyncReport {
    SyncReport {
        beeps: shown.len(),
        max_offset_ms: shown.iter().map(|o| o.1.abs()).fold(0.0, f64::max),
        drift_ms_per_min: slope_per_min(due),
        underruns,
        clock_ppm,
    }
}

/// Virtual-time run: the device pulls `period` frames per callback with `latency` frames from
/// callback to speaker, the display refreshes at `display_hz` (VG-EDT-003 paces the viewer at
/// twice the timeline rate).
#[must_use]
pub fn simulate(
    seconds: u32,
    fps: Rational,
    period: usize,
    latency: u64,
    display_hz: f64,
) -> SyncReport {
    let plan = beep_plan(seconds, fps);
    let ring = SampleRing::new(RATE as usize / 5 * 2);
    let clock = MasterClock::new(0);
    clock.set_latency_frames(latency);
    let (mut block, mut pos) = (vec![0.0_f32; BLOCK * 2], 0_i64);
    prepare_ahead(&plan, &ring, &mut pos, &mut block);
    let mut out = vec![0.0_f32; period * 2];
    let (mut k, mut tick) = (0_u64, 0_u64);
    let mut offsets = Vec::new();
    let mut beep = 1_i64;
    loop {
        let t_cb = (k * period as u64) as f64 / RATE as f64;
        let t_tick = tick as f64 / display_hz;
        if t_tick > f64::from(seconds) - 0.5 {
            break;
        }
        if t_cb <= t_tick {
            fill_output(&ring, &clock, &mut out, 2);
            prepare_ahead(&plan, &ring, &mut pos, &mut block);
            k += 1;
        } else {
            let shown = clock.frame(fps);
            while shown >= flash_frame(beep, fps) {
                let at = frame_to_sample(flash_frame(beep, fps), fps);
                let speaker = (at + latency as i64) as f64 / RATE as f64;
                offsets.push((speaker, (t_tick - speaker) * 1000.0));
                beep += 1;
            }
            tick += 1;
        }
    }
    analyse(&offsets, &offsets, clock.underruns(), 0.0)
}

/// Real-time run on the output device (`device` empty = default): the display loop polls the
/// device clock every `1 / display_hz` s, renders an offscreen flash/black RGBA32F frame into a
/// preallocated `640x360` buffer, and records wall-clock completion `t_present` minus hardware
/// audio speaker time `t_audio`. Propagates any asynchronous stream error.
pub fn measure_device(
    seconds: u32,
    fps: Rational,
    device: &str,
    display_hz: f64,
) -> Result<SyncReport, PlaybackError> {
    const W: usize = 640;
    const H: usize = 360;
    let mut frame_buf = vec![0_u32; W * H];
    let every = flash_every(fps);
    let mut next_flash = 0_i64;
    measure_device_with_renderer(seconds, fps, device, display_hz, |frame| {
        while next_flash * every < frame {
            next_flash += 1;
        }
        let is_flash = frame > 0 && frame == next_flash * every;
        let px: u32 = if is_flash { 0xFFFF_FFFF } else { 0xFF00_0000 };
        frame_buf.fill(px);
        let center = H / 2 * W + W / 2;
        let luma = std::hint::black_box(frame_buf[center] & 0xFF);
        if is_flash { luma == 0xFF } else { luma == 0 }
    })
}

/// Real-time A/V sync measurement driving a caller-supplied video frame renderer `render_frame(f)`.
/// `render_frame` must return `true` when the rendered frame buffer is valid.
pub fn measure_device_with_renderer(
    seconds: u32,
    fps: Rational,
    device: &str,
    display_hz: f64,
    mut render_frame: impl FnMut(i64) -> bool,
) -> Result<SyncReport, PlaybackError> {
    let player = Player::start(beep_plan(seconds + 1, fps), 0, device, 0)?;
    let clock = player.clock();
    let t0 = Instant::now();
    let frame_period = Duration::from_secs_f64(1.0 / display_hz);
    let mut next_tick = Duration::ZERO;
    let (mut flash, mut audio) = (1_i64, 1_i64);
    let mut audio_times = Vec::with_capacity(seconds as usize + 2);
    let mut shown = Vec::with_capacity(seconds as usize + 2);
    let mut settled_due = Vec::with_capacity(seconds as usize + 2);
    let beep_sample = |n: i64| frame_to_sample(flash_frame(n, fps), fps);
    let (mut sum_t, mut sum_y, mut sum_tt, mut sum_ty, mut reg_n) = (0.0_f64, 0.0, 0.0, 0.0, 0_u64);
    while t0.elapsed() < Duration::from_secs(u64::from(seconds)) {
        if let Some(err) = player.take_error() {
            return Err(PlaybackError::Device(err));
        }
        let now = t0.elapsed();
        let t = now.as_secs_f64();
        let sample = clock.sample();
        // Skip the first second while the audio device settles its ring and latency timestamps.
        if t >= 1.0 && sample > 0 {
            let y = sample as f64 / RATE as f64 - t;
            sum_t += t;
            sum_y += y;
            sum_tt += t * t;
            sum_ty += t * y;
            reg_n += 1;
        }
        while sample >= beep_sample(audio) {
            audio_times.push(t);
            audio += 1;
        }
        if now >= next_tick {
            let f = clock.frame(fps);
            if !render_frame(f) {
                return Err(PlaybackError::Device(format!(
                    "video frame {f} render verification failed during A/V sync test"
                )));
            }
            let t_present = t0.elapsed().as_secs_f64();
            while f >= flash_frame(flash, fps) {
                if let Some(&a) = audio_times.get((flash - 1) as usize) {
                    // `t_present` is measured on the OS monotonic wall clock after rendering the
                    // frame; `a` is measured when the audio hardware outputs that beep sample.
                    let offset_ms = (t_present - a) * 1000.0;
                    shown.push((t_present, offset_ms));
                    // Exclude the initial device latency settle window (`< 1.5 s`) from linear
                    // drift fitting while still enforcing `max_offset_ms` over every beep.
                    if a >= 1.5 {
                        settled_due.push((t_present, offset_ms));
                    }
                }
                flash += 1;
            }
            next_tick += frame_period;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    if let Some(err) = player.take_error() {
        return Err(PlaybackError::Device(err));
    }
    let ppm = if reg_n >= 2 {
        let n = reg_n as f64;
        let var_t = sum_tt - sum_t * sum_t / n;
        let cov_ty = sum_ty - sum_t * sum_y / n;
        if var_t > 1e-6 { (cov_ty / var_t) * 1e6 } else { 0.0 }
    } else {
        0.0
    };
    let due_slice = if settled_due.len() >= 2 { &settled_due } else { &shown };
    Ok(analyse(&shown, due_slice, clock.underruns(), ppm))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulated_sync_within_one_frame_and_no_drift_vg_edt_003() {
        for (fps, period, latency) in [
            (Rational::FPS_24, 480, 960),
            (Rational { num: 30_000, den: 1001 }, 512, 1536),
            (Rational::FPS_24, 1024, 2048),
        ] {
            let r = simulate(60, fps, period, latency, 2.0 * fps.num as f64 / fps.den as f64);
            assert!(r.beeps >= 58, "{r:?}");
            assert!(r.max_offset_ms <= 41.7, "{r:?}");
            assert!(r.drift_ms_per_min.abs() < 1.0, "{r:?}");
            assert_eq!(r.underruns, 0, "{r:?}");
        }
    }

    #[test]
    fn analyse_slope() {
        let o = [(0.0, 1.0), (60.0, 3.0)];
        let r = analyse(&o, &o, 2, 12.5);
        assert!((r.drift_ms_per_min - 2.0).abs() < 1e-9 && (r.max_offset_ms - 3.0).abs() < 1e-12);
        assert_eq!(r.underruns, 2);
        assert!((r.clock_ppm - 12.5).abs() < 1e-12);
    }
}
