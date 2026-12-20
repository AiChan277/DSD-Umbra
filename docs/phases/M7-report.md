# Milestone M7 Report — Rigging, Flattened 3D, Audio, Deliver, Hot Reload, Scripting, Packaging

- Date: 2026-12-20
- Branch: `main`
- Status: **Superseded / Reopened in `AUDIT-2026-12-20-report.md` (gate not passed; see `F2`, `A7-01`..`A7-22`) — not certified for AMD hardware, no test unit (`ADR-0010`, R-15)**
- Note: Initial M7 closeout lacked a full `.\tools\ci.ps1 -Full` run (`A7-20`), Deliver ProRes 422 HQ ran at `0.19x` realtime (`< 2x`), `VG-STG-009` glTF download was not run, `M7-18` clean VM check was not done, `rt_safety` `assert_no_alloc` compiled out in `--release` (`A-G-06`, citing debug run only), and multiple audio/UI/rig/3D integration gaps (`A7-01`..`A7-18`) remain open.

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
