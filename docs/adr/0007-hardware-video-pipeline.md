# ADR-0007: Hardware-First Video Pipeline and Zero-Copy Interop

- **Status**: Accepted (supersedes the "phase 2, post-M7" note that ARCHITECTURE 9.3 used to carry)
- **Date**: 2026-12-11
- **Spec Reference**: `UMBRA-ARCH-001` sections 9.1 to 9.4, HR-13; `UMBRA-SPEC-EMAD` sections 7.2, 7.5, 7.6

## Context

The Licensor requires every decode and encode that the hardware can do to run on the hardware, on
NVIDIA, AMD and Intel, with the same Studio-level behaviour as DaVinci Resolve Studio (GPU decode and
encode of H.264, HEVC and AV1 including 10-bit and 4:2:2 where the GPU supports it). The original
plan (software decode, one CPU copy, hardware interop after v1) fails that requirement and wastes
memory bandwidth: a 4K 10-bit frame copied through CPU memory costs about 25 MB per frame in each
direction.

Options considered:

1. FFmpeg hwaccel on a separate device, frames transferred to CPU memory (the old phase 1). Simple,
   but not zero-copy and double the VRAM for surfaces.
2. FFmpeg hwaccel on **the renderer's own device** (d3d12va on DX12, Vulkan Video on Vulkan), surfaces
   wrapped into wgpu with `wgpu-hal` `texture_from_raw`. Zero-copy, one device, one budget; needs
   `unsafe` interop code in one module.
3. Vendor SDKs directly (NVDEC/NVENC, AMF, oneVPL) without FFmpeg, as FilmCraft does in its
   `filmcraft-platform` crate. Most control, three code paths to maintain, still needs FFmpeg for
   the long tail of formats.

## Decision

1. Option 2 is the primary path: hardware decode and encode run on the renderer's device; frames move
   between the video engine and the render graph without a CPU copy. The interop lives in
   `crates/umbra-gpu/src/interop/` (Rust, `unsafe` allowed only there, each block with a `SAFETY:`
   comment) and `cpp/media_io/src/hw_device.cpp` (FFmpeg device and frames contexts created from the
   raw device handed over by the bridge).
2. FFmpeg (LGPL, ADR-0005) remains the demux, mux and software codec layer. Vendor encoders are used
   through FFmpeg (`*_nvenc`, `*_amf`, `*_qsv`, `*_mf`, `*_vulkan`, `*_d3d12va` where present), so no
   proprietary SDK is linked; headers involved (nv-codec-headers, AMF, oneVPL) are MIT.
3. Option 3 is used only where FFmpeg cannot reach a feature the Licensor needs (for example a
   session option not exposed); such a path is added behind the same `HwEncoder` trait with a parity
   test, and FilmCraft's Apache-2.0 / MIT `filmcraft-platform` code MAY be adapted for it under
   `docs/REFERENCES.md` section 2.
4. Intra-frame codecs (ProRes, DNxHR) are GPU-accelerated with WGSL compute for the transform stages
   and CPU threads for entropy coding (no fixed-function engine exists for them on PC GPUs).
5. Every hardware path has a software twin; parity and fallback are gated (VG-HW-001 to VG-HW-006).
   Support is probed at runtime per adapter and driver, never derived from a hard-coded GPU list.

## Consequences

- `unsafe` code is confined to two files and reviewed; the rest of the workspace keeps
  `unsafe_code = "forbid"`.
- The FFmpeg build needs `--enable-d3d12va --enable-d3d11va --enable-vulkan --enable-nvenc
  --enable-nvdec --enable-amf --enable-libvpl` (all LGPL-compatible) and must not use
  `--enable-nonfree` (so no `cuda-nvcc`/`libnpp` filters).
- Milestone M2 grows by tasks M2-10 to M2-14 (spike, interop, matrix, GPU intra codecs, memory).
- Testing needs the full vendor matrix (ADR-0006); WARP covers only the software paths in CI.
