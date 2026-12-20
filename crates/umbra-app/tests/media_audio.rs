//! Integration tests for M2-05: planar `f32` audio decode via FFmpeg, `rubato`
//! 256-tap Blackman-Harris resampling, `2 s` pre-allocated read-ahead cache,
//! sample-accurate seeking, and explicit `Status::Unsupported` when compiled
//! without FFmpeg.

#![allow(clippy::expect_used, clippy::panic)]

use std::f64::consts::PI;
use std::path::PathBuf;
use std::process::Command;

use umbra_audio::cache::{AudioReadAheadCache, CacheError, NativeAudioSource};
use umbra_ffi::{AudioReader, FfiError, Status};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn ensure_test_media_generated() -> PathBuf {
    let root = repo_root();
    let media_dir = root.join("target/test-media");
    let script = root.join("tools/generate_test_media.ps1");
    let out = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg("-OutDir")
        .arg(&media_dir)
        .output()
        .expect("spawn generate_test_media.ps1");
    assert!(
        out.status.success(),
        "generate_test_media.ps1 failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    media_dir
}

struct FfiAudioSource {
    reader: AudioReader,
}

impl NativeAudioSource for FfiAudioSource {
    fn sample_rate(&self) -> u32 {
        self.reader.info().sample_rate
    }

    fn channels(&self) -> u16 {
        self.reader.info().channels
    }

    fn read_native_frames(
        &mut self,
        start_sample: i64,
        num_frames: u32,
        out_planar: &mut Vec<f32>,
    ) -> Result<(i64, u32), CacheError> {
        let block = self
            .reader
            .read_frames(start_sample, num_frames)
            .map_err(|err| CacheError::Source(err.to_string()))?;
        out_planar.clear();
        out_planar.extend_from_slice(&block.planar_data);
        Ok((block.start_sample, block.frames))
    }
}

fn measure_peak_frequency_hz(samples: &[f32], sample_rate: u32, center_hz: f64) -> f64 {
    let n = samples.len();
    let inv_n_minus_1 = 1.0 / (n.saturating_sub(1).max(1) as f64);
    let windowed: Vec<f64> = samples
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let w = 0.5 * (1.0 - (2.0 * PI * (i as f64) * inv_n_minus_1).cos());
            f64::from(s) * w
        })
        .collect();

    let power_at = |freq: f64| -> f64 {
        let step = 2.0 * PI * freq / f64::from(sample_rate);
        let mut re = 0.0f64;
        let mut im = 0.0f64;
        for (i, &w) in windowed.iter().enumerate() {
            let ang = step * (i as f64);
            re += w * ang.cos();
            im -= w * ang.sin();
        }
        re * re + im * im
    };

    let mut lo = center_hz - 2.0;
    let mut hi = center_hz + 2.0;
    for _ in 0..60 {
        let m1 = lo + (hi - lo) / 3.0;
        let m2 = hi - (hi - lo) / 3.0;
        if power_at(m1) < power_at(m2) {
            lo = m1;
        } else {
            hi = m2;
        }
    }
    0.5 * (lo + hi)
}

fn measure_thd_n_db(samples: &[f32], sample_rate: u32, freq_hz: f64) -> f64 {
    let n = samples.len();
    let step = 2.0 * PI * freq_hz / f64::from(sample_rate);
    let mut c2 = 0.0f64;
    let mut s2 = 0.0f64;
    let mut cs = 0.0f64;
    let mut xc = 0.0f64;
    let mut xs = 0.0f64;
    for (i, &s) in samples.iter().enumerate() {
        let ang = step * (i as f64);
        let c = ang.cos();
        let sn = ang.sin();
        let x = f64::from(s);
        c2 += c * c;
        s2 += sn * sn;
        cs += c * sn;
        xc += x * c;
        xs += x * sn;
    }
    let det = c2 * s2 - cs * cs;
    let a = (xc * s2 - xs * cs) / det;
    let b = (xs * c2 - xc * cs) / det;

    let mut fund_pow = 0.0f64;
    let mut err_pow = 0.0f64;
    for (i, &s) in samples.iter().enumerate() {
        let ang = step * (i as f64);
        let est = a * ang.cos() + b * ang.sin();
        let err = f64::from(s) - est;
        fund_pow += est * est;
        err_pow += err * err;
    }
    let rms_fund = (fund_pow / (n as f64)).sqrt();
    let rms_err = (err_pow / (n as f64)).sqrt().max(1.0e-12);
    20.0 * (rms_err / rms_fund).log10()
}

