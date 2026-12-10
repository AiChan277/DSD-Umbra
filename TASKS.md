# DSD Umbra — Implementation Tasks

| Field | Value |
|---|---|
| Document ID | UMBRA-TASKS |
| Version | 1.0 |
| Date | 2026-12-10 |
| Owner / Licensor | Rachel (AiChan277) |
| Rules | `AGENTS.md` (R-01 to R-14). A box is checked only when the task's acceptance check and `.\tools\ci.ps1` pass. |

Conventions:

* Task id `M<milestone>-<nn>`; commit messages start with the id (R-06).
* "Spec" names the normative sections; "Accept" is the task's own check, run in addition to the full
  gate. Tolerances are ARCHITECTURE section 11.3 unless the task states otherwise.
* PAR tasks compare against DaVinci Resolve 20 on the Licensor's machine; reference frames and exports
  stay outside the repository, with hashes in `docs/reference/MANIFEST.toml`.
* Each milestone ends with a **Verification Gate**: run every command, in order, from a clean
  `cargo clean` build; every pass criterion must hold; then write `docs/phases/M<n>-report.md`.

---

## M1 — Foundation: workspace, native build, core model, shader library, CPU reference, GUI shell

- [x] **M1-01 Cargo workspace and lints.** Eight crates (`umbra-core`, `-gpu`, `-stage`, `-color`, `-audio`, `-ffi`, `-ui`, `-app`), edition 2024, pinned toolchain 1.100.0, workspace lints (`unsafe_code = "deny"` outside `umbra-ffi`, clippy pedantic subset), `rustfmt.toml`, `deny.toml`. Spec: ARCH 3, ADR-0001. Accept: `cargo clippy --workspace --all-targets -- -D warnings` clean.
- [x] **M1-02 Native build and cxx bridge.** Root `CMakeLists.txt`, `CMakePresets.json` (`windows-debug`, `windows-release`, `windows-full`), `vcpkg.json`, modules `cpp/common`, `cpp/media_io`, `cpp/color_ocio`, `cpp/model_3d`, `cpp/bridge`; `umbra-ffi/build.rs` drives CMake; `.cube` parser with 1D shaper and tetrahedral 3D evaluation in C++; compiled-out backends return `Status::Unsupported`. Spec: ARCH 8, ADR-0003, SPEC_COLOR 9. Accept: `ctest --preset windows-debug` and `cargo test -p umbra-ffi` (5 tests) pass.
- [x] **M1-03 Core data model.** Ids (ULID), `Rational` time, SMPTE drop-frame timecode, `FrameRange`, timeline (tracks, clips, no-overlap invariant, 29 composite modes), Stage scene model, colour node graph (acyclic check), Bezier keyframes (auto tangents, cycle extrapolation), undo stack with merge and groups, RON `.umbra` with magic and version check. Spec: ARCH 5, EMAD 2, SPEC_STAGE 11. Accept: `cargo test -p umbra-core`.
- [x] **M1-04 CPU reference math.** `umbra-color` (transfer functions DI/ACEScct/sRGB/BT.1886/PQ/HLG, UWG matrices, Bradford, CCT, luma, Primaries in RM18 order), `umbra-stage` (optics magnification and penumbra, lens CoC and FOV, fog and Henyey-Greenstein, PCG noise), `umbra-audio` (RBJ biquads, K-weighting, compressor/gate curves, pan laws). Spec: SPEC_COLOR 3, 7.1; SPEC_STAGE 3, 5, 6; EMAD 5. Accept: VG-CLR-001, VG-CLR-002, VG-STG-001, VG-AUD-001.
- [x] **M1-05 Shader library.** 28 WGSL files (`common`, `color`, `compositing`, `scopes`, `stage`, `user_fx_examples`), `//!include` preprocessor, user FX annotation parser, VRAM budget model. Spec: ARCH 6.3, 6.4; EMAD 12.2. Accept: `umbra-app --validate-shaders --shaders shaders` reports 28 passed, 0 failed.
- [x] **M1-06 CLI and CPU reference renderer, UI data.** `umbra-app --info`, `--validate-shaders`, `--make-test-scene`, `--render-test` (CPU reference: solid and gradient generators, Normal composite, Rec.709/sRGB output) with golden images; command registry, DaVinci/Premiere/Blender keymaps, themes, workspace presets with invariants. Spec: ARCH 11, 13; EMAD 12. Accept: `cargo test -p umbra-app` (golden byte-exact), `cargo test -p umbra-ui`.
- [ ] **M1-07 GPU device, texture pool and render graph.** Enable reserved pins `wgpu`, `pollster`, `bytemuck`, `slotmap`. `umbra-gpu::device` (adapter selection: high performance, DX12 first on Windows, required features and limits per ARCH 6.1, device-lost handling), `TexturePool` (`Rgba32Float` storage textures keyed by size/format, frame-scoped leases, VRAM budget from `budget.rs`), `RenderGraph` (passes declare reads/writes; topological order; transient aliasing; one submit per frame), shader module cache with include expansion. Implement `--render-test --backend gpu` for everything the CPU reference supports (generators, Normal composite, output encode) with readback to PNG. Spec: ARCH 6.1, 6.2, 6.5, 6.6, 11. Accept: new test `gpu_matches_cpu_reference` renders both golden scenes on the GPU, max abs diff <= 1 and mean <= 0.05 against the CPU PNG; test `pool_reuses_textures` (second frame allocates 0 textures); on a machine without an adapter the test prints the reason and the gate records it as skipped only in CI, never locally (R-13).
- [ ] **M1-08 Theme, fonts and icon atlas.** `tools/fetch_fonts.ps1` (Open Sans with tnum, Noto Sans JP subset; pinned SHA-256; OFL texts copied to `assets/fonts/`), theme loader applies tokens (UI_TOKENS 1 to 5) including density and per-monitor DPI, icon atlas built from `docs/design/icons/**/*.svg` with `resvg` (allowlist entry first) into an SDF or MSDF atlas at build time. Spec: UI_TOKENS. Accept: unit test renders every icon into the atlas without missing glyphs; contrast test asserts the AA ratios in UI_TOKENS 2.
- [ ] **M1-09 GUI shell.** Enable `winit`, `dear-imgui-*`. Main window with menu bar, page content dock space and bottom page switcher (EMAD 1.1, 1.2); six pages with their default panels as empty but titled panels; multi-viewport tear-off (`ConfigFlags::VIEWPORTS_ENABLE`), docking; UI renders through the shared wgpu device. `umbra-app` with no headless flag opens the GUI (remove the exit-3 path from STATUS). Spec: ADR-0002, ARCH 10, EMAD 1. Accept: `umbra-app --gui-smoke` (new flag) opens the window offscreen-capable, switches through the six pages, tears off the Scopes panel into an OS window, re-docks it, exits 0, and prints frame times (idle p95 <= 8 ms on the reference machine).
- [ ] **M1-10 Command dispatch, keymaps, command palette.** Menu items, toolbar buttons and shortcuts dispatch command ids through one dispatcher with page context (EMAD 12.4); keymap preset switching at runtime; user overlay file; command palette (Ctrl+Shift+P) with fuzzy search; keyboard customisation dialog listing bindings and conflicts. Spec: EMAD 12.4. Accept: test that every command id bound in each preset has a handler or an explicit "disabled until <task>" state shown greyed in menus; `--gui-smoke` presses Shift+6 and asserts the Color page is active.
- [ ] **M1-11 Workspace presets in the GUI.** Translate `WorkspacePreset` to ImGui dock builder and viewports and back; save current layout as preset, reset page layout, load the four built-ins; missing monitor fallback to primary. Spec: EMAD 12.1. Accept: VG-UI-003: `--gui-smoke --workspace dual-monitor-grading` loads, saves to a temp file, reloads, and the saved TOML equals the loaded one after normalisation.
- [ ] **M1-12 Viewer and display transform.** Viewer panel shows a GPU texture from the render graph with zoom (fit, 100 %, 200 %), pan, checkerboard for alpha, safe-area overlay, pixel picker (scene-linear and display values), display transform per ARCH 7 (UWG/UI or ACEScct working space to Rec.709 Gamma 2.4 or sRGB). Spec: ARCH 7, EMAD 1.3, SPEC_COLOR 12. Accept: picking the centre pixel of `solid_grey` reports the documented scene-linear value and the display value equal to the golden PNG's 8-bit value.

