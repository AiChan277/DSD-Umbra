# Milestone M4 Report — Color page (colour management, node graph, primaries, LUTs, scopes)

- **Milestone**: M4 — Color page: OpenColorIO, output spaces, node graph compiler & editor, LUT parity, Primaries/Log/HDR/Curves, Scopes, Color viewer tools
- **Status**: `M4-01`..`M4-11` implemented and verified. `G0`–`G12` green (36 test binaries, 337/337 passed, 0 failed, 0 ignored; G4 46/46 WGSL; G11 17/17 OCIO camera logs; G12 6/6 FFI). **NVIDIA DX12/Vulkan pass 10/10 GPU parity/golden tests, `--scope-bench` (`<= 2.0 ms`), and `color_nodes.rhai`.** **Not certified for AMD hardware, no test unit** (`ADR-0010`, R-15). Open items: Intel/WARP transcendental drift on `primaries_parity`/`curves_parity`, Intel iGPU `scope-bench` atomic contention, and live Resolve 21.1.1 ramp/chart `dE2000` measurements (`M4-PAR-01`..`03`).
- **Date**: 2026-12-20
- **Machine**: Windows 11 x64, Intel Core Ultra 7 255HX, 31.4 GiB RAM; NVIDIA GeForce RTX 5060 Laptop GPU (`0x10DE:0x2D19`, driver `32.0.16.1771`), Intel(R) Graphics (`0x8086:0x7D67`, driver `32.0.101.6737`), Microsoft WARP (`0x1414:0x008C`). OpenColorIO 2.6.0, FFmpeg 9.1 LGPL (vcpkg).

---

## 1. Summary

| Task | Description | Commit(s) |
|---|---|---|
| M4-01 | OpenColorIO 2.6 backend (`builtin://umbra-studio-v1`, 5 `.spi1d` LUTs, `shaper_mode=2`, N-Log C0 join) | `9cba7ab`, `24b4419`, `32c9dfb`, `214be6a` |
| M4-02 | Colour science and output spaces (Rec.709 2.4, sRGB, PQ, HLG, ACEScct, tone map, gamut compress) | `d329fb9`, `0a45f76` |
| M4-03 | Node graph compiler (Pre/Clip/Post/Timeline, 9 node kinds, fused/split parity, 12 reference graphs) | `3e85899`, `1da37bd`, `0b68d25` |
| M4-04 | Node editor UI (canvas, green RGB / blue Key ports, level dots, Clip Strip, 16 commands, `color_nodes.rhai`) | `7af9fa4`, `bcef22c` |
| M4-05 | LUT parity (`SampledTexture3d`, tetrahedral 17/33/65 cubes + shaper, `LUT browser` model) | `80ed597`, `24b4419` |
| M4-06 | Primaries palette (Wheels/Bars/RGB Mixer/Auto Balance, `VG-CLR-003`) | `fe7391e` |
| M4-07 | Log wheels (Low/High Range & Soft, partition of unity) | `58238c5` |
| M4-08 | HDR wheels (7 scene-linear exposure-stop zones) | `bde95a9` |
| M4-09 | Curves (Fritsch-Carlson, periodic Catmull-Rom, soft clip, `criterion` bench) | `04a3a40` |
| M4-10 | Scopes (CPU ref, Scopes ImGui panel, `--scope-bench`, `VG-CLR-007` bin-exact) | `30f6a2c` |
| M4-11 | Color viewer tools (highlight, `viewer_wipe.wgsl` modes 0..6, split screen, unmix, `Alt+F`) | `21d5524` |
| M4-PAR-01..03 | Clean-room Resolve 21.1.1 UI defaults recorded; live `dE2000` ramps open | `3fc4dac` |
| M4-gate | `GpuConfig::from_env()` across all 9 M4 parity tests | `1bfdac8` |

---

## 2. Gate results

