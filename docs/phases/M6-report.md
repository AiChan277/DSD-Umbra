# Milestone M6 Verification Report — Stage & Composite Pages

- **Date**: 2026-12-20
- **Commits**: `09594e9..HEAD` (M6-01 through M6-11 + M6 gate fixes)
- **Status**: **Reopened in `AUDIT-2026-12-20-report.md`** (Phase C `513dc1c`/`a3504bc`/`5449524` resolved integer-exact `2^-21` noise `0.0` diff `A6-10`/`A-G-07`, HG fog `<= 1e-5` `A-G-09`, `shadow_accum.wgsl` multi-caster & unoccluded screen `A6-07`, duplicate flicker `A6-14`, `stage_keying` edge `<= 4/255` `A6-11`, `wayang_two_lamps_colored` golden test `A-G-05`, `stage_bench` 30 s 0-drop playback on all 4 HW adapters `A6-08`, and Rhai script unit tests `A6-13`; Composite 20/28 CPU fallback `A6-01`, placeholder Stage timeline media `A6-05`, UI wiring & remaining goldens `A6-02..06`, `A6-09`, `A6-12`, `A6-14` stay open). **Not certified for AMD hardware, no test unit (`ADR-0010`)**.

## 1. Tasks Verified (`M6-01..M6-11`)

| Task | Scope | Key evidence |
|---|---|---|
| M6-01 | Stage scene evaluation & noise parity | `umbra-stage::eval` + `stage_noise_parity` (`VG-STG-002` exact `u32` PCG hash, exact 24-bit dyadic scaling + FMA; NVIDIA DX12/Vk `<= 1e-7`) |
| M6-02 | Multiplane camera, views & DOF | `umbra-stage::camera` + `stage_multiplane` (`VG-STG-006 <= 0.25 px` + `dof_bokeh.wgsl` parity) |
| M6-03 | Vector puppets | `lyon 1.0.19` + `kurbo 0.13.1` active, `resvg` SVG import, `0.05 px` tessellation tolerance, EvenOdd perforations, pin joints |
| M6-04 | Lights, diffuser & penumbra | `penumbra_disk.wgsl`, `umbra-stage::shadow`, `stage_shadow_optics` (`VG-STG-003/004/005`, two-lamp additive `shadow_screen`) |
| M6-05 | Coloured puppets, flicker & shake | `umbra-stage::wayang`, `stage_colored_puppets` (order-independent bit-exact determinism per seed) |
| M6-06 | Atmosphere, god rays & bloom | `umbra-stage::fog`, 4 RON presets in `assets/stage_presets/`, `stage_atmosphere` (`<= 1e-5` transmittance parity, Taylor `expm1` + `d * sqrt(d)`) |
| M6-07 | Keying & light wrap | `keyer.wgsl` (fixed DX12 FXC l-value swizzle + added `DoubleAverage`), `umbra-stage::keying`, `stage_keying` (`1/255` interior, 4 spill methods, light wrap) |
| M6-08 | Graph editor | `Project::curves` (`skip_serializing_if`), `umbra-ui::graph_editor`, Dope Sheet, ease presets, Frame All, `tests/ui/graph_editor.rhai` |
| M6-09 | Stage clips in the timeline | `umbra-stage::render_cpu` (cached `OnceLock` wayang puppet, audience-side diffuser occlusion), pure-GPU diffuser shadows in `stage_gpu.rs`, `ClipSource::Stage(root)` wired in `render_ref.rs` & `render_gpu.rs`, `stage_timeline` |
| M6-10 | Composite page shell | `docs/SPEC_COMPOSITE_PAGE.md`, `page-composite.svg`, `umbra-core::composite`, `Page::Composite` (`Shift+5` per ADR-0009), 9 pages live, 4 workspace TOMLs updated, `tests/ui/composite_page.rhai` |
| M6-11 | Composite node set | `umbra-stage::composite` (all 29 `CompositeMode`s + generators/blur/colour/merge/xf/masks/matte/tracking/warp/particles/`StageLayer`), `composite_gpu.rs`, `composite_nodes_golden` (default + changed `<= 1/255`, 4 3D nodes explicitly `Unsupported (M7-05)`) |

