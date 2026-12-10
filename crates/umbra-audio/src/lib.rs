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

pub mod biquad;
pub mod dynamics;
pub mod loudness;
pub mod units;
