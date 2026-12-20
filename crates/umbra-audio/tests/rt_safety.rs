//! VG-AUD-003 part 1 (M3-10): the device callback body and the T4 mix never allocate. The global
//! allocator aborts on any allocation inside `assert_no_alloc` (debug builds); the run covers
//! 10 min of a 32-track session in virtual time.

use std::sync::Arc;

#[cfg(debug_assertions)]
use assert_no_alloc::AllocDisabler;
use assert_no_alloc::assert_no_alloc;
use umbra_audio::mixer::{Fade, MixClip, MixPlan, RATE, Source};
use umbra_audio::playback::{BLOCK, MasterClock, fill_output, prepare_ahead};
use umbra_audio::ring::SampleRing;

#[cfg(debug_assertions)]
#[global_allocator]
static A: AllocDisabler = AllocDisabler;

#[test]
fn callback_and_mix_do_not_allocate_over_10_min_32_tracks() {
    const SECONDS: i64 = 600;
    const CLIP: i64 = 10 * RATE;
    let source: Source =
        Arc::from((0..CLIP * 2).map(|i| ((i % 97) as f32 - 48.0) / 480.0).collect::<Vec<_>>());
    // Volume keyframes on every other track (M3-13): a ramp from -12 dB to 0 dB.
    let mut ramp = umbra_core::keyframe::Curve::new("volume");
    ramp.set_key(umbra_core::keyframe::Key::new(0.0, -12.0));
    ramp.set_key(umbra_core::keyframe::Key::new(240.0, 0.0));
    let ramp = Arc::new(ramp);
    let tracks = (0..32)
        .map(|t| {
            (0..SECONDS * RATE / CLIP)
                .map(|k| MixClip {
                    source: Arc::clone(&source),
                    start: k * CLIP,
                    end: (k + 1) * CLIP,
                    src_start: t,
                    speed: (1, 1),
                    gain: 0.5,
                    fade_in: Fade { len: RATE / 10, equal_power: k % 2 == 0 },
                    fade_out: Fade { len: RATE / 10, equal_power: false },
                    volume: (t % 2 == 0).then(|| (Arc::clone(&ramp), 2000.0)),
                })
                .collect()
        })
        .collect();
    let plan = MixPlan { tracks };
    let ring = SampleRing::new(RATE as usize / 5 * 2);
    let clock = MasterClock::new(0);
    let mut block = vec![0.0_f32; BLOCK * 2];
    let mut out = vec![0.0_f32; 480 * 6];
    let mut pos = 0;
    assert_no_alloc(|| {
        prepare_ahead(&plan, &ring, &mut pos, &mut block);
        while clock.sample() < SECONDS * RATE {
            // A 5.1 device pulling 10 ms per callback.
            fill_output(&ring, &clock, &mut out, 6);
            prepare_ahead(&plan, &ring, &mut pos, &mut block);
        }
    });
    assert_eq!(clock.underruns(), 0);
    assert!(out.iter().all(|s| s.is_finite()));
}
