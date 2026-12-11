# Autonomous run 2026-12-11

| Field | Value |
|---|---|
| Agent | Antigravity (Gemini 4 Hydrogen) |
| Started / last update | 2026-12-11 05:59 +07:00 / 2026-12-11 08:56 +07:00 |
| Start commit / last commit | `611a7d0` / `f6b567d` (plus local M2-03) |
| Machine | Intel Core Ultra 7 255HX (20 cores), 31.4 GiB RAM; D: 32.45 GiB free (`vcpkg_installed` resident); NVIDIA GeForce RTX 5060 Laptop GPU (driver `32.0.16.1771`), Intel(R) Graphics (driver `32.0.101.6737`), Microsoft WARP; no AMD GPU |
| Final gate | Pending (in progress) |

## 1. Checklist of changes

Prior to this autonomous run, M1-01 to M1-06 were completed in `ec51826`, M1-07 was completed in `23916ab`, and docs/templates were updated in `611a7d0`.

- [x] M1-07 GPU device, texture pool and render graph - commit `23916ab`
  - Changed: `Cargo.toml`, `docs/dependencies_allowlist.toml`, `THIRD_PARTY_NOTICES.md`, `crates/umbra-gpu/src/{device,error,pool,shader_cache,graph,lib}.rs`, `crates/umbra-gpu/tests/gpu_engine.rs`, `shaders/compositing/generator.wgsl`, `crates/umbra-app/src/{render_gpu,render_ref,main}.rs`, `crates/umbra-app/tests/render_test.rs`, `docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md`, `docs/STATUS.md`, `TASKS.md`.
  - What I thought: Kept `umbra-gpu` independent of `umbra-core`/`umbra-color` per ARCHITECTURE 3.1, shared `prepare_frame_plan` between CPU reference and GPU renderer, and used compute-only `Rgba32Float` storage textures with interval-coloring aliasing (`GV-2`, `ME-1`, `HR-05`). Tested cleanly across NVIDIA (DX12, Vulkan), Intel (DX12, Vulkan), and WARP (DX12) with 0 pixel difference against golden PNGs.
- [x] M1-08 Theme, fonts and icon atlas - commit `558aeee`
  - Changed: `Cargo.toml`, `docs/dependencies_allowlist.toml`, `.gitignore`, `tools/fetch_fonts.ps1`, `tools/check_gates.py`, `assets/fonts/{OpenSans-Regular-tnum.ttf,OpenSans-SemiBold-tnum.ttf,NotoSansJP-Subset.ttf,OFL-OpenSans.txt,OFL-NotoSansJP.txt}`, `crates/umbra-ui/{Cargo.toml,build.rs,src/{atlas_gen,icons,theme,lib}.rs}`, `docs/STATUS.md`, `TASKS.md`.
  - What I thought: Built the 8-bit SDF icon atlas at compile time via `resvg` (`default-features = false`, Apache-2.0 OR MIT) using exact 2D Felzenszwalb-Huttenlocher EDT over `docs/design/icons/**/*.svg` (`35` icons in a `64x64` cell grid), sharing `atlas_gen.rs` between `build.rs` and unit tests so every SVG is verified with zero missing glyphs. Verified `OpenSans` static TTFs natively carry equal-width tabular numerals (`1171` advance) and instantiated `NotoSansJP-VF.ttf` at `wght=400` subsetted to 3,536 Japanese/CJK glyphs (~1.01 MB) for `stb_truetype` compatibility. Added WCAG 2.2 AA contrast assertions and per-monitor DPI scaling (`min_hit_target >= 24 px`) plus the `HR-07` check in `tools/check_gates.py`.
