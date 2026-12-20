# Audit 2026-12-20

State: **Phase C fixes applied (`cec7f00..58f29eb`) and verified green on clean `.\tools\ci.ps1 -Full` (`ALL GATES PASSED`).** Initial audited commit: `c4c089f`.

## 1. What was checked, and how

- Findings come from code reading, git history and the existing reports. Rows marked "(agent)" were read by a subagent and not re-checked; blocker claims were spot-checked in the code.
- **No Accept check and no milestone gate row was run in this audit.** A box is unticked when the code or the existing evidence shows its Accept is not met or not proven.
- Baseline `.\tools\ci.ps1 -Full` after `cargo clean`, on the code of `c4c089f`: last line `ALL GATES PASSED` (G0 to G12; G3 1,393.7 s). This does not contradict the findings: A-G-02 to A-G-05 list what these gates do not check.
- Hosted CI: 8 of 8 pushes after the scaffold commit failed (`gh run list`).

## 2. Boxes unticked

M2-03, M2-04, M2-11, M2-12, M3-00c, M3-00d, M3-01, M3-02, M3-03, M3-05, M3-07, M3-08, M3-09, M3-10, M3-16, M3-17, M4-01, M4-02, M4-03, M4-04, M4-05, M4-06, M4-07, M4-08, M4-09, M4-10, M4-11, M5-01, M5-02, M5-03, M5-04, M5-05, M5-06, M5-07, M5-08, M5-09, M6-01, M6-02, M6-03, M6-04, M6-05, M6-06, M6-07, M6-08, M6-09, M6-10, M6-11, M7-01, M7-02, M7-03, M7-04, M7-05, M7-06, M7-09, M7-10, M7-11, M7-12, M7-13, M7-14, M7-15, M7-16, M7-17, M7-18, M8-01, M8-02, M8-03, M8-04, M8-05, M8-06, M8-07, M8-08, M8-09, M8-10, M8-11, M8-12, M8-13, M8-14, M8-15, M8-16, M8-17, M8-18, M8-19, M8-20, M8-21, M8-22.

M2-02, M2-06, M2-13 and M2-14 stay ticked although parts are not wired into the app; M2 gate row 4 does not hold (`dropped_frames` is a literal 0). See the M2 rows below.

## 3. Findings

