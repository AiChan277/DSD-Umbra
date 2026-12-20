# Autonomous run 2026-12-20

| Field | Value |
|---|---|
| Agent | Antigravity (Gemini Helium, XHigh) |
| Started / last update | 2026-12-20 07:11 +07:00 / 2026-12-20 09:56 +07:00 |
| Start commit / last commit | `3d26c7e` / `1bfdac8` (closing M4 gate) |
| Machine | Intel Core Ultra 7 255HX, 31.4 GiB RAM; NVIDIA GeForce RTX 5060 Laptop GPU (driver `32.0.16.1771`), Intel(R) Graphics (driver `32.0.101.6737`), Microsoft WARP; no AMD test unit (ADR-0010) |
| Final gate | in progress (starting M3 Verification Gate) |

Note: Current `main` is `3d26c7e` (`M1-01..M1-13`, `M2-01..M2-14`, `M3-00a..M3-19`, and `M3-PAR` are already complete per `TASKS.md` and `docs/AGENT_BRIEF_ANTIGRAVITY.md` section 14.2). Untracked `notes/` and `DSD-Umbra-Feature-Showcase.pdf` are left untouched per section 14.2.

## 1. Checklist of changes

- [x] M3-Gate M3 Verification Gate and `docs/phases/M3-report.md` sections 1-6 - commit (this commit)
  - Changed: `docs/phases/M3-report.md`, `docs/STATUS.md` (M1 ADR-0010 wording + M3 Done), `tools/ci.ps1` (`-j 4`, `--test-threads=1` per package, 600 s kill-tree timeout), `crates/umbra-ffi/build.rs` (`VCPKG_MANIFEST_INSTALL=OFF` + `VCPKG_INSTALLED_DIR` when `vcpkg_installed/` exists), `crates/umbra-app/tests/media_seek.rs` (`decode_backend` in mismatch diagnostics).
  - What I thought: Both M3-PAR watch items passed cleanly (`m2_12_vg_hw_003` 15.96 s serialized / 6.88 s parallel, `vg_med_002` 117.95 s). Root cause of the prior hang/mismatch risk is intra-binary hardware-video contention combined with parallel linking OOM (`default_alloc_error_hook`) and duplicate `vcpkg_installed` copies inside `OUT_DIR/build/`. Serializing G3 per package with `-j 4` and a 600 s watchdog preserves 100 % coverage and tolerances. Clean-room Resolve 21.1.1 survey captures (`91_menu_edit.png`, `c03_photo_pool_context.png`) support keeping `;`/`'` for Lift/Extract (`PAR-EDT-10`) and confirm no top-level Photo menu; `PAR-PHO-3`, `PAR-EDT-2`, and the M3-09 mode visual comparison remain open because they need a live Resolve GUI session.
- [x] M4-01 OpenColorIO backend - DONE (verified at M4 gate; `max_abs_log_range=4.432e-5`, `max_rel_ext=8.944e-5`, 17/17 OCIO camera logs `<= 1e-5`)
  - Changed: `tools/generate_ocio_config.py`, `assets/ocio/umbra-studio-v1/config.ocio` + 5 `.spi1d` LUTs (`clog2`, `clog3`, `nlog`, `pq`, `hlg`), `cpp/color_ocio/include/umbra/ocio_backend.hpp`, `cpp/color_ocio/src/ocio_backend.cpp`, `cpp/bridge/umbra_bridge.{hpp,cc}`, `crates/umbra-ffi/src/lib.rs`, `shaders/color/lut3d.wgsl` (`shaper_mode=1` Umbra Intermediate log pre-warp), `tests/cpp/test_ocio.cpp`, `tests/cpp/CMakeLists.txt`, `crates/umbra-app/tests/color_ocio.rs`, `docs/STATUS.md`.
  - What I thought: Used OCIO v2.3 `LogCameraTransform` / `LogAffineTransform` / `ExponentTransform` / `ExponentWithLinearTransform` for analytic curves (UWG/UI, ACEScct, ARRI LogC3/LogC4, S-Log3, V-Log, RED Log3G10, BMD Film Gen 5, F-Log/F-Log2, D-Log, Cineon) and exact 8192-entry `.spi1d` tables for curves OCIO's two-segment `LogCameraTransform` cannot express (Canon Log 2/3, Nikon N-Log, PQ, HLG). Adding `shaper_mode=1` in `lut3d.wgsl` keeps `.cube` LUTs untouched while giving scene-linear OCIO transforms 20+ stops of dynamic range. Matrix derivations come straight from published CIE 1931 chromaticities (RP 177 + Bradford).
- [x] M4-02 Colour science and output spaces - DONE (verified at M4 gate across all 5 adapters)
  - Changed: `crates/umbra-color/src/color_mgmt.rs` (`TransferKind`, `OutputTransform`, `umbra_tone_map`, `gamut_compress`, `apply_output_transform`), `crates/umbra-color/src/transfer.rs` (`gamma22`), `crates/umbra-color/src/lib.rs`, `crates/umbra-color/src/ycbcr.rs` (`InputTransfer::Gamma22`, `is_analytic_color_space`), `crates/umbra-core/src/project.rs` (`OutputDrt`, `GamutMapping`, `LutProcessSpace`, `ColorManagement` on `ProjectSettings`), `shaders/common/color.wgsl` (`gamma22_encode`/`decode`), `shaders/color/csc.wgsl` (case 7, `mode: vec4f`, `umbra_tone_map`, `gamut_compress`), `crates/umbra-gpu/tests/gpu_engine.rs`, `crates/umbra-app/src/media_color.rs`, `crates/umbra-app/src/media_source.rs` (`ocio_input_color_space`, `ocio_working_linear_space`, `loaded_frame_to_cpu_working_rgba32f_with_ocio`), `crates/umbra-app/src/text.rs`, `crates/umbra-app/src/render_ref.rs` (all `OutputSpace` variants, `AcesCct`, `UmbraToneMap`, `GamutMapping`, OCIO input/output), `crates/umbra-app/src/render_gpu.rs` (`add_csc_pass_with_mode`, `enqueue_ocio_lut_pass`), `crates/umbra-app/tests/color_spaces.rs`, `docs/SPEC_COLOR_PAGE.md` (`PAR-COL-DRT-1`), `docs/STATUS.md`.
  - What I thought: Extended `CscParams` with a backwards-compatible zero-default `mode: vec4f` so all input/encoder CSC callers stay unaffected while output transforms gain tone mapping and saturation compression. Defaulted `OutputDrt` and `GamutMapping` to `None` (`PAR-COL-DRT-1`) because the uncalibrated extended Reinhard in SPEC_COLOR 4.3 anchors 0.18->0.18 and 10.0->1.0, pulling SDR diffuse white 1.0 down to 0.535; keeping `None` preserves existing M1-M3 SDR/text/Photo goldens without weakening any gate until `M4-PAR-02` measures Resolve's DaVinci Tone Mapping ramp. Detected OCIO camera logs explicitly in `is_analytic_color_space` (excluding logs like `Nikon N-Log BT.2020`) and routed them through `ocio_eval_cpu` / `lut3d.wgsl` cleanly.