### M1 Verification Gate

| # | Command | Pass criterion |
|---|---|---|
| 1 | `.\tools\ci.ps1` | prints `ALL GATES PASSED` (G0 to G8) |
| 2 | `cargo test -p umbra-gpu -- --include-ignored` | `gpu_matches_cpu_reference` and `pool_reuses_textures` pass on the local GPU |
| 3 | `cargo run -p umbra-app -- --render-test tests/scenes/gradient_over_solid.umbra --frame 0 --backend gpu --out target/m1_gpu.png` | exit 0; image matches `tests/golden/expected/gradient_over_solid_f0.png` within max 1 / mean 0.05 |
| 4 | `cargo run -p umbra-app --release -- --gui-smoke` | exit 0; log shows six pages visited, one tear-off and redock, idle UI frame p95 <= 8 ms |
| 5 | `cargo run -p umbra-app --release -- --gui-smoke --workspace dual-monitor-grading` | exit 0; preset round trip equal |
| 6 | `python tools/check_gates.py` | 0 violations; `docs/STATUS.md` no longer lists the GUI and GPU backend stubs |

---

## M2 — Media I/O

- [ ] **M2-01 FFmpeg backend and probe.** vcpkg FFmpeg with LGPL features only (ADR-0005; configure line printed by `--info`), `UMBRA_WITH_FFMPEG=ON` in `windows-full`, `probe()` fills `MediaInfo` including colour tags and start timecode; `umbra-app --probe <file>` prints JSON. Test media generated at test time with the FFmpeg CLI from vcpkg (`testsrc2`, `sine`; 8-bit 4:2:0 H.264 via `h264_mf` or OpenH264, ProRes 422 HQ 10-bit, DNxHR HQX, PNG sequence, WAV) into `target/test-media/`, never committed. Spec: EMAD 7. Accept: VG-MED-001.
- [ ] **M2-02 Decode and frame-accurate seek.** Reader with packet demux, decoder, 8-frame look-ahead, PTS to frame mapping, VFR conform, reader pool. Spec: EMAD 7.1. Accept: VG-MED-002 (200 random seeks bit-exact against sequential decode for each test file).
- [ ] **M2-03 Hardware decode.** D3D12VA, D3D11VA, NVDEC, QSV on Windows (VAAPI, VideoToolbox code paths compile behind cfg), fallback to software on error, `hw_decoders` reported. Spec: EMAD 7.2. Accept: decode of the H.264 and HEVC test files with hardware equals software decode within 1 code value per plane (decoder rounding), and a forced hardware failure falls back without error.
- [ ] **M2-04 Planes to RGBA32F on the GPU.** Staging upload (row pitch 256), `yuv_to_rgb.wgsl` (BT.601/709/2020 NCL, video/full range, chroma siting, 4:2:0 and 4:2:2 upsampling), input colour space conversion to the working space. Spec: EMAD 7.3, ARCH 9. Accept: VG-MED-003 golden frames; GPU vs CPU reference conversion 1e-4 relative.
- [ ] **M2-05 Audio decode and resample.** Planar f32 decode, `rubato` sinc resampler to the project rate, 2 s read-ahead cache. Spec: EMAD 7.4. Accept: 44.1 kHz sine resampled to 48 kHz has THD+N below -100 dB and the expected frequency within 0.01 Hz.
- [ ] **M2-06 Proxies and caches.** Proxy generation on T6 (ProRes 422 Proxy half resolution), fingerprint with `sha2`, proxy mode switch, thumbnail and waveform caches, render cache key. Spec: EMAD 8, ARCH 6.6. Accept: proxy of a moved original is found by fingerprint; proxy frame N equals original frame N downscaled within 8-bit tolerance 2.
- [ ] **M2-07 Encode and mux.** Encoders per EMAD 6.3 (NVENC/AMF/QSV/MF for H.264/HEVC/AV1, OpenH264 and SVT-AV1 fallbacks, `prores_ks` with the six profiles, `dnxhd` DNxHR profiles, AAC, PCM, FLAC, Opus), containers MP4/MOV/MKV/MXF, colour tags, HDR metadata; explicit error when a hardware encoder is missing. Spec: EMAD 6.3, 7.5. Accept: for each codec and profile, encode 48 frames of `testsrc2`, probe back: codec, profile FourCC (`apco`, `apcs`, `apcn`, `apch`, `ap4h`, `ap4x` for ProRes), size, rate, frames, colour tags as configured.
- [ ] **M2-08 Image sequences.** PNG 8/16-bit and OpenEXR half/float (PIZ, ZIP, DWAA) read and write with chromaticities; sequence pattern detection with gap report. Enable `exr`, `png`, `half`. Spec: EMAD 2.3, 6.3. Accept: EXR float round trip bit-exact; half round trip within half precision; 16-bit PNG round trip exact.
- [ ] **M2-09 Media in the render path.** Media clips render through `--render-test` (GPU and CPU reference via the decoded frames); `render_ref` no longer returns Unsupported for media sources. Spec: ARCH 2, 11.2. Accept: new golden scene `media_testsrc2.umbra` (references generated test media) renders frame 0 and frame 47 matching blessed goldens; STATUS updated.

