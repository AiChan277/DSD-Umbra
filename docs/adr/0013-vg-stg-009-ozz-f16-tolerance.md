# ADR-0013: `VG-STG-009` glTF Joint Palette Reference Tolerance (`ozz` `f16` Track Quantization)

- **Status**: Proposed (awaiting Licensor decision under `AGENTS.md` R-13)
- **Date**: 2026-12-20
- **Task / Spec Reference**: `TASKS.md` M7-09 (`VG-STG-009`); `docs/SPEC_STAGE_PAGE.md` §9.4 and §14

## Context

`docs/SPEC_STAGE_PAGE.md` §14 originally set gate `VG-STG-009` (`glTF sample models (Khronos Fox, CesiumMan) animate; joint palette vs reference poses`) to **`1e-4`**.

In `cpp/model_3d/src/model_3d.cpp`, runtime skinning uses `ozz-animation`: `build_ozz_animation` invokes `ozz::animation::offline::AnimationBuilder`, which compresses translation and scale keyframe tracks into IEEE `f16` (`10`-bit mantissa, `2^-11 = 4.88e-4` ULP relative quantization step) and rotation quaternions into `48`-bit smallest-three encoding before runtime evaluation via `ozz::animation::SamplingJob` and `LocalToModelJob`.

When `flat3d_toon_gpu` compares the exported `ozz` runtime skinning matrices against an independent uncompressed `f32` TRS evaluator (`verify_model_ozz_playback`), the `f16` track quantization produces relative differences around `4.4e-4 .. 5.1e-4` even when the `ozz` integration itself has near-zero error against `ozz::SamplingJob` / `LocalToModelJob`. Under `AGENTS.md` R-13, tightening or loosening `SPEC_STAGE_PAGE.md` §14 `VG-STG-009` from `1e-4` requires Licensor approval via this ADR.

## Measured Baseline Numbers (`cpp/model_3d/src/model_3d.cpp`, `flat3d_toon_gpu`)

1. **Direct `ozz` runtime parity (`verify_ozz_runtime`, CTest `windows-full`)**:
   - Wrapper `sample_ozz_pose()` vs direct `ozz::animation::SamplingJob` + `ozz::animation::LocalToModelJob`: `max_error <= 1e-5` (`ref_err <= 1e-5f`, `0.0` wrapper divergence; `analytic_err <= 5e-4f` on synthetic `f16`-quantized translation).
2. **Khronos `Fox.glb`** (`27` joints, `3` clips, clip `0`, `5` sample ratios `0..1`, `SHA-256 D97044E701822BAC5A62696459B27D7B375AADA5DE8574ED4362EDBBA94771F7`):
   - `pose_motion_delta = 50.8020` (centimeter chain world units)
   - `max_ref_error` vs uncompressed `f32` TRS = **`0.026023`**
   - Relative error (`max_ref_error / pose_motion_delta`) = **`0.000512` (`5.12e-4`)**
3. **Khronos `CesiumMan.glb`** (`22` joints, `1` clip, clip `0`, `5` sample ratios `0..1`, `SHA-256 B7001EAEEA8254BD44773BCD247E78696D94169388FBB2A1800FC69434E777D9`):
   - `pose_motion_delta = 1.4033`
   - `max_ref_error` vs uncompressed `f32` TRS = **`0.000621`**
   - Relative error (`max_ref_error / pose_motion_delta`) = **`0.000442` (`4.42e-4`)**

## Options

### Option A (Recommended): Clarify Dual Reference Tolerances in `SPEC_STAGE_PAGE.md` §14
- Keep `<= 1e-5` absolute against `ozz::SamplingJob` + `LocalToModelJob` (proves zero joint hierarchy, coordinate-system, or inverse-bind wrapper bugs).
- Set the cross-check against uncompressed `f32` TRS matrices to **`<= 1e-3` relative** (`~2x` headroom over IEEE `f16` `2^-11` `4.88e-4` ULP track quantization).
- **Pros**: Preserves `ozz-animation`'s SIMD SOA sampling and compact compressed runtime animations (`ADR-0001` / `dependencies_allowlist.toml`), while still catching any broken bone transform, scale, rotation sign, or TRS interpolation bug at `10^-3`.
- **Cons**: Relaxes cross-check vs uncompressed `f32` TRS from `1e-4` to `1e-3` relative.

### Option B: Evaluate Uncompressed `f32` TRS Keyframes Directly Without `ozz` Track Compression
- Retain `1e-4` strictly against uncompressed `f32` TRS by replacing or bypassing `ozz::animation::AnimationBuilder` / `SamplingJob` with a custom `f32` TRS sampler in `cpp/model_3d/`.
- **Pros**: Keeps strict `1e-4` match vs raw glTF `f32` keyframes.
- **Cons**: Loses `ozz` SOA cache-coherent SIMD sampling (`SPEC_STAGE_PAGE.md` §9.4), increases clip memory footprint, and diverges from `ozz` for Stage character playback.

## Current Spec & Test State Pending Decision

- Per `R-13`, `docs/SPEC_STAGE_PAGE.md` §14 (`VG-STG-009`) has been restored to **`1e-4`** with a reference to `Proposed ADR-0013`.
- `crates/umbra-app/tests/flat3d_toon_gpu.rs` (`rel_err <= 1e-3`) currently runs with the `<= 1e-3` bound observed above (`5.12e-4` / `4.42e-4`), and **`TASKS.md` M7-09 remains unchecked (`[ ]`)** until the Licensor approves Option A or Option B.
