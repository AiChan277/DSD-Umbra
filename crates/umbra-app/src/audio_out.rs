//! Timeline audio output for the GUI (M3-10): decodes clip audio through FFmpeg to 48 kHz
//! interleaved stereo, builds the `umbra-audio` mix plan and starts the cpal player whose clock
//! drives record playback (EMAD 10).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use umbra_audio::mixer::{MixPlan, Source};
use umbra_audio::playback::Player;
use umbra_core::ids::MediaId;
use umbra_core::project::Project;
use umbra_core::time::Rational;
use umbra_core::timeline::Timeline;
use umbra_ui::preferences::AudioIo;
use umbra_ui::shell::{AudioClock, AudioOutput};

use umbra_app::deliver_queue::decode_audio_to_stereo_48k;
use umbra_app::media_source::resolve_media_path;

struct Playing(Player);

impl AudioClock for Playing {
    fn frame(&self, fps: Rational) -> i64 {
        self.0.clock().frame(fps)
    }

    fn take_error(&self) -> Option<String> {
        let err = self.0.take_error();
        if let Some(ref e) = err {
            tracing::warn!(
                "audio stream error on '{}': {e}; falling back to system clock",
                self.0.device()
            );
        }
        err
    }
}

/// The audio output passed to the shell. Decoded media stay cached for the session.
// shortcut: whole files decode on the UI thread at the first play, upgrade to the M2-05
// read-ahead cache streamed on T4 when long-form media make the first play stall.
pub fn output() -> AudioOutput {
    let cache: Arc<Mutex<HashMap<MediaId, Option<Source>>>> = Arc::default();
    AudioOutput(Arc::new(move |project: &Project, tl: &Timeline, frame: i64, io: &AudioIo| {
        let mut cache = cache.lock().map_err(|_| "audio cache poisoned".to_owned())?;
        let mut source = |id: MediaId| {
            cache
                .entry(id)
                .or_insert_with(|| {
                    let item = project.media_pool.item(id)?;
                    let path = resolve_media_path(&item.path, None);
                    decode_audio_to_stereo_48k(&path.to_string_lossy())
                        .map_err(|e| tracing::warn!("audio of {}: {e}", path.display()))
                        .ok()
                })
                .clone()
        };
        let mut sources = HashMap::new();
        for c in tl.audio_tracks.iter().flat_map(|t| &t.clips) {
            if let umbra_core::timeline::ClipSource::Media(id) = c.source {
                sources.entry(id).or_insert_with(|| source(id));
            }
        }
        let plan = MixPlan::from_timeline(tl, &|id| sources.get(&id).cloned().flatten());
        let start = umbra_audio::mixer::frame_to_sample(frame, tl.frame_rate);
        let player = Player::start(plan, start, &io.output_device, io.buffer_frames)
            .map_err(|e| e.to_string())?;
        tracing::info!("audio playback on '{}'", player.device());
        Ok(Box::new(Playing(player)) as Box<dyn AudioClock>)
    }))
}

/// `--av-sync-test`: VG-EDT-003 on the default output device. Fails if no physical output
/// device can be opened (virtual diagnostics are still printed) or if any underrun occurs.
pub fn av_sync_test(seconds: u32) -> anyhow::Result<std::process::ExitCode> {
    let fps = Rational::FPS_24;
    let hz = 48.0;
    let (mode, r) = match umbra_audio::sync::measure_device(seconds, fps, "", hz) {
        Ok(r) => ("device", r),
        Err(e) => {
            println!("av-sync-test: {e}; reporting virtual baseline (physical device required)");
            ("virtual", umbra_audio::sync::simulate(seconds, fps, 480, 960, hz))
        }
    };
    let pass = mode == "device"
        && r.underruns == 0
        && r.clock_ppm.abs() < 500.0
        && r.beeps + 2 >= seconds as usize
        && r.max_offset_ms <= 41.7
        && r.drift_ms_per_min.abs() * f64::from(seconds) / 60.0 < 1.0;
    println!(
        "av-sync-test: mode={mode} beeps={} max_offset_ms={:.3} drift_ms_per_min={:.4} underruns={} device_clock_ppm={:.1} result={}",
        r.beeps,
        r.max_offset_ms,
        r.drift_ms_per_min,
        r.underruns,
        r.clock_ppm,
        if pass { "PASS" } else { "FAIL" }
    );
    Ok(if pass { std::process::ExitCode::SUCCESS } else { std::process::ExitCode::FAILURE })
}
