//! # umbra-gpu
//!
//! GPU engine (`docs/ARCHITECTURE.md` §6). M1 adds the `wgpu` 30 device,
//! render graph and texture pool on top of the contracts defined here:
//!
//! * [`shader_lib`] — WGSL `//!include` preprocessor and naga validation (gate VG-SHD-001).
//! * [`user_fx`] — `// @param` annotation parser for hot-reload user effects (§12 of the Edit spec).
//! * [`budget`] — RGBA32F texture memory accounting for the pool.

pub mod budget;
pub mod shader_lib;
pub mod user_fx;

/// The one texture format of the processing pipeline (HR-06).
pub const PIPELINE_FORMAT_NAME: &str = "Rgba32Float";
/// Bytes per texel of the processing format.
pub const PIPELINE_BYTES_PER_TEXEL: u64 = 16;
