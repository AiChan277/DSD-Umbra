# Milestone M5 Report — Color page (secondaries, tracking, grade management)

- **Milestone**: M5 — Color page: Color Warper, Qualifier & Matte Finesse, Power Windows, Tracker & optical-flow pyramid, Blur/Sharpen/Mist & local tone, Key palette & Key Mixer, Gallery, LUT browser & export, Grade management
- **Status**: **Reopened in `AUDIT-2026-12-20-report.md`** (Phase C `a3504bc` resolved Intel `color_warper` `1.52e-5` `sincos` drift `A5-14`, `qualifier.rs` Matte Finesse CPU spec order/sigma `A5-03`, per-channel sharpen `A5-10`, and per-channel node LUT domain `A5-11` so `secondaries_golden` passes `6/6` at `<= 1e-5` across all 5 local adapters; UI/caller gaps `A5-01..02`, `A5-04..09`, `A5-12..13` keep `M5-01..09` unticked). **Not certified for AMD hardware, no test unit** (`ADR-0010`, R-15).
- **Date**: 2026-12-20
- **Machine**: Windows 11 x64, Intel Core Ultra 7 255HX, 31.4 GiB RAM; NVIDIA GeForce RTX 5060 Laptop GPU (`0x10DE:0x2D19`, driver `32.0.16.1771`), Intel(R) Graphics (`0x8086:0x7D67`, driver `32.0.101.6737`), Microsoft WARP (`0x1414:0x008C`). OpenColorIO 2.6.0, FFmpeg 9.1 LGPL (vcpkg).

---

## 1. Summary

| Task | Description | Commit(s) |
|---|---|---|
| M5-01 | Color Warper (2D polar TPS solver, `256x64` field, `pin`/`grab`/`smooth`, res `6..=16`, GPU/CPU wiring) | `243b50f` |
| M5-02 | Qualifier (HSL/RGB/Luma/3D, 5x5 picker, add/subtract) and full spatial Matte Finesse | `08a00ea` |
| M5-03 | Power Windows (analytic SDF CPU twin for Circle/Linear/Polygon/Curve/Gradient, `ExternalReadOnlyBuffer`, `node_mixers` `op=7` `mode=2` `max(a,b)`) | `f8414bb` |
| M5-04 | Tracker (`GrayPyramid`, Shi-Tomasi, pyramidal KLT, RANSAC PanTilt/Similarity/Perspective DLT, planar ECC, stabiliser, optical-flow retime) | `4898706` |
| M5-05 | Blur, Sharpen, Mist (`blur_sharpen_mist.wgsl`) and node local tone (`local_tone.wgsl` + `photo_blur.wgsl`) | `a2664c2` |
| M5-06 | Key palette & Key Mixer (`SPEC_COLOR 6.6` exact order, per-input `KeyMixer` gains, Blur/Key palette UI tabs) | `cdbd82f` |
| M5-07 | Gallery (`GalleryStore`, albums, PowerGrades, 8 Memories, EXR half Zip16 + RON persistence, `color.grab_still`, Replace/Append-Compound, `Panel::Gallery`) | `a8d6aa6` |
| M5-08 | LUT browser & export (pure-Rust `.cube` parse/eval/export 17/33/65 + shaper, spatial-op guard, thumbnails, CDL XML, Pre/Post node LUT on CPU & GPU, `Panel::LutBrowser`) | `514b221` |
| M5-09 | Grade management (copy/paste, append, ripple, local/remote versions, Pre/Post groups, shared-node propagation in 1 undo step, reset, ColorTrace, `color_secondaries.rhai`) | `b74f09d` |
| M5-gate | 64x64 blur test, spoke-3 warper probe, shared minimax `atan2_exact` in `shaders/common/color.wgsl` | `414165a` |

---

## 2. Gate results

