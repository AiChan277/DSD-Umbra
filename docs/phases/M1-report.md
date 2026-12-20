# Milestone M1 Report — Foundation

- **Milestone**: M1 — Foundation (workspace, native build, core model, shader library, CPU reference, GUI shell)
- **Status**: All code, tests, and local vendor-matrix gates pass on **NVIDIA**, **Intel**, and **Microsoft WARP** (DX12 and Vulkan); **not certified for AMD hardware, no test unit** (`AGENTS.md` R-15, `ADR-0006` §5, `ADR-0010`).
- **Date**: 2026-12-11
- **Machine**: Windows 11 x64, Intel Core Ultra 7 255HX (20 cores), 31.4 GiB RAM; NVIDIA GeForce RTX 5060 Laptop GPU (`0x10DE:0x2D19`, driver `32.0.16.1771` / Vulkan `617.71`), Intel(R) Graphics (`0x8086:0x7D67`, driver `32.0.101.6737` / Vulkan `101.6737`), Microsoft Basic Render Driver WARP (`0x1414:0x008C`, `10.0.26100.10248`).

---

## 1. Summary

| Task | Description | Commit |
|---|---|---|
| M1-01..M1-06 | Monorepo scaffold, native C++/cxx bridge & `.cube` LUTs, core model/timecode/undo, CPU reference colour/stage/audio math, 28 (now 30) WGSL shaders, CLI & CPU reference renderer | `ec51826` |
| M1-07 | wgpu device/adapter enumeration & selection, `Rgba32Float` pooled textures & aliasing `RenderGraph`, `ShaderCache`, `--render-test --backend gpu`, `gpu_matches_cpu_reference` & `pool_reuses_textures` | `23916ab` |
| M1-08 | Theme loader with WCAG 2.2 AA contrast & DPI/density scaling, pinned Open Sans (`tnum`) & Noto Sans JP fonts, build-time SDF icon atlas (`resvg`), `HR-07` panel hex check | `558aeee` |
| M1-09 | `winit` + `dear-imgui-rs`/`dear-imgui-wgpu` 0.24 docking & multi-viewport GUI shell, custom panel chrome with 2 px accent focus bar & tear-off buttons, bottom 6-page switcher, `--gui-smoke`, UI PAR captures | `9a05cce` |
| M1-10 | Unified `UiShellState::dispatch_command`, page-contextual `Keymap` (`davinci`/`premiere`/`blender`) & overlay, fuzzy Command Palette (`Ctrl+Shift+P`), Keyboard Customisation UI | `7c92503` |
| M1-11 | Bidirectional `WorkspacePreset` ImGui dock/viewport translation, Save Workspace dialog, Load Preset submenu, missing-monitor primary fallback, `VG-UI-003` round-trip check | `c8bb563` |
| M1-12 | GPU Viewer (`shaders/color/viewer_blit.wgsl` -> `Rgba8UnormSrgb`), `UWG Lin`/`UWG/UI`/`ACEScct` -> `Rec.709 2.4`/`sRGB` transforms, zoom/pan/checkerboard/safe areas, scene-linear + display pixel picker | `4700536` |
| M1-13 | Native C++ DXGI `QueryVideoMemoryInfo` + budget-change notifications (`cpp/common` -> `umbra-ffi`), Optimus/Switchable Graphics `/EXPORT`s, full `--info`, `Preferences > Hardware`, live device-loss recovery (`--debug-lose-device-after 30`), CI WARP GPU job | `1c82246` |

---

## 2. Gate results