### M2 Verification Gate

| # | Command | Pass criterion |
|---|---|---|
| 1 | `.\tools\ci.ps1 -Full` | `ALL GATES PASSED` (G0 to G12) |
| 2 | `cargo run -p umbra-app -- --probe target/test-media/prores_hq_10bit.mov` | JSON: codec `prores`, profile `HQ`, 10-bit, 1920x1080, 24000/1001 or 24/1 as generated, frame count exact |
| 3 | `cargo test -p umbra-ffi --features ffmpeg -- seek` | 200/200 seeks bit-exact for each test file |
| 4 | `cargo run -p umbra-app --release -- --decode-bench target/test-media/hevc_4k_10bit.mp4 --seconds 60` (new flag) | hardware decode + upload + RGBA32F conversion sustains >= 24 fps, 0 dropped frames |
| 5 | `cargo test -p umbra-app -- media_` | media golden frames exact |
| 6 | `python tools/check_gates.py` | 0 violations; FFmpeg probe stub removed from STATUS |

---

## M3 — Edit page and playback

- [ ] **M3-01 Media page.** Media Storage browser with hover scrub, Media Pool bins and Smart Bins, metadata panel and editable fields, import (Ctrl+I), relink by name and fingerprint, clip colours. Enable `indexmap`, `insta`. Spec: EMAD 3. Accept: snapshot tests (`insta`) of pool model after import of the test media set; relink test.
- [ ] **M3-02 Source viewer and JKL.** Shuttle speeds 1, 2, 4, 8, 16, 32x both directions, K+J/K+L stepping, I/O marks, markers, source timecode. Spec: EMAD 3.4. Accept: transport state-machine unit tests for every key sequence in EMAD 3.4.
- [ ] **M3-03 Timeline widget.** Track headers, ruler, zoom, clip drawing with thumbnails and waveforms, playhead, In/Out, snapping indicators; virtualised drawing (only visible clips). Spec: EMAD 4.8, UI_TOKENS. Accept: 10 000-clip timeline draws in <= 2 ms CPU per frame in `--gui-smoke --bench-timeline`.
- [ ] **M3-04 Edit operations.** Insert F9, Overwrite F10, Replace F11, Place on Top F12, Append Shift+F12, Ripple Overwrite Shift+F10, Fit to Fill Shift+F11 (PAR), three-point rules, source patching, auto-select. Spec: EMAD 4.2. Accept: one unit test per row of the EMAD 4.2 table; VG-EDT-001 property test (part 1).
- [ ] **M3-05 Trimming.** Selection, Trim, Blade tools; ripple, roll, slip, slide, dynamic trim; handle limits; trim viewer. Spec: EMAD 4.3. Accept: unit tests per row of EMAD 4.3; VG-EDT-001 (part 2).
- [ ] **M3-06 Blade, delete, ripple delete, lift and extract.** Spec: EMAD 4.4. Accept: VG-EDT-001 complete: 10 000 random command sequences keep I-TL-1 and undo restores the exact prior timeline (RON equality).
- [ ] **M3-07 Multitrack GPU compositing.** Render graph builds the clip stack per frame: input sizing, transform (`layer_transform.wgsl`, Catmull-Rom), crop with softness, opacity, Normal composite; compound clips and adjustment clips. Spec: EMAD 4.5, ARCH 2. Accept: golden scenes `three_track_transform`, `compound_nested`, GPU vs CPU max 1.
- [ ] **M3-08 Transitions.** Cross Dissolve (Ctrl+T), Dip to Colour, Wipe, Push, Slide, Iris; default 1 s centred; handle check. Spec: EMAD 4.4. Accept: golden frames at progress 0, 0.5, 1 for each transition; audio crossfade -3 dB at midpoint.
- [ ] **M3-09 Composite modes.** All 29 modes in `blend_modes.wgsl` and the CPU reference with the excess pass-through rule. Spec: EMAD 4.6. Accept: VG-EDT-002 (29 x 1 000 random pixel pairs GPU vs CPU 1e-5); STATUS updated.
- [ ] **M3-10 Audio playback and A/V sync.** Enable `cpal`, `rubato`, `assert_no_alloc` (test-only). Audio engine on T4 with master clock, track mixing (clip gain, fades), device selection, video frame scheduling from the audio clock, dropped-frame counter. Spec: EMAD 10, ARCH 4. Accept: VG-EDT-003 (+/- 1 frame, drift < 1 ms/min), VG-AUD-003 part 1 (no allocation in the callback over 10 min).
- [ ] **M3-11 Undo grouping and autosave.** Gesture-level undo groups (a drag is one step), autosave every 2 min with 10 rotating copies, crash recovery prompt. Spec: ARCH 5.3, EMAD 2.2. Accept: kill-and-recover test restores the last autosave; undo of a 500-clip drag <= 5 ms.
- [ ] **M3-12 Text generator.** Enable `rustybuzz`, `swash` (pin at first use). Shaping, SDF atlas, layout options, GPU text rendering in scene-linear from display-referred colour. Spec: EMAD 11. Accept: golden `text_title.umbra`; CPU reference renders text (STATUS updated).
- [ ] **M3-13 Inspector.** Transform, Cropping, Composite, Retime, Audio, Effects sections for the selected clip; every numeric field keyframeable with the keyframe diamond; drag-scrub, Ctrl-drag fine, double-click reset to default. Spec: EMAD 4.5, 4.7. Accept: UI command tests: changing each field creates exactly one undo step and the value round-trips through `.umbra`.
- [ ] **M3-14 Interchange.** OTIO, EDL CMX 3600, FCPXML import/export. Enable `serde_json`, `quick-xml`. Spec: EMAD 9. Accept: VG-EDT-004 round trips of the reference timelines; unsupported elements listed in the report.
- [ ] **M3-15 Retime.** Constant speed (including reverse), Retime Controls (Ctrl+R) with speed points and ramps, Nearest and Frame Blend interpolation (Optical Flow arrives with M5-04). Spec: EMAD 4.4. Accept: 50 % speed shows each source frame twice (Nearest); frame blend mid-frame equals the average of neighbours within 1e-6.
- [ ] **M3-PAR Edit parity.** Verify page shortcuts (Shift+2 to Shift+8), Fit to Fill, Lift/Extract keys, roll/ripple-trim keys, Select Clips Forward direction, zoom keys, viewer playback behaviour against Resolve 20; update keymaps and specs; record results in the M3 report.

