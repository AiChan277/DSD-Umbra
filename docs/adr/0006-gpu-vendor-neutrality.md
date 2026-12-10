# ADR-0006: GPU Vendor Neutrality (NVIDIA, AMD, Intel)

- **Status**: Accepted
- **Date**: 2026-12-11
- **Spec Reference**: `UMBRA-ARCH-001` sections 6.1, 6.1.1 (GV-1 to GV-10), 15.1; `UMBRA-SPEC-EMAD` sections 6.3, 7.2

## Context

DSD Umbra must work on NVIDIA, AMD and Intel GPUs, discrete and integrated, because editors and
colourists use all three (towers with NVIDIA or AMD cards, laptops with Intel or AMD integrated
graphics, hybrid laptops with both). Vendors differ in subgroup size, storage-texture format support,
float behaviour at the edges (NaN, denormals, out-of-range loads), memory architecture (dedicated VRAM
against shared system memory) and hardware video engines (NVENC/NVDEC, AMF, Quick Sync). A renderer
tuned on one vendor commonly breaks, or produces different pixels, on another.

## Decision

1. The renderer targets the **WebGPU core feature set and default limits** through wgpu 30 on DX12
   and Vulkan. Optional features only make things faster or add profiling; they never change pixels
   (GV-5).
2. Shaders follow GV-1 to GV-4: no vendor branches, write-only `Rgba32Float` storage with ping-pong,
   no subgroup-size assumptions, `u32`/`i32` atomics only, explicit clamping and NaN sanitising.
3. Video decode uses the vendor-neutral D3D12VA / D3D11VA path first; vendor-native decoders (NVDEC,
   QSV) are optional accelerators. Encoders are probed at runtime per adapter (NVENC, AMF, QSV, Media
   Foundation, then software fallbacks); the Deliver page offers only what the probe found.
4. Adapter selection, hybrid-laptop exports, memory budget from DXGI and device-loss recovery follow
   GV-6 to GV-9.
5. **Verification on all three vendors** (GV-10, AGENTS.md R-15): every GPU parity and golden test
   runs on NVIDIA, AMD and Intel hardware, on DX12 and Vulkan, and on Microsoft WARP in CI, before a
   milestone with GPU work is closed. The development laptop provides NVIDIA (GeForce RTX 5060
   Laptop) and Intel (integrated); an AMD machine (RDNA 2 or newer, discrete or Radeon 680M/780M
   integrated) must be arranged by the Licensor.

## Consequences

- Some fast paths are unavailable (subgroup reductions, read-write RGBA32F images, float atomics);
  the cost is extra passes and memory for ping-pong textures, accepted for correctness.
- Tolerances of ARCHITECTURE 11.3 apply across vendors; a vendor that exceeds them is a bug to fix,
  not a reason to widen the tolerance (R-13).
- Milestone reports record adapter names, driver versions and results per vendor and backend.
- Until an AMD machine is available, AMD rows stay "pending hardware" and the affected milestone
  cannot be closed (R-01).