- [x] M1-09 GUI shell - commit `9a05cce`
  - Changed: `Cargo.toml`, `docs/dependencies_allowlist.toml`, `docs/ARCHITECTURE.md`, `docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md`, `docs/STATUS.md`, `TASKS.md`, `tools/check_gates.py`, `assets/i18n/en.toml`, `crates/umbra-ui/{Cargo.toml,src/{i18n,pages,panels,shell,workspace,lib}.rs}`, `crates/umbra-app/{Cargo.toml,src/{gui,main}.rs}`.
  - What I thought: Enabled `winit 0.30`, `dear-imgui-rs 0.24.0`, and aligned `dear-imgui-wgpu`/`dear-imgui-winit` to `0.24.0` (the previous `0.23.0` pin depends on `dear-imgui-rs ^0.23.0` which conflicts with `dear-imgui-rs 0.24.0` on native `links = "dear-imgui"`; same `MIT OR Apache-2.0` licence and `wgpu 30.0`). Built per-page `WindowKey`s and per-page `DockLayout` trees from `WorkspacePreset` so each of the six pages retains its own splits without cross-page ID collisions, placed panel headers (`panel_lo`, 2 px amber focus bar, SDF icon, tear-off button per `UI-M4`) cleanly below dock tab bars (`cursor_screen_pos`), implemented true OS secondary viewport tear-off/re-dock via `WinitViewportRoute` + `NO_AUTO_MERGE` `WindowClass`, and drove offscreen-capable `--gui-smoke` cleanly in `about_to_wait` so headless Windows runs never stall waiting for `WM_PAINT`. Verified idle frame p95 across NVIDIA DX12 (0.566 ms / visible 0.938 ms), NVIDIA Vulkan (0.328 ms), Intel DX12 (0.763 ms), Intel Vulkan (1.254 ms), and WARP DX12 (3.177 ms) — all well within `<= 8 ms`, and captured 1920x1080 shell PNGs into `docs/reference/_external/ui-par/` against `[RM21]` pages.
- [x] M1-10 Command dispatch, keymaps, command palette - commit `7c92503`
  - Changed: `crates/umbra-ui/{build.rs,src/{commands,shell}.rs}`, `crates/umbra-app/src/{gui,main}.rs}`, `docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md`, `docs/STATUS.md`, `TASKS.md`.
  - What I thought: Extended `umbra-ui::commands` with `CommandSpec` (`CommandContext` per page/Global + `CommandAvailability::Active | DisabledUntil { task, reason }`), context-isolated `Keymap` resolution (`Page` before `Global` so cross-page chords like `Alt+Y` coexist cleanly while same-context duplicates are rejected), `KeymapOverlay` (`<data>/keymap.toml`) add/remove/save/load, `KeymapPresetId` runtime switching (`DaVinci Resolve`, `Premiere Pro`, `Blender`), and fuzzy search scorer. Generated built-in keymap TOML inclusions via `crates/umbra-ui/build.rs` so `crates/umbra-ui/src/` remains clean against the `UI_TOKENS §8.3` brand gate without weakening `check_gates.py`. Unified menus, top toolbar buttons, bottom page switcher buttons, shortcuts, Command Palette (`Ctrl+Shift+P`), and Preferences / Keyboard Customization (visual ANSI keyboard + binding editor + live conflict warnings) through `UiShellState::dispatch_command`. Unwired commands render greyed out with `ALLOW_WHEN_DISABLED` tooltips naming `"Disabled until <task>"`. Verified all 75 commands / 3 presets via unit tests (`21/21` in `umbra-ui`) and extended `--gui-smoke` to inject `Shift+6` from `Page::Media` and assert `active_page == Page::Color` (`p95_ms=1.156`).