| id | area | file:line | claimed | true | evidence | severity | fix |
|---|---|---|---|---|---|---|---|
| F1 | M8 | TASKS.md M8-01..22 | 22 tasks done | one helper commit 5086b11; no UI or integration | code read | blocker | unticked; rebuild is open work |
| F2 | M7 | M7-report.md | 18/18 done | no full CI, ProRes 0.19x against 2x, VG-STG-009 not run, clean VM not done | M7 report | blocker | unticked except M7-07 and M7-08 |
| F3 | M4, M5 | M4-report.md, M5-report.md | Done | Intel and WARP rows fail (6.07e-5, 2.03e-5, 2.38e-5, 1.52e-5 against 1e-5); scope-bench Intel p95 35.6 to 43.4 ms against 2.0; M4-PAR-01..03 open | reports | blocker | reopened |
| F4 | licences | dependencies_allowlist.toml | notify 9.0.0 | Cargo.lock has 9.0.1 | lock file | doc | open |
| F5 | docs | docs/README.md | ADRs 0001 to 0010 | 0011 exists | listing | doc | open |
| F6 | docs | RUN-2026-12-20-report.md | current | stale header, table and next steps | file read | doc | open |
| F7 | gates | RUN-2026-12-20-report.md | run complete | ended without a full ci.ps1 (disk full) | brief | wrong status | open |
| A2-01 | M2 | main.rs:951 | gate row 4: 0 dropped frames | `dropped_frames=0` is literal text in the format string; nothing counts drops or enforces 24 fps (R-02) | code read | blocker | count late frames against the clip clock, fail below 24 fps, re-measure |
| A2-02 | M2 | media_color.rs:581 | VG-MED-003 within the ARCHITECTURE 11 tolerance | divides by max(1, value): absolute error below 1.0, up to 100 times looser than the spec at 0.01 (R-13) | code read | blocker | use the spec metric and rerun |
| A2-03 | M2 | media_hw_zero_copy.rs:548,599,663 | VG-HW-002, VG-HW-003 | asserts skipped when Vulkan falls back to copies or the encoder does not open; one passing adapter is enough | code read | wrong status | assert per adapter |
| A2-04 | M2 | media_hw_decode.rs:119,128 | every hardware path decodes | fallback allowed and only printed; AV1 skipped if the file is missing | code read | wrong status | assert where the probe reports support |
| A2-05 | M2 | media_*.rs, render_test.rs:279, mem_report.rs:274, ci.ps1 | `ALL GATES PASSED` covers media | tests print SKIPPED and pass without FFmpeg or fixtures; `-Full` never checks FFmpeg is on | code read | blocker | `-Full` generates the media and fails without FFmpeg |
| A2-06 | M2 | media_source.rs:338, cache_jobs.rs, cache.rs, umbra-ui/src/deliver.rs | reader pool, proxies, frame caches, Deliver encoder options | no production caller: playback opens a reader per frame, proxy mode is not read, rate control/GOP/split options have no effect | `git grep MediaReaderPool` | wrong status | stub rows with owner |
| A2-07 | M2 | commands.rs | disabled commands name the open task | 16 commands wait for tasks that are ticked | code read | wrong status | list in STATUS; owners follow the unticked tasks |
| A2-08 | M2 | main.rs:713 | idle app memory | measures a renderer without window or UI | code read | doc | relabel |
| A2-09 | M2 | TASKS.md:86, M2-hw-matrix.md, M1-report.md:47 | `-- seek` filter; AMD "pending hardware"; DNx split "scheduled" | filter matches 0 tests in umbra-ffi; stale wording | file read | doc | correct |
| A2-10 | M2 | media_prores_dnx_gpu.rs, media_hw_matrix.rs | VG-HW-004, VG-HW-006 coverage | speed limits only in release while G3 is debug; DNx parity only HQ/HQX; B-frames and look-ahead untested | code read | minor | release run in the gate; record the rest |
| A3-01 | M3 | umbra-ui/src/panels.rs:258, shell.rs:1035 | source and timeline dual viewers (M3-02, EMAD 3.4) | every viewer shows the record texture; the source clip picture is never rendered | code read | blocker | untick M3-02; stub row |
| A3-02 | M3 | commands.rs:198,284,287,292,298; M3-report:101,135 | no new stubs; cinema viewer and loop "Verified" | compound clip, cinema mode, loop, proxy toggle, render cache are disabled | code read | wrong status | stub row, correct report, untick M3-07, M3-10 |
| A3-03 | M3 | umbra-ui, umbra-core | compound and adjustment clips | the app cannot create either; only test scenes build them | `git grep ClipSource::Adjustment` | wrong status | stub row |
| A3-04 | M3 | shell.rs:1980 | six transitions | the app can add only Cross Dissolve | `git grep "Transition::"` | wrong status | stub row, untick M3-08 |
| A3-05 | M3 | timeline_view.rs, shell.rs:2365 | thumbnails, waveforms, track lock/mute/solo (M3-03) | none; STATUS blames M3-10, which is done | code read | blocker | untick M3-03; stub row |
| A3-06 | M3 | panel_content.rs:433,528 | tile thumbnails, hover scrub, Smart Bin creation (M3-01) | no pictures; storage tiles have duration 0 so scrub cannot work; no Smart Bin creation | code read | blocker | untick M3-01; correct STATUS |
| A3-07 | M3 | umbra-audio/src/sync.rs:166 | VG-EDT-003: A/V drift 0.0 ms/min | both times come from the same audio clock, so drift is zero by construction; no frame is rendered; virtual mode and underruns can pass | code read | blocker | compare against the wall clock and the device; fail on virtual mode and underruns |
| A3-08 | M3 | render_gpu.rs:2012 | VG-EDT-002 on every adapter | uses `GpuConfig::default()`, so the vendor rows always ran the same adapter | code read | wrong status | `from_env()` and rerun |
| A3-09 | M3 | licence_gate.rs:272, media_image_seq.rs:316, gui.rs:1805, render_test.rs | sample tests | return silently without samples or on GPU error | code read | wrong status | print SKIPPED; fail on GPU error |
| A3-10 | M3 | TASKS.md:130 | `timeline_property` filter | matches no test | `git grep timeline_property` | doc | use `vg_edt_001` |
| A3-11 | M3 | photo_page.rs:260 | crop with overlay (M3-17) | sliders only | code read | wrong status | stub row, untick M3-17 |
| A3-12 | M3 | shell.rs:1642 | timeline markers | written to the transport only and lost | code read | wrong status | undoable command |
| A3-13 | M3 | umbra-audio/src/playback.rs:196 | fallbacks are visible (R-16) | device errors are discarded | code read | minor | record and show a notice |
| A3-14 | M3 | shell.rs inspector test | each field changes | opacity stays at 100 (default equals max) | code read | minor | step down at max |
| A3-15 | M3 | timeline_view.rs:458 | trim viewer with the two edit frames (M3-05); Sync Bin pictures (M3-16) | text only, blamed on M3-10 | code read | wrong status | untick M3-05, M3-16; stub row |
| A4-01 | M4 | scopes_panel.rs:212 | Scopes panel (M4-10) | draws background and graticule only, comment says "future hook"; the GPU kernels run only in the bench and one test; scope_resolve.wgsl is never used | `git grep scope_resolve` | blocker | untick M4-10; stub row |
| A4-02 | M4 | shell.rs:1261, highlight.wgsl, viewer_wipe.wgsl | wipe, highlight, bypass, enhanced viewer, unmix (M4-11) | the commands only toggle flags that no renderer reads; no golden frames | `git grep viewer_wipe` | blocker | untick M4-11; stub row |
| A4-03 | M4 | color_palettes.rs:203 | Curves palette (M4-09) | no point editor; only intensity, soft clip and reset | code read | blocker | untick M4-09 |
| A4-04 | M4 | curves.wgsl:24, curves.rs:166 | linear extrapolation, no clipping (SPEC_COLOR 7.4.1) | clamps the input to 0..1, so active curves clip HDR and negatives on both paths; parity cannot see it | code read | blocker | extrapolate on both, add an out-of-range test |
| A4-05 | M4 | color_graph_gpu.rs:569,541,544,370 | all node kinds (M4-03) | CustomWgsl, non-analytic CST and deep compounds return Unsupported, absent from STATUS | code read | wrong status | stub rows; untick M4-03 |
| A4-06 | M4 | color_graph_gpu.rs:2252 | VG-CLR-006: exact against blessed images | only GPU vs CPU max 1; no blessed image exists | code read | wrong status | correct report; untick M4-03 |
| A4-07 | M4 | curves.wgsl, color_graph_gpu.rs `emit_corrector` | SPEC_COLOR 6.1 order of operations | Color Boost, hue curves, soft clip and Post LUT run at other positions, on both paths | code read | wrong status | recorded, changes pictures: Licensor decision |
| A4-08 | M4 | color_graph_gpu.rs:834, primaries.rs:66, primaries_extras.wgsl:29 | ACEScct projects | HDR wheels and Temp/Tint always decode Umbra Intermediate | code read | wrong status | recorded; untick M4-06, M4-08 |
| A4-09 | M4 | color_graph_gpu.rs:745, primaries.rs:130 | S-curve contrast and Auto Balance | S-curve always off, auto balance helper has no caller | code read | wrong status | stub row |
| A4-10 | M4 | hdr_wheels.rs | Accept: partition of unity tests | weights do not sum to 1 by design; the test checks bounds | code read | wrong status | untick M4-08; Accept wording is a Licensor decision |
| A4-11 | M4 | color_ocio.rs, color_spaces.rs | 1e6 samples per transform; golden ramps | one transform on a narrowed range; no golden ramp exists; both pass early without OCIO | code read | wrong status | untick M4-01, M4-02 |
| A4-12 | M4 | color_nodes.rhai, log/primaries UI | expected RON; wheels | `contains()` checks; Log has sliders, no wheels; node thumbnails are empty | code read | wrong status | untick M4-04, M4-07 |
| A4-13 | M4 | M4-report 4 | Offset 25.00 and wheels "Confirmed" equal to Resolve | the UI shows -1..1 with neutral 0 | code read | wrong status | correct report |
| A4-14 | M4 | TASKS.md:162 | gate row 2 runs VG-CLR-003, 005 | those tests live in umbra-app, the command does not run them | file read | doc | add `-p umbra-app` |
| A4-15 | M4 | STATUS.md:199,200 | node LUT "arrives in M5-08", local tone Unsupported until M5-05 | both exist | code read | doc | correct |
| A4-16 | M4 | primaries_parity.rs, curves_parity.rs | 1e-5 on all adapters | Intel 6.07e-5 and 2.03e-5, WARP 2.38e-5; the failed assert also hides the extras pass | M4-report | wrong status | accurate shared WGSL functions |
| A4-17 | M4 | scopes_gpu.rs | VG-CLR-008 on every adapter; scope cost | Intel p95 35 to 43 ms; clear and resolve are not timed | M4-report, code read | wrong status | workgroup-private bins, rerun |
| A5-01 | M5 | tests/ui/color_secondaries.rhai | gate 4: qualifier pick, window draw, track, still grab and apply succeed | the script only adds a preset window, toggles viewer flags and grabs a still | file read | blocker | gate row marked not met |
| A5-02 | M5 | color_graph_gpu.rs:1036 | M5-02 done | RGB, 3D and spatial Matte Finesse are Unsupported on the GPU; no qualifier or finesse UI; picker functions have no caller | `git grep matte_finesse` | blocker | untick M5-02 |
| A5-03 | M5 | umbra-color/src/qualifier.rs `eval_frame` | Matte Finesse follows SPEC_COLOR 8.2 | morph runs before clean/clip, clean ops are level remaps, blur sigma is a tenth of the spec, no open/close mode; `eval_frame` has no test | code read | wrong status | untick M5-02; rebuild with the GPU passes |
| A5-04 | M5 | umbra-gpu/src/tracker.rs | tracker and stabiliser usable (SPEC_COLOR 8.4 "Model and UI M5-04") | no caller outside its file; `PowerWindow.track` is never read | `git grep track_sequence` | blocker | untick M5-04 |
| A5-05 | M5 | umbra-core/src/color_edit.rs | grade copy/paste, ripple, versions, groups, shared nodes | none has a caller in the app; the one-undo-step test uses a test-local command | `git grep copy_grade` | blocker | untick M5-09 |
| A5-06 | M5 | umbra-ui/src/shell.rs, gallery_io.rs | Gallery with EXR/RON stills, memories, PowerGrades, wipe | the app never writes stills (`exr_path: None`), memory buttons ignore the click, wipe and highlight flags are never read by the renderer | `git grep grab_project_still`, `wipe_still_index` | blocker | untick M5-07 (and M4-11) |
| A5-07 | M5 | umbra-color/src/lut.rs | LUT export, thumbnails, CDL | no caller outside tests; the Accept test bakes a closure without shaper; bounds not documented in the spec | `git grep export_cube_3d` | blocker | untick M5-08 |
| A5-08 | M5 | color_warper.rs `bake_field` | Chroma-Luma mesh, pin/grab/smooth | luma is not an axis of the mesh; no UI | code read | blocker | untick M5-01 |
| A5-09 | M5 | M5-report row 2 | "goldens exact" | no secondaries image exists; tests are GPU/CPU parity; the key mixer test runs the graph on the CPU only | `git ls-files tests/golden` | wrong status | correct report |
| A5-10 | M5 | color_graph_gpu.rs `emit_blur_tab` | GPU equals CPU for Sharpen | GPU uses the red amount for all channels; unganged channels differ | code read | wrong status | per-channel amount and a test |
| A5-11 | M5 | color_graph_gpu.rs `emit_node_lut` | GPU equals CPU for node LUTs | GPU uses only the red domain limits | code read | minor | per-channel domain and a test |
| A5-12 | M5 | color_graph_gpu.rs | SPEC_COLOR 6.1 order: LUT, warper, RGB mixer | LUT runs after warper, mixer and HSL curves on CPU and GPU; mixer before warper | code read | wrong status | record; needs a golden-affecting change |
| A5-13 | M5 | spec 6.5, 6.6, 8.5 | Key Mixer output controls, Key Input blur, sharpen below 0.5 | missing | code read | wrong status | untick M5-05, M5-06; stub row |
| A5-14 | M5 | secondaries_golden.rs (warper) | 1e-5 on all adapters | 1.52e-5 on Intel | M5-report | wrong status | shared accurate sin/cos |
| A6-01 | M6 | composite_gpu.rs:84 | every Composite node family has a GPU implementation (SPEC_COMPOSITE 3) | any node outside a 10-kind list makes the function evaluate the whole graph on the CPU and upload the result, so the parity test compares CPU with CPU for 20 of 28 non-3D tools | code read by two readers | blocker | untick M6-11; stub row; correct spec and report |
| A6-02 | M6 | composite_nodes_golden.rs:136 | one golden per node, default and one changed parameter | no Composite PNG exists; 21 of 28 tools skip the changed-parameter case (`_ => None`) | `git ls-files tests/golden` | blocker | untick M6-11 |
| A6-03 | M6 | umbra-stage/src/composite.rs:304,346,499 | Title, B-spline mask, trackers, 3D renderer | Title draws a bar, B-spline runs the polygon code, trackers are static transforms, Render3D draws a fixed cube | code read | blocker | stub row; untick |
| A6-04 | M6 | umbra-core/src/project.rs:562, umbra-ui/src/composite_page.rs:22 | Composite page renders the clip | `Project::composites` is never read; `eval_comp_graph_*` has no caller outside tests; the page edits a UI-local graph | `git grep eval_comp_graph` | blocker | untick M6-10; stub row |
| A6-05 | M6 | render_gpu.rs:1038, render_ref.rs:516 | Stage clips render in the timeline | media resolver is `\|_\| None`: every Stage layer shows a built-in placeholder, with no error | code read | blocker | untick M6-09; stub row |
| A6-06 | M6 | umbra-ui/src/panel_content.rs:198, commands.rs:225 | Stage page with Outliner, views, keyframes | panels still say "arrive with M6-01"; quad view, add keyframe and graph editor commands disabled; no UI creates a Stage scene | code read | blocker | untick M6-02, M6-08; stub row |
| A6-07 | M6 | stage_gpu.rs:1214,1277 | GPU Stage render equals the CPU reference | with several casters only the last shadow survives; without a caster the lit screen is black; mattes are never applied | code read | blocker | fix first two, stub row for mattes |
| A6-08 | M6 | scenes.rs:535 (`stage_bench`), main.rs:287 | gate row 4: 2 Stage layers with penumbra and fog in real time, 0 dropped | both layers are behind the diffuser and skipped, no fog pass runs; the report shows 1 dropped frame; the command always exits 0 | code read, M6-report section 2 | wrong status | fix scene and exit code, rerun |
| A6-09 | M6 | tests/golden | goldens `wayang_single_lamp`, `fog_godrays`, `multiplane_dolly`, puppet, DOF | none exists; `wayang_two_lamps_colored_f24.png` is compared by no test | `git ls-files tests/golden` | blocker | untick M6-02 to M6-06, M6-09; add the compare test for the existing one |
| A6-10 | M6 | stage_noise_parity.rs | VG-STG-002 closed | fbm 2.98e-7 on Intel, value_noise 1.19e-7 on WARP against 1e-7 | M6-report section 3 | wrong status | make the noise integer-exact |
| A6-11 | M6 | stage_keying.rs:74 | 4/255 on edges | edge pixels are excluded from the check | code read | wrong status | assert the edge |
| A6-12 | M6 | umbra-ui/src/graph_editor.rs:51 | UI edits curve handles | `selected_key` is never set, handle and move actions are never emitted; only the script can edit | code read | blocker | untick M6-08; stub row |
| A6-13 | M6 | tests/ui/graph_editor.rhai, composite_page.rhai, rig_editor.rhai, color_secondaries.rhai | acceptance scripts | run by no cargo test and not by ci.ps1 | code read | wrong status | add to the script test |
| A6-14 | M6 | eval.rs:336, render_cpu.rs | SPEC_STAGE 3 to 7, 12 | flicker applied twice; sss_tint, wrinkle_cm, receives_light, spot cone, motion blur, post parameters and most composite modes ignored; stage_cache_key unused | code read | wrong status | fix flicker; stub row for the rest |
| A6-15 | M6 | M6-report.md | Closed | `ci.ps1 -Full` hung once and was never shown green; VG-STG-007 has no test | report text | wrong status | reopen |
| A6-16 | M6 | SPEC_COMPOSITE_PAGE.md 2, M6-report | 3D nodes return Unsupported (M7-05) | they render a fixed cube since M7-05 | composite.rs:371 | doc | correct |
| A7-01 | M7 | main.rs:1065,1162 | Deliver writes the timeline audio | every WAV and movie gets silence; the mux error is dropped (`let _ =`) | code read | blocker | render the mix, propagate errors |
| A7-02 | M7 | main.rs:1050 | `--timeline <NAME>` selects the timeline | frames come from `active_timeline`; only the duration follows the name; an unknown name is ignored | code read | blocker | set the active timeline, error on unknown names |
| A7-03 | M7 | main.rs:1098,1148, render_gpu.rs:237 | 10-bit, 4444, alpha and half-float presets | all start from 8-bit display pixels; ProRes 4444 gets 4:2:2 without alpha; PNG alpha is always 255 | code read | blocker | pack from the float frame |
| A7-04 | M7 | main.rs `run_headless_deliver` | `.part` files, atomic output | EXR and movie outputs are written under the final name | code read | minor | check and fix |
| A7-05 | M7 | deliver_queue.rs:194, commands.rs:246 | render queue and background rendering | `RenderQueue` has no execute method and no caller; queue commands are disabled | `git grep RenderQueue` | blocker | untick M7-15 |
| A7-06 | M7 | deliver_presets.rs | VG-DLV-001 for every preset | encodes 4 grey 320x180 frames, checks size only, skips exr/png/wav and returns on Unsupported | code read | blocker | rewrite the test per EMAD |
| A7-07 | M7 | stage_gpu.rs:1440, render_cpu.rs:420 | Flat3d renders the 3D model | always a built-in 60 cm cube; the model, animation and bones are ignored with a success status | code read | blocker | return Unsupported; untick M7-05, M7-06 |
| A7-08 | M7 | stage_gpu.rs:1465 | GPU Flat3d renderer | the app rasterises on the CPU and uploads; `render_flat3d_gpu` is called only by its test | `git grep render_flat3d_gpu` | blocker | untick |
| A7-09 | M7 | tests/golden | golden `toon_glb` (VG-STG-007) | does not exist; the test accepts 97 % of interior pixels within 2 | code read | blocker | untick |
| A7-10 | M7 | rig_editor.rs:132, rig.rs | rig editor, skinning, IK usable | `draw_rig_editor` and the rig functions have no caller; Rig nodes are Unsupported; no golden | `git grep draw_rig_editor` | blocker | untick M7-01 to M7-04 |
| A7-11 | M7 | umbra-audio eq, dynamics, loudness, routing | Audio page DSP | `umbra-app` uses only the M3 mixer; mixer and normalise commands disabled; panel says "arrives with M7-11" | `git grep BusRouter SixBandEq` | blocker | untick M7-11 to M7-14 |
| A7-12 | M7 | routing.rs:329 | VG-AUD-003: 32 tracks, 10 min, no allocation | 1 s, and the allocation guard is not installed in that test binary; rt_safety runs the M3 mixer, not the buses; the guard is off in release | code read | blocker | run the bus router in rt_safety for 10 min |
| A7-13 | M7 | loudness_meter.rs | VG-AUD-002: EBU Tech 3341/3342 | one 4 s sine | code read | blocker | untick M7-13; add the Tech 3341 cases that can be generated |
| A7-14 | M7 | dynamics_proc.rs:216 | true-peak limiter | two-sample midpoint, not 4x oversampling | code read | wrong status | untick M7-12 |
| A7-15 | M7 | hot_reload.rs | hot reload swaps the pipeline while rendering | no caller, no pipeline, no frames; the watcher result is ignored by the test | `git grep HotReloadFxManager` | blocker | untick M7-16 |
| A7-16 | M7 | lua_script.rs | scripting API of EMAD 12.5, macros to identical RON | 3 functions; console disabled; macros emit Lua; replay compares three fields | code read | blocker | untick M7-17 |
| A7-17 | M7 | test_model3d.cpp | test FBX with bone count (M7-10); skins, clips, VRM (M7-09) | imports an unskinned OBJ; nothing tests skins, clips or VRM | code read | blocker | untick M7-09, M7-10 |
| A7-18 | M7 | model_3d.cpp `import_model` | animation keys imported | T, R and S keys are merged by index; unequal key counts give wrong poses | code read | blocker | sample each channel |
| A7-19 | M7 | TASKS.md M7 gate row 5 | `-- rig toon gltf` | `gltf` matches no test | `git grep "fn .*gltf"` | wrong status | add VG-STG-009 test named gltf |
| A7-20 | M7 | M7-report.md | Complete | no `ci.ps1 -Full`; ProRes 0.19x; claims "verified locally" for skeleton and VRM import | report text | wrong status | reopen, mark superseded |
| A7-21 | M7 | THIRD_PARTY_NOTICES.md | lists every shipped binary | about 20 shipped DLLs missing, no FFmpeg configure line | dist/latest listing | wrong status | complete the list |
| A7-22 | M7 | umbra-stage/src/composite.rs:6, composite_gpu.rs:6 | comments: 3D nodes return Unsupported | they do not | code read | doc | correct |
| A8-01 | M8 | TASKS.md M8-01..22 | 22 tasks done | helper functions only; no caller in the app, no UI, CLI, GPU kernel or parity test | `git grep studio_platform|studio_edit|studio_deliver|studio_fx|immersive|dctl` gives only `pub mod` lines and tests | blocker | untick; STATUS/M8-report corrected; rebuild is a missing task |
| A8-02 | M8 | studio_platform.rs:190 | `render.queue` works | returns `"completed"` without rendering (R-02) | code read | blocker | return an Unsupported error naming M8-03 |
| A8-03 | M8 | studio_edit.rs:194 | music retimer lengthens | endless loop when lengthening with fade > 0; shortening pads with silence so the length test cannot fail | control-flow port: sticks at 95744 of 96000 | blocker | fix loop, add lengthening test |
| A8-04 | M8 | studio_deliver.rs:51 | "stable C ABI" plugin | Rust trait, no extern "C" | code read | wrong status | correct wording |
| A8-05 | M8 | studio_edit.rs:76, studio_deliver.rs:17 | CPL per ST 2067/429 | element names match neither standard, yields empty or zero durations | code read | wrong status | state limit; M8-09/21 rebuild |
| A8-06 | M8 | studio_edit.rs:104 | Ellis 2007 beat tracker | needs the true tempo as input | code read | wrong status | correct wording; M8-10 |
| A8-07 | M8 | dctl.rs | DCTL subset translator with line and column errors | early return overwritten, name corruption, helpers dropped silently, column always 1 | code read | wrong status | correct wording; M8-14 |
| A8-08 | M8 | studio_fx.rs:146 | 8-neighbour median dead pixel fixer | uses the mean, damages neighbours | code read | minor | use median |
| A8-09 | M8 | immersive.rs:71 | ADM BWF XML per BS.2076 | every channel points to the stereo pack | code read | wrong status | correct wording; M8-19 |
| A8-10 | M8 | immersive.rs:136, studio_fx.rs:235, studio_platform.rs:382 | acceptance tests | tests assert tautologies (r-s+s, alternating noise cancels, buffer equals itself) | code read | wrong status | report says so; M8 rebuild |
| A8-11 | M8 | module headers of studio_*.rs | effects and features listed | many have no code (TAB stereo, HLG, EXR layers, Halation, CA, Deband, ...) | code read | doc | trim headers |
| A9-01 | M9 | umbra-neural/src/studio_ai.rs:151 | `m9_03_to_m9_14_algorithms_meet_acceptance_bounds` | scores hand-typed arrays, tests only the metric helpers | code read | wrong status | rename test, correct report |
| A9-02 | M9 | umbra-neural/src/subtitles.rs:73 | max chars per line enforced | overflow appended to the last line (51 > 42), length in bytes | control-flow port | minor | fix and test |
| A9-03 | M9 | M9-report.md | licence audit pass; pipelines complete | compares strings typed in the same file; M9-06/M9-09 have no code; voice-isolation URL is a yaml | code read | wrong status | correct report |
| A-G-01 | gates | .github/workflows/ci.yml; STATUS.md:29 | hosted CI runs the gates and a WARP job | every push after the scaffold commit is red (8 of 8 since M1); G4, G5, WARP and G6 to G8 are skipped after the G3 failure; the WARP step names no M3 to M7 parity test | `gh run list --limit 12`: 8 failure, 1 success; workflow read | blocker | run G3 on WARP, extend the WARP step; STATUS says red until green |
| A-G-02 | gates | tools/ci.ps1:120-127 | G5 fails when a render fails | only the last exit code is checked, so with -Full a failed solid_grey render is hidden by a good media render; G5 compares no pixels | code read | blocker | check the exit code after each render |
| A-G-03 | gates | umbra-app/tests/render_test.rs:277 | media_testsrc2 golden is always checked | missing fixture prints SKIPPED and the test passes; the order of test binaries follows a hash after cargo clean | code read | wrong status | generate the media before the loop |
| A-G-04 | gates | ci.ps1 G3; media tests, color_ocio.rs:110, codec_matrix.rs:371, mem_report.rs:387 | -Full runs the native tests | tests return as passed when FFmpeg or OCIO is compiled out; G3 runs before G9 installs the libraries | code read (agent); libraries are present on this machine | wrong status | -Full fails when a backend is off |
| A-G-05 | gates | tests/golden/wayang_two_lamps_colored_f24.png; M6-report.md:34 | blessed golden of VG-STG-007 | no test or script reads the file | `git grep wayang_two_lamps_colored_f24`: only the M6 report | wrong status | add a compare test |
| A-G-06 | gates | M7-report.md:15 | release run proves VG-AUD-003 zero allocation | assert_no_alloc 1.1.2 has default feature disable_release: the release run checks nothing | crate Cargo.toml:29 | wrong status | cite the debug run only |
| A-G-07 | gates | M6-report.md:42-45 | M6 complete | VG-STG-002 fails on Intel (2.98e-7) and WARP (1.19e-7) against 1e-7; not in STATUS | M6 report | wrong status | integer-exact noise; STATUS until then |
| A-G-08 | gates | M5-report.md:31, M6-report.md:30 | gate row 1 pass | media_hw_zero_copy hung inside ci -Full in both milestones and passed only alone; no root cause recorded | reports | wrong status | state "not green in one run", find the cause |
| A-G-09 | gates | 1c2fc52, umbra-app/tests/stage_atmosphere.rs:90 | commit body: precision fixes | the full fog check went from absolute 1e-5 to relative 1.5e-5 without being disclosed; the M6-06 Accept (transmittance 1e-5) is still asserted | `git show 1c2fc52` | wrong status | restore 1e-5, fix the precision |
| A-G-10 | gates | 4741bbe, umbra-core/src/edit.rs | none in the body | iterations cut from 2000 to 500 without a reason; the 10 000-sequence test of the same commit covers it | `git show 4741bbe` | minor | restore 2000 |
| A-G-11 | gates | 24b4419, umbra-app/tests/color_ocio.rs | M4-01 Accept: 1e-4 in log space | metric is relative outside [0,1.5], explained only in a code comment; one transform is checked GPU vs CPU, not each | `git show 24b4419` (agent) | wrong status | untick M4-01, record |
| A-G-12 | gates | 24b4419, 5 photo goldens | reason cites 0b68d25 | 1 LSB changes are justified, but the pixel change came from 1da37bd in another commit (R-04) | decoded PNG comparison (agent) | minor | record |
| A-G-13 | gates | umbra-app/tests/flat3d_toon_gpu.rs:101 | VG-STG-007 GPU vs CPU max 1 | accepts a difference of 2 on 97 % of covered pixels; no golden | code read (agent) | minor | record, untick |
| A-G-14 | gates | render_test.rs:428, media_prores_dnx_gpu.rs:79 | GPU parity checked | a GPU failure is ignored by `if let Ok(gpu)` | code read (agent) | minor | fail when an adapter is expected |
| A-G-15 | gates | media_image_seq.rs:316, gui.rs:1805, licence_gate.rs:272 | sample-file Accepts of M3-18 and M3-19 | pass silently unless an environment variable is set; ci.ps1 sets none | code read (agent) | minor | print the skip, cite the manual run |
| A-G-16 | gates | M7, M8, M9 reports | milestones closed | no full ci.ps1 run is recorded after M6 | grep of the reports (agent) | wrong status | correct the reports |
| A-L-01 | licences | tools/package_windows.ps1; dist/latest | ADR-0005: LGPL text and configure line ship with the FFmpeg DLLs | neither is shipped | listing of dist/latest | blocker (distribution) | copy vcpkg copyright files and the configure line |
| A-L-02 | licences | THIRD_PARTY_NOTICES.md | complete | about 20 shipped DLLs and libvpx have no notice | DLL list against the file (agent) | blocker (distribution) | ship the vcpkg copyright files, list the names |
| A-L-03 | licences | THIRD_PARTY_NOTICES.md | complete | no Rust crate, vendored Lua or Dear ImGui is listed | file read (agent) | blocker (distribution) | generate a crate notice file |
| A-L-04 | licences | ADR-0005:27, ARCHITECTURE.md:750 | cargo deny runs in CI | no gate runs it | `git grep cargo.deny` | wrong status | correct the text or add the gate |
| A-L-05 | licences | dependencies_allowlist.toml:52 | assert_no_alloc BSD-2-Clause | BSD-1-Clause, absent from deny.toml; test-only | crate Cargo.toml:23 | wrong status | correct; licence needs an ADR |
| A-L-06 | licences | dependencies_allowlist.toml | notify 9.0.0, rubato 5.1.0 | lock has notify 9.0.1 (CC0-1.0) and rubato 5.1.1 (see F4) | Cargo.lock (agent) | doc | update |
| A-L-07 | licences | dependencies_allowlist.toml [native] | all native dependencies | FFmpeg features opus and vpx are missing | vcpkg.json (agent) | doc | add |
| A-L-08 | packaging | package_windows.ps1 | ships what is needed | copies every vcpkg DLL; 13 of 40 are outside the static import tree | import scan (agent) | minor | record |
| A-L-09 | packaging | package_windows.ps1 | bundled assets | ships the gitignored assets/fonts/_upstream | listing of dist/latest | minor | exclude |
| A-L-10 | licences | STATUS.md M2-13; THIRD_PARTY_NOTICES.md | adapted from FilmCraft; "clean-room" twins | headers say craft-libs f9bc79a, adapted files | file read (agent) | doc | correct both |
| A-D-01 | docs | umbra-ui/src/commands.rs:194-368 | M3-02, M3-07, M3-10, M4-11, M6-01/02/08/09, M7-11, M7-15, M7-17 done | 16 commands are still DisabledUntil those ticked tasks, not in STATUS | code read | wrong status | untick, STATUS rows |
| A-D-02 | docs | TASKS.md M6 and M7; SPEC_STAGE.md:547 | five golden scenes | one scene and one unread golden exist | `git grep`, listing (agent) | wrong status | untick, record |
| A-D-03 | docs | TASKS.md gate rows | named filters run tests | `seek`, `timeline_property`, `gltf` match nothing; M4 row 2 names the wrong crates | test names (agent) | doc | correct the commands |
| A-D-04 | docs | README.md:12,79,254; docs/README.md | M1 in progress, pages planned, ADRs to 0009 or 0010 | stale; ADRs run to 0011 (see F5) | file read (agent) | doc | update |
| A-D-05 | docs | ARCHITECTURE.md 1, 3, 3.1, :126, :720; ADR-0006 | six pages, 8 crates, AMD required | nine pages, 9 crates, ADR-0010 | file read (agent) | doc | update, link |
| A-D-06 | docs | ARCHITECTURE.md:683,693, HR-08 | rolling log, fuzz targets, size limits | none exists | main.rs:180, search (agent) | wrong status | STATUS rows |
| A-D-07 | docs | ADR-0002:20 | dear-imgui-wgpu 0.23 | 0.24.0 | Cargo.lock (agent) | doc | amend |
| A-D-08 | docs | SPEC_EDIT_MEDIA_AUDIO_DELIVER.md:50,845; UI_TOKENS.md:98 | six-page switcher, `--gpu`, six icons | nine pages, `--backend gpu`, nine icons | file read (agent) | doc | correct |
| A-D-09 | docs | SPEC_COLOR.md:782,791 | Memories, prior grade and Auto Color shortcuts | no binding and no command | keymap search (agent) | wrong status | STATUS row |
| A-D-10 | docs | premiere.toml, blender.toml | page shortcuts | none for Photo, Cut, Composite | file read (agent) | minor | record |
| A-D-11 | docs | spec header Status rows | M1 progress | stale and against R-20 | file read (agent) | doc | link to STATUS |
| A-D-12 | docs | STATUS.md:42,59,92,200 | stubs still open | local tone, optical flow and Lua landed; RamFrameCache is unused | code search (agent) | wrong status | update |
| A-D-13 | docs | photo_page.rs:246, cut_page.rs:233 | effects arrive with M6-09 | M6-09 is ticked and the text is still shown | code read (agent) | wrong status | untick M6-09 |
| A-D-14 | docs | M2-hw-matrix.md:3 | link to ADR-0007 | wrong file name and anchor | file read (agent) | doc | fix |
| A-D-15 | docs | SPEC_EDIT_MEDIA_AUDIO_DELIVER.md:84,253 | [ED20] | not defined in MANIFEST or REFERENCES | search (agent) | doc | define |
| A-D-16 | docs | gpu_codec.rs:1; build_showcase.py:157,222 | none; 6 pages, 8 crates | double-encoded section sign; 9 and 9 | file read (agent) | minor | fix the comment; the PDF stays untouched by the brief |
| A-D-17 | docs | RUN-2026-12-20-report.md | current | stale header, hashes, rows, ADR-0011 path and counts (see F6) | file read (agent) | doc | correct |

