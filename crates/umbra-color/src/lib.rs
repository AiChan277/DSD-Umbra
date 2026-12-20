//! # umbra-color
//!
//! The **CPU reference implementation** of every Color page operation. GPU
//! kernels in `shaders/color/*.wgsl` must match this crate within the
//! tolerances of `SPEC_COLOR_PAGE.md` §14 (golden gate VG-CLR-*). When the GPU
//! and CPU disagree, the CPU reference is the oracle and the spec decides who is wrong.
//!
//! * [`transfer`] — OETFs/EOTFs: Umbra/DaVinci Intermediate, ACEScct, sRGB, BT.1886, PQ, HLG.
//! * [`color_mgmt`] — output transforms, Umbra Tone Map, and ACES-style gamut compression.
//! * [`gamut`] — primaries, RGB<->XYZ matrices derived from chromaticities, Bradford CAT.
//! * [`primaries`] — Lift/Gamma/Gain/Offset, Contrast/Pivot, Saturation, Hue, Temp/Tint.
//! * [`luma`] — luma coefficients and YCbCr conversions used by qualifiers and scopes.
//! * [`ycbcr`] — planar Y'CbCr upsampling (4-tap Catmull-Rom + chroma siting) and input CSC.

pub mod blur;
pub mod color_mgmt;
pub mod color_warper;
pub mod curves;
pub mod dctl;
pub mod gamut;
pub mod hdr_wheels;
pub mod log_wheels;
pub mod luma;
pub mod lut;
pub mod node_graph;
pub mod photo;
pub mod power_window;
pub mod primaries;
pub mod qualifier;
pub mod scopes;
pub mod studio_fx;
pub mod transfer;
pub mod viewer_tools;
pub mod ycbcr;

/// Linear-light value of 18% grey — the pivot of every stop-based control.
pub const MID_GREY: f32 = 0.18;