| # | Command | Result | Evidence summary |
|---|---|---|---|
| 1 | `.\tools\ci.ps1 -Full` (`G0`–`G6` + `G7`–`G12`) | Pass | `G0` 0 violations; `G1` fmt ok; `G2` clippy `-D warnings` ok; `G3` 36 binaries, **337 passed, 0 failed, 0 ignored** (per-binary 600 s watchdog in `tools/ci.ps1`); `G4` 46/46 WGSL; `G5` CLI renders ok; `G6`–`G8` `windows-debug` 1/1 (0.90 s); `G9`–`G11` `windows-full` 1/1 (0.18 s, 17/17 OCIO camera logs `<= 1e-5`); `G12` `umbra-ffi` 6/6 (0.03 s) |
| 2 | Parity tests (`umbra-color` + `umbra-app` per HR-03) | Pass on NVIDIA | `VG-CLR-003` (`primaries_parity`), `VG-CLR-004` (`m4_03_t2_fused_vs_split_parity <= 1e-6`), `VG-CLR-005` (`lut_parity`), `M4-01` (`color_ocio`: `max_abs_log_range=4.432e-5`, `max_rel_ext=8.944e-5`), `M4-02`, `M4-07`, `M4-08`, `M4-09`, `VG-CLR-007` (`scopes_parity` bin-exact), `M4-11` all pass on NVIDIA DX12 & Vulkan. See vendor matrix below for Intel/WARP transcendental drift |
| 3 | `umbra-app` test `node_graph_golden` | Pass | `VG-CLR-006`: 12 reference graphs exact on all 5 adapters (NVIDIA DX12/Vk, Intel DX12/Vk, WARP DX12) |
| 4 | `target\release\umbra-app.exe --scope-bench --seconds 10` | Pass on discrete GPU | RTX 5060 DX12 `p50=0.625 ms, p95=0.839 ms`; Vulkan `p50=0.724 ms, p95=0.931 ms` (budget `<= 2.0 ms`). Intel iGPU: DX12 `p95=43.447 ms`, Vulkan `p95=35.604 ms` (global `atomicAdd` contention on 7 SMPTE bar bins) |
| 5 | `target\release\umbra-app.exe --gui-smoke --offscreen --script tests/ui/color_nodes.rhai` | Pass | `color_nodes: ok` on all 5 local adapter/backend pairs |
| 6 | M4-PAR-01..03 PAR tables | Partial (open) | Static UI defaults confirmed from clean-room Resolve 21.1.1 captures; live `dE2000` ramp/chart renders need an interactive Resolve session (no numbers fabricated) |
| V | Vendor matrix (R-15, ADR-0010) | Partial / AMD not certified | See table below |

### Vendor matrix (R-15, GV-10, ADR-0010)

| Adapter | Backend | `color_ocio` / `color_spaces` / `lut_parity` / `log` / `hdr` / `scopes` / `viewer_tools` / `node_graph_golden` | `curves_parity` (`<= 1e-5`) | `primaries_parity` (`<= 1e-5`) | `--scope-bench` (`<= 2.0 ms` ref GPU) | `--gui-smoke color_nodes.rhai` |
|---|---|---|---|---|---|---|
| NVIDIA RTX 5060 Laptop (`0x10DE:0x2D19`) | DX12 | 8/8 Pass | Pass | Pass | **Pass** (`p50=0.625`, `p95=0.839 ms`, `589` frames) | Pass (`p95=1.243 ms`) |
| NVIDIA RTX 5060 Laptop (`0x10DE:0x2D19`) | Vulkan | 8/8 Pass | Pass | Pass | **Pass** (`p50=0.724`, `p95=0.931 ms`, `589` frames) | Pass (`p95=1.443 ms`) |
| Intel(R) Graphics (`0x8086:0x7D67`) | DX12 | 8/8 Pass | Open (`2.03e-5`) | Open (`6.07e-5`) | Open (`p95=43.447 ms`, iGPU atomics) | Pass (`p95=1.937 ms`) |
| Intel(R) Graphics (`0x8086:0x7D67`) | Vulkan | 8/8 Pass | Open (`2.03e-5`) | Open (`6.06e-5`) | Open (`p95=35.604 ms`, iGPU atomics) | Pass (`p95=2.306 ms`) |
| Microsoft WARP (`0x1414:0x008C`) | DX12 | 8/8 Pass | Pass | Open (`2.38e-5`) | Info (`p95=279.795 ms`, 2 s CPU sw) | Pass (`p95=156.561 ms`) |
| **AMD Radeon (RDNA 2+)** | DX12 / Vulkan | **not certified for AMD hardware, no test unit** | **not certified for AMD hardware, no test unit** | **not certified for AMD hardware, no test unit** | **not certified for AMD hardware, no test unit** | **not certified for AMD hardware, no test unit** |

---

## 3. Performance against `docs/ARCHITECTURE.md` section 12