| # | Command | Result | Evidence summary |
|---|---|---|---|
| 1 | `.\tools\ci.ps1 -Full` (`G0`–`G12`) | **Not green in one run (`A-G-08`)** | `media_hw_zero_copy` hit the 600 s watchdog once right after `media_seek` inside cumulative `-Full`, then passed 3/3 standalone in 15.79 s (`A-G-08`: cumulative run was not re-verified green) |
| 2 | `cargo test -p umbra-app --test secondaries_golden` | Parity checks on NVIDIA & WARP (no PNG goldens committed, `A5-09`) | `warper`, `qualifier_hsl`, `power_windows` (5 shapes), `blur_sharpen_mist_and_local_tone`, `key_mixer` (CPU graph only), `node_cube_lut`: 6/6 `<= 1e-5` on NVIDIA DX12/Vk and WARP DX12; 5/6 on Intel DX12/Vk (`color_warper` `1.52e-5`) |
| 3 | `cargo test -p umbra-gpu --release -- tracker` | Pass | 3/3 passed (`tracker_klt_similarity_and_pan_below_0_1_px_rms`, `tracker_planar_ecc_perspective_below_0_1_px_rms`, `tracker_stabilize_and_flow_blend_work`) |
| 4 | `target\release\umbra-app.exe --gui-smoke --offscreen --script tests/ui/color_secondaries.rhai` | Pass | `color_secondaries: ok` on all 5 local adapter/backend pairs |
| 5 | PAR comparison (Matte Finesse & window softness) | Partial (open) | Algorithm order and defaults recorded below; live Resolve 21.1.1 matte/softness edge profile captures need an interactive Resolve session (no numbers fabricated) |
| V | Vendor matrix (R-15, ADR-0010) | Partial / AMD not certified | See table below |

### Vendor matrix (R-15, GV-10, ADR-0010)

| Adapter | Backend | `secondaries_golden` (`<= 1e-5`, 6 tests) | `--gui-smoke color_secondaries.rhai` |
|---|---|---|---|
| NVIDIA RTX 5060 Laptop (`0x10DE:0x2D19`) | DX12 | **6/6 Pass** | **Pass** (`p50=1.129`, `p95=2.012 ms`, `max=2.199 ms`) |
| NVIDIA RTX 5060 Laptop (`0x10DE:0x2D19`) | Vulkan | **6/6 Pass** | **Pass** (`p50=0.905`, `p95=1.595 ms`, `max=1.757 ms`) |
| Intel(R) Graphics (`0x8086:0x7D67`) | DX12 | 5/6 Pass; Open: `color_warper` (`1.52e-5`) | **Pass** (`p50=1.430`, `p95=2.259 ms`, `max=2.375 ms`) |
| Intel(R) Graphics (`0x8086:0x7D67`) | Vulkan | 5/6 Pass; Open: `color_warper` (`1.52e-5`) | **Pass** (`p50=1.985`, `p95=2.395 ms`, `max=2.549 ms`) |
| Microsoft WARP (`0x1414:0x008C`) | DX12 | **6/6 Pass** | **Pass** (`p50=153.717`, `p95=166.467 ms`, `max=166.924 ms`) |
| **AMD Radeon (RDNA 2+)** | DX12 / Vulkan | **not certified for AMD hardware, no test unit** | **not certified for AMD hardware, no test unit** |

---

## 3. Performance notes

- `color_secondaries.rhai` idle frame times match `docs/ARCHITECTURE.md` §12 targets (`RTX 5060` DX12 `p95=2.012 ms <= 8.0 ms`, Vulkan `p95=1.595 ms <= 8.0 ms`; `Intel` DX12 `p95=2.259 ms <= 16.6 ms`, Vulkan `p95=2.395 ms <= 16.6 ms`).
- `secondaries_golden` executes all 6 secondary GPU tests in `1.10..3.37 s`.
- `media_hw_matrix` completed in `505.1 s` (within the 600 s per-binary watchdog).

---

## 4. PAR notes (Matte Finesse & window softness)

