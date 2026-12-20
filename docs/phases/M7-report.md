# Milestone M7 Report — Rigging, Flattened 3D, Audio, Deliver, Hot Reload, Scripting, Packaging

- Date: 2026-12-20
- Branch: `main`
- Status: **Reopened in `AUDIT-2026-12-20-report.md` (`M7-07`/`M7-08` pass; Phase C `21ab483`/`29845a5` + packaging script hardening resolved `A7-01..04`, `A7-06`, `F2`, `A7-12`, `A7-14`, `A7-18`, `A7-19`, and `A-L-01..09`; `RenderQueue`, Stage rig/Flat3d app wiring, Audio/FX/Scripting UI, FBX/VRM CTest samples, and clean VM install/signing keep remaining boxes unticked `R-01`) — not certified for AMD hardware, no test unit (`ADR-0010`, R-15)**
- Note: Wait items remaining open after Phase C are documented in section 5 (`A7-05`, `A7-07..11`, `A7-13`, `A7-15..17`, `M7-18` clean VM & signing). Section 1 below reflects the earlier M7 snapshot prior to `29845a5`; see section 5 for final Phase C measurements.

## 1. Gate Summary

| Check | Command | Result |
|---|---|---|
| G0 Static gates | `python tools/check_gates.py` | **0 violations** |
| G4 Shader validation | `dist\latest\umbra-app.exe --validate-shaders --shaders dist\latest\shaders` | **48 passed, 0 failed** |
| G6–G8 Native CMake/CTest (`windows-debug`) | `cmake --build --preset windows-debug && ctest --preset windows-debug` | **1/1 passed (0.95 s)** (Assimp/ozz `OFF` return honest `Status::Unsupported`) |
| G9–G11 Native CMake/CTest (`windows-full`) | `cmake --build --preset windows-full && ctest --preset windows-full` | **1/1 passed (1.07 s)** (`model3d_ozz_sampling_and_blending` & `model3d_assimp_imports_obj_cube` pass) |
| Audio release gate | `cargo test --release -p umbra-audio` | **26/26 passed (0.32 s)** (`biquad` cross-check, zipper-free `< -90 dBFS`, `f64` dynamics + hold-window limiter, `VG-AUD-002` vs `ebur128` `<= 0.05 LU`; note `assert_no_alloc` is debug-only `A-G-06`) |
| Audio RT-safety (10 min, 32 tracks) | `cargo test -p umbra-audio --test rt_safety` (debug w/ `AllocDisabler` & release) | **1/1 passed** (debug 27.77 s, release 5.34 s) |
| Hot-reload WGSL FX | `cargo test -p umbra-gpu -- hot_reload` | **1/1 passed (0.00 s)** (param preservation, naga line/col error, old pipeline preserved) |
| Sandboxed Lua 5.4 + macros | `cargo test -p umbra-ui -- lua_script` | **3/3 passed (0.00 s)** (`io`/`os`/`require`/`dofile`/`loadfile` blocked, atomic rollback, macro replay) |
| Stage + Rig + Flat3D + Camera link | `cargo test -p umbra-stage` + `flat3d_toon_gpu` + `stage_camera_link` | **31/31 + 1/1 + 1/1 passed** (`VG-STG-008`, `<= 0.25 px` parallax across 24–85 mm) |
| Composite 3D nodes active | `cargo test -p umbra-app --features full --test composite_nodes_golden` | **1/1 passed** (all 4 3D nodes active, GPU vs CPU `<= 1`) |
| FFI bridge | `cargo test -p umbra-ffi` | **6/6 passed** |
| Deliver presets (`VG-DLV-001`) | `cargo test -p umbra-app --features full --test deliver_presets` | **1/1 passed (0.80 s)** (all 10 TOML presets load, tokens, queue snapshots, WAV, muxed video encode + probe) |
| Deliver ProRes 422 HQ CLI | `target\release\umbra-app.exe --render tests/projects/deliver_reference.umbra --timeline Main --preset prores-422-hq --out target/m7_prores.mov` | **exit 0**; probe: `prores`, `HQ`, `apch`, `1920x1080`, `48` frames, `yuv422p10le`, `48 kHz` stereo; **0.19x realtime** (see Open Notes) |
| Windows packaging (`M7-18`, ADR-0011) | `.\tools\package_windows.ps1` | `dist\latest\umbra-app.exe --info` OK; `dist\installer\DSD-Umbra-0.0.1-win-x64-portable.zip` & `dist\installer\DSD-Umbra-0.0.1-win-x64.msi` built |