| # | Command | Result | Evidence summary |
|---|---|---|---|
| 1 | `.\tools\ci.ps1` | Pass | `ALL GATES PASSED`: G0 `check_gates` 0 violations; G1 `cargo fmt --check`; G2 `cargo clippy --workspace --all-targets -- -D warnings`; G3 all workspace tests (incl. `umbra-ui` 28/28 with `every_active_command_has_real_handler_arm`) + doctests; G4 `umbra-app --validate-shaders --shaders shaders` (`30 passed, 0 failed`); G5 headless render-test (`solid_grey.umbra`); G6-G8 CMake + CTest (`umbra_native_tests` 1/1 passed) |
| 2 | `cargo test -p umbra-gpu -- --include-ignored` & `cargo test -p umbra-app --test render_test -- --include-ignored` | Pass | Note: `pool_reuses_textures` lives in `umbra-gpu/tests/gpu_engine.rs` (10+3+1 tests passed) and `gpu_matches_cpu_reference` lives in `umbra-app/tests/render_test.rs` (4/4 passed) because `umbra-gpu` is decoupled from `umbra-core`/`umbra-color` (`ARCH §3.1`) |
| 3 | `target\release\umbra-app.exe --render-test tests\scenes\gradient_over_solid.umbra --frame 0 --backend gpu --out target\m1_gpu.png` | Pass | `max_diff=0`, `mean_diff=0.0` vs `tests/golden/expected/gradient_over_solid_f0.png` (within max 1 / mean 0.05) across all available adapters/backends |
| 4 | `target\release\umbra-app.exe --gui-smoke` (visible) | Pass | 6/6 pages visited, tear-off Scopes (`2` OS windows) + redock (`1` OS window), `Shift+6=Color`, `viewer_pick=ok`, GPU-completed `p50_ms=1.002`, `p95_ms=4.386`, `max_ms=5.200` (`<= 8.0 ms` discrete target) |
| 5 | `target\release\umbra-app.exe --gui-smoke --workspace dual-monitor-grading` (visible) | Pass | `workspace_roundtrip=ok`, `tear_off_os_windows=3`, `redocked_os_windows=2`, GPU-completed `p50_ms=1.681`, `p95_ms=5.736`, `max_ms=5.794` (`<= 8.0 ms` target) |
| 6 | `python tools/check_gates.py` | Pass | `0 violation(s)`; M1-07 GPU backend stub and M1-09 GUI entry-point stub removed from `docs/STATUS.md` |
| 7 | `dumpbin /exports target\release\umbra-app.exe` | Pass | Exports `AmdPowerXpressRequestHighPerformance` (ordinal `1`, RVA `00BCFA30`) and `NvOptimusEnablement` (ordinal `531`, RVA `00BCFA34`) |
| 8 | `target\release\umbra-app.exe --info` | Pass | Lists all 5 enumerated adapter paths (NVIDIA Vulkan/DX12, Intel Vulkan/DX12, Microsoft WARP DX12) with vendor/device IDs, driver strings, limits, optional features, and DXGI `QueryVideoMemoryInfo` budgets + `local_usage` (`0 B` when idle, live VRAM usage verified by `info_dxgi_local_usage_is_queried_and_tracks_live_gpu_allocations`) |

### Vendor matrix (R-15, GV-10)

| Vendor | Backend | `gpu_matches_cpu_reference` & `gradient_over_solid` | `--gui-smoke --offscreen` | `--debug-lose-device-after 30` recovery |
|---|---|---|---|---|
| NVIDIA GeForce RTX 5060 Laptop GPU (`0x10DE:0x2D19`) | DX12 | Pass (`max_diff=0`, `mean=0.0`) | Pass (`p50=0.563 ms`, `p95=1.286 ms`, `target=8.0 ms`, `viewer_pick=ok`, `dxgi_watcher=true`) | Pass (`recoveries=1`, `post_loss_golden=ok`, `p95=1.176 ms`) |
| NVIDIA GeForce RTX 5060 Laptop GPU (`0x10DE:0x2D19`) | Vulkan | Pass (`max_diff=0`, `mean=0.0`) | Pass (`p50=0.446 ms`, `p95=1.052 ms`, `target=8.0 ms`, `viewer_pick=ok`, `dxgi_watcher=true`) | Pass (`recoveries=1`, `post_loss_golden=ok`, `p95=1.386 ms`) |
| Intel(R) Graphics (`0x8086:0x7D67`) | DX12 | Pass (`max_diff=0`, `mean=0.0`) | Pass (`p50=1.009 ms`, `p95=1.306 ms`, `target=16.6 ms`, `viewer_pick=ok`, `dxgi_watcher=true`) | Pass (`recoveries=1`, `post_loss_golden=ok`, `p95=2.179 ms`) |
| Intel(R) Graphics (`0x8086:0x7D67`) | Vulkan | Pass (`max_diff=0`, `mean=0.0`) | Pass (`p50=0.979 ms`, `p95=1.331 ms`, `target=16.6 ms`, `viewer_pick=ok`, `dxgi_watcher=true`) | Pass (`recoveries=1`, `post_loss_golden=ok`, `p95=3.433 ms`) |
| Microsoft WARP (`0x1414:0x008C`, CI baseline) | DX12 | Pass (`max_diff=0`, `mean=0.0`) | Pass (`p50=131.686 ms`, `p95=139.629 ms`, software `target=n/a`, `viewer_pick=ok`) | Pass (`recoveries=1`, `post_loss_golden=ok`, debug `p95=154.590 ms`) |
| **AMD Radeon (RDNA 2+)** | DX12 / Vulkan | **not certified for AMD hardware, no test unit (ADR-0010)** | **not certified for AMD hardware, no test unit (ADR-0010)** | **not certified for AMD hardware, no test unit (ADR-0010)** |