### M3 Verification Gate

| # | Command | Pass criterion |
|---|---|---|
| 1 | `.\tools\ci.ps1 -Full` | `ALL GATES PASSED` |
| 2 | `cargo test -p umbra-core -- timeline_property --release` | VG-EDT-001: 10 000 sequences, 0 invariant failures |
| 3 | `cargo test -p umbra-app -- composite_modes` | VG-EDT-002 passes for all 29 modes |
| 4 | `cargo run -p umbra-app --release -- --av-sync-test --seconds 60` (new flag) | offset within +/-41.7 ms at every beep, drift < 1 ms over 60 s |
| 5 | `cargo run -p umbra-app --release -- --gui-smoke --script tests/ui/edit_basic.rhai` | scripted import, insert, trim, blade, transition, undo all succeed; exit 0 |
| 6 | `cargo test -p umbra-app -- interchange` | VG-EDT-004 round trips equal |
| 7 | M3-PAR checklist in `docs/phases/M3-report.md` | every item verified or recorded as PAR with a decision |

---

## M4 — Color page: colour management, node graph, primaries, LUTs, scopes

- [ ] **M4-01 OpenColorIO backend.** `UMBRA_WITH_OCIO=ON`, built-in config `builtin://umbra-studio-v1` shipped as `assets/ocio/umbra-studio-v1/config.ocio` (UWG/UI, ACEScct, ACES2065-1, Rec.709, sRGB, Rec.2100 PQ/HLG, camera logs: ARRI LogC3/LogC4, Sony S-Log3/S-Gamut3.Cine, Canon Log 3, Panasonic V-Log, RED Log3G10, Blackmagic Film Gen 5), baked to shaper + 65^3 LUT per transform for the GPU. Spec: SPEC_COLOR 4. Accept: OCIO CPU processor vs baked GPU LUT, 1e6 samples, max error 1e-4 in log space; STATUS updated.
- [ ] **M4-02 Colour science and output spaces.** Project colour science (UmbraManaged UWG/UI default, ACEScct), input CSC per clip, timeline space, output space and display transforms (Rec.709 Gamma 2.4, sRGB, Rec.2100 PQ 1000 nits, HLG), Umbra Tone Map, gamut compression. Spec: SPEC_COLOR 3, 4. Accept: CPU reference supports all output spaces and ACEScct (STATUS updated); golden ramps per output space.
- [ ] **M4-03 Node graph compiler.** Levels Pre-Clip, Clip, Post-Clip, Timeline; node kinds (Corrector, Parallel Mixer, Layer Mixer, Key Mixer, Splitter/Combiner, Outside, Shared, Compound, CustomWgsl); RGB and key ports; compile to render-graph passes with fused/split Corrector rule; node sizing. Spec: SPEC_COLOR 5, 6. Accept: VG-CLR-004 (test `M4-03-T2` fused vs split 1e-6), VG-CLR-006 (12 reference graphs golden).
- [ ] **M4-04 Node editor UI.** Node canvas with RGB (green) and key (blue) ports, shortcuts Alt+S, Shift+S, Alt+K, Alt+P, Alt+L, Alt+O, Alt+Y, Alt+C/Q/G/B, Ctrl+D, Alt+D; drag connections, node labels, thumbnails, level selector, clip strip. Spec: SPEC_COLOR 5.4, 13. Accept: scripted UI test performs every editing operation of SPEC_COLOR 5.4 and the resulting graph equals the expected RON.
- [ ] **M4-05 LUT parity.** `lut3d.wgsl` tetrahedral, shaper support, node LUT position (Post default), LUT browser data model. Spec: SPEC_COLOR 6.2, 9. Accept: VG-CLR-005 (GPU vs C++ 1e-5 for 17/33/65 cubes, 1e6 inputs).
- [ ] **M4-06 Primaries palette (full).** Wheels and bars modes, Lift/Gamma/Gain/Offset, Contrast/Pivot, Saturation/Hue/Lum Mix, Temp/Tint, Midtone Detail, Color Boost, Shadows/Highlights, Auto balance; RGB Mixer. Spec: SPEC_COLOR 7.1, 7.5. Accept: VG-CLR-003 (GPU vs CPU 1e-5 over 4096 pixels x 256 states); wheel interaction tests (drag ring, Ctrl fine, reset).
- [ ] **M4-07 Log wheels.** Shadow/Midtone/Highlight/Offset with Low/High Range, Low/High Soft. Spec: SPEC_COLOR 7.2. Accept: CPU tests of range partition sums; GPU vs CPU 1e-5.
- [ ] **M4-08 HDR wheels.** Zones (Black, Dark, Shadow, Light, Highlight, Specular, Global) with exposure-stop ranges, falloff. Spec: SPEC_COLOR 7.3. Accept: zone weights partition of unity tests; GPU vs CPU 1e-5.
- [ ] **M4-09 Curves.** Custom (YRGB, linked, soft clip), Hue vs Hue/Sat/Lum, Lum vs Sat, Sat vs Sat, Sat vs Lum; monotone Fritsch-Carlson where required; baked to 1D/2D textures. Enable `criterion`. Spec: SPEC_COLOR 7.4. Accept: curve evaluation benches; GPU vs CPU 1e-5.
- [ ] **M4-10 Scopes.** Parade, Waveform, Vectorscope (2X zoom, skin tone line at 123 degrees), Histogram, CIE 1931 chromaticity; GPU accumulate with integer atomics and resolve; Low/High range lines 0.30/0.70 default; Colorize, Extents, Combine. Spec: SPEC_COLOR 11. Accept: VG-CLR-007 (bin-exact bars), VG-CLR-008 (<= 2.0 ms for all five at 1080p).
- [ ] **M4-11 Color viewer tools.** Wipe (still vs live, horizontal/vertical/mix/alpha), split screen, highlight (Shift+H) and B/W highlight (Alt+Shift+H), bypass all (Shift+D), enhanced viewer, unmix. Spec: SPEC_COLOR 12. Accept: golden wipe and highlight frames.
- [ ] **M4-PAR-01 Primaries and log parity.** Measure in Resolve 20: Offset UI scale, Log ranges defaults (0.333/0.550 hypothesis), contrast S-curve `k`, window softness overlap, Color page keyboard rows marked PAR. Update spec and code. Accept: VG-CLR-PAR mean dE2000 < 1.0, p99 < 2.0 for the primaries and log test set.
- [ ] **M4-PAR-02 HDR and tone mapping parity.** 21-step exposure ramp through HDR zones and Umbra Tone Map vs Resolve DaVinci Tone Mapping; adjust zone defaults. Accept: VG-CLR-PAR on the ramp set.
- [ ] **M4-PAR-03 Colour management parity.** Input DRT, Process Node LUTs In, OCIO camera transforms vs Resolve RCM. Accept: VG-CLR-PAR on camera-log test charts.