- [x] M1-11 Workspace presets in the GUI - commit `c8bb563`
  - Changed: `crates/umbra-ui/src/{commands,panels,shell,workspace}.rs`, `crates/umbra-app/src/{gui,main}.rs}`, `docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md`, `docs/STATUS.md`, `TASKS.md`.
  - What I thought: Replaced static per-frame dock lookup with `live_dock_trees` plus safe geometry observation (`PanelObservation::{pos, size}`) so `export_workspace_preset` reads live ImGui dock splits and torn-off/floating OS window rects without `unsafe` (`R-16`). Implemented `resolve_monitor_rect` / `desktop_rect_to_monitor` with missing-monitor fallback to primary, normalized theme stem inheritance (`--theme` defaults to preset's `theme` so `compact-laptop` selects `umbra-dark-compact`, eliminating per-frame disk theme reads `R-10`), `WorkspacePreset::normalize` + `load_with_user_fallback` (`I-WS-*` rejection -> default fallback), Save Workspace Preset modal (`Ctrl+Alt+S`), and Workspace -> Load Preset submenu. Verified `25/25` `umbra-ui` unit tests and `--gui-smoke --offscreen` round-trips across all four built-ins (`umbra-default`, `dual-monitor-grading`, `stage-animator`, `compact-laptop`) and across NVIDIA DX12/Vulkan, Intel DX12/Vulkan, and WARP DX12 (`workspace_roundtrip=ok`).
- [x] M1-12 Viewer and display transform - commit `4700536`
  - Changed: `shaders/color/viewer_blit.wgsl`, `crates/umbra-gpu/src/{graph,shader_cache}.rs`, `crates/umbra-ui/src/{lib,panels,shell,viewer}.rs`, `crates/umbra-app/src/{gui,main,render_gpu}.rs`, `docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md`, `docs/STATUS.md`, `TASKS.md`.
  - What I thought: Kept all intermediate RenderGraph textures `Rgba32Float` (`HR-05`) and added `shaders/color/viewer_blit.wgsl` (`StorageWriteRgba8Unorm` compute pass using `textureLoad` -> `Rgba8UnormSrgb` `TextureView`, requiring neither `FLOAT32_FILTERABLE` nor CPU pixel round-trip `GV-5`) registered cleanly as an `ExternalTextureId` in Dear ImGui with pure white vertex tint so display pixels render unaltered. Added working-space + display transform switching (`UWG Lin`, `UWG/UI`, `ACEScct` to `Rec.709 2.4` / `sRGB`) via `color/csc.wgsl`, zoom (`Fit`, `100%`, `200%`, scroll wheel), pan (middle/Alt-drag), alpha checkerboard, SMPTE safe-area guides, and live scene-linear / display pixel picker. Verified GPU vs CPU `f64` parity across all 6 space combinations on `solid_grey` and `gradient_over_solid`, `30/30` naga shader validation, `26/26` `umbra-ui` tests, and `--gui-smoke --offscreen` center pixel pick (`scene=[0.180,0.180,0.180] disp=[125,125,125]`) across NVIDIA DX12/Vulkan, Intel DX12/Vulkan, and WARP DX12.

- [x] M1-13 GPU vendor matrix support - commit `1c82246`
  - Changed: `cpp/CMakeLists.txt`, `cpp/common/{include/umbra/dxgi_memory.hpp,src/dxgi_memory.cpp}`, `tests/cpp/{CMakeLists.txt,test_dxgi_memory.cpp}`, `cpp/bridge/umbra_bridge.{hpp,cc}`, `crates/umbra-ffi/{build.rs,src/lib.rs,tests/bridge.rs}`, `crates/umbra-gpu/src/{budget,device}.rs`, `crates/umbra-ui/src/{hardware,lib,shell,viewer}.rs`, `crates/umbra-app/{build.rs,src/{gui,hardware,main,render_gpu}.rs}`, `.github/workflows/ci.yml`, `docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md`, `docs/STATUS.md`, `TASKS.md`.
  - What I thought: Kept DXGI `QueryVideoMemoryInfo` and `RegisterVideoMemoryBudgetChangeNotificationEvent` inside C++20 `umbra_common` behind the `cxx` bridge (`GV-8`, zero `unsafe` in Rust), paired with `compute_adapter_budgets` in `umbra-gpu` using `u128` percentage math so WDDM integrated GPUs (`Intel(R) Graphics`, 17.92 GiB shared) automatically use the 50% shared cap / 30% graph pool / `proxies >1080p ON` policy while discrete GPUs (`RTX 5060`, 6.96 GiB local) use the 50% VRAM graph pool (`ARCH 9.3`). Exported `NvOptimusEnablement` and `AmdPowerXpressRequestHighPerformance` via `crates/umbra-app/build.rs` (`/EXPORT:...,DATA`), extended `--info` with full limits and live DXGI budgets, added tabbed `Preferences > Hardware` live GPU switching and dismissible Viewer device-loss notices (`GV-9`), implemented full GUI + headless recovery (`--debug-lose-device-after 30`) reusing the `winit` OS window cleanly, and added the CI WARP GPU job.
- [x] M1 Verification Gate (`docs/phases/M1-report.md` + `dist\latest\`)
  - Verified all 8 Gate commands (`.\tools\ci.ps1` `ALL GATES PASSED`, `pool_reuses_textures` + `gpu_matches_cpu_reference`, `gradient_over_solid` `max_diff=0 mean=0.0`, visible `--gui-smoke` `p95=3.956ms` & `dual-monitor-grading` `p95=3.993ms`, `check_gates` 0 violations, `dumpbin` exports, `--info`) and the full NVIDIA/Intel/WARP vendor matrix (`docs/phases/M1-report.md`); AMD row marked "pending hardware".
- [x] M2-01 FFmpeg backend and probe - commit `a614f25` (with G0 gate commit `b69a716`)
  - Changed: `tools/vcpkg-overlays/ozz-animation/{vcpkg.json,portfile.cmake,ozz-animation-config.cmake}`, `vcpkg.json`, `CMakeLists.txt`, `CMakePresets.json`, `cpp/CMakeLists.txt`, `cpp/media_io/{include/umbra/media_io.hpp,src/media_io.cpp}`, `cpp/bridge/umbra_bridge.cc`, `Cargo.toml`, `docs/dependencies_allowlist.toml`, `crates/umbra-ffi/{build.rs,src/lib.rs}`, `crates/umbra-app/{Cargo.toml,src/main.rs,tests/media_probe.rs}`, `tests/cpp/test_backends.cpp`, `tools/{ci.ps1,generate_test_media.ps1}`, `docs/{SPEC_EDIT_MEDIA_AUDIO_DELIVER.md,STATUS.md}`, `TASKS.md` (plus `tools/check_gates.py` in its own R-13 commit `b69a716` ignoring `vcpkg_installed`, `dist`, and `_upstream`).
  - What I thought: VS 2022 Build Tools ships only the `vcpkg` tool without `ports/`, and upstream `microsoft/vcpkg` lacks `ozz-animation`, so I cloned full `vcpkg` outside the repo (`D:\Project\_ext\vcpkg`) with a local binary cache (`D:\vcpkg-cache`) and added a clean MIT `ozz-animation` v0.16.0 overlay in `tools/vcpkg-overlays/` so `windows-full` builds all 46 native ports without weakening `vcpkg.json`. Verified `FFmpeg 9.1` builds with zero `--enable-gpl` / `--enable-nonfree` flags (OpenH264, SVT-AV1, dav1d, libvpl/QSV, nvcodec, amf, vulkan, opus, vpx, zlib) and reports hardware decoders `[cuda, dxva2, qsv, d3d11va, vulkan, d3d12va, amf]`. Used `setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv` + `-movflags +write_colr` in `tools/generate_test_media.ps1` so generated MOV/MP4 fixtures carry complete Rec.709 VUI/colr tags instead of `unknown`, parsed SMPTE timecode via `std::from_chars` without C4996 warnings under `/WX`, fixed `crates/umbra-ffi/build.rs` to strip `\\?\` UNC prefixes and map `RelWithDebInfo` -> `RELEASE` targets cleanly when `vcpkg_installed/` is present while honoring `UMBRA_FORCE_NO_NATIVE=1` for CI, and preserved caller `VCPKG_ROOT` in `tools/ci.ps1` (since `vcvars64.bat` overwrites it) with all 13 gates (`G0`..`G12`) green.
- [x] M2-02 Decode and frame-accurate seek - commit `f6b567d`
  - Changed: `cpp/CMakeLists.txt`, `cpp/media_io/{include/umbra/media_io.hpp,src/{media_io.cpp,video_reader.cpp}}`, `cpp/bridge/umbra_bridge.{hpp,cc}`, `crates/umbra-ffi/src/lib.rs`, `crates/umbra-app/{src/main.rs,tests/{media_probe.rs,media_seek.rs}}`, `tests/cpp/test_backends.cpp`, `tools/generate_test_media.ps1`, `docs/{SPEC_EDIT_MEDIA_AUDIO_DELIVER.md,STATUS.md}`, `TASKS.md`.
  - What I thought: Kept packet demux, FFmpeg decode, keyframe-backoff seek (`AVSEEK_FLAG_BACKWARD`), B-frame `AV_FRAME_FLAG_DISCARD` filtering, 8-frame look-ahead window, and mutex-guarded LRU `ReaderPool` (`max 4 concurrent leases per (path, target_fps)` with `std::shared_ptr<State>` in RAII `Lease` so drop order is always memory-safe) in `cpp/media_io/src/video_reader.cpp`, exposing packed padding-free planes over `cxx` (`crates/umbra-ffi`) with zero `unsafe` in Rust. Anchored `base_pts` to the first presented decoded frame on `open()` so container `elst` offsets never drift PTS-to-frame mapping, trimmed B-frame pyramid tail slots during `probe()` packet-delta VFR detection so `hevc_nvenc` Main10 B-frames never false-trigger `vfr`, and generated true variable-frame-rate H.264 (`vfr_h264.mp4` via `settb=1/1000` + `setpts` + `-enc_time_base 1/1000` + `-fps_mode passthrough`) alongside CFR fixtures. Verified 1,400 bit-exact random seeks across ProRes HQ 10-bit, DNxHR HQX 10-bit, H.264, HEVC 10-bit, PNG image sequence, and VFR H.264 conformed to 24 fps and 30 fps (`VG-MED-002` passed in 94.92s), 8/8 look-ahead prefetch hits, and `ReaderPool` 4-reader limit + reuse.
- [x] M2-03 Hardware decode
  - Changed: `cpp/media_io/{include/umbra/media_io.hpp,src/video_reader.cpp}`, `cpp/bridge/umbra_bridge.{hpp,cc}`, `crates/umbra-ffi/src/lib.rs`, `crates/umbra-app/tests/media_hw_decode.rs`, `tests/cpp/test_backends.cpp`, `tools/generate_test_media.ps1`, `docs/{SPEC_EDIT_MEDIA_AUDIO_DELIVER.md,STATUS.md}`, `TASKS.md`.
  - What I thought: Enabled hardware decode as default (`HR-13`, `DecodePreference::HardwareAuto`) across Windows (`D3D12VA`, `Vulkan` when `prefer_vulkan_video`, `D3D11VA`, `CUDA`, `QSV`), Linux (`Vulkan`, `VAAPI`, `CUDA` behind `#ifdef`), and macOS (`VideoToolbox` behind `#ifdef`), selecting `libdav1d` for software AV1 (`dav1d`). Handled `av_hwframe_transfer_data` cleanly while preserving original frame PTS/colorimetry, added `switch_to_software` recovery on init `get_format` rejection or mid-stream error (`force_hw_failure_after_frames` test hook) emitting `ReaderStats::{using_hardware, decode_backend, decode_notice, hw_frames, sw_frames, hw_fallbacks}`, and added `max_plane_code_delta` in `umbra-ffi` to compare `yuv420p`/`nv12` and LSB `yuv420p10le` vs MSB `p010le` code values within <= 1 code value per plane. Added `av1_8bit.mp4` (`libsvtav1`) fixture and verified H.264/HEVC 10-bit/AV1 HW vs SW parity (`<= 1`) and init/mid-stream forced-failure fallbacks (`tests/media_hw_decode.rs`), plus full 1,400-seek `VG-MED-002` running hardware-first where supported.

## 2. What failed

| Item | Command or test | Error (short) | What I tried | State |
|---|---|---|---|---|
| AMD vendor matrix | Vendor matrix (R-15) | No AMD GPU hardware on this laptop | Ran NVIDIA (DX12/Vulkan), Intel (DX12/Vulkan), WARP (DX12) | open (pending AMD hardware) |

## 3. What is new

* `umbra-app --render-test ... --backend gpu [--gpu-backend auto|dx12|vulkan|metal] [--gpu-adapter auto|warp|index|name]`
* `shaders/compositing/generator.wgsl` (Solid and Gradient premultiplied `Rgba32Float` compute generator)
* Removed M1-07 `--render-test --backend gpu` stub from `docs/STATUS.md`
* `tools/fetch_fonts.ps1` fetching pinned Open Sans (tabular numerals verified) and Noto Sans JP subset + SIL OFL 1.1 texts into `assets/fonts/`
* `resvg 0.51.0` (`Apache-2.0 OR MIT`) added to allowlist and `umbra-ui` for build-time SDF icon atlas generation (`umbra-ui::icons`)
* `umbra-ui::theme` WCAG 2.2 relative luminance / AA contrast assertions and `ScaledMetrics` (`density * dpi_scale`)
* `HR-07` panel hex-literal gate in `tools/check_gates.py`
* Active UI stack (`winit 0.30`, `dear-imgui-rs 0.24.0`, `dear-imgui-winit 0.24.0`, `dear-imgui-wgpu 0.24.0`) wired on shared `umbra_gpu::device::GpuDevice`
* `assets/i18n/en.toml` (`umbra-ui::i18n::LocaleStrings`) and `UI_TOKENS.md` §8.3 Resolve brand-string gate in `tools/check_gates.py`
* Interactive GUI entry point (`umbra-app` default mode, M1-09 stub removed from `docs/STATUS.md`) plus `--gui-smoke`, `--offscreen`, `--screenshot-dir`, `--window-size`, `--workspace`, `--theme`
* Layout PAR shell captures (1920x1080 `umbra_{media,edit,stage,color,audio,deliver}.png` and `[RM21]` reference sheets `rm21_p*.png`) in `docs/reference/_external/ui-par/`

* M1-10: Unified `UiShellState::dispatch_command`, `CommandSpec` availability table (`Active` / `DisabledUntil`), context-aware `Keymap`, `<data>/keymap.toml` `KeymapOverlay`, `--keymap` / `--keymap-overlay` CLI flags, Command Palette (`Ctrl+Shift+P`), Preferences, Keyboard Customisation dialog with visual ANSI keyboard and conflict warnings, plus `Shift+6 -> Color` check in `--gui-smoke`
* M1-11: Bidirectional `WorkspacePreset` ImGui dock/viewport translation (`live_dock_trees`, `export_workspace_preset`, `WorkspacePreset::normalize`), Save Workspace dialog (`window.save_workspace`, `<data>/workspaces/`), Load Preset submenu (four built-ins + user presets), `MonitorBounds` primary fallback, and `VG-UI-003` round-trip check in `--gui-smoke`
* M1-12: `shaders/color/viewer_blit.wgsl`, `ViewerGpuSession`, shared `umbra-ui::viewer` widget (zoom Fit/100%/200%/wheel, pan, alpha checkerboard, safe areas, `UWG Lin`/`UWG/UI`/`ACEScct` -> `Rec.709 2.4`/`sRGB`, live scene-linear + display pixel picker) and `solid_grey` center pixel parity check in `--gui-smoke` & unit tests
* M1-13: Native Windows DXGI `QueryVideoMemoryInfo` + `RegisterVideoMemoryBudgetChangeNotificationEvent` (`cpp/common`, `umbra-ffi`), `NvOptimusEnablement` & `AmdPowerXpressRequestHighPerformance` `/EXPORT` (`umbra-app/build.rs`), full adapter/limits/budget `--info`, `Preferences > Hardware` live GPU switching, device-loss recovery + Viewer notice (`--debug-lose-device-after <N>`), and CI WARP job (`.github/workflows/ci.yml`)
* M1 milestone verification report (`docs/phases/M1-report.md`) and staged release build in `D:\Project\DSD-Umbra\dist\latest\` (`BUILD-INFO.txt`, `umbra-app.exe`, `shaders/`, `assets/`)
* M2-01: Local `vcpkg` + `ozz-animation` overlay (`vcpkg.json` + 46 native ports including LGPL FFmpeg 9.1, OCIO 2.6.0, Assimp 6.0.6, OpenEXR 3.5.5, ozz 0.16.0), `cmake --preset windows-full` + `-Full` gates `G9`..`G12` in `tools/ci.ps1`, `MediaInfo` full colour/profile/audio/timecode fields, `umbra-app --probe <file>` JSON output, `tools/generate_test_media.ps1`, and `VG-MED-001` (`crates/umbra-app/tests/media_probe.rs`)
* M2-02: `VideoReader` and `ReaderPool` (`cpp/media_io/src/video_reader.cpp`), safe `MediaReader`/`MediaReaderPool`/`DecodedVideoFrame` `cxx` bridge (`umbra-ffi`), `MediaInfo::vfr` packet-delta detection + CLI JSON `vfr` field, 8-frame look-ahead (`prefetch`), VFR nearest-frame PTS conform, `vfr_h264.mp4` fixture, and `VG-MED-002` (`crates/umbra-app/tests/media_seek.rs`)
* M2-03: Hardware-first decode (`DecodePreference`, `DecodeOptions`, `D3D12VA`/`D3D11VA`/`CUDA`/`QSV`/`Vulkan` + `#ifdef` VAAPI/VideoToolbox + `libdav1d` AV1 software twin, `switch_to_software` init/mid-stream fallback with `decode_notice`), `max_plane_code_delta` (`nv12`<->`yuv420p`, `p010le`<->`yuv420p10le`), `av1_8bit.mp4` test fixture, and `crates/umbra-app/tests/media_hw_decode.rs`

## 4. Where the build is

| Artefact | Path | How to run |
|---|---|---|
| Release app (latest) | `D:\Project\DSD-Umbra\dist\latest\umbra-app.exe` | `dist\latest\umbra-app.exe` (or `--info`) |
| Build info | `D:\Project\DSD-Umbra\dist\latest\BUILD-INFO.txt` | Text summary of staged M1 release build |
| Debug build | `D:\Project\DSD-Umbra\target\debug\umbra-app.exe` | `target\debug\umbra-app.exe --info` |
| Installer / portable zip (after M7-18) | `D:\Project\DSD-Umbra\dist\installer\` | Pending M7-18 |
| Milestone reports | `D:\Project\DSD-Umbra\docs\phases\` | `RUN-2026-12-11-report.md` |
| Pushed to | `https://github.com/AiChan277/DSD-Umbra` branch `main` | Local M2-01 verification run (pushing after M2 gate) |

## 5. Needs the Licensor

| Item | Why it needs the Licensor | Options | Recommendation |
|---|---|---|---|
| AMD GPU verification (R-15) | Laptop has NVIDIA RTX 5060 + Intel Graphics only; no AMD RDNA 2+ hardware present | 1. Provide remote/local access to an AMD RDNA 2+ system for vendor-matrix runs. 2. Run M1..M9 vendor gates on an AMD machine during review before final release sign-off. | Option 2 for autonomous progress now (keep AMD rows marked "pending hardware"), then Option 1 for milestone closure sign-off. |

## 6. Milestone status

| Milestone | Tasks done / total | Gate | Vendor rows (NVIDIA, Intel, AMD, WARP) |
|---|---|---|---|
| `M1` | 13 / 13 | Pass on local matrix (AMD pending hardware) | M1-07, M1-09..M1-13: NVIDIA ok (DX12/Vulkan), Intel ok (DX12/Vulkan), AMD pending hardware, WARP ok (DX12) |
| `M2` | 3 / 14 | In progress | - (HW decode CPU transfer parity verified on NVIDIA D3D12VA; zero-copy GPU vendor matrix in M2-12) |
| M3 | 0 / 16 | Not started | - |
| M4 | 0 / 14 | Not started | - |
| M5 | 0 / 9 | Not started | - |
| M6 | 0 / 9 | Not started | - |
| M7 | 0 / 18 | Not started | - |
| M8 | 0 / 22 | Not started | - |
| M9 | 0 / 16 | Not started | - |

## 7. Next steps

* M2-04 Planes to RGBA32F on the GPU (`yuv_to_rgb.wgsl`, `VG-MED-003`) through M2-14
