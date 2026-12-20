//! # umbra-stage
//!
//! CPU reference math for the Stage page (`docs/SPEC_STAGE_PAGE.md`). The GPU
//! passes in `shaders/stage/*.wgsl` consume the parameters computed here
//! (per-layer penumbra radius, CoC, transmittance) through uniform buffers, so
//! the physics lives in one tested place.
//!
//! * [`optics`] — shadow magnification, penumbra radius, diffuser scattering (§3).
//! * [`lens`] — field of view, thin-lens circle of confusion (§5.2).
//! * [`atmosphere`] — aerial perspective / height fog transmittance (§6.1).
//! * [`noise`] — deterministic 1D fractal noise for light flicker and camera shake (§3.5).

pub use glam;

pub mod atmosphere;
pub mod camera;
pub mod composite;
pub mod eval;
pub mod flat3d;
pub mod fog;
pub mod keying;
pub mod lens;
pub mod noise;
pub mod optics;
pub mod puppet;
pub mod render_cpu;
pub mod rig;
pub mod shadow;
pub mod wayang;