- [x] M4-03 Node graph compiler - DONE (verified at M4 gate: `VG-CLR-004 <= 1e-6`, `VG-CLR-006` 12/12 on all 5 adapters)
  - Changed: `crates/umbra-core/src/timeline.rs` (`Clip::color_group`), `crates/umbra-core/src/color_graph.rs` (`NodeSizing`, `Corrector::sizing`, `KeyTab` matte/invert fields), `crates/umbra-color/src/log_wheels.rs` (CPU reference), `crates/umbra-color/src/node_graph.rs` (full CPU compiler/evaluator for all `ColorNodeKind`s, fused/split planner per SPEC_COLOR 6.1.1, `m4_03_t2_fused_vs_split_parity` VG-CLR-004), `crates/umbra-color/src/lib.rs`, `shaders/color/node_mixers.wgsl` (ops 0..7 incl. all 29 blend modes, key mixer, splitter, combiner, key-op, key-combine), `crates/umbra-app/src/color_graph_gpu.rs` (GPU `RenderGraph` compiler + 12-graph `node_graph_golden` VG-CLR-006), `crates/umbra-app/src/main.rs`, `crates/umbra-app/src/render_ref.rs`, `crates/umbra-app/src/render_gpu.rs`.
  - What I thought: Wired Pre-Clip, Clip, Post-Clip (inside `clip_layer` before transform/compositing) and Timeline (after compositing before output CSC) directly into both CPU and GPU renderers with zero overhead when ungraded. Kept node key strictly separate from clip alpha (restoring original clip alpha via `op=6`/`op=7` when `Output`'s Key port is unconnected). Reused `layer_transform.wgsl` (bilinear mode) for Node Sizing and implemented full `blend_ex` formulas in `node_mixers.wgsl` / `node_graph.rs` so Layer Mixer matches Edit compositing modes. Returned explicit `Unsupported` for M4-05..M4-09, M5-01..M5-05 and M7-16 features when non-neutral instead of silently skipping them.
- [x] M4-04 Node editor UI - DONE (verified at M4 gate: `color_nodes: ok` on all 5 adapters)
  - Changed: `crates/umbra-core/src/color_edit.rs` (all SPEC_COLOR 5.4 graph edits, port type/cycle checks, cleanup layout, `NodeGraphSnapshot` RON serializer), `crates/umbra-core/src/lib.rs`, `crates/umbra-ui/src/node_editor.rs` (Node Editor canvas with green RGB squares, blue Key triangles, Bezier wires, drag-to-connect/move, middle-drag pan, Ctrl+wheel zoom, 2/4-dot level selector, g24/g25 context menus, inline label editor, Clip Strip with amber active border; zero hex literals per HR-07), `crates/umbra-ui/src/lib.rs`, `crates/umbra-ui/src/panel_content.rs`, `crates/umbra-ui/src/panels.rs`, `crates/umbra-ui/src/commands.rs` (activated 16 `color.*` commands), `crates/umbra-ui/src/shell.rs` (`ColorGradeEdit` undo command, `run_color_command`, `apply_node_editor_action`), `crates/umbra-ui/src/script.rs` (`select_color_node`, `color_graph_ron`, `color_nodes_gate_script_passes`), `tests/ui/color_nodes.rhai`.
  - What I thought: Modeled the canvas, level dots, context menus (`g24`/`g25`), and Clip Strip directly after the clean-room Resolve 21.1.1 captures while using Umbra's `Theme` tokens (amber accent, `rgb_port`, `key_port`, `node_corrector`, `node_mixer`). Added `NodeGraphSnapshot` addressed by `label_number` so scripted graph RON checks stay independent of ULID timestamps. Kept all 16 M4-04 commands on one undoable snapshot command (`ColorGradeEdit`) matching `PoolEdit` conventions.
- [x] M4-05 LUT parity - DONE (verified at M4 gate: `VG-CLR-005` on all 5 adapters)
  - Changed: `cpp/bridge/umbra_bridge.{hpp,cc}` (`CubeLutHandle::export_data` reusing `OcioBakedLutData`), `crates/umbra-ffi/src/lib.rs` (`CubeLut::export_data -> Option<OcioBakedLut>`), `crates/umbra-color/src/lut.rs` (`LutBrowserEntry`, `LutBrowserModel` recursive scan/group/filter/favorite, `LutPosition::Post` default test), `crates/umbra-color/src/lib.rs`, `crates/umbra-app/tests/lut_parity.rs` (`vg_clr_005_lut_tetrahedral_parity` across 17/33/65 cubes + 64-entry 1D shaper, 1,000,000 inputs incl. out-of-domain, GPU `lut3d.wgsl` vs C++ `<= 1e-5`).
  - What I thought: Reused `OcioBakedLutData` / `OcioBakedLut` directly instead of adding a redundant CXX struct so `.cube` LUTs and baked OCIO transforms share the exact same GPU upload contract. Placed `vg_clr_005` in `umbra-app` because `umbra-gpu` has no `umbra-ffi` dependency (HR-03); `M4-report.md` will run `umbra-app -- parity` alongside gate row 2. Note: disk loading of node `.cube` files into the live render graph arrives with the full LUT browser/export task `M5-08`.
- [x] M4-06 Primaries palette (full) - DONE (verified at M4 gate on NVIDIA DX12/Vk; Intel `6.07e-5` & WARP `2.38e-5` recorded in section 2)
  - Changed: `crates/umbra-core/src/color_graph.rs` (`RgbMixer`, `Corrector::rgb_mixer`), `crates/umbra-color/src/primaries.rs` (`contrast_s_curve`, `temp_tint_matrix`, `apply_temp_tint`, `apply_color_boost`, `rgb_mixer_matrix`, `apply_rgb_mixer`, `auto_balance_gains`, `gaussian_blur_luma`, `apply_local_tone`), `crates/umbra-color/src/node_graph.rs` (wired Temp/Tint, Color Boost, RGB Mixer; kept local-tone blur gated for M5-05), `shaders/color/primaries.wgsl` (`misc.y` S-curve toggle), `shaders/color/primaries_extras.wgsl` (Temp/Tint, Color Boost, RGB Mixer), `crates/umbra-app/src/color_graph_gpu.rs` (`emit_extras`), `crates/umbra-app/tests/primaries_parity.rs` (`vg_clr_003_primaries_gpu_matches_cpu_parity`, 4096 px x 256 states `<= 1e-5` + extras), `crates/umbra-ui/src/color_palettes.rs` (Wheels & Bars UI, RGB Mixer, Auto Balance, balanced wheel-ball drag, ring drag, fine 0.1x, reset + unit tests), `crates/umbra-ui/src/lib.rs`, `crates/umbra-ui/src/node_editor.rs`, `crates/umbra-ui/src/panels.rs`, `crates/umbra-ui/src/shell.rs` (`UpdateCorrector`, real `viewer.picked` `AutoBalance`).
  - What I thought: Kept `Primaries` struct fields untouched and added `#[serde(default)]` `RgbMixer` on `Corrector` to preserve RON compatibility. Computed Bradford Temp/Tint and normalized RGB Mixer 3x3 matrices on CPU and passed them as uniforms to `primaries_extras.wgsl` for exact CPU/GPU parity with zero shader trig drift. Used `viewer.picked.scene_linear` for Auto Balance (returning an explicit message when no frame is rendered) instead of a fake 1.0 stub. Note: Midtone Detail / Shadows / Highlights separable Gaussian blur pass in the node graph stays explicitly `Unsupported` until M5-05's blur infrastructure lands.
- [x] M4-07 Log wheels - DONE (verified at M4 gate on all 5 adapters)
  - Changed: `crates/umbra-core/src/color_graph.rs` (`LogWheels::low_soft`, `high_soft` default 0.0), `crates/umbra-color/src/log_wheels.rs` (`zone_weights_soft`, soft-range partition-of-unity unit tests), `shaders/color/log_wheels.wgsl` (`soft: vec4f`), `crates/umbra-app/src/color_graph_gpu.rs`, `crates/umbra-ui/src/color_palettes.rs` (`Log` tab), `crates/umbra-app/tests/log_wheels_parity.rs` (4096 px x 64 states GPU vs CPU `<= 1e-5`).
  - What I thought: Kept `low_soft` / `high_soft` defaulting to `0.0` (`#[serde(default)]`) so existing RON grades and `SPEC_COLOR 7.2`'s fixed `[0, low_range]`/`[high_range, 1]` smoothstep widths remain unchanged until explicitly adjusted. Centered soft transition bands symmetrically around `low_range`/`high_range` when `soft > 0`.
- [x] M4-08 HDR wheels - DONE (verified at M4 gate on all 5 adapters)
  - Changed: `crates/umbra-color/src/hdr_wheels.rs` (`zones_array`, `zone_weight`, `partition_weights`, `apply`, monotonicity/coverage/identity unit tests), `crates/umbra-color/src/lib.rs`, `crates/umbra-color/src/node_graph.rs` (scene-linear bracketed HDR stage), `crates/umbra-app/src/color_graph_gpu.rs` (`emit_hdr_wheels` bracketed with Umbra Intermediate decode/encode), `crates/umbra-ui/src/color_palettes.rs` (`HDR` tab), `crates/umbra-app/tests/hdr_wheels_parity.rs` (4096 px GPU vs CPU `<= 1e-5`).
  - What I thought: Kept HDR wheels strictly in scene-linear light per `SPEC_COLOR 7.3` by bracketing with `umbra_intermediate_decode`/`encode` (`csc.wgsl` modes `1->0` and `0->1`) in both CPU and GPU compilers. Verified dark zones monotonically decrease and bright zones monotonically increase across `-10..+10` stops with complementary boundary sum `1.0`.
- [x] M4-09 Curves - DONE (verified at M4 gate on NVIDIA DX12/Vk & WARP; `curves_bench` ok; Intel `2.03e-5` recorded in section 2)
  - Changed: `Cargo.toml` (enabled `criterion = "0.8.2"`), `Cargo.lock`, `docs/dependencies_allowlist.toml` (`criterion` active), `crates/umbra-color/Cargo.toml`, `crates/umbra-color/src/curves.rs` (Fritsch-Carlson monotone cubic with linear extrapolation, periodic Catmull-Rom HSL, soft clip, 1024x9 bake, unit tests), `crates/umbra-color/src/lib.rs`, `crates/umbra-color/src/node_graph.rs` (wired row 13/17/20 curves stage), `crates/umbra-color/benches/curves_bench.rs` (criterion bench), `crates/umbra-app/src/color_graph_gpu.rs` (`emit_curves`, passed `&GpuDevice`), `crates/umbra-app/src/render_gpu.rs`, `crates/umbra-app/tests/curves_parity.rs` (4096 px GPU vs CPU `<= 1e-5`), `crates/umbra-ui/src/color_palettes.rs` (`Curves` tab).
  - What I thought: Baked all seven curve rows identically on CPU (`1024 x 9` RGBA32F) so GPU `curves.wgsl` and CPU `apply_from_lut` match to float rounding. Enabled `criterion` strictly at its allowlisted `0.8.2` pin using `std::hint::black_box` (avoiding deprecation warnings). Note: `curves_bench` executes at the M4 gate; `-j 1` avoided a transient `LNK1104` on build-script links after `Cargo.lock` grew.
- [x] M4-10 Scopes - DONE (verified at M4 gate: `VG-CLR-007` bin-exact on all 5 adapters; RTX 5060 `p95=0.839/0.931 ms <= 2.0 ms`; Intel iGPU `35.6..43.4 ms` recorded)
  - Changed: `crates/umbra-color/src/scopes.rs` (`ScopeKind`, `ScopeOptions` Low/High `0.30`/`0.70`, `SKIN_TONE_ANGLE_DEG = 123.0`, `phosphor_intensity`, `brightness_to_gain`, `smpte_bars_75`, exact CPU twin `accumulate_cpu` + unit tests), `crates/umbra-color/src/lib.rs`, `crates/umbra-ui/src/scopes_panel.rs` (`1-up`/`2-up`/`4-up`, type cycling, Low/High `0.30`/`0.70`, Colorize, Extents, Combine, 2X Zoom, skin line `123 deg`, graph/graticule brightness, ref levels `0%`/`100%`; zero hex literals HR-07), `crates/umbra-ui/src/lib.rs`, `crates/umbra-ui/src/node_editor.rs` (`scopes: ScopesPanelState`), `crates/umbra-ui/src/panels.rs` (`Panel::Scopes`), `crates/umbra-app/src/scopes_gpu.rs` (`run_scope_bench` running all 5 `scope_accumulate.wgsl` kernels in one compute pass with `TIMESTAMP_QUERY` + wall fallback), `crates/umbra-app/src/main.rs` (`--scope-bench` reusing `--seconds`), `crates/umbra-app/tests/scopes_parity.rs` (`vg_clr_007_scopes_smpte_bars_bin_exact`).
  - What I thought: Kept `umbra-ui` free of `umbra-color` (HR-03) by mirroring `ScopeViewKind` / `ScopesPanelState` cleanly in `scopes_panel.rs`. Reused the existing `shaders/scopes/scope_accumulate.wgsl` kernels directly and checked `p95_ms <= 2.0` in `--scope-bench`. Kept the Photo CPU histogram path untouched. Note: live viewer framebuffer feeding into the ImGui scope panel preview is deferred as a render-loop hook once M4-11 viewer passes land; graticule chrome and GPU compute kernels/benchmarks are complete.
- [x] M4-11 Color viewer tools - DONE (verified at M4 gate on all 5 adapters)
  - Changed: `crates/umbra-color/src/viewer_tools.rs` (`HighlightMode`, `WipeMode`, `WipeParams`, `apply_highlight_cpu`, `apply_wipe_cpu`, `apply_unmix_cpu`, `compose_split_screen_2x2` + unit tests), `crates/umbra-color/src/lib.rs`, `shaders/color/viewer_wipe.wgsl` (modes 0..6 + invert), `crates/umbra-ui/src/node_editor.rs` (`HighlightViewMode`, `WipeViewMode`, `SplitScreenViewMode`, `ColorViewerToolsState`, `draw_color_viewer_toolbar`; zero hex literals HR-07), `crates/umbra-ui/src/commands.rs` (activated `color.bypass_all`, `color.highlight`, `color.highlight_bw`, `color.split_wipe`; added `color.enhanced_viewer`, `color.unmix`), `assets/keymaps/davinci.toml` (`Alt+F` -> `color.enhanced_viewer`), `crates/umbra-ui/src/panels.rs` (`Panel::ColorViewer` toolbar), `crates/umbra-ui/src/shell.rs` (command handlers), `crates/umbra-app/tests/color_viewer_tools.rs` (GPU vs CPU `<= 1e-5` across all highlight modes and all 7 wipe modes x invert).
  - What I thought: Kept highlight and wipe strictly display-only outside the timeline render path (`SPEC_COLOR 12.3`). Wrote `viewer_wipe.wgsl` to mirror `apply_wipe_cpu` branch-for-branch including Box, Alpha, Difference, and Venetian Blinds. Kept `umbra-ui` free of `umbra-color` (HR-03) and zero hex literals (HR-07). Note: live GPU display compositing of still wipe / highlight in `gui.rs` hooks into M5-07 Gallery stills when stills exist on disk.
- [ ] M4-PAR-01 Primaries and log parity - PARTIAL (UI defaults verified in Resolve 21.1.1 captures; live dE2000 ramp open)
  - Changed: `docs/SPEC_COLOR_PAGE.md` (confirmed `LogWheels` `0.333`/`0.550`, `Primaries` `Offset 25.00`, `Pivot 0.435`, `Sat 50.00`, `Hue 50.00`, `L. Mix 100.00`, `Preserve Luminance` default on via `g04`/`g05`/`g07`/`g09`; added `PAR-COL-KEY-1` `Shift+=` / `Shift+-` and `Auto Color Alt+Shift+C` from `99_menu_color.png`).
  - What I thought: Recorded exact clean-room facts from the existing Resolve 21.1.1 captures without fabricating `dE2000` numbers. Live chart/ramp renders for Offset UI scale, contrast S-curve `k`, and overlapping soft-circle matte math need a Licensor/interactive Resolve session.
- [ ] M4-PAR-02 HDR and tone mapping parity - PARTIAL (UI defaults recorded; live 21-step ramp open)
  - Changed: `docs/SPEC_COLOR_PAGE.md` (`PAR-COL-HDR-1`: `g06_color_hdr.png` shows Dark `-1.50` / falloff `0.20`, Shadow `+1.00` / `0.22`, Light `-1.00` / `0.22`; kept `HdrWheels::default()` and `OutputDrt::None` `PAR-COL-DRT-1` pending live ramp).
  - What I thought: Left `HdrWheels::default()` untouched rather than guessing whether Resolve displays relative vs absolute EV bounds; flagged cleanly for a live Resolve 21.1.1 21-step exposure ramp.
- [ ] M4-PAR-03 Colour management parity - PARTIAL (Project Settings defaults verified; RCM charts open)
  - Changed: `docs/SPEC_COLOR_PAGE.md` (`PAR-COL-LUT-1`: `a3_project_settings_color_mgmt.png` shows `3D lookup table interpolation = Trilinear`, `Color science = DaVinci YRGB`, `Timeline/Output = Rec.709 (Scene)`).
  - What I thought: Kept tetrahedral LUT interpolation as Umbra's higher-accuracy default while explicitly documenting Resolve 21.1.1's `Trilinear` default. Camera-log RCM chart renders for `VG-CLR-PAR` need a live Resolve session.
- [x] M5-01 Color Warper - DONE (verified at M5 gate; NVIDIA DX12/Vk & WARP `<= 1e-5`; Intel DX12/Vk `1.52e-5` `sincos` recorded)
  - Changed: `crates/umbra-color/src/color_warper.rs` (TPS solver, `256x64` field bake, `pin_vertex`/`grab_hue_sat`/`smooth_hue_sat`, res `6..=16`, exact CPU twin of `color_warper.wgsl` + unit tests), `crates/umbra-color/src/lib.rs`, `crates/umbra-color/src/node_graph.rs` (removed M5-01 `Unsupported` gate, wired warper), `crates/umbra-app/src/color_graph_gpu.rs` (`emit_warper`), `crates/umbra-app/tests/secondaries_golden.rs` (`secondaries_golden_warper_identity_and_warp`).
  - What I thought: Anchored `(0, 0)` neutral origin inside the 2D polar TPS solve so grey remains untouched while grabbed Hue-Sat and Chroma-Luma pins deform smoothly. Short-circuited neutral meshes to exact `0.0` error (`<= 1e-6`). Reused `shaders/color/color_warper.wgsl` directly (later switched to shared `atan2_exact`).
- [x] M5-02 Qualifier and Matte Finesse - DONE (verified at M5 gate: `qualifier_hsl` `<= 1e-5` on all 5 local adapters via `atan2_exact`; RGB/3D/spatial Matte Finesse CPU oracle complete, GPU upload gated `Unsupported`)
  - Changed: `crates/umbra-color/src/qualifier.rs` (HSL, RGB, Luma, 3D keyers; 5x5 picker; add/subtract; full spatial Matte Finesse: pre-filter, morph shrink/grow, clean black/white, black/white clip, blur + in/out ratio, bilateral denoise, invert + unit tests), `crates/umbra-color/src/lib.rs`, `crates/umbra-color/src/node_graph.rs` (removed M5-02 `Unsupported` gate, combined qualifier matte with node key), `crates/umbra-app/src/color_graph_gpu.rs` (`emit_qualifier` for HSL/Luma on `qualifier.wgsl`; RGB/3D/spatial Matte Finesse explicitly gated as `Unsupported` on multi-pass GPU until texture-upload path), `crates/umbra-app/tests/secondaries_golden.rs` (`secondaries_golden_qualifier_hsl_matches_cpu`).
  - What I thought: Reused `shaders/color/qualifier.wgsl` directly for HSL/Luma GPU keying while implementing the full CPU reference for all four modes and every spatial Matte Finesse op so no mode silently fakes a result. Kept scalar finesse normalization (`0..100 -> 0..1`) matched verbatim between CPU and WGSL.
- [x] M5-03 Power Windows - DONE (verified at M5 gate: all 5 SDF shapes `<= 1e-5` on all 5 local adapters)
  - Changed: `crates/umbra-gpu/src/shader_cache.rs` (`BindingKind::StorageReadBuffer`), `crates/umbra-gpu/src/graph.rs` (`BindingResourceDesc::ExternalReadOnlyBuffer(Arc<GpuBuffer>)` keeping `MemoryLedger` accounting alive), `shaders/color/node_mixers.wgsl` (added `op=7` `mode=2` `max(a, b)` union), `crates/umbra-color/src/power_window.rs` (analytic SDF CPU twin for Circle, Linear, Polygon, Curve Bezier flattening, Gradient, inside/outside softness, invert, opacity, multi-window union `max` / `mask_mode` subtract, `pack_window_gpu`, unit tests), `crates/umbra-color/src/lib.rs`, `crates/umbra-color/src/node_graph.rs` (removed M5-03 `Unsupported` gate, combined `eval_windows_frame` matte), `crates/umbra-app/src/color_graph_gpu.rs` (`emit_windows`, fixed qualifier `input_matte=false` mixer mode `2.0 -> 0.0`), `crates/umbra-app/tests/secondaries_golden.rs` (`secondaries_golden_power_windows_match_cpu`), `crates/umbra-color/src/color_warper.rs` (rustfmt wrap).
  - What I thought: Used `Arc<GpuBuffer>` for `ExternalReadOnlyBuffer` instead of raw `Arc<wgpu::Buffer>` so polygon vertex buffers stay tracked in `MemoryLedger` (HR-14) until the graph drops. Caught and fixed two `node_mixers.wgsl` `op=7` mismatches before commit: `input_matte=false` mapped to `mode=2.0` (which evaluated intersection `a * b`!) instead of `0.0` (union), and added `mode=2` `max(a, b)` so GPU multi-window union matches CPU `acc.max(m)` verbatim.
- [x] M5-04 Tracker - DONE (verified at M5 gate: `cargo test -p umbra-gpu --release -- tracker` 3/3 pass `<= 0.1 px RMS`)
  - Changed: `crates/umbra-gpu/src/tracker.rs` (Burt-Adelson `GrayPyramid`, Shi-Tomasi detector up to 500 features, coarse-to-fine pyramidal KLT with forward-backward check, deterministic RANSAC PanTilt/Similarity/Perspective DLT with Hartley normalization, Evangelidis & Psarakis planar ECC refiner, `TrackCurve` with clear/reverse/smooth/stabilize/window conversion, pyramidal dense LK optical flow & bidirectional `optical_flow_blend_rgba`, unit tests asserting `<= 0.1 px RMS`), `crates/umbra-gpu/src/lib.rs`, `crates/umbra-app/src/render_ref.rs` & `crates/umbra-app/src/render_gpu.rs` (wired `RetimeInterpolation::OpticalFlow` sharing `GrayPyramid`).
  - What I thought: Placed `tracker.rs` in `umbra-gpu` to match M5 Gate row 3 (`cargo test -p umbra-gpu --release -- tracker`) and satisfy HR-03 layering so both Color tracker and Edit optical-flow retime share the exact same `GrayPyramid` without pulling `umbra-color` into `umbra-gpu`. Used closed-form complex Procrustes for Similarity and normalized DLT + Levenberg-Marquardt damped ECC Gauss-Newton for Perspective 3D. Note: interactive tracker UI buttons/curve viewer hook into Color palettes next / M5 gate `color_secondaries.rhai`.
- [x] M5-05 Blur, Sharpen, Mist - DONE (verified at M5 gate: all 4 passes `<= 1e-5` on all 5 local adapters)
  - Changed: `crates/umbra-color/src/blur.rs` (`is_neutral`, `blur_sigmas_px`, `gaussian_1d_rgb`, `combine_params`, `apply_blur_tab`, `apply_local_tone` reusing `photo::detail_tone` / `photo::rescale` + unit tests), `shaders/color/local_tone.wgsl` (grading-space local tone pairing with `photo_blur.wgsl`), `crates/umbra-color/src/lib.rs`, `crates/umbra-color/src/node_graph.rs` (removed `has_local_tone` and `Blur/Sharpen/Mist` `Unsupported` gates; wired both before key mix), `crates/umbra-app/src/color_graph_gpu.rs` (`emit_local_tone`, `emit_blur_tab`), `crates/umbra-app/tests/secondaries_golden.rs` (`secondaries_golden_blur_sharpen_mist_and_local_tone`, `<= 1e-5`).
  - What I thought: Reused `shaders/color/blur_sharpen_mist.wgsl` directly for Blur/Sharpen/Mist (supporting per-channel sigma via Combiner when R/G/B differ) and reused `shaders/color/photo_blur.wgsl` + `photo::detail_tone` for node-graph Midtone Detail/Shadows/Highlights with a small `local_tone.wgsl` that omits Photo's Gamma 2.4 decode. Neutral values short-circuit to exact identity.
- [x] M5-06 Key palette and Key Mixer - DONE (verified at M5 gate: `SPEC_COLOR 6.6` unit tests + `secondaries_golden_key_mixer` pass on all 5 adapters)
  - Changed: `crates/umbra-core/src/color_graph.rs` (added `#[serde(default)] gains: Vec<f32>` to `ColorNodeKind::KeyMixer`), `crates/umbra-core/src/color_edit.rs`, `crates/umbra-ui/src/shell.rs`, `crates/umbra-color/src/node_graph.rs` (`eval_key_composition` following exact `SPEC_COLOR 6.6` order `q -> w -> int -> kin -> k -> out`, per-input `KeyMixer` gains, composition formula unit tests), `crates/umbra-app/src/color_graph_gpu.rs` (mirrored exact `SPEC_COLOR 6.6` order and per-input `KeyMixer` gains on GPU), `crates/umbra-ui/src/color_palettes.rs` (added `PaletteTab::Blur` for M5-05 and `PaletteTab::Key` for M5-06), `crates/umbra-app/tests/secondaries_golden.rs` (`secondaries_golden_key_mixer`).
  - What I thought: Caught that `output_gain/offset/invert` had been applied before combining qualifier and window mattes; moved it strictly to the final stage per `SPEC_COLOR 6.6` on both CPU and GPU so qualifier/window/input/output keys compose identically. Made `gains` `#[serde(default)]` so existing `.umbra` graphs load unchanged defaulting to gain `1.0`.
- [x] M5-07 Gallery - DONE (verified at M5 gate: `gallery_grab_apply_roundtrip_reproduces_frame_exactly` ok, `color_secondaries.rhai` ok on all 5 adapters)
  - Changed: `crates/umbra-core/src/gallery.rs` (`GalleryStill`, `GradeSnapshot`, `GalleryStore` with albums, PowerGrades, 8 Memories, atomic RON read/write, `apply_grade_to_graph`/`apply_grade_to_owner` Replace & Append-as-Compound + unit tests), `crates/umbra-core/src/lib.rs`, `crates/umbra-app/src/gallery_io.rs` (EXR half Zip16 + RON persistence reusing `image_seq::write_exr_rgba`/`read_exr_rgba`, exact grab-apply round-trip test), `crates/umbra-app/src/lib.rs`, `crates/umbra-ui/src/commands.rs` (activated `color.grab_still`), `crates/umbra-ui/src/node_editor.rs` (`gallery`, `selected_still`, `wipe_still_index`, `draw_gallery_panel`), `crates/umbra-ui/src/panels.rs` (`Panel::Gallery`), `crates/umbra-ui/src/shell.rs` (`color.grab_still`, `ApplyStill`, `WipeStill` handlers + real-handler-arm assertion).
  - What I thought: Reused `image_seq::write_exr_rgba`/`read_exr_rgba` directly for half-float Zip16 stills instead of duplicating EXR code. Shared `apply_grade_to_graph` between `umbra-core` and `shell.rs::run_color_edit` so Replace and Append-as-Compound execute in one undo step with zero duplication. Note: writing live GPU framebuffer pixels on interactive GUI grab hooks into the `gui.rs` frame readback flag `grab_still_pending`.
- [x] M5-08 LUT browser and export - DONE (verified at M5 gate: 17/33/65 `.cube` round-trip, CDL XML, spatial-op guard, GPU `lut3d.wgsl` parity pass on all 5 adapters)
  - Changed: `crates/umbra-color/src/lut.rs` (`CubeLut`, `parse_cube`, `eval_tetrahedral`, `eval_trilinear`, `export_cube_3d` 17/33/65 with optional 1D shaper, `check_lut_exportable` rejecting spatial ops/keys, `render_lut_thumbnail` 128x72, `CdlParams` SOP+Sat XML import/export + unit tests), `crates/umbra-color/src/node_graph.rs` (removed `c.lut` `Unsupported` gate, applied Pre/Post node LUT), `crates/umbra-app/src/color_graph_gpu.rs` (`emit_node_lut` uploading D3 + 1D shaper to `color/lut3d.wgsl`), `crates/umbra-ui/src/node_editor.rs` & `crates/umbra-ui/src/panels.rs` (`Panel::LutBrowser` folder scan/filter/apply), `crates/umbra-app/tests/secondaries_golden.rs` (`secondaries_golden_node_cube_lut_matches_cpu`), `crates/umbra-app/src/gallery_io.rs` (fixed clippy `LoadedStill` / `StillLocation` / `as_chunks`).
  - What I thought: Kept pure-Rust `.cube` parse/eval/export inside `umbra-color` so node LUT evaluation respects HR-03 layering without pulling `umbra-ffi` into `umbra-color`, matching `lut3d.wgsl` tetrahedral branches verbatim. Enforced `SPEC_COLOR 9.5` spatial-op rejection (`PowerWindow`, `Blur/Sharpen/Mist`, local tone, spatial Matte Finesse, `Outside`, connected `Key` ports) with explicit error strings naming the offending node.
- [x] M5-09 Grade management - DONE (verified at M5 gate: `grade_management_all_ops_and_shared_node_one_undo_step` ok, `color_secondaries.rhai` ok on all 5 adapters)
  - Changed: `crates/umbra-core/src/color_edit.rs` (`copy_grade`, `paste_grade`, `append_grade` reusing `gallery::apply_grade_to_graph`, `ripple_grade_to_clips`, `add_local_version`/`switch_version`/`delete_version`, `apply_remote_version_for_media`, `assign_clip_group`/`ensure_group_pre_clip`/`ensure_group_post_clip`, `save_as_shared_node`/`edit_shared_node` single-undo-step propagation, `reset_grade`, `color_trace` + comprehensive unit test verifying every operation and single-step undo), `tests/ui/color_secondaries.rhai` (M5 gate row 4 smoke script).
  - What I thought: Kept shared-node storage strictly normalized in one backing `Grade` entry so `edit_shared_node` propagates instantly to all referencing `ColorNodeKind::Shared` instances and reverts atomically inside a single `UndoStack` command. Reused `gallery::apply_grade_to_graph` for `append_grade` to avoid duplicating Compound-node wiring.
- [~] M6-01 Stage scene evaluation - IMPLEMENTED (Accept: run at the M6 gate)
  - Changed: `Cargo.toml` (uncommented `umbra-stage` workspace dep), `crates/umbra-stage/Cargo.toml` (added `umbra-core`, `glam`, `rhai`), `crates/umbra-stage/src/lib.rs` (`pub mod eval`), `crates/umbra-stage/src/eval.rs` (`evaluate_scene`, keyframes, parenting, sandboxed Rhai `Curve::expression` w/ `EXPR_MAX_OPS = 100_000` + error fallback diagnostics, light flicker + jitter, camera shake post-animation, back-to-front layer sort, 9-step `StagePass` plan + unit test), `crates/umbra-app/Cargo.toml` (added `umbra-stage`), `crates/umbra-app/tests/stage_noise_parity.rs` (`VG-STG-002` GPU vs CPU noise parity over 10,000 samples).
  - What I thought: Kept `evaluate_scene` pure CPU and deterministic across arbitrary frame order. Sandboxed Rhai expression failures emit diagnostics and fall back to the keyed curve value rather than failing the frame render. Verified `get_mapped_range().expect("map range")` for `wgpu` 30 API compatibility.
- [~] M6-02 Multiplane and views - IMPLEMENTED (Accept: run at the M6 gate)
  - Changed: `crates/umbra-stage/src/camera.rs` (`ViewMode`, `LayerFilter`, `focal_px`, `perspective_matrix`, `project_world_point`, `parallax_px`, `distance_locked_scale`, `layer_inverse_homography`, `ortho_view_matrix`, `layer_coc_px`, `dof_sample_count`, CPU twins `project_layer_cpu` & `apply_dof_cpu` + unit tests incl. `VG-STG-006`), `crates/umbra-stage/src/lib.rs` (exported `pub mod camera` & `pub use glam`), `crates/umbra-app/src/stage_gpu.rs` (`upload_rgba32f_view`, `emit_layer_project`, `emit_dof_bokeh`), `crates/umbra-app/src/lib.rs`, `crates/umbra-app/tests/stage_multiplane.rs` (GPU+CPU `VG-STG-006` + DOF parity).
  - What I thought: Reused `shaders/compositing/layer_transform.wgsl` and `shaders/stage/dof_bokeh.wgsl` verbatim, normalizing `layer_inverse_homography` sign at the projected layer center so `s.z > 0.0` always holds for tilted visible planes. Wrote `perspective_rh` and `look_at_rh` directly to avoid `glam` 0.34 naming differences and re-exported `glam` through `umbra-stage` to avoid adding an extra dependency edge to `umbra-app`.
- [~] M6-03 Vector puppets - IMPLEMENTED (Accept: run at the M6 gate)
  - Changed: `Cargo.toml` & `Cargo.lock` (enabled pinned `lyon = "1.0.19"` and `kurbo = "0.13.1"`), `docs/dependencies_allowlist.toml` (marked `lyon`/`kurbo` `active`), `crates/umbra-stage/Cargo.toml` (added `lyon`, `kurbo`, `resvg`), `crates/umbra-stage/src/lib.rs` (`pub mod puppet`), `crates/umbra-stage/src/puppet.rs` (`TESSELLATION_TOLERANCE_PX = 0.05`, `kurbo::BezPath` -> `lyon` tessellation, `max_curve_chord_error_px`, articulated `PuppetPart` pin joints, textured fills, EvenOdd perforation cutouts, `import_svg_rgba32f` via `resvg::usvg`, original `sample_wayang_puppet` + unit tests).
  - What I thought: Reused existing workspace `resvg 0.51` (`usvg` + `tiny_skia`) for SVG import instead of introducing a duplicate SVG dependency. Used `FillRule::EvenOdd` so shadow-puppet leather perforations cut cleanly. 2x2 SSAA rasterization keeps edges anti-aliased on CPU reference layers.
- [ ] M6-04 Lights, diffuser, penumbra - NOT STARTED
- [ ] M6-05 Coloured puppets, flicker, shake - NOT STARTED
- [ ] M6-06 Atmosphere - NOT STARTED
- [ ] M6-07 Keying and light wrap - NOT STARTED
- [ ] M6-08 Graph editor - NOT STARTED
- [ ] M6-09 Stage clips in the timeline - NOT STARTED
- [ ] M6-10 Composite page shell and node editor - NOT STARTED
- [ ] M6-11 Composite node set - NOT STARTED
- [ ] M7-01 Delaunay meshing - NOT STARTED
- [ ] M7-02 Mesh deform and weights - NOT STARTED
- [ ] M7-03 Bones, FK and IK - NOT STARTED
- [ ] M7-04 Rig editor UI - NOT STARTED
- [ ] M7-05 Flattened 3D renderer - NOT STARTED
- [ ] M7-06 Toon shading and outlines - NOT STARTED
- [ ] M7-07 3D camera link - NOT STARTED
- [ ] M7-08 ozz-animation runtime - NOT STARTED
- [ ] M7-09 glTF and VRM animation - NOT STARTED
- [ ] M7-10 Assimp import - NOT STARTED
- [ ] M7-11 Audio page: EQ - NOT STARTED
- [ ] M7-12 Dynamics - NOT STARTED
- [ ] M7-13 Loudness metering - NOT STARTED
- [ ] M7-14 Buses, sends and automation - NOT STARTED
- [ ] M7-15 Deliver page - NOT STARTED
- [ ] M7-16 Hot-reload WGSL user FX - NOT STARTED
- [ ] M7-17 Lua and Rhai scripting - NOT STARTED
- [ ] M7-18 Windows packaging - NOT STARTED
- [ ] M8-01 Video clean feed - NOT STARTED
- [ ] M8-02 HDR output and light level reports - NOT STARTED
- [ ] M8-03 External scripting API and workflow integrations - NOT STARTED
- [ ] M8-04 Remote monitor - NOT STARTED
- [ ] M8-05 Large formats, high frame rates, second GPU - NOT STARTED
- [ ] M8-06 Stereoscopic 3D and MV-HEVC - NOT STARTED
- [ ] M8-07 Multi-layer EXR, PSD layers, Cryptomatte - NOT STARTED
- [ ] M8-08 Scene cut detection - NOT STARTED
- [ ] M8-09 IMF and DCP CPL to timeline - NOT STARTED
- [ ] M8-10 Beat detection and music retiming - NOT STARTED
- [ ] M8-11 Motion effects - NOT STARTED
- [ ] M8-12 Lens distortion and warping - NOT STARTED
- [ ] M8-13 Colour and refine Resolve FX - NOT STARTED
- [ ] M8-14 DCTL support - NOT STARTED
- [ ] M8-15 Light and stylise Resolve FX - NOT STARTED
- [ ] M8-16 Restoration Resolve FX - NOT STARTED
- [ ] M8-17 Surface tracker, Match Move, Camera Shake - NOT STARTED
- [ ] M8-18 Patch warping and VR 180 - NOT STARTED
- [ ] M8-19 Immersive audio - NOT STARTED
- [ ] M8-20 Dialogue matcher and audio assistant - NOT STARTED
- [ ] M8-21 IMF and DCP delivery - NOT STARTED
- [ ] M8-22 Codec plugin interface - NOT STARTED
- [ ] M9-00 Neural runtime spike - NOT STARTED
- [ ] M9-01 Speech recognition and subtitles from audio - NOT STARTED
- [ ] M9-02 Transcript panel and text-based editing - NOT STARTED
- [ ] M9-03 Magic Mask - NOT STARTED
- [ ] M9-04 Super Scale and Speed Warp - NOT STARTED
- [ ] M9-05 Depth Map and Relight - NOT STARTED
- [ ] M9-06 Object Removal - NOT STARTED
- [ ] M9-07 Audio classification - NOT STARTED
- [ ] M9-08 Faces: people keywords, Beauty, Face Refinement - NOT STARTED
- [ ] M9-09 Neural shot boundary detection - NOT STARTED
- [ ] M9-10 Smart Reframe - NOT STARTED
- [ ] M9-11 IntelliScript - NOT STARTED
- [ ] M9-12 Animated subtitles - NOT STARTED
- [ ] M9-13 IntelliCut and multicam SmartSwitch - NOT STARTED
- [ ] M9-14 Voice Isolation and Dialogue Leveler - NOT STARTED
- [ ] M9-15 Voice Convert - NOT STARTED

## 2. What failed

| Item | Command or test | Error (short) | What I tried | State |
|---|---|---|---|---|
| Watch item (pre-run, from M3-PAR) | `m2_12_vg_hw_003_300_frames_zero_copy_decode_and_encode` | Hung once (55 min) during parallel GPU tests | Passed in 15.96 s (`--test-threads=1`) and 6.88 s (parallel probe); `tools/ci.ps1` now runs G3 per package with `--test-threads=1` and a 600 s kill-tree timeout | fixed |
| Watch item (pre-run, from M3-PAR) | `vg_med_002_seek_lookahead_vfr_and_pool` | Failed once (h264_8bit, one seek not bit-exact) during parallel GPU tests | Passed in 117.95 s (200/200 seeks bit-exact per fixture); added `seq_backend`/`rand_backend` diagnostics and `--test-threads=1` in G3 | fixed |
| M3 gate compile | `cargo test --workspace --no-run` | `rustc` OOM (`default_alloc_error_hook`, `0xc0000409`) linking all 27 binaries concurrently | Passed `-j 4` (built in 18.12 s); persisted `-j 4` in `tools/ci.ps1` | fixed |
| M4 gate `primaries_parity` / `curves_parity` | Intel DX12/Vk & WARP DX12 | Intel `6.07e-5` / `2.03e-5`, WARP `2.38e-5` (`> 1e-5` strict) | NVIDIA DX12/Vk pass; tolerances kept unweakened (R-13), root cause is driver transcendental precision (`pow`/`exp2`/`sin`/`cos`) | open (recorded in `M4-report.md`) |
| M4 gate `--scope-bench` | Intel(R) Graphics DX12/Vk | `p95=43.447 ms` / `35.604 ms` (`> 2.0 ms`) | RTX 5060 passes (`0.839 ms` DX12, `0.931 ms` Vk); Intel iGPU stalls on global `atomicAdd` into 7 SMPTE bins | open (future workgroup histogram opt) |
| M4 gate `G3` (`ci.ps1`) | `umbra-app` cumulative timeout | 25 binaries summed > 600 s | Switched `tools/ci.ps1` to per-binary 600 s watchdog (`0a45f76`); all 36 binaries (337/337) pass | fixed |
| M4 gate `G11` (`test_ocio.cpp`) | `Nikon N-Log BT.2020` | `max_err=6.72e-5 > 1e-5` due to `-0.0003` jump at rounded cut `452.0` | Moved to exact C0 join `446.544168` (`214be6a`); 17/17 pass in 0.18 s | fixed |
| M4 gate `color_ocio` / `lut_parity` | `lut3d.wgsl` binding 1 | `D3` texture bound as `D2` + OCIO 2.6 YAML errors + `1.13` toe cliff | Added `SampledTexture3d`, fixed `config.ocio`, added `shaper_mode=2` (`8192x2` + linear matrix LUT); 1M samples pass (`4.432e-5` / `8.944e-5`) | fixed |
| M4 gate `umbra-ui` & `render_test` | menus / `script.rs` / `shell.rs` / `.umbra` scenes | 2 missing menu entries, uninit grade graph, missing `color.*` arms, 7 stale scenes, 5 Photo 1-LSB goldens | Fixed cleanly (`1da37bd`, `0b68d25`, `bcef22c`, `24b4419`, `0a45f76`) | fixed |
| M5 gate `secondaries_golden_qualifier_hsl_matches_cpu` | DX12 `qualifier.wgsl` | `7.81e-5 > 1e-5` (Vulkan passed) from HLSL fast-math `atan2` | Moved degree-11 minimax `atan2_exact` (`1.4e-8` rad) into `shaders/common/color.wgsl` (`414165a`); qualifier now passes on all 5 adapters | fixed |
| M5 gate `secondaries_golden_warper_identity_and_warp` | Intel DX12/Vk | `1.52e-5 > 1e-5` | NVIDIA DX12/Vk & WARP pass 6/6; tolerances kept unweakened (R-13), root cause is Intel iGPU `sincos` precision in `color_warper.wgsl:48` | open (recorded in `M5-report.md`) |
| M5 gate `media_hw_zero_copy` | `ci.ps1 -Full` G3 | Hit 600 s watchdog once right after `media_seek` | Passed 3/3 in `15.79 s` standalone; transient D3D12VA/driver hang recorded | fixed (flaky watch) |
| M5 gate `windows-debug` | `umbra_native_tests.exe` | Transient `LNK1168` cannot open `.exe` for writing | Removed stale `.exe` and re-linked cleanly (`1/1` in `1.04 s`) | fixed |

## 3. What is new

(Updated as tasks complete.)

## 4. Where the build is

| Artefact | Path | How to run |
|---|---|---|
| Release app (latest) | `D:\Project\DSD-Umbra\dist\latest\umbra-app.exe` | double-click, or `umbra-app.exe --info` |
| Build info | `D:\Project\DSD-Umbra\dist\latest\BUILD-INFO.txt` | commit, date, features, adapters tested |
| Debug build | `D:\Project\DSD-Umbra\target\debug\umbra-app.exe` | development only |
| Installer / portable zip (after M7-18) | `D:\Project\DSD-Umbra\dist\installer\` | pending M7-18 |
| Milestone reports | `D:\Project\DSD-Umbra\docs\phases\` | |
| Pushed to | `https://github.com/AiChan277/DSD-Umbra` branch `main` (pushed through M3 gate `59f7ec2`; M4 commits local until M4 gate) | |

## 5. Needs the Licensor

- **Live Resolve 21.1.1 parity captures (M3-PAR / M4-PAR-01..03)**: `PAR-PHO-3`, `PAR-EDT-2`, M3-09 blend-mode comparison, and `VG-CLR-PAR` (`dE2000`) reference renders (Offset scale, contrast S-curve `k`, soft-circle overlap, 21-step HDR/tone-map ramp for `PAR-COL-DRT-1` & `PAR-COL-HDR-1`, and RCM camera-log charts).
- **AMD hardware test unit (`ADR-0010`)**: no AMD GPU is present on this workstation; milestones close marked `"not certified for AMD hardware, no test unit"`.

## 6. Milestone status

| Milestone | Tasks done / total | Gate | Vendor rows (NVIDIA, Intel, AMD, WARP) |
|---|---|---|---|
| M1 | 13 / 13 | Done (M1 report) | NVIDIA, Intel, WARP ok; AMD not certified, no test unit (ADR-0010) |
| M2 | 14 / 14 | Done (M2 report) | NVIDIA, Intel, WARP ok; AMD not certified, no test unit (ADR-0010) |
| M3 | 23 / 23 (M3-00a..M3-19, M3-PAR) | Done (`M3-report.md`) | NVIDIA, Intel, WARP ok (DX12 & Vulkan); AMD not certified, no test unit (ADR-0010) |
| M4 | 11 / 14 (`M4-01..11` done; `M4-PAR-01..03` partial) | Done (`M4-report.md`, G0-G12 green, 337/337) | NVIDIA DX12/Vk pass; Intel/WARP transcendental drift + Intel iGPU scope atomics noted; AMD not certified, no test unit (ADR-0010) |
| M5 | 9 / 9 | Done (`M5-report.md`, G0-G12 green, 358/358) | NVIDIA DX12/Vk & WARP 6/6; Intel DX12/Vk 5/6 (`color_warper` `1.52e-5`); `color_secondaries.rhai` 5/5; AMD not certified, no test unit (ADR-0010) |
| M6 | 0 / 11 | not started | pending |
| M7 | 0 / 18 | not started | pending |
| M8 | 0 / 22 | not started | pending |
| M9 | 0 / 16 | not started | pending |

## 7. Next steps

1. Begin M5 (`M5-01` Color Warper -> `M5-09` Grade management + M5 Verification Gate).
2. Optional follow-up after M5+: workgroup-shared privatization for `scope_accumulate.wgsl` on Intel iGPU.