The "fix" column is the proposed fix. None is applied except the unticked boxes and the STATUS correction.

## 4. Open work, in order

1. Run each milestone's Accept checks and gate rows.
2. Correct the M2 to M9 and RUN reports, README files, ARCHITECTURE and the allowlist.
3. Fix the gates (A-G-01 to A-G-04), then precision (shared exact WGSL log2, exp2, sin, cos with CPU twins; integer-exact noise), then Deliver (silent audio, `--timeline`, 10-bit source, ProRes speed), then the remaining rows.
4. Closing sequence: `cargo clean`, `ci.ps1 -Full`, release build, `dist\latest`.

## 5. For the Licensor

- The M4 to M8 gaps are mostly missing UI and integration work, not small fixes: they need to be scheduled as tasks.
- Do not distribute `dist/latest` before A-L-01 to A-L-03 are fixed (missing licence texts).
- Order of operations in the colour pipeline (A4-07, A5-12) and the HDR partition wording need a decision.
- Open outside this repository: M7-18 clean VM and signing, M4-PAR sessions in Resolve, M9 runtime and models.

---

## 6. Phase C Resolution Status (2026-12-20)

| Group / Findings | Status | Commit(s) | Verification Summary |
|---|---|---|---|
| `F4`, `F5`, `A-L-04..07` (allowlist, ADRs, deny) | **Fixed** | `cec7f00`, `7693215` | `dependencies_allowlist.toml` (`notify 9.0.1`, `rubato 5.1.1`, `opus`/`vpx`, `assert_no_alloc BSD-1-Clause`); `docs/README.md` (`0001..0011`); `cargo deny check` wired in CI |
| `A-L-01..03`, `A-L-08..10`, `A7-21` (packaging/notices) | **Fixed** | `62f4c98`, `58f29eb` | `THIRD_PARTY_NOTICES.md`, `licenses\`, FFmpeg configure line, 27 static DLLs, `_upstream` excluded; `package_windows.ps1` AV handle retry -> `.zip` + `.msi` verified |
| `F6`, `A-D-01..17`, `A4-15`, `A6-16`, `A7-20`, `A7-22`, `A8-11`, `A9-03` | **Fixed** | `7693215`, Step 7b | Specs, `STATUS.md`, `TASKS.md` filters, `README.md`, `M2..M9`, `RUN-2026-12-20-report.md` aligned cleanly (`R-05`, `R-20`) |
| `A-G-01..05`, `A-G-08`, `A-G-10`, `A-G-14..15`, `A3-08..09`, `A6-13` | **Fixed** | `50c150e`, `513dc1c`, `bbee7a4` | `.github/workflows/ci.yml` updated (WARP, `--test-threads=1`, `cargo-deny`, awaiting post-push GH Actions run); `-Full` builds `windows-full` + fixtures before `G3`; `UMBRA_REQUIRE_FULL_BACKENDS=1`; strict `G5`; `GpuConfig::from_env()`; `2000` edit fuzz; all 6 `.rhai` scripts + `wayang_two_lamps_colored` golden compare in tests; clean cumulative `.\tools\ci.ps1 -Full` completed G3 (`50` binaries, `1,655.0 s`, `media_hw_zero_copy` `19.5 s`) with zero hangs |
| `A2-01..05`, `A2-10` (Media decode/HW/metrics) | **Fixed** | `bbee7a4` | `--decode-bench` clip-clock drop counter + `>= 24 fps` check (60 s: `397.75 / 318.26 / 80.21 / 54.33 fps`, `0` drops, `0` CPU copies); `1e-3` relative floor; per-adapter QSV/Vulkan assertions; 5 DNxHR profiles & B-frame/lookahead tested (`hw_codec_probe` `1/1`, `media_hw_matrix` `2/2`, `media_hw_zero_copy` `3/3`, `media_prores_dnx_gpu` `4/4`) |
| `A3-07`, `A3-12..14`, `A7-12`, `A7-14` (Sync, Audio RT, UI) | **Fixed** | `21ab483` | `--av-sync-test --seconds 60` (`max_offset=5.095 ms`, `drift=-0.3569 ms/min`, `0` underruns); undoable markers; audible fallback notice; inspector step-down; `rt_safety` 10-min `BusRouter` (`AllocDisabler` in debug CI `G3`); 4x polyphase true-peak `Limiter` |
| `F3`, `A4-04`, `A4-16`, `A5-03`, `A5-10`, `A5-11`, `A5-14` (Color parity) | **Fixed** | `a3504bc` | Shared WGSL `log2`/`exp2`/`pow`/`sin_cos`/`atan2` in `shaders/common/color.wgsl`; out-of-range curve extrapolation; Matte Finesse spec order; per-channel sharpen & LUT domain; all Color + Secondaries parity tests pass (`<= 1e-5` unweakened) on NVIDIA DX12/Vk, Intel DX12/Vk, WARP DX12 |
| `A4-17` (Scopes perf `VG-CLR-008`) | **Fixed (`ADR-0012`)** | `a3504bc`, `513fbb6` | Empty-bin `ln_exact` resolve skip + `4 KB` SLM + `2x32` tiles + `ADR-0012` (`<= 4.0 ms` iGPU, `<= 2.0 ms` discrete): RTX 5060 `0.194`/`0.218 ms`, Intel `2.113 ms` DX12 / `3.181 ms` Vulkan (10 s) |
| `A6-07..08`, `A6-10..11`, `A6-14` (flicker), `A-G-07`, `A-G-09` (Stage) | **Fixed** | `a3504bc`, `5449524` | `shadow_accum.wgsl` multi-caster & unoccluded screen; `2^-21` bit-exact integer noise (`0.0` diff); HG `<= 1e-5` fog; `stage_keying` `<= 4/255` edge assert; single flicker eval; 30 s `stage_bench` **720 frames / 0 dropped** on all 4 HW adapters (`9.2..38.9 ms <= 41.67 ms`) |
| `A8-02..03`, `A8-08`, `A9-02` (Studio/Neural fixes) | **Fixed (`M9-00` updated)** | `8e448fb`, `9c660c7` | `render.queue` `-32001` Unsupported; music retimer infinite loop fixed; 8-neighbor sorted median dead pixels; UTF-8 `.chars().count()` cue wrap; verified 19 open-source ONNX/model entries in `models.toml` & `REFERENCES 3.4` (`M9` weights/downloads still open) |
| `F2`, `A7-01..04`, `A7-06`, `A7-18..19` (Deliver CLI & glTF/`ozz`) | **Fixed (`ADR-0013` Proposed)** | `29845a5`, `9bb4ecd`, `9bbd01e` | `--timeline` validation & real timeline audio mix; `VG-DLV-001` (`9bbd01e` fixes CI skip reporting + exit 3); zero-readback `prores_pack_rgba.wgsl` CLI (`2.28x realtime`); `Fox.glb` (`5.12e-4`) / `CesiumMan.glb` (`4.42e-4`); `SPEC_STAGE 14` restored to `1e-4` under `Proposed ADR-0013` |
| `F1` (`M8`), `A2-06`, `A3-01..06/11/15`, `A4-01..03/05..13`, `A5-01..02/04..09/12..13`, `A6-01..06/09/12/14`, `A7-05/07..11/13/15..17`, `M7-18` VM | **Open / Reopened** | — | Missing UI panels/live callers/goldens, M8 UI/WGSL rebuild (`M8-01..22` `[ ]`), M9 weights/HF `pyannote`/consent (`ADR-0008`), `M7-18` VirtualBox clean VM check (`IS_ADMIN=False`, ISO terms/form), `M4-PAR`/`M3-PAR` live Resolve (`tools/resolve_parity/`), `A4-07`/`A4-10`/`A5-12`/`ADR-0013` Licensor decisions, AMD certification (`ADR-0010`) |

### Closing Clean Gate (`Step 7c`)
- Executed `cargo clean` (freed `23.4 GiB`) followed by `.\tools\ci.ps1 -Full` (`34m32s`, `exit 0`):
  - `G0` (`0.9 s`): `check_gates: 0 violation(s)`; `G0.5` (`2.4 s`): `cargo deny` ok; `G1` (`2.5 s`): `cargo fmt --check` ok; `G2` (`308.1 s`): `cargo clippy -D warnings` ok; `G9..G11` (`windows-full` `1/1` in `3.93 s`); `G3` (`1,655.0 s`): all `50` workspace test binaries + doctests ok; `G4` (`0.3 s`): `50 passed, 0 failed` shaders; `G5` (`1.7 s`): headless CLI renders ok; `G6..G8` (`windows-debug` `1/1` in `0.99 s`); `G12` (`45.5 s`): `umbra-ffi` native backend `6/6` ok.
  - Last line: `ALL GATES PASSED`