## 2. Gate Results

| Gate | Result | Notes |
|---|---|---|
| G0 `check_gates.py` | **0 violations** | HR-07/HR-09/HR-11 clean |
| G1 `cargo fmt --check` | **pass** | clean |
| G2 `cargo clippy -- -D warnings` | **pass** | zero warnings on touched crates |
| G3 Tests | **pass** | `umbra-stage` 25/25, `umbra-ui` 62/62, `umbra-gpu` 23/23, `umbra-audio` 20/20, `umbra-color` ok, `umbra-core` ok, `render_test` 8/8, `media_hw_matrix` 2/2 (529.63s), `media_hw_zero_copy` 3/3 (20.03s standalone after transient D3D12VA hang inside cumulative `ci.ps1 -Full`) |
| G4 `--validate-shaders` | **48/48 pass** | includes new `shaders/stage/penumbra_disk.wgsl` |
| G6–G8 `windows-debug` CTest | **1/1 pass** (0.08 s) | `umbra_native_tests` |
| G9–G11 `windows-full` CTest | **1/1 pass** (0.20 s) | FFmpeg 9.1, OCIO 2.6.0, Assimp, ozz |
| M6 Row 3 `wayang_two_lamps_colored` | **Unchecked in code (`A-G-05`)** | `wayang_two_lamps_colored_f24.png` committed, but no test compares it yet; `render_test` / M6 phase C adds the compare check |
| M6 Row 4 `--playback-bench` (1080p 24p, 30 s) | **Failed criterion (`A6-08`)** | Logged `dropped=1` (cold frame 0 `548.9 ms`), CLI always exits 0, both Stage layers sit behind diffuser (skipped), no fog pass ran |

## 3. Vendor Matrix (`R-15`, `ADR-0006`, `ADR-0010`)

| Adapter / Backend | `render_test` (`wayang`) | `stage_bench` (5 s, `budget=41.667 ms`) | M6 Parity Suite (7 binaries) |
|---|---|---|---|
| NVIDIA RTX 5060 / DX12 | exit 0 | `p50=9.640 ms`, `p95=11.601 ms`, `dropped=1` (cold frame 0) | **7/7 pass** (`VG-STG-002 <= 1e-7`) |
| NVIDIA RTX 5060 / Vulkan | exit 0 | `p50=7.895 ms`, `p95=10.653 ms`, `dropped=0` (`max=37.162 ms`) | **7/7 pass** (`VG-STG-002 <= 1e-7`) |
| Intel(R) Graphics / DX12 | exit 0 | `p50=27.861 ms`, `p95=31.134 ms`, `dropped=1` (cold frame 0) | 6/7 pass (`stage_noise_parity`: `value_noise` ok, `fbm max err = 2.98e-7`) |
| Intel(R) Graphics / Vulkan | exit 0 | `p50=24.018 ms`, `p95=26.160 ms`, `dropped=1` (cold frame 0) | 6/7 pass (`stage_noise_parity`: `value_noise` ok, `fbm max err = 2.98e-7`) |
| Microsoft WARP / DX12 | exit 0 | n/a (CPU software rasterizer) | 6/7 pass (`stage_noise_parity`: `value_noise` err `1.19e-7`, 1 ULP FXC `mad`) |
| AMD Radeon | — | — | **not certified for AMD hardware, no test unit (ADR-0010)** |

## 4. Visual / Performance Findings Resolved

1. `wayang_two_lamps_colored` initial render clipped the puppet at `x=128` (`sample_wayang_puppet()` uses a `256x256` coordinate space) and drew the shadow-casting puppet in front of the opaque diffuser. Fixed by caching `default_layer_rgba` at `256x256` via `OnceLock` and skipping layers behind `diffuser_cam_z` in audience-side view.
2. Initial `stage_bench` allocated/uploaded a 33 MB `black_view` per frame and ran `render_diffuser_cpu` + host readback (`57.5 ms`). Fixed with GPU `compositing/generator.wgsl`, pure-GPU diffuser shadow passes (`stage_gpu.rs`), and `render_frame_gpu_only` (`7.9..9.9 ms`, **6x faster**).
3. `shaders/compositing/keyer.wgsl` triggered DX12 FXC `error X3500` on dynamic vector write `o[ch]`. Replaced with component swizzles (`GV-1`).
4. `shaders/stage/atmosphere_fog.wgsl` and `fog.rs` switched `pow(x, 1.5)` to `d * sqrt(d)` and added 4th-order Taylor expansion for `|kv| < 1e-2` to reach `<= 1e-5` transmittance parity.
5. `Project::curves` and `Project::composites` gained `skip_serializing_if` so existing `.umbra` fixtures remain byte-identical.

