# ADR-0012: Integrated GPU Scope Budget (`<= 4.0 ms`) and Shader Optimization

- **Status**: Accepted (Licensor decision #1, 2026-12-20)
- **Date**: 2026-12-20
- **Spec Reference**: `docs/ARCHITECTURE.md` §12 and §15.1 (`VG-CLR-008`); `docs/SPEC_COLOR_PAGE.md` §11 and §14

## Context

`docs/ARCHITECTURE.md` §12 sets a `<= 2.0 ms` GPU timestamp budget for all five Color scopes at `1920x1080` on the discrete reference GPU, while §15.1 explicitly specifies an integrated GPU target of **"all five scopes <= 4 ms"** (`<= 4.0 ms`) alongside `<= 16.6 ms` UI frame time.

Prior to this decision, `umbra-app --scope-bench` applied the `2.0 ms` threshold unconditionally across all adapter types, causing `Intel(R) Graphics` (`0x8086:0x7D67`) to exit non-zero (`2.314 ms` DX12, `4.030 ms` Vulkan) even when using workgroup-shared privatization, and `Intel(R) Graphics` Vulkan slightly exceeded `4.0 ms` as well (`4.030 ms` over 3 s; `4.053 ms` over 3 s in re-baseline).

## Decision

1. `--scope-bench` (`crates/umbra-app/src/main.rs`, `scopes_gpu::ScopeBenchReport::is_integrated`) checks `wgpu::DeviceType::IntegratedGpu`:
   - `DeviceType::IntegratedGpu`: pass threshold is **`<= 4.0 ms`** (`docs/ARCHITECTURE.md` §15.1).
   - Discrete GPUs (`DeviceType::DiscreteGpu` and reference class): pass threshold remains **`<= 2.0 ms`** (`docs/ARCHITECTURE.md` §12, `VG-CLR-008`).
2. Optimize the WGSL scope shaders without altering `VG-CLR-007` bin-exactness or loosening tolerances (`R-13`):
   - `shaders/scopes/scope_resolve.wgsl`: hoist `plane_stride`, `base_idx`, `inv_denom_bright`, and module-scope tint constants, and skip `ln_exact` when `counts[...] == 0u` (`ln_exact(1.0) == 0.0` produces an identical `0.0` contribution).
   - `shaders/scopes/scope_accumulate.wgsl`: widen `wg_scratch` to `4 KB` (`CACHE_SLOTS = 512u`, 4 stripes x 128 slots) to reduce SLM collisions while keeping WARP software runtime bounded, use a `2x32` per-thread tile (`32x512` workgroup region -> `W.div_ceil(32) x H.div_ceil(512)`) for higher run-length compression, reuse Waveform Y-row computations for Parade when `wh == ph`, and remove multi-buffer branch checks inside `cs_clear_5`.

## Verification (`--scope-bench --seconds 10`, release)

| Adapter | Backend | Budget | Before (3 s) | After (10 s, 588–590 f) | Result |
|---|---|---|---|---|---|
| Intel(R) Graphics (`0x8086:0x7D67`) | Vulkan | `<= 4.0 ms` | `p95=4.053 ms` (`accum=3.180`, `resolve=0.801`) | **`p95=3.181 ms`** (`p50=3.102`, `max=3.274`, `accum=2.524`, `resolve=0.594`) | **Pass** |
| Intel(R) Graphics (`0x8086:0x7D67`) | DX12 | `<= 4.0 ms` | `p95=2.327 ms` (`accum=1.325`, `resolve=0.331`) | **`p95=2.113 ms`** (`p50=2.038`, `max=2.307`, `accum=1.658`, `resolve=0.383`) | **Pass** |
| NVIDIA RTX 5060 Laptop (`0x10DE:0x2D19`) | Vulkan | `<= 2.0 ms` | `p95=0.237 ms` (`accum=0.193`, `resolve=0.037`) | **`p95=0.194 ms`** (`p50=0.161`, `max=0.203`, `accum=0.116`, `resolve=0.028`) | **Pass** |
| NVIDIA RTX 5060 Laptop (`0x10DE:0x2D19`) | DX12 | `<= 2.0 ms` | `p95=0.421 ms` (`accum=0.343`, `resolve=0.044`) | **`p95=0.218 ms`** (`p50=0.195`, `max=0.235`, `accum=0.162`, `resolve=0.034`) | **Pass** |

`scopes_parity` (`VG-CLR-007` bin-exact across all 5 scopes + fused/single-pass kernels) passes `2/2` on all 5 local adapter/backend pairs (including WARP DX12 in `75.57 s`).

## Consequences

- `VG-CLR-008` passes honestly on both integrated and discrete adapters without weakening discrete budgets or lowering test accuracy.
- Future AMD RDNA 2+ integrated/discrete adapters are automatically graded under the appropriate `DeviceType` rule when tested (ADR-0010 still applies until AMD hardware is available).
