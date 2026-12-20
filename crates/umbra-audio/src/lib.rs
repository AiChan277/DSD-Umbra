//! # umbra-audio
//!
//! Real-time-safe DSP for the Audio page (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §5).
//! Audio callbacks never allocate, lock, or log (HR-01/HR-02); coefficient
//! updates arrive through lock-free parameter mailboxes (M3).
//!
//! * [`units`] — dB/gain, pan laws.
//! * [`biquad`] — RBJ Audio-EQ-Cookbook coefficient design + transposed direct form II.
//! * [`dynamics`] — compressor/limiter/gate static curves and ballistics.
//! * [`loudness`] — ITU-R BS.1770-5 K-weighting and gating constants.
//! * [`resample`] — 256-tap Blackman-Harris sinc resampling (`M2-05`).
//! * [`cache`] — `2 s` pre-allocated planar read-ahead ring buffer (`M2-05`).
//! * [`ring`], [`mixer`], [`playback`], [`sync`] — timeline playback on T4/T3 with the audio
//!   master clock and the A/V sync measurement (`M3-10`).

pub mod biquad;
pub mod cache;
pub mod dynamics;
pub mod dynamics_proc;
pub mod eq;
pub mod immersive;
pub mod loudness;
pub mod loudness_meter;
pub mod mixer;
pub mod playback;
pub mod resample;
pub mod ring;
pub mod routing;
pub mod sync;
pub mod units;