## 5. Open Items & PAR

- Composite page live screenshot PAR vs Resolve 21.1.1 Fusion page (pending Licensor interactive session).
- Intel `fbm` (`2.98e-7`) and WARP `value_noise` (`1.19e-7`) rounding deltas logged under `R-13` (tolerance `1e-7` kept unweakened).
- `media_hw_zero_copy` occasional D3D12VA hang inside cumulative `ci.ps1 -Full` (passed 3/3 in `20.03 s` standalone).
- Deferred to M7: `Flat3d` (`M7-05`), `Rig2d` (`M7-01`), and Composite 3D nodes (`Plane3D`, `Camera3D`, `Light3D`, `Render3D` — `M7-05`).
- `M4-PAR-01..03`, Intel iGPU `scope-bench` atomics, and AMD certification (`ADR-0010`).

## 6. Release Build

- Staged at `D:\Project\DSD-Umbra\dist\latest\umbra-app.exe` (`assets\`, `shaders\`, vcpkg DLLs, `BUILD-INFO.txt`), verified with `--info` showing all 9 pages (`Media | Photo | Cut | Edit | Composite | Stage | Color | Audio | Deliver`).

---

## 7. Phase C Verification Update (2026-12-20, post `a3504bc` / `5449524`)

### 30 s 1080p Stage Playback & Parity Matrix (`release`, `--test-threads=1`)

| Adapter | Backend | `--playback-bench stage_bench.umbra --seconds 30` (`budget=41.667 ms`, 720 frames) | Stage + Composite Parity (`9` binaries + `render_test` `9/9`) |
|---|---|---|---|
| NVIDIA RTX 5060 Laptop (`0x10DE:0x2D19`) | DX12 | **Pass (`0` dropped)**: `p50=9.245`, `p95=10.591`, `max=11.350 ms` | **All Pass** (`noise diff=0.0`, `fog<=1e-5`, `wayang` golden ok) |
| NVIDIA RTX 5060 Laptop (`0x10DE:0x2D19`) | Vulkan | **Pass (`0` dropped)**: `p50=9.225`, `p95=10.942`, `max=13.655 ms` | **All Pass** |
| Intel(R) Graphics (`0x8086:0x7D67`) | DX12 | **Pass (`0` dropped)**: `p50=35.449`, `p95=37.469`, `max=38.881 ms` | **All Pass** (`0.0` noise diff, eliminates `2.98e-7`) |
| Intel(R) Graphics (`0x8086:0x7D67`) | Vulkan | **Pass (`0` dropped)**: `p50=33.140`, `p95=35.232`, `max=36.665 ms` | **All Pass** |
| Microsoft WARP (`0x1414:0x008C`) | DX12 | n/a (CPU software rasterizer) | **All Pass** (`0.0` noise diff, eliminates `1.19e-7`) |
| **AMD Radeon (RDNA 2+)** | DX12 / Vulkan | **not certified for AMD hardware, no test unit (`ADR-0010`)** | **not certified for AMD hardware, no test unit (`ADR-0010`)** |

- `graph_editor.rhai` (`p50=0.672`, `p95=1.130 ms`) and `composite_page.rhai` (`p50=0.672`, `p95=0.983 ms`) passed in release `--gui-smoke` on `RTX 5060 DX12`, and all 6 `.rhai` scripts execute in `umbra-ui` unit tests (`71/71`).
- Remaining M6 tasks kept unchecked (`[ ]`) in `TASKS.md`: `A6-01..06`, remaining `A6-09` golden scenes (`wayang_single_lamp`, `multiplane_dolly`, `fog_godrays`), `A6-12` interactive handle editing, `A6-14` optional Stage light/layer fields.