| Item | Spec / Resolve model | Umbra implementation | Status |
|---|---|---|---|
| Matte Finesse order & scaling (`SPEC_COLOR 8.2`) | Pre-Filter -> Clean Black (open) -> Clean White (close) -> Black/White Clip -> Blur Radius + In/Out Ratio -> Morph (shrink/grow) -> Bilateral Denoise -> Invert | Exact CPU reference (`umbra_color::qualifier`), scalar finesse parity on GPU (`qualifier.wgsl`) | Implemented; live Resolve edge profile open |
| Power Window softness (`SPEC_COLOR 8.3`) | Analytic SDF `1 - smoothstep(-soft_in, soft_out, d)` with per-edge Soft 1..4 on Linear/Polygon | Analytic SDF CPU twin (`umbra_color::power_window`) + `power_window.wgsl` storage buffer; Linear `soft[0..4]` currently averages to symmetric `soft_in/out` | Documented; live Resolve gradient curve open |
| Qualifier hue precision | Vendor-neutral circular hue | Shared degree-11 minimax `atan2_exact` (`1.4e-8` rad) in `shaders/common/color.wgsl`; eliminates DX12 HLSL fast-math `atan2` error (`7.8e-5 -> <= 1e-5`) | Verified on all 5 local adapters |
| Key composition (`SPEC_COLOR 6.6`) | `q -> w -> int -> kin -> k -> out_gain/offset/invert` | Matched verbatim on CPU and GPU; `output_gain` default `1.00`, range `0..2` | Verified |

---

## 5. Deviations & findings

- **Tolerances preserved (`R-13`)**: `secondaries_golden_warper_identity_and_warp` (`1e-5`) was NOT weakened. Intel DX12 and Intel Vulkan both report `0.000015199184` (`1.52e-5`) from hardware `sincos` precision in `color_warper.wgsl:48` after `atan2_exact` fixed `qualifier_hsl` on all 5 adapters.
- **Qualifier GPU multi-pass subset**: HSL and Luma qualifiers with scalar Matte Finesse run natively on `qualifier.wgsl`. RGB, 3D, and spatial Matte Finesse remain complete on the CPU oracle and explicitly return `RenderError::Unsupported` inside the multi-pass GPU node graph until a CPU-to-GPU intermediate matte upload hook is wired.
- **Key Mixer `node_mixers.wgsl` fixes (`f8414bb`)**: fixed `input_matte=false` passing `mode=2.0` (which executed intersection `a * b`) to `mode=0.0` (union `a + b - a * b`), and added `mode=2` (`max(a, b)`) for multi-window union parity.
- **Transient Windows/driver items**: `media_hw_zero_copy` hit the 600 s watchdog once right after `media_seek` inside `ci.ps1 -Full` and passed 3/3 in `15.79 s` standalone; `build\windows-debug\tests\cpp\umbra_native_tests.exe` hit transient `LNK1168` and linked/passed `1/1 (1.04 s)` immediately after removing the stale `.exe`.
- **AMD (`ADR-0010`)**: closed marked **"not certified for AMD hardware, no test unit"**.

---

## 6. Phase C Verification Update (2026-12-20, post `a3504bc`)

- `secondaries_golden` (`6/6` tests, release, unweakened `<= 1e-5`, `--test-threads=1`): **PASS (`6/6`) on all 5 local adapter/backend combinations** (`NVIDIA DX12`, `NVIDIA Vulkan`, `Intel DX12`, `Intel Vulkan`, `WARP DX12`). Shared `atan2_exact` + `sin_cos_exact` in `shaders/common/color.wgsl` eliminated Intel's `color_warper` `1.52e-5` drift (`A5-14`).
- `color_graph_gpu::tests` (`node_graph_` `3/3`, incl. `node_graph_sharpen_unganged_rgb_matches_cpu` for `A5-10` and `node_graph_lut_non_uniform_domain_matches_cpu` for `A5-11`): **PASS (`3/3`) on all 5 local adapters**.
- `color_secondaries.rhai` (`RTX 5060 DX12`, release `--gui-smoke --offscreen`): `p50=0.646 ms`, `p95=0.882 ms`, `max=1.127 ms`, `script: color_secondaries: ok`.
- **AMD Radeon**: **not certified for AMD hardware, no test unit (`ADR-0010`)**.
- Still open: UI/app integration tasks (`A5-01..02`, `A5-04..08`), committed secondary goldens (`A5-09`), Key Input blur/sharpen < 0.5 (`A5-13`), and Licensor pipeline order decision (`A5-12`).