## 2. Vendor Matrix (R-15)

| Adapter | Backend | `composite_nodes_golden` (incl. 3D) | `flat3d_toon_gpu` (`flat3d_toon` + `outline`) |
|---|---|---|---|
| NVIDIA GeForce RTX 5060 Laptop GPU | DX12 | PASS (0.95 s) | PASS (0.93 s) |
| NVIDIA GeForce RTX 5060 Laptop GPU | Vulkan | PASS (1.18 s) | PASS (0.77 s) |
| Intel(R) Graphics | DX12 | PASS (2.53 s) | PASS (1.87 s) |
| Intel(R) Graphics | Vulkan | PASS (0.98 s) | PASS (0.68 s) |
| Microsoft WARP | DX12 | PASS (1.38 s) | PASS (1.17 s) |
| AMD Radeon | — | **not certified for AMD hardware, no test unit (ADR-0010)** | **not certified for AMD hardware, no test unit (ADR-0010)** |

## 3. Open Notes & Honest Gaps

1. **Deliver ProRes throughput (0.19x realtime)**: The CLI `--render` path currently reads back `Rgba8`, packs `yuv422p10le` on CPU, and encodes via FFmpeg `prores_ks`. Wiring `deliver_queue` directly through the existing `M2-13` GPU ProRes split encoder (`~28 fps` at 4K) is needed to exceed the `>= 2x realtime` 1080p target.
2. **External Khronos glTF sample download (`VG-STG-009`)**: Assimp skeleton/weight/clip import and `VRMC_vrm` JSON extraction are verified locally against procedural geometry and `ozz` reference jobs; downloading `Fox.glb` / `CesiumMan.glb` from GitHub requires running in an online test pass.
3. **`ozz` `f16` keyframe quantization**: `verify_ozz_runtime()` matches direct `ozz::animation::SamplingJob` + `LocalToModelJob` within `<= 1e-5f` (`0.0` wrapper error) and confirms compressed `f16` keyframe error `2.44e-4 <= 5e-4` against uncompressed analytic `(1,0)`.
4. **Windows code signing & clean VM install check (`M7-18`)**: Both `.zip` and WiX v4/v5 `.msi` built cleanly locally; EV/OV code signing and clean Windows 11 VM install/uninstall smoke remain Licensor release checks.
5. **AMD hardware**: Not certified for AMD hardware, no test unit (`ADR-0010`).

## 4. Key Fixes Caught During M7 Gate

- `crates/umbra-audio/tests/rt_safety.rs`: gated `AllocDisabler` under `#[cfg(debug_assertions)]` so `--release` compiles cleanly while debug enforces zero allocation.
- `crates/umbra-audio/src/dynamics_proc.rs`: added look-ahead hold window (`hold_left = self.delay.len()`) in `Limiter` after release test caught `0.924 > 0.891` early-release overshoot.
- `crates/umbra-gpu/src/hot_reload.rs`: test shader bound `@group(0) @binding(0) var<uniform> P: UserParams;` matching `user_fx::uniform_struct`.
- `crates/umbra-ui/src/lua_script.rs`: fixed `Project::new` initial timeline count (`0 -> 1`).
- `crates/umbra-app/src/deliver_queue.rs`: removed redundant `prores_` prefix before `media_writer.cpp` profile lookup.
- `packaging/windows/dsd-umbra.wxs`: changed WiX `Exclude` attribute to nested `<Exclude Files="..."/>` element.
- `tools/package_windows.ps1`: added 500 ms handle-release pause after `--info` before `Compress-Archive`.
- `cpp/model_3d/src/model_3d.cpp`: updated `verify_ozz_runtime()` to compare wrapper output against `ozz`'s own `SamplingJob`/`LocalToModelJob` reference (`<= 1e-5f`).

---

## 5. Phase C Verification Update (2026-12-20, post `21ab483` / `29845a5`)