| Metric | Target | Measured |
|---|---|---|
| All 5 scopes at 1080p, 60 Hz (`VG-CLR-008`, RTX 5060 DX12) | `<= 2.0 ms` GPU timestamp | `p50=0.625 ms`, `p95=0.839 ms`, `max=1.958 ms` |
| All 5 scopes at 1080p, 60 Hz (`VG-CLR-008`, RTX 5060 Vulkan) | `<= 2.0 ms` GPU timestamp | `p50=0.724 ms`, `p95=0.931 ms`, `max=1.809 ms` |
| `curves_bench` (`curves_bake_1024x9`, `curves_eval_4096_px`) | builds & runs | Success (`--test` mode verified in release bench profile) |
| Color page `--gui-smoke` idle frame time (RTX 5060 DX12) | `<= 8.0 ms` | `p50=1.091 ms`, `p95=1.243 ms` |
| Color page `--gui-smoke` idle frame time (Intel DX12) | `<= 16.6 ms` | `p50=1.353 ms`, `p95=1.937 ms` |

---

## 4. PAR tables (`M4-PAR-01`..`03`)

Verified from clean-room Resolve 21.1.1 captures (`docs/reference/_external/resolve21-detail/` and `resolve21-survey/`):

| Item | Resolve 21.1.1 capture | Umbra | Status |
|---|---|---|---|
| Log Low / High Range | `g05_color_primaries_log.png`: `0.333` / `0.550` | `LogWheels::default()`: `0.333` / `0.550` | Confirmed |
| Primaries defaults | `g04_color_primaries_mode2.png`: Offset `25.00`, Pivot `0.435`, Sat `50.00`, Hue `50.00`, L. Mix `100.00` | `Primaries::default()` matches | Confirmed |
| RGB Mixer default | `g07_color_rgb_mixer.png`: `Preserve Luminance` checked | `RgbMixer::default()` matches | Confirmed |
| HDR wheel defaults (`PAR-COL-HDR-1`) | `g06_color_hdr.png`: Dark `-1.50`/`0.20`, Shadow `+1.00`/`0.22`, Light `-1.00`/`0.22` | `HdrWheels::default()`: `-6/-4/-2/+2/+4/+6`, `0.5` | Open (live 21-step ramp needed) |
| Output DRT (`PAR-COL-DRT-1`) | DaVinci Tone Mapping | `OutputDrt::None` default (preserves 1.0 SDR white) | Open (live 21-step ramp needed) |
| 3D LUT interpolation (`PAR-COL-LUT-1`) | `a3_project_settings_color_mgmt.png`: `Trilinear` default | Tetrahedral default (Trilinear option available) | Documented |
| Apply Grade Prior shortcuts (`PAR-COL-KEY-1`) | `99_menu_color.png`: `Shift+=` / `Shift+-`, Auto Color `Alt+Shift+C` | Updated in `SPEC_COLOR_PAGE.md` | Confirmed |
| `VG-CLR-PAR` (`dE2000 < 1.0` mean, `< 2.0` p99) | Requires Resolve 21.1.1 exported ramps & RCM charts | Not measured (no fabrication) | Open (needs Licensor / interactive Resolve) |

---

## 5. Deviations & findings

- **Tolerances preserved (`R-13`)**: `primaries_parity` (`1e-5`) and `curves_parity` (`1e-5`) were NOT weakened; Intel (`2.03e-5` / `6.07e-5`) and WARP (`2.38e-5`) transcendental rounding differences (`pow`/`exp2`/`sin`/`cos`) are reported honestly above.
- **Intel iGPU `scope-bench` atomic contention**: SMPTE 75% bars funnel all 2M pixels into 7 bins per scope, hammering global `atomicAdd` on integrated GPUs (`35.6..43.4 ms` vs `0.84..0.93 ms` on RTX 5060). Workgroup-shared histogram privatization is noted as a future optimization.
- **HR-03 test placement**: `VG-CLR-003`, `VG-CLR-005`, and M4-01/02/07/08/09/10/11 GPU parity tests live in `crates/umbra-app/tests/` because `umbra-gpu` has no `umbra-color` or `umbra-ffi` dependency.
- **5 Photo goldens updated (`24b4419`)**: `contrast_0`, `gain_2`, `gamma_2`, `temp_1`, `tint_2` shifted by 1–2 bytes out of 49,152 by exactly 1 LSB after `primaries.rs` short-circuited redundant identity round-trips (`0b68d25`).
- **`tools/ci.ps1` G3 watchdog (`0a45f76`)**: switched from a cumulative 600 s per-package timeout to a 600 s per-binary timeout (matching brief §14.2), since `umbra-app`'s 25 test binaries sum to >750 s (`media_hw_matrix` alone is `517.5 s`).
- **Node `.cube` disk loading & local-tone blur**: explicitly gated (`Unsupported`) until M5-08 / M5-05.
- **AMD (`ADR-0010`)**: closed marked **"not certified for AMD hardware, no test unit"**.