#[test]
fn media_audio_decode_resample_and_2s_cache() {
    let backend = umbra_ffi::media_backend_info();
    if !backend.ffmpeg_enabled {
        let err = AudioReader::open("does_not_exist.wav")
            .expect_err("expected Status::Unsupported without ffmpeg");
        assert!(matches!(err, FfiError::Native { status: Status::Unsupported, .. }));
        umbra_ffi::skip_unless_full_backends("media_audio FFmpeg tests (UMBRA_WITH_FFMPEG=OFF)");
        return;
    }

    let media_dir = ensure_test_media_generated();
    let wav_path = media_dir.join("sine_44k1_f32.wav");
    let reader = AudioReader::open(&wav_path.to_string_lossy()).expect("open sine_44k1_f32.wav");
    let info = reader.info();
    assert_eq!(info.sample_rate, 44_100);
    assert_eq!(info.channels, 2);

    let mut source = FfiAudioSource { reader };
    let project_rate = 48_000u32;
    let mut cache =
        AudioReadAheadCache::new(usize::from(info.channels), info.sample_rate, project_rate)
            .expect("construct 2 s read-ahead cache");
    assert_eq!(cache.capacity_frames(), 96_000);
    let (ptr_before, cap_before) = cache.ring_storage_identity();

    // Prime 2 s read-ahead at playhead 0.
    let primed = cache.ensure_read_ahead(0, &mut source).expect("prime cache");
    assert_eq!(primed, 96_000);

    // Stream 1.5 s sequentially across 1024-frame blocks, recording ch0 and ch1.
    let block_frames = 1024usize;
    let mut block_buf = vec![0.0f32; 2 * block_frames];
    let mut ch0_stream = Vec::with_capacity(48_000 * 2);
    let mut ch1_stream = Vec::with_capacity(48_000 * 2);
    for step in 0..75 {
        let playhead = (step * block_frames) as i64;
        let _ = cache.ensure_read_ahead(playhead, &mut source).expect("refill cache");
        let read = cache
            .read_cached(playhead, block_frames, &mut block_buf)
            .expect("zero-alloc cached read");
        assert_eq!(read.frames_from_cache, block_frames);
        ch0_stream.extend_from_slice(&block_buf[..block_frames]);
        ch1_stream.extend_from_slice(&block_buf[block_frames..2 * block_frames]);
    }

    // Backing ring must not reallocate during read-ahead playback.
    let (ptr_after, cap_after) = cache.ring_storage_identity();
    assert_eq!(ptr_before, ptr_after);
    assert_eq!(cap_before, cap_after);

    // Trim 4096 guard frames from start, keep >= 1.25 s continuous steady-state 1 kHz tone.
    let guard = 4096usize;
    for (ch, samples) in [&ch0_stream[guard..], &ch1_stream[guard..]].iter().enumerate() {
        let peak_hz = measure_peak_frequency_hz(samples, project_rate, 1000.0);
        let thd_n_db = measure_thd_n_db(samples, project_rate, 1000.0);
        println!(
            "FFmpeg sine_44k1_f32 -> 48k ch{ch}: peak_hz={peak_hz:.6}, thd_n={thd_n_db:.2} dB"
        );
        assert!(
            (peak_hz - 1000.0).abs() < 0.01,
            "ch{ch} peak frequency {peak_hz:.6} Hz exceeded 0.01 Hz tolerance"
        );
        assert!(thd_n_db < -100.0, "ch{ch} THD+N {thd_n_db:.2} dB did not meet < -100 dB");
    }

    // Backward seek to 1.0 s (`48_000`) through FFmpeg AudioReader must stay phase-coherent.
    let seek_frame = 48_000i64;
    cache.ensure_read_ahead(seek_frame, &mut source).expect("backward seek read-ahead");
    let status =
        cache.read_cached(seek_frame, block_frames, &mut block_buf).expect("read after seek");
    assert_eq!(status.frames_from_cache, block_frames);
    let seq_at_48k = &ch0_stream[seek_frame as usize..seek_frame as usize + block_frames];
    let max_seek_diff = block_buf[..block_frames]
        .iter()
        .zip(seq_at_48k.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_seek_diff < 1e-4,
        "FFmpeg backward seek mismatch vs sequential stream: {max_seek_diff}"
    );

    // Verify additional containers/codecs (PCM 16-bit, PCM 24-bit in MOV, AAC in MP4).
    for (fixture, expected_rate) in [
        ("sine_48k.wav", 48_000u32),
        ("sine_44k1.wav", 44_100u32),
        ("prores_hq_10bit.mov", 48_000u32),
        ("h264_yuv420p_8bit.mp4", 48_000u32),
    ] {
        let p = media_dir.join(fixture);
        let mut r = AudioReader::open(&p.to_string_lossy())
            .unwrap_or_else(|e| panic!("open audio in {fixture}: {e}"));
        let ainfo = r.info();
        assert_eq!(ainfo.sample_rate, expected_rate, "rate mismatch for {fixture}");
        assert_eq!(ainfo.channels, 2, "channel mismatch for {fixture}");
        let blk =
            r.read_frames(1024, 2048).unwrap_or_else(|e| panic!("read_frames in {fixture}: {e}"));
        assert_eq!(blk.frames, 2048, "short read on {fixture}");
        assert_eq!(blk.planar_data.len(), 2 * 2048);
        assert!(blk.planar_data.iter().all(|s| s.is_finite()));
    }
}
