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

/// VG-AUD-003 (M7-14): 32 tracks through the full Fairlight channel-strip graph (`EQ -> Gate ->
/// Compressor -> Limiter -> DelayComp -> Sends -> Main/Submix/Aux buses`) + automation lanes for
/// 10 minutes (`60,000` blocks of `480` frames = `28.8M` frames @ `48 kHz`) with zero heap
/// allocations enforced by the global `AllocDisabler`.
#[test]
fn bus_router_32_tracks_10_min_zero_alloc_vg_aud_003() {
    use umbra_audio::routing::{AutomationLane, AutomationMode, BusKind, BusRouter, SendSlot};
    const BLOCK: usize = 480;
    const BLOCKS_10_MIN: usize = (600 * RATE as usize) / BLOCK;
    let mut router =
        BusRouter::new(RATE as u32, BLOCK, 32, vec![BusKind::Main, BusKind::Submix, BusKind::Aux]);
    for (ti, strip) in router.strips.iter_mut().enumerate() {
        strip.output_bus = if ti < 16 { 0 } else { 1 };
        strip.sends.push(SendSlot {
            bus_idx: 2,
            level_db: -6.0,
            pan: 0.0,
            pre_fader: ti % 2 == 0,
            enabled: true,
        });
    }
    // Exercise active EQ, compression, limiting, and send mix across tracks without allocations.
    router.strips[0].eq_l.set_band(
        1,
        umbra_audio::eq::EqBandParams {
            enabled: true,
            kind: umbra_audio::eq::BandKind::Peaking,
            freq_hz: 1_000.0,
            gain_db: 2.0,
            q: 1.0,
        },
    );
    router.strips[0].comp_l.params.threshold_db = -24.0;
    let tracks: Vec<Vec<f32>> = (0..32)
        .map(|t| {
            let amp = if t == 0 { 1.1_f32 } else { 0.04_f32 };
            (0..BLOCK * 2).map(|i| (((i + t) % 64) as f32 - 32.0) / 32.0 * amp).collect()
        })
        .collect();
    let refs: Vec<&[f32]> = tracks.iter().map(Vec::as_slice).collect();
    let mut auto =
        AutomationLane::new(AutomationMode::Touch, BLOCKS_10_MIN, 0.0, RATE as u32, BLOCK);
    let mut out = vec![0.0_f32; BLOCK * 2];
    assert_no_alloc(|| {
        for b in 0..BLOCKS_10_MIN {
            let db = auto.step(b, b % 120 < 10, -2.5);
            router.strips[0].fader_db = db;
            router.process_block(&refs, &mut out);
        }
    });
    assert!(out.iter().any(|&v| v.abs() > 1e-6));
    assert!(out.iter().all(|v| v.is_finite()));
}
