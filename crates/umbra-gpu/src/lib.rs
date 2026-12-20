//! # umbra-gpu
//!
//! GPU engine (`docs/ARCHITECTURE.md` §6). M1 adds the `wgpu` 30 device,
//! render graph and texture pool on top of the contracts defined here:
//!
//! * [`device`] — adapter enumeration, vendor-neutral selection, device-loss handling.
//! * [`pool`] — `Rgba32Float` pooled textures with frame-scoped leases and VRAM budget.
//! * [`graph`] — SSA render graph with culling, deterministic scheduling, aliasing, 1 submit/frame.
//! * [`shader_cache`] — WGSL `//!include` module & compute pipeline cache.
//! * [`shader_lib`] — WGSL `//!include` preprocessor and naga validation (gate VG-SHD-001).
//! * [`user_fx`] — `// @param` annotation parser for hot-reload user effects (§12 of the Edit spec).
//! * [`budget`] — RGBA32F texture memory accounting for the pool.
//! * [`memory`] — labelled per-pool ledger of every GPU allocation (ME-10, HR-14).
//! * [`cache`] — `Rgba16Float` GPU and YUV RAM frame caches with LRU byte budgets (ME-2, ME-6).
//! * [`upload`] — 256-byte row-pitched staging buffer uploads for planar media (`ARCH §9.1`).

//! * [`interop`] — `wgpu-hal` zero-copy hardware video surface and fence/semaphore interop (`ARCH §9`, ADR-0007).

#[forbid(unsafe_code)]
pub mod budget;
#[forbid(unsafe_code)]
pub mod cache;
#[forbid(unsafe_code)]
pub mod device;
#[forbid(unsafe_code)]
pub mod error;
#[forbid(unsafe_code)]
pub mod graph;
#[forbid(unsafe_code)]
pub mod hot_reload;
pub mod interop;
#[forbid(unsafe_code)]
pub mod memory;
#[forbid(unsafe_code)]
pub mod pool;
#[forbid(unsafe_code)]
pub mod shader_cache;
#[forbid(unsafe_code)]
pub mod shader_lib;
#[forbid(unsafe_code)]
pub mod tracker;
#[forbid(unsafe_code)]
pub mod upload;
#[forbid(unsafe_code)]
pub mod user_fx;

pub use wgpu;

/// The one texture format of the processing pipeline (HR-06).
pub const PIPELINE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
/// String name of [`PIPELINE_FORMAT`].
pub const PIPELINE_FORMAT_NAME: &str = "Rgba32Float";
/// Bytes per texel of the processing format.
pub const PIPELINE_BYTES_PER_TEXEL: u64 = 16;