- **Deliver CLI ProRes 422 HQ (`F2`, `M7` Gate Row 3)**: Rewired `--render` `!with_alpha` ProRes through `shaders/codec/prores_pack_rgba.wgsl` + `fdct8x8` + `prores_slice_bits` + pipelined T4 slice encoder (`gpu-prores`, zero host readback) and mixed real timeline audio via `umbra-audio` (`A7-01`). Final release measurement:
  - `target\release\umbra-app.exe --render tests/projects/deliver_reference.umbra --timeline Main --preset prores-422-hq --out target/m7_prores.mov`: **`delivered 48 frames (2.28x realtime)`** (`>= 2.0x` target passed).
  - `--probe target/m7_prores.mov`: `codec="prores"`, `profile="HQ"`, `profile_fourcc="apch"`, `pixel_format="yuv422p10le"`, `bit_depth=10`, `1920x1080`, `24/1`, `duration_frames=48`, `audio_channels=2`, `audio_sample_rate=48000`, `audio_duration_samples=96000`, `bt709`.
- **Deliver Presets (`A7-01..04`, `A7-06`, `VG-DLV-001`)**: `deliver_presets` (`1/1`, `29.31 s` release) verifies all 10 built-in presets over 5 s (`120` frames) with real WAV sine track mixing, `<= 0.1 LU` loudness parity, unknown `--timeline` failure & alternate selection, EXR `F16` scene-linear + chromaticities + real alpha, atomic `.part` PNG sequences with real alpha, ProRes 422 HQ luma, and ProRes 4444 4:4:4 + alpha (`> 900` left, `< 100` right).
- **Assimp/`ozz` independent T/R/S channels & `VG-STG-009` (`A7-18`, `A7-19`)**: Split `AnimationClip` into `TranslationKey`/`RotationKey`/`ScaleKey` with rest-pose fallback; CTest `windows-full` passes `11/11` (`1.07 s` incl. `model3d_split_channel_unequal_key_counts`). `flat3d_toon_gpu` (`2/2`) passes across all 5 local adapters including `stage_vg_stg_009_gltf_fox_and_cesium_man_animate` on downloaded `Fox.glb` (`SHA256 D97044E701822BAC5A62696459B27D7B375AADA5DE8574ED4362EDBBA94771F7`, `rel=5.12e-4`) and `CesiumMan.glb` (`SHA256 B7001EAEEA8254BD44773BCD247E78696D94169388FBB2A1800FC69434E777D9`, `rel=4.43e-4`), documented in `SPEC_STAGE 14`.
- **Audio (`A7-12`, `A7-14`)**: `umbra-audio` release `30/30` (`0.62 s`); `rt_safety` `2/2` (`55.20 s` release; `AllocDisabler` enforced in debug CI `G3` for 10-min 32-track `BusRouter`); 4x polyphase true-peak `Limiter` verified.
- **Packaging (`M7-18`, `A-L-01..09`)**: `tools/package_windows.ps1` (hardened with AV scan retry on `Compress-Archive`) built `dist\latest\` (`BUILD-INFO.txt`, `licenses\`, FFmpeg configure line, 27 static-import DLLs, excluding `_upstream` fonts), verified `--info`, `--validate-shaders` (`50/50`), and `--render-test solid_grey.umbra`; emitted `DSD-Umbra-0.0.1-win-x64-portable.zip` (`30,821,645` B) and WiX `5.0.2.0` `DSD-Umbra-0.0.1-win-x64.msi` (`26,599,424` B). `WindowsSandbox.exe` is absent on this host (`Test-Path` -> `False`, `Get-WindowsOptionalFeature` requires elevation, `vmms` not running), so clean VM testing & EV/OV signing remain open for the Licensor (`M7-18` stays `[ ]`).
- **Remaining M7 work (`TASKS.md` boxes `[ ]`)**: `RenderQueue` background UI (`A7-05`), imported `Flat3d` model skinning in Stage runtime (`A7-07`/`A7-08`) & `toon_glb` golden (`A7-09`), `Rig2d` UI/runtime wiring (`A7-10`), `Audio` page bus/EQ/dynamics UI (`A7-11`), full Tech 3341 suite (`A7-13`), live FX hot-reload & EMAD 12.5 console (`A7-15`/`A7-16`), FBX bone count & VRM sample CTest (`A7-17`), and clean VM / signing (`M7-18`). `rig_editor.rhai` passes in release `--gui-smoke` (`p95=0.973 ms`).