---

## 3. Performance against `docs/ARCHITECTURE.md` section 12

| Metric | Target | Measured (this machine) |
|---|---|---|
| UI frame time (idle, all panels, discrete DX12 visible, GPU-waited) | `<= 8 ms` | `p50 = 1.002 ms`, `p95 = 4.386 ms`, `max = 5.200 ms` |
| UI frame time (dual-monitor torn-off preset, visible, GPU-waited) | `<= 8 ms` | `p50 = 1.681 ms`, `p95 = 5.736 ms`, `max = 5.794 ms` |
| UI frame time (integrated Intel DX12 offscreen, GPU-waited) | `<= 16.6 ms` | `p50 = 1.009 ms`, `p95 = 1.306 ms`, `max = 1.427 ms` |
| UI frame time (CPU WARP DX12 offscreen, GPU-waited) | n/a (software CI rasteriser) | `p50 = 131.686 ms`, `p95 = 139.629 ms` (`154.590 ms` debug) |
| naga WGSL validation across all shaders | all pass | `30 passed, 0 failed` in `0.4 s` |

---

## 4. Parity and UI PAR notes

- Clean-room layout captures (`1920x1080`) for all six pages (`Media`, `Edit`, `Stage`, `Color`, `Audio`, `Deliver`) were captured in `docs/reference/_external/ui-par/` and compared structurally against `[RM21]` pages per `UI_TOKENS.md` §8.4 (shell + Viewer + docked workspace panels).
- Open PAR items carried forward to page milestones (`M3-PAR`..`M7`):
  - Resolve Studio shortcut parity verification on page-specific actions (Edit `Fit to Fill`, `Lift`/`Extract`, `Select Clips Forward` in M3-PAR; Color node shortcuts in M4; Stage spline/keyframe shortcuts in M6; Audio busing/automation in M7).
  - Detailed panel widget parity arrives per milestone (`M3-01` Media Pool, `M3-03` Timeline, `M3-13` Inspector, `M4-03..M4-06` Color Wheels/Curves/Node Graph/Scopes, `M6` Stage 3D Viewport/Graph Editor, `M7` Audio Mixer/Deliver).

---

## 5. Status changes (`docs/STATUS.md`)

- **Removed stubs**:
  - M1-07: `umbra-app --render-test --backend gpu` stub removed (`23916ab`).
  - M1-09: GUI entry-point (`umbra-app` default mode) exit-3 stub removed (`9a05cce`).
- **Remaining stubs**: Only future-milestone paths (`M2` media I/O / FFmpeg, `M3` text/composites/editing, `M4` OCIO/ACEScct/output transforms, `M6` Stage sources, `M7` Assimp import), all explicitly tagged and verified by `tools/check_gates.py`.

---

## 6. Deviations

- **Dear ImGui wrapper crate alignment (ADR-0002 / M1-09)**: `dear-imgui-wgpu` and `dear-imgui-winit` are pinned at `0.24.0` (matching `dear-imgui-rs 0.24.0` with `wgpu 30` and `MIT OR Apache-2.0` licence) instead of `0.23.0` because `0.23.0` conflicts on `links = "dear-imgui"`.
- **Command Palette shortcut display**: Implemented fuzzy Command Palette on `Ctrl+Shift+P` (`SPEC_EDIT` §12.4) using an unambiguous chord alongside standard Resolve global bindings.
- **AMD vendor row (R-15 / ADR-0006)**: No AMD RDNA 2+ hardware is available on the developer laptop; per autonomous run guidance (`AGENT_BRIEF_ANTIGRAVITY.md` §14), AMD rows remain marked **pending hardware** while autonomous execution proceeds into M2.
