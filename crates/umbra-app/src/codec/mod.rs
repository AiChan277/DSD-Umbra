//! Codec helpers and GPU/T4 split codecs for Apple ProRes (RDD 36) and Avid DNxHD/DNxHR
//! (SMPTE ST 2019-1) (`M2-13`, `ARCHITECTURE.md` §9.1, `SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §7.6).

pub mod bitstream;
pub mod dct;
pub mod dnx;
pub mod gpu_codec;
pub mod prores;
pub mod t4_pool;