### M4 Verification Gate

| # | Command | Pass criterion |
|---|---|---|
| 1 | `.\tools\ci.ps1 -Full` | `ALL GATES PASSED` |
| 2 | `cargo test -p umbra-color -p umbra-gpu -- --include-ignored parity` | VG-CLR-003, 004, 005 pass |
| 3 | `cargo test -p umbra-app -- node_graph_golden` | VG-CLR-006: 12 graphs exact; GPU vs CPU max 1 |
| 4 | `cargo run -p umbra-app --release -- --scope-bench --seconds 10` (new flag) | VG-CLR-008: p95 <= 2.0 ms for all five scopes at 1080p, 60 Hz update |
| 5 | `cargo run -p umbra-app --release -- --gui-smoke --script tests/ui/color_nodes.rhai` | every node shortcut of SPEC_COLOR 13 produces the expected graph |
| 6 | `docs/phases/M4-report.md` PAR tables | VG-CLR-PAR thresholds met for M4-PAR-01..03 |

---

## M5 — Color page: secondaries, tracking, grade management

- [ ] **M5-01 Color Warper.** Hue-Saturation and Chroma-Luma meshes, pin/grab/smooth, resolution 6 to 16. Spec: SPEC_COLOR 8.1. Accept: identity mesh is identity (1e-6); golden warps.
- [ ] **M5-02 Qualifier and Matte Finesse.** HSL, RGB, LUM, 3D qualifiers; picker, add/subtract; Matte Finesse (pre-filter, clean black/white, black/white clip, blur radius, in/out ratio, morph, shrink/grow); highlight. Spec: SPEC_COLOR 8.2. Accept: synthetic chart key golden; Matte Finesse operations unit-tested against CPU reference.
- [ ] **M5-03 Power Windows.** Linear, circular, polygon, curve (Bezier), gradient; softness inside/outside, invert, transform, multiple windows per node with mask mode. Spec: SPEC_COLOR 8.3. Accept: analytic SDF tests; golden windows; GPU vs CPU max 1.
- [ ] **M5-04 Tracker.** Point (KLT, Shi-Tomasi features, image pyramid) and planar (ECC) tracking for pan, tilt, zoom, rotate, perspective 3D; stabiliser; keyframable tracking data; optical flow retime uses the pyramid. Spec: SPEC_COLOR 8.4, EMAD 4.4. Accept: synthetic sequences with known motion tracked within 0.1 px RMS.
- [ ] **M5-05 Blur, Sharpen, Mist.** Radius 0.50 neutral, H/V ratio 0.50, scaling, coring for sharpen, mist mix. Spec: SPEC_COLOR 8.5. Accept: neutral values are identity; GPU vs CPU 1e-5.
- [ ] **M5-06 Key palette and Key Mixer.** Key input/output gain and offset (Key Output Gain default 1.00, range 0..2), qualifier/window/key-input combination, Key Mixer add/subtract and gain per input. Spec: SPEC_COLOR 6.5, 6.6. Accept: composition formula unit tests; golden key mixer graph.
- [ ] **M5-07 Gallery.** Stills (grab still, EXR + DRX-like grade snapshot in RON), albums, PowerGrades, apply grade (append, replace), wipe against still. Spec: SPEC_COLOR 10. Accept: grab-apply round trip reproduces the frame exactly.
- [ ] **M5-08 LUT browser and export.** Browse, preview thumbnails, apply to node, generate 17/33/65 `.cube` from a node or grade (including shaper), CDL import/export. Spec: SPEC_COLOR 9. Accept: exported LUT applied to the source matches the grade within LUT interpolation error (documented bound).
- [ ] **M5-09 Grade management.** Copy/paste grades, append, ripple to selected clips, versions (local/remote), group pre/post clip, shared nodes propagation, reset grade. Spec: SPEC_COLOR 5, 10. Accept: unit tests for each operation; shared node edit propagates to all users in one undo step.

### M5 Verification Gate

| # | Command | Pass criterion |
|---|---|---|
| 1 | `.\tools\ci.ps1 -Full` | `ALL GATES PASSED` |
| 2 | `cargo test -p umbra-app -- secondaries_golden` | warper, qualifier, windows, key mixer goldens exact |
| 3 | `cargo test -p umbra-gpu --release -- tracker` | synthetic tracks <= 0.1 px RMS |
| 4 | `cargo run -p umbra-app --release -- --gui-smoke --script tests/ui/color_secondaries.rhai` | qualifier pick, window draw, track, still grab and apply succeed |
| 5 | `docs/phases/M5-report.md` | PAR comparison for Matte Finesse and window softness recorded |

---

## M6 — Stage page: 2.5D multiplane, shadow-puppet optics, atmosphere, keying

- [ ] **M6-01 Stage scene evaluation.** Evaluate scene graph at a frame (keyframes, parenting, expressions), compile to render-graph passes, GPU noise bit-identical to CPU. Spec: SPEC_STAGE 2, 11, 12. Accept: VG-STG-002.
- [ ] **M6-02 Multiplane and views.** Layers at depth in cm, camera with sensor/focal/aperture, Camera, Top and Side views, parallax, DOF bokeh. Spec: SPEC_STAGE 2, 5. Accept: VG-STG-006; DOF golden.
- [ ] **M6-03 Vector puppets.** Bezier shapes (lyon tessellation, kurbo), cut-out parts with joints, textures, import SVG. Enable `lyon`, `kurbo`. Spec: SPEC_STAGE 2.3. Accept: tessellation tolerance 0.05 px; golden puppet.
- [ ] **M6-04 Lights, diffuser, penumbra.** Point/area lamps with size D, puppet-screen distance, magnification and penumbra per SPEC_STAGE 3, diffuser screen, Gaussian and exact-disk quality modes, multiple lamps additive. Spec: SPEC_STAGE 3, 4. Accept: VG-STG-003, 004, 005; golden `wayang_single_lamp`.
- [ ] **M6-05 Coloured puppets, flicker, shake.** Translucent coloured puppet materials, lamp flicker (noise driven), hand-held shake of puppets. Spec: SPEC_STAGE 3.6, 11. Accept: golden `wayang_two_lamps_colored`; deterministic per seed.
- [ ] **M6-06 Atmosphere.** Height/uniform fog (Beer-Lambert, HG phase), god rays, anime atmosphere bloom (dual filter). Spec: SPEC_STAGE 6, 7. Accept: golden `fog_godrays`; GPU vs CPU fog transmittance 1e-5.
- [ ] **M6-07 Keying and light wrap.** Chroma keyer (green/blue, despill, edge), luma key, mattes, light wrap. Spec: SPEC_STAGE 8. Accept: key of a synthetic green-screen chart vs analytic alpha within 1/255 on interior and 4/255 on edges.
- [ ] **M6-08 Graph editor.** Curve editor for any keyframed property: Bezier handles, auto/linear/constant, ease presets, frame-all, multiple curves. Spec: SPEC_STAGE 11, 13. Accept: UI script edits handles; the evaluated curve equals the expected RON.
- [ ] **M6-09 Stage clips in the timeline.** Stage scenes as timeline clips (cached, render cache key), CPU reference support. Spec: SPEC_STAGE 12, EMAD 4.1. Accept: golden `multiplane_dolly` through the timeline; STATUS updated.

### M6 Verification Gate

| # | Command | Pass criterion |
|---|---|---|
| 1 | `.\tools\ci.ps1 -Full` | `ALL GATES PASSED` |
| 2 | `cargo test -p umbra-stage -p umbra-app -- --include-ignored stage` | VG-STG-002 to 007 pass |
| 3 | `cargo run -p umbra-app --release -- --render-test tests/scenes/wayang_two_lamps_colored.umbra --frame 24 --backend gpu --out target/m6.png` | exit 0; matches blessed golden |
| 4 | `cargo run -p umbra-app --release -- --playback-bench tests/scenes/stage_bench.umbra --seconds 30` (new flag) | 1080p 24p, 3 video tracks + 2 Stage layers with penumbra and fog in real time, 0 dropped frames |

---

## M7 — Rigging, Flattened 3D, Audio page, Deliver, hot reload, scripting

- [ ] **M7-01 Delaunay meshing.** Constrained Delaunay of a puppet image outline with `spade`, interior point density control. Spec: SPEC_STAGE 10.1. Accept: mesh validity (no flipped or degenerate triangles), outline preserved.
- [ ] **M7-02 Mesh deform and weights.** Linear blend skinning, heat or distance weights, weight paint brush, pins. Spec: SPEC_STAGE 10.2. Accept: rest pose identity; weight normalisation tests.
- [ ] **M7-03 Bones, FK and IK.** 2D bone hierarchy, FK, two-bone analytic IK and FABRIK chains, constraints (angle limits). Spec: SPEC_STAGE 10.3. Accept: VG-STG-008.
- [ ] **M7-04 Rig editor UI.** Bone creation, binding, weight paint, pose mode, keyframing poses. Spec: SPEC_STAGE 10.4, 13. Accept: UI script builds a two-bone arm rig and poses it; golden frame.
- [ ] **M7-05 Flattened 3D renderer.** Render 3D models into a Stage layer with orthographic or perspective flattening, depth-sorted into the multiplane. Spec: SPEC_STAGE 9.1. Accept: golden `toon_glb` (part 1).
- [ ] **M7-06 Toon shading and outlines.** Ramp shading, MToon-like parameters, inverted hull and screen-space outlines. Spec: SPEC_STAGE 9.2. Accept: golden `toon_glb` complete.
- [ ] **M7-07 3D camera link.** Stage camera drives the 3D camera (shared intrinsics), layer depth consistent with multiplane parallax. Spec: SPEC_STAGE 9.3. Accept: parallax of a 3D object equals a 2D layer at the same depth within 0.25 px.
- [ ] **M7-08 ozz-animation runtime.** `UMBRA_WITH_OZZ=ON`, sampling and blending jobs, skinning matrices to the GPU. Spec: SPEC_STAGE 9.4. Accept: ozz sample playback matches ozz's reference output 1e-5.
- [ ] **M7-09 glTF and VRM animation.** glTF 2.0 skins and animations, VRM 1.0 humanoid and expressions. Spec: SPEC_STAGE 9.4. Accept: VG-STG-009 (Khronos Fox, CesiumMan downloaded at test time).
- [ ] **M7-10 Assimp import.** `UMBRA_WITH_ASSIMP=ON`, FBX/OBJ/DAE import into the model asset; `import_model` implemented (STATUS updated). Spec: SPEC_STAGE 9.4. Accept: import of the test FBX yields the expected node, mesh and bone counts.
- [ ] **M7-11 Audio page: EQ.** Six-band EQ per channel strip with graph display and coefficient crossfade. Enable `biquad` (cross-check only). Spec: EMAD 5.3. Accept: magnitude response vs analytic within 0.01 dB; zipper-free parameter sweep (no sample discontinuity above -90 dBFS).
- [ ] **M7-12 Dynamics.** Expander/gate, compressor with sidechain, limiter with true-peak look-ahead and latency compensation. Spec: EMAD 5.4. Accept: static curves and ballistics vs reference implementation 1e-6 (f64).
- [ ] **M7-13 Loudness metering.** Momentary, short-term, integrated with gating, LRA, true peak 4x; loudness panel and normalise. Enable `ebur128` (cross-check only). Spec: EMAD 5.7. Accept: VG-AUD-002 (EBU Tech 3341/3342 within +/-0.1 LU; vs `ebur128` within 0.05 LU).
- [ ] **M7-14 Buses, sends and automation.** Main/Submix/Aux buses, sends pre/post, patch matrix, delay compensation, automation modes Off/Read/Touch/Latch/Write. Spec: EMAD 5.5, 5.6. Accept: VG-AUD-003 (32 tracks, 10 min, no allocation, 0 xruns); automation write/read round trip exact.
- [ ] **M7-15 Deliver page.** Render settings, presets in `assets/render_presets/`, render queue with snapshots, `.part` files, background rendering, `umbra-app --render`. Spec: EMAD 6. Accept: VG-DLV-001 for every built-in preset; ProRes 422 HQ 1080p renders >= 2x real time.
- [ ] **M7-16 Hot-reload WGSL user FX.** Enable `notify`. File watching, re-parse and validate, pipeline swap between frames, parameter preservation by name, error badges. Spec: EMAD 12.2. Accept: test edits a user FX file while rendering frames; next frame uses the new shader; a syntax error keeps the old pipeline and reports line and column.
- [ ] **M7-17 Lua and Rhai scripting.** Enable `mlua`, `rhai`. Sandboxed API, undo grouping, macros recorder, script console. Spec: EMAD 12.5. Accept: sandbox escape tests (no `io`, `os.execute`, native `require`); recorded macro replays to the identical project RON.

### M7 Verification Gate

| # | Command | Pass criterion |
|---|---|---|
| 1 | `.\tools\ci.ps1 -Full` | `ALL GATES PASSED` |
| 2 | `cargo test -p umbra-audio --release` | VG-AUD-002 conformance passes |
| 3 | `cargo run -p umbra-app --release -- --render tests/projects/deliver_reference.umbra --timeline Main --preset prores-422-hq --out target/m7_prores.mov` | exit 0; probe shows `apch`, 1920x1080, exact frame count; >= 2x real time |
| 4 | `cargo test -p umbra-app -- deliver_presets` | VG-DLV-001 for every built-in preset |
| 5 | `cargo test -p umbra-stage -p umbra-app -- --include-ignored rig toon gltf` | VG-STG-007 (`toon_glb`), 008, 009 pass |
| 6 | `cargo test -p umbra-gpu -- hot_reload` and `cargo test -p umbra-ui -- scripting` | pass |
| 7 | `python tools/check_gates.py` and `docs/STATUS.md` | 0 violations; Open Stubs table contains only optional runtime features |
