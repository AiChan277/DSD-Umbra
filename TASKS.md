# DSD Umbra — Implementation Tasks

| Field | Value |
|---|---|
| Document ID | UMBRA-TASKS |
| Version | 1.1 |
| Date | 2026-12-11 |
| Owner / Licensor | Rachel (AiChan277) |
| Rules | `AGENTS.md` (R-01 to R-19). A box is checked only when the task's acceptance check and `.\tools\ci.ps1` pass. |

Conventions:

* Task id `M<milestone>-<nn>`; commit messages start with the id (R-06).
* "Spec" names the normative sections; "Accept" is the task's own check, run in addition to the full
  gate. Tolerances are ARCHITECTURE section 11.3 unless the task states otherwise.
* PAR tasks compare against DaVinci Resolve on the Licensor's machine (Resolve 21.1.1 installed at
  `D:\BlackMagicDesign`, used clean-room only per REFERENCES 1.2 and R-19: GUI, black-box
  measurement and the documented scripting API, never disassembly); reference frames and exports
  stay outside the repository, with hashes in `docs/reference/MANIFEST.toml`.
* Each milestone ends with a **Verification Gate**: run every command, in order, from a clean
  `cargo clean` build; every pass criterion must hold; then write `docs/phases/M<n>-report.md`.
* Every gate ends with row **V** (vendor matrix, R-15): the GPU steps are repeated on NVIDIA, AMD and
  Intel, on DX12 and Vulkan, plus Microsoft WARP in CI, and the results are recorded per adapter.
* Scope: M1 to M7 build the product; M8 (classical Studio features) and M9 (Neural Engine features)
  complete DaVinci Resolve Studio parity (UMBRA-SPEC-STUDIO).

---

## M1 — Foundation: workspace, native build, core model, shader library, CPU reference, GUI shell

- [x] **M1-01 Cargo workspace and lints.** Eight crates (`umbra-core`, `-gpu`, `-stage`, `-color`, `-audio`, `-ffi`, `-ui`, `-app`), edition 2024, pinned toolchain 1.100.0, workspace lints (`unsafe_code = "deny"` outside `umbra-ffi`, clippy pedantic subset), `rustfmt.toml`, `deny.toml`. Spec: ARCH 3, ADR-0001. Accept: `cargo clippy --workspace --all-targets -- -D warnings` clean.
- [x] **M1-02 Native build and cxx bridge.** Root `CMakeLists.txt`, `CMakePresets.json` (`windows-debug`, `windows-release`, `windows-full`), `vcpkg.json`, modules `cpp/common`, `cpp/media_io`, `cpp/color_ocio`, `cpp/model_3d`, `cpp/bridge`; `umbra-ffi/build.rs` drives CMake; `.cube` parser with 1D shaper and tetrahedral 3D evaluation in C++; compiled-out backends return `Status::Unsupported`. Spec: ARCH 8, ADR-0003, SPEC_COLOR 9. Accept: `ctest --preset windows-debug` and `cargo test -p umbra-ffi` (5 tests) pass.
- [x] **M1-03 Core data model.** Ids (ULID), `Rational` time, SMPTE drop-frame timecode, `FrameRange`, timeline (tracks, clips, no-overlap invariant, 29 composite modes), Stage scene model, colour node graph (acyclic check), Bezier keyframes (auto tangents, cycle extrapolation), undo stack with merge and groups, RON `.umbra` with magic and version check. Spec: ARCH 5, EMAD 2, SPEC_STAGE 11. Accept: `cargo test -p umbra-core`.
- [x] **M1-04 CPU reference math.** `umbra-color` (transfer functions DI/ACEScct/sRGB/BT.1886/PQ/HLG, UWG matrices, Bradford, CCT, luma, Primaries in RM18 order), `umbra-stage` (optics magnification and penumbra, lens CoC and FOV, fog and Henyey-Greenstein, PCG noise), `umbra-audio` (RBJ biquads, K-weighting, compressor/gate curves, pan laws). Spec: SPEC_COLOR 3, 7.1; SPEC_STAGE 3, 5, 6; EMAD 5. Accept: VG-CLR-001, VG-CLR-002, VG-STG-001, VG-AUD-001.
- [x] **M1-05 Shader library.** 28 WGSL files (`common`, `color`, `compositing`, `scopes`, `stage`, `user_fx_examples`), `//!include` preprocessor, user FX annotation parser, VRAM budget model. Spec: ARCH 6.3, 6.4; EMAD 12.2. Accept: `umbra-app --validate-shaders --shaders shaders` reports 28 passed, 0 failed.
- [x] **M1-06 CLI and CPU reference renderer, UI data.** `umbra-app --info`, `--validate-shaders`, `--make-test-scene`, `--render-test` (CPU reference: solid and gradient generators, Normal composite, Rec.709/sRGB output) with golden images; command registry, DaVinci/Premiere/Blender keymaps, themes, workspace presets with invariants. Spec: ARCH 11, 13; EMAD 12. Accept: `cargo test -p umbra-app` (golden byte-exact), `cargo test -p umbra-ui`.
- [x] **M1-07 GPU device, texture pool and render graph.** Enable reserved pins `wgpu`, `pollster`, `bytemuck`, `slotmap`. `umbra-gpu::device` (adapter enumeration and selection per GV-6, DX12 first on Windows, shaders and passes follow GV-1 to GV-5, required features and limits per ARCH 6.1, device-lost handling), `TexturePool` (`Rgba32Float` storage textures keyed by size/format, frame-scoped leases, VRAM budget from `budget.rs`), `RenderGraph` (passes declare reads/writes; topological order; transient aliasing; one submit per frame), shader module cache with include expansion. Implement `--render-test --backend gpu` for everything the CPU reference supports (generators, Normal composite, output encode) with readback to PNG. Spec: ARCH 6.1, 6.2, 6.5, 6.6, 11. Accept: new test `gpu_matches_cpu_reference` renders both golden scenes on the GPU, max abs diff <= 1 and mean <= 0.05 against the CPU PNG; test `pool_reuses_textures` (second frame allocates 0 textures); on a machine without an adapter the test prints the reason and the gate records it as skipped only in CI, never locally (R-13).
- [x] **M1-08 Theme, fonts and icon atlas.** `tools/fetch_fonts.ps1` (Open Sans with tnum, Noto Sans JP subset; pinned SHA-256; OFL texts copied to `assets/fonts/`), theme loader applies tokens (UI_TOKENS 1 to 5) including density and per-monitor DPI, icon atlas built from `docs/design/icons/**/*.svg` with `resvg` (allowlist entry first) into an SDF or MSDF atlas at build time. Spec: UI_TOKENS. Accept: unit test renders every icon into the atlas without missing glyphs; contrast test asserts the AA ratios in UI_TOKENS 2.
- [x] **M1-09 GUI shell.** Enable `winit`, `dear-imgui-*`. Main window with menu bar, page content dock space and bottom page switcher (EMAD 1.1, 1.2); six pages with their default panels as empty but titled panels; multi-viewport tear-off (`ConfigFlags::VIEWPORTS_ENABLE`), docking; UI renders through the shared wgpu device. `umbra-app` with no headless flag opens the GUI (remove the exit-3 path from STATUS). Resolve parity and Umbra identity per UI_TOKENS 8 (UI-P1 to UI-P6 layout, UI-M1 to UI-M7 differences, names of 8.3, layout PAR of 8.4 for the empty shell; add the trademark-string rule to `check_gates.py`). Spec: ADR-0002, ARCH 10, EMAD 1, UI_TOKENS 8. Accept: `umbra-app --gui-smoke` (new flag) opens the window offscreen-capable, switches through the six pages, tears off the Scopes panel into an OS window, re-docks it, exits 0, and prints frame times (idle p95 <= 8 ms on the reference machine).
- [x] **M1-10 Command dispatch, keymaps, command palette.** Menu items, toolbar buttons and shortcuts dispatch command ids through one dispatcher with page context (EMAD 12.4); keymap preset switching at runtime; user overlay file; command palette (Ctrl+Shift+P) with fuzzy search; keyboard customisation dialog listing bindings and conflicts. Spec: EMAD 12.4. Accept: test that every command id bound in each preset has a handler or an explicit "disabled until <task>" state shown greyed in menus; `--gui-smoke` presses Shift+6 and asserts the Color page is active.
- [x] **M1-11 Workspace presets in the GUI.** Translate `WorkspacePreset` to ImGui dock builder and viewports and back; save current layout as preset, reset page layout, load the four built-ins; missing monitor fallback to primary. Spec: EMAD 12.1. Accept: VG-UI-003: `--gui-smoke --workspace dual-monitor-grading` loads, saves to a temp file, reloads, and the saved TOML equals the loaded one after normalisation.
- [x] **M1-12 Viewer and display transform.** Viewer panel shows a GPU texture from the render graph with zoom (fit, 100 %, 200 %), pan, checkerboard for alpha, safe-area overlay, pixel picker (scene-linear and display values), display transform per ARCH 7 (UWG/UI or ACEScct working space to Rec.709 Gamma 2.4 or sRGB). Spec: ARCH 7, EMAD 1.3, SPEC_COLOR 12. Accept: picking the centre pixel of `solid_grey` reports the documented scene-linear value and the display value equal to the golden PNG's 8-bit value.

- [x] **M1-13 GPU vendor matrix support.** `--gpu-adapter <index|name|warp>` and Preferences > Hardware; `--info` lists every adapter (vendor id, device id, backend, driver, limits, memory budget); `umbra-app.exe` exports `NvOptimusEnablement` and `AmdPowerXpressRequestHighPerformance` (linker `/EXPORT` in `build.rs`); DXGI `QueryVideoMemoryInfo` and budget-change notification in `cpp/common` through the bridge (enable `windows` crate or C++ DXGI); device-loss recovery (rebuild pools and graph, viewer notice); CI job runs the GPU tests on WARP (`--gpu-adapter warp`). Spec: ARCH 6.1.1 (GV-6 to GV-10), 9.3, 15.1, ADR-0006. Accept: `dumpbin /exports target\release\umbra-app.exe` lists both symbols; `--info` on the developer laptop lists the NVIDIA and the Intel adapters; `gpu_matches_cpu_reference` passes with `--gpu-adapter` set to each of them and to WARP; a simulated device loss (`--debug-lose-device-after 30`) recovers and the next frame equals the golden frame.

### M1 Verification Gate

| # | Command | Pass criterion |
|---|---|---|
| 1 | `.\tools\ci.ps1` | prints `ALL GATES PASSED` (G0 to G8) |
| 2 | `cargo test -p umbra-gpu -- --include-ignored` | `gpu_matches_cpu_reference` and `pool_reuses_textures` pass on the local GPU |
| 3 | `cargo run -p umbra-app -- --render-test tests/scenes/gradient_over_solid.umbra --frame 0 --backend gpu --out target/m1_gpu.png` | exit 0; image matches `tests/golden/expected/gradient_over_solid_f0.png` within max 1 / mean 0.05 |
| 4 | `cargo run -p umbra-app --release -- --gui-smoke` | exit 0; log shows six pages visited, one tear-off and redock, idle UI frame p95 <= 8 ms |
| 5 | `cargo run -p umbra-app --release -- --gui-smoke --workspace dual-monitor-grading` | exit 0; preset round trip equal |
| 6 | `python tools/check_gates.py` | 0 violations; `docs/STATUS.md` no longer lists the GUI and GPU backend stubs |
| 7 | `dumpbin /exports target\release\umbra-app.exe` | `NvOptimusEnablement` and `AmdPowerXpressRequestHighPerformance` exported |
| 8 | `cargo run -p umbra-app --release -- --info` | every adapter listed with vendor id and memory budget |
| V | Vendor matrix (R-15): repeat every GPU step above on NVIDIA, AMD and Intel, DX12 and Vulkan; WARP in CI | results per adapter in `docs/phases/M1-report.md`; an AMD row marked "pending hardware" blocks the close |

---

## M2 — Media I/O

- [x] **M2-01 FFmpeg backend and probe.** vcpkg FFmpeg with LGPL features only (ADR-0005; configure line printed by `--info`), `UMBRA_WITH_FFMPEG=ON` in `windows-full`, `probe()` fills `MediaInfo` including colour tags and start timecode; `umbra-app --probe <file>` prints JSON. Test media generated at test time with the FFmpeg CLI from vcpkg (`testsrc2`, `sine`; 8-bit 4:2:0 H.264 via `h264_mf` or OpenH264, ProRes 422 HQ 10-bit, DNxHR HQX, PNG sequence, WAV) into `target/test-media/`, never committed. Spec: EMAD 7. Accept: VG-MED-001.
- [x] **M2-02 Decode and frame-accurate seek.** Reader with packet demux, decoder, 8-frame look-ahead, PTS to frame mapping, VFR conform, reader pool. Spec: EMAD 7.1. Accept: VG-MED-002 (200 random seeks bit-exact against sequential decode for each test file).
- [x] **M2-03 Hardware decode.** Hardware first (HR-13). D3D12VA, D3D11VA, NVDEC, QSV on Windows, Vulkan Video on the Vulkan backend, dav1d for software AV1 (VAAPI, VideoToolbox code paths compile behind cfg), fallback to software on error, `hw_decoders` reported. Spec: EMAD 7.2. Accept: decode of the H.264 and HEVC test files with hardware equals software decode within 1 code value per plane (decoder rounding), and a forced hardware failure falls back without error.
- [x] **M2-04 Planes to RGBA32F on the GPU.** Staging upload (row pitch 256), `yuv_to_rgb.wgsl` (BT.601/709/2020 NCL, video/full range, chroma siting, 4:2:0 and 4:2:2 upsampling), input colour space conversion to the working space. Spec: EMAD 7.3, ARCH 9. Accept: VG-MED-003 golden frames; GPU vs CPU reference conversion 1e-4 relative.
- [x] **M2-05 Audio decode and resample.** Planar f32 decode, `rubato` sinc resampler to the project rate, 2 s read-ahead cache. Spec: EMAD 7.4. Accept: 44.1 kHz sine resampled to 48 kHz has THD+N below -100 dB and the expected frequency within 0.01 Hz.
- [x] **M2-06 Proxies and caches.** Proxy generation on T6 (ProRes 422 Proxy half resolution), fingerprint with `sha2`, proxy mode switch, thumbnail and waveform caches, render cache key. Spec: EMAD 8, ARCH 6.6. Accept: proxy of a moved original is found by fingerprint; proxy frame N equals original frame N downscaled within 8-bit tolerance 2.
- [x] **M2-07 Encode and mux.** Encoders per EMAD 6.3 (NVENC/AMF/QSV/MF for H.264/HEVC/AV1, OpenH264 and SVT-AV1 fallbacks, `prores_ks` with the six profiles, `dnxhd` DNxHR profiles, AAC, PCM, FLAC, Opus), containers MP4/MOV/MKV/MXF, colour tags, HDR metadata; explicit error when a hardware encoder is missing. Spec: EMAD 6.3, 7.5. Accept: for each codec and profile, encode 48 frames of `testsrc2`, probe back: codec, profile FourCC (`apco`, `apcs`, `apcn`, `apch`, `ap4h`, `ap4x` for ProRes), size, rate, frames, colour tags as configured.
- [x] **M2-08 Image sequences.** PNG 8/16-bit and OpenEXR half/float (PIZ, ZIP, DWAA) read and write with chromaticities; sequence pattern detection with gap report. Enable `exr`, `png`, `half`. Spec: EMAD 2.3, 6.3. Accept: EXR float round trip bit-exact; half round trip within half precision; 16-bit PNG round trip exact.
- [x] **M2-09 Media in the render path.** Media clips render through `--render-test` (GPU and CPU reference via the decoded frames); `render_ref` no longer returns Unsupported for media sources. Spec: ARCH 2, 11.2. Accept: new golden scene `media_testsrc2.umbra` (references generated test media) renders frame 0 and frame 47 matching blessed goldens; STATUS updated.

- [x] **M2-10 Hardware video spike and codec probe.** Build FFmpeg with `--enable-d3d12va --enable-d3d11va --enable-vulkan --enable-nvenc --enable-nvdec --enable-amf --enable-libvpl --enable-libdav1d` (LGPL, no nonfree; update `vcpkg.json` features and the `--info` configure line). `umbra-app --info --codecs [--json]` opens a 64x64 session for every codec, profile, bit depth and chroma format of EMAD 7.6 per adapter, records maximum size and session limit, caches by adapter and driver version. Write `docs/phases/M2-hw-matrix.md` with the measured matrix on each available machine and which zero-copy surface type each encoder accepts. Spec: EMAD 7.6, ARCH 9.4, ADR-0007. Accept: VG-HW-001 on the NVIDIA, Intel (and AMD when available) adapters.
- [x] **M2-11 Hardware codec matrix.** Decode and encode every profile the probe reports, including 10-bit and 4:2:2 where supported; Deliver page encoder options (rate control, quality, preset, B-frames, look-ahead, GOP, bit depth, chroma, profile, HDR10 SEI) mapped per encoder, unsupported combinations disabled; split encode across engines with IDR joins. Spec: EMAD 7.5, 7.6. Accept: VG-HW-004 for each probed encoder; a split encode decodes identically to a single-session encode of the same settings within PSNR 0.1 dB.
- [x] **M2-12 Zero-copy interop.** Enable `wgpu-hal`. `crates/umbra-gpu/src/interop/` (D3D12 and Vulkan surface import, fences, plane views) and `cpp/media_io/src/hw_device.cpp` (FFmpeg device and frames contexts created on the renderer's device); Path A decode and GPU encode (ARCH 9.1, 9.2); metric `frames_copied_cpu`; software twin fallback with notice. `unsafe` only in `interop/` with `SAFETY:` comments. Spec: ARCH 9.1 to 9.4, ADR-0007. Accept: VG-HW-002, VG-HW-003, VG-HW-005 on every available vendor, DX12 and Vulkan.
- [x] **M2-13 GPU-accelerated ProRes and DNxHR.** `shaders/codec/` (`idct8x8.wgsl`, `fdct8x8.wgsl`, `prores_dequant.wgsl`, `dnx_dequant.wgsl`) with CPU twins; slice-parallel entropy decode and encode on T4; FFmpeg Vulkan compute ProRes decoder used when probed on the Vulkan backend. FilmCraft's ProRes and DNxHR Rust code (MIT OR Apache-2.0) MAY be adapted under REFERENCES section 2. Spec: ARCH 9.1, EMAD 7.6. Accept: VG-HW-006; 4K ProRes 422 HQ decode >= 48 fps and encode >= 24 fps on the developer laptop's NVIDIA GPU.
- [x] **M2-14 Memory accounting and efficiency.** Labelled pools for every GPU allocation, budgets of ARCH 9.3 from the OS budget with change notifications, `--mem-report` and Help > Memory panel, cache formats per ME-2, eviction per ME-6, forced tiling switch for tests (`--debug-force-tiles 4`). Spec: ARCH 6.5, 9.3, 9.5. Accept: VG-MEM-001 to VG-MEM-003; idle and 4K playback memory targets of ARCH 9.5 on each available vendor.

### M2 Verification Gate

| # | Command | Pass criterion |
|---|---|---|
| 1 | `.\tools\ci.ps1 -Full` | `ALL GATES PASSED` (G0 to G12) |
| 2 | `cargo run -p umbra-app -- --probe target/test-media/prores_hq_10bit.mov` | JSON: codec `prores`, profile `HQ`, 10-bit, 1920x1080, 24000/1001 or 24/1 as generated, frame count exact |
| 3 | `cargo test -p umbra-ffi --features ffmpeg -- seek` | 200/200 seeks bit-exact for each test file |
| 4 | `cargo run -p umbra-app --release -- --decode-bench target/test-media/hevc_4k_10bit.mp4 --seconds 60` (new flag) | hardware decode + upload + RGBA32F conversion sustains >= 24 fps, 0 dropped frames |
| 5 | `cargo test -p umbra-app -- media_` | media golden frames exact |
| 6 | `python tools/check_gates.py` | 0 violations; FFmpeg probe stub removed from STATUS |
| 7 | `cargo run -p umbra-app --release -- --info --codecs --json` | matrix recorded in `docs/phases/M2-hw-matrix.md` for each adapter (VG-HW-001) |
| 8 | `cargo test -p umbra-app --release -- --include-ignored hw_` | VG-HW-002 to VG-HW-006 pass on each adapter |
| 9 | `cargo run -p umbra-app --release -- --decode-bench target/test-media/hevc_4k_10bit.mp4 --seconds 60 --mem-report` | `frames_copied_cpu = 0`; VRAM and RAM within ARCH 9.5 targets (VG-MEM-001) |
| 10 | `cargo test -p umbra-gpu -p umbra-app --release -- mem_` | VG-MEM-002 and VG-MEM-003 pass |
| V | Vendor matrix (R-15): repeat every GPU step above on NVIDIA, AMD and Intel, DX12 and Vulkan; WARP in CI | results per adapter in `docs/phases/M2-report.md`; an AMD row marked "pending hardware" blocks the close |

---

## M3 — Edit page and playback

- [x] **M3-00a Project Manager at boot.** Shown at start unless the "reload last project" preference is on (default off, as in Resolve): local project library with grid and list views, create, open, rename, move to trash, import and export of a project archive, recent projects, sort and search. Own layout and visuals (UI-M7). Spec: ADR-0009, EMAD 2 (Project Manager section added with this task), survey section 2. Accept: UI script creates, renames, reopens and archives a project; the archive re-imports to an equal `.umbra` (RON equality).
- [x] **M3-00b Preferences and Project Settings.** Category dialogs following Resolve's options where they exist: System (Memory and GPU, Media Storage, Decode Options, Audio I/O), User (UI Settings, Project Save and Load, Playback, Keyboard), Project (Master Settings, Image Scaling, Color Management, General Options, Capture and Playback). Cancel discards, Save applies; values persist in `<data>/preferences.toml` and the project. Spec: EMAD 2, survey section 5. Accept: every listed field round-trips; Cancel leaves files byte-identical.
- [x] **M3-00c Command catalog and menus.** Full menu bar (File, Edit, Trim, Timeline, Clip, Mark, View, Playback, page menus, Workspace, Help) generated from one command catalog that also feeds the command palette and a Keyboard Customization dialog (search, conflict display, preset switching). Commands without an implementation are shown disabled with their owning task id in the tooltip. Spec: EMAD 12, survey section 4. Accept: a test asserts every menu item maps to a catalog command and every catalog shortcut is unique per page context.
- [x] **M3-00d Panel content and density.** Per-panel toolbars, Media Storage and Media Pool with thumbnails and list view, empty-state messages instead of placeholder text, UI-P6 density at 1920x1080 and 3840x2160 at 200 %. Spec: UI_TOKENS 8, survey section 6. Accept: layout PAR (UI_TOKENS 8.4) for Media and Edit within 5 %; screenshots in the M3 report.
- [x] **M3-01 Media page.** Media Storage browser with hover scrub, Media Pool bins and Smart Bins, metadata panel and editable fields, import (Ctrl+I), relink by name and fingerprint, clip colours. Enable `indexmap`, `insta`. Spec: EMAD 3. Accept: snapshot tests (`insta`) of pool model after import of the test media set; relink test.
- [x] **M3-02 Source viewer and JKL.** Shuttle speeds 1, 2, 4, 8, 16, 32x both directions, K+J/K+L stepping, I/O marks, markers, source timecode. Spec: EMAD 3.4. Accept: transport state-machine unit tests for every key sequence in EMAD 3.4.
- [x] **M3-03 Timeline widget.** Track headers, ruler, zoom, clip drawing with thumbnails and waveforms, playhead, In/Out, snapping indicators; virtualised drawing (only visible clips). Spec: EMAD 4.8, UI_TOKENS. Accept: 10 000-clip timeline draws in <= 2 ms CPU per frame in `--gui-smoke --bench-timeline`.
- [x] **M3-04 Edit operations.** Insert F9, Overwrite F10, Replace F11, Place on Top F12, Append Shift+F12, Ripple Overwrite Shift+F10, Fit to Fill Shift+F11 (PAR), three-point rules, source patching, auto-select. Spec: EMAD 4.2. Accept: one unit test per row of the EMAD 4.2 table; VG-EDT-001 property test (part 1).
- [x] **M3-05 Trimming.** Selection, Trim, Blade tools; ripple, roll, slip, slide, dynamic trim; handle limits; trim viewer. Spec: EMAD 4.3. Accept: unit tests per row of EMAD 4.3; VG-EDT-001 (part 2).
- [x] **M3-06 Blade, delete, ripple delete, lift and extract.** Spec: EMAD 4.4. Accept: VG-EDT-001 complete: 10 000 random command sequences keep I-TL-1 and undo restores the exact prior timeline (RON equality).
- [x] **M3-07 Multitrack GPU compositing.** Render graph builds the clip stack per frame: input sizing, transform (`layer_transform.wgsl`, Catmull-Rom), crop with softness, opacity, Normal composite; compound clips and adjustment clips. Spec: EMAD 4.5, ARCH 2. Accept: golden scenes `three_track_transform`, `compound_nested`, GPU vs CPU max 1.
- [x] **M3-08 Transitions.** Cross Dissolve (Ctrl+T), Dip to Colour, Wipe, Push, Slide, Iris; default 1 s centred; handle check. Spec: EMAD 4.4. Accept: golden frames at progress 0, 0.5, 1 for each transition; audio crossfade -3 dB at midpoint.
- [x] **M3-09 Composite modes.** All 29 modes in `blend_modes.wgsl` and the CPU reference with the excess pass-through rule. Spec: EMAD 4.6. Accept: VG-EDT-002 (29 x 1 000 random pixel pairs GPU vs CPU 1e-5); STATUS updated.
- [x] **M3-10 Audio playback and A/V sync.** Enable `cpal`, `rubato`, `assert_no_alloc` (test-only). Audio engine on T4 with master clock, track mixing (clip gain, fades), device selection, video frame scheduling from the audio clock, dropped-frame counter. Spec: EMAD 10, ARCH 4. Accept: VG-EDT-003 (+/- 1 frame, drift < 1 ms/min), VG-AUD-003 part 1 (no allocation in the callback over 10 min).
- [x] **M3-11 Undo grouping and autosave.** Gesture-level undo groups (a drag is one step), autosave every 2 min with 10 rotating copies, crash recovery prompt. Spec: ARCH 5.3, EMAD 2.2. Accept: kill-and-recover test restores the last autosave; undo of a 500-clip drag <= 5 ms.
- [x] **M3-12 Text generator.** Enable `rustybuzz`, `swash` (pin at first use). Shaping, SDF atlas, layout options, GPU text rendering in scene-linear from display-referred colour. Spec: EMAD 11. Accept: golden `text_title.umbra`; CPU reference renders text (STATUS updated).
- [x] **M3-13 Inspector.** Transform, Cropping, Composite, Retime, Audio, Effects sections for the selected clip; every numeric field keyframeable with the keyframe diamond; drag-scrub, Ctrl-drag fine, double-click reset to default. Spec: EMAD 4.5, 4.7. Accept: UI command tests: changing each field creates exactly one undo step and the value round-trips through `.umbra`.
- [x] **M3-14 Interchange.** OTIO, EDL CMX 3600, FCPXML import/export. Enable `serde_json`, `quick-xml`. Spec: EMAD 9. Accept: VG-EDT-004 round trips of the reference timelines; unsupported elements listed in the report.
- [x] **M3-15 Retime.** Constant speed (including reverse), Retime Controls (Ctrl+R) with speed points and ramps, Nearest and Frame Blend interpolation (Optical Flow arrives with M5-04). Spec: EMAD 4.4. Accept: 50 % speed shows each source frame twice (Nearest); frame blend mid-frame equals the average of neighbours within 1e-6.
- [x] **M3-16 Cut page.** Source tape and dual timeline (upper overview, lower detail), Sync Bin with multicam angle grid, Smart Insert / Append / Ripple Overwrite / Close Up / Place on Top / Source Overwrite edit buttons, Insert mode menu (video and audio, video only, audio only), Transitions, Titles and Effects libraries, Inspector, full-screen multiview; all edits go through the M3-04 to M3-06 timeline commands. Original page icon. Spec: ADR-0009, EMAD 1.2 (Cut section added with this task). Accept: UI script performs one edit of each button kind and the timeline equals the Edit-page reference RON; layout PAR (UI_TOKENS 8.4) for the Cut page.
- [x] **M3-17 Photo page.** Album and filter sidebar, still-image grid, Raw / Photo / Effects / File Inspector tabs (source transform, crop with overlay, Temp, Tint, Lift, Gamma, Gain, Contrast, Pivot, Midtone detail, Shadows, Highlights, Saturation, Hue; rating, flags, colour tag, keywords), histogram, Quick Export presets; the adjustments evaluate through the Color page corrector (CPU reference first). Original page icon. Spec: ADR-0009, EMAD 1.2 (Photo section added with this task). Accept: golden stills for each adjustment at three values GPU vs CPU max 1; metadata edits round-trip through `.umbra`; layout PAR for the Photo page.
- [x] **M3-18 Licence-gated camera formats.** Detect Blackmagic RAW, ARRIRAW, ARRICORE, REDCODE RAW, Nikon N-RAW and Canon Cinema RAW Light from public container information on import; keep the clip in the pool marked "Licence required"; any render of it fails with the licence message instead of black frames. Licensor decision 2026-12-19. Spec: EMAD 3.6, R-18. Accept: header-only fixtures built from the verified signatures are detected and ordinary QuickTime/MXF fixtures are not; a gated clip imports, round-trips through `.umbra`, and rendering it returns `LicenceRequired` with the message; detection confirmed on the BRAW and ALEXA 35 sample files.
- [x] **M3-19 Cineon image sequences.** Import and play `.cin` frames and sequences with a native reader (FFmpeg has none). Licensor request 2026-12-19. Spec: EMAD 7.3, [CIN45]. Accept: a synthetic 10-bit Cineon frame decodes to its exact code values in both byte orders; unsupported packing returns `UnsupportedFormat`; the 542-frame 4K sample sequence imports as one clip with 4096x1716 and renders a frame.
- [x] **M3-PAR Edit parity.** Verify page shortcuts (Shift+2 to Shift+8, plus the Photo page shortcut if Resolve 21 assigns one), Fit to Fill, Lift/Extract keys, roll/ripple-trim keys, Select Clips Forward direction, zoom keys, viewer playback behaviour against Resolve 20; update keymaps and specs; record results in the M3 report.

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
| V | Vendor matrix (R-15): repeat every GPU step above on NVIDIA, AMD and Intel, DX12 and Vulkan; WARP in CI | results per adapter in `docs/phases/M3-report.md`; an AMD row marked "pending hardware" blocks the close |

---

## M4 — Color page: colour management, node graph, primaries, LUTs, scopes

- [x] **M4-01 OpenColorIO backend.** `UMBRA_WITH_OCIO=ON`, built-in config `builtin://umbra-studio-v1` shipped as `assets/ocio/umbra-studio-v1/config.ocio` (UWG/UI, ACEScct, ACES2065-1, Rec.709, sRGB, Rec.2100 PQ/HLG, camera logs: ARRI LogC3/LogC4, Sony S-Log3/S-Gamut3.Cine, Canon Log 3, Panasonic V-Log, RED Log3G10, Blackmagic Film Gen 5), baked to shaper + 65^3 LUT per transform for the GPU. Spec: SPEC_COLOR 4. Accept: OCIO CPU processor vs baked GPU LUT, 1e6 samples, max error 1e-4 in log space; STATUS updated.
- [x] **M4-02 Colour science and output spaces.** Project colour science (UmbraManaged UWG/UI default, ACEScct), input CSC per clip, timeline space, output space and display transforms (Rec.709 Gamma 2.4, sRGB, Rec.2100 PQ 1000 nits, HLG), Umbra Tone Map, gamut compression. Spec: SPEC_COLOR 3, 4. Accept: CPU reference supports all output spaces and ACEScct (STATUS updated); golden ramps per output space.
- [x] **M4-03 Node graph compiler.** Levels Pre-Clip, Clip, Post-Clip, Timeline; node kinds (Corrector, Parallel Mixer, Layer Mixer, Key Mixer, Splitter/Combiner, Outside, Shared, Compound, CustomWgsl); RGB and key ports; compile to render-graph passes with fused/split Corrector rule; node sizing. Spec: SPEC_COLOR 5, 6. Accept: VG-CLR-004 (test `M4-03-T2` fused vs split 1e-6), VG-CLR-006 (12 reference graphs golden).
- [x] **M4-04 Node editor UI.** Node canvas with RGB (green) and key (blue) ports, shortcuts Alt+S, Shift+S, Alt+K, Alt+P, Alt+L, Alt+O, Alt+Y, Alt+C/Q/G/B, Ctrl+D, Alt+D; drag connections, node labels, thumbnails, level selector, clip strip. Spec: SPEC_COLOR 5.4, 13. Accept: scripted UI test performs every editing operation of SPEC_COLOR 5.4 and the resulting graph equals the expected RON.
- [x] **M4-05 LUT parity.** `lut3d.wgsl` tetrahedral, shaper support, node LUT position (Post default), LUT browser data model. Spec: SPEC_COLOR 6.2, 9. Accept: VG-CLR-005 (GPU vs C++ 1e-5 for 17/33/65 cubes, 1e6 inputs).
- [x] **M4-06 Primaries palette (full).** Wheels and bars modes, Lift/Gamma/Gain/Offset, Contrast/Pivot, Saturation/Hue/Lum Mix, Temp/Tint, Midtone Detail, Color Boost, Shadows/Highlights, Auto balance; RGB Mixer. Spec: SPEC_COLOR 7.1, 7.5. Accept: VG-CLR-003 (GPU vs CPU 1e-5 over 4096 pixels x 256 states); wheel interaction tests (drag ring, Ctrl fine, reset).
- [x] **M4-07 Log wheels.** Shadow/Midtone/Highlight/Offset with Low/High Range, Low/High Soft. Spec: SPEC_COLOR 7.2. Accept: CPU tests of range partition sums; GPU vs CPU 1e-5.
- [x] **M4-08 HDR wheels.** Zones (Black, Dark, Shadow, Light, Highlight, Specular, Global) with exposure-stop ranges, falloff. Spec: SPEC_COLOR 7.3. Accept: zone weights partition of unity tests; GPU vs CPU 1e-5.
- [x] **M4-09 Curves.** Custom (YRGB, linked, soft clip), Hue vs Hue/Sat/Lum, Lum vs Sat, Sat vs Sat, Sat vs Lum; monotone Fritsch-Carlson where required; baked to 1D/2D textures. Enable `criterion`. Spec: SPEC_COLOR 7.4. Accept: curve evaluation benches; GPU vs CPU 1e-5.
- [x] **M4-10 Scopes.** Parade, Waveform, Vectorscope (2X zoom, skin tone line at 123 degrees), Histogram, CIE 1931 chromaticity; GPU accumulate with integer atomics and resolve; Low/High range lines 0.30/0.70 default; Colorize, Extents, Combine. Spec: SPEC_COLOR 11. Accept: VG-CLR-007 (bin-exact bars), VG-CLR-008 (<= 2.0 ms for all five at 1080p).
- [x] **M4-11 Color viewer tools.** Wipe (still vs live, horizontal/vertical/mix/alpha), split screen, highlight (Shift+H) and B/W highlight (Alt+Shift+H), bypass all (Shift+D), enhanced viewer, unmix. Spec: SPEC_COLOR 12. Accept: golden wipe and highlight frames.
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
| V | Vendor matrix (R-15): repeat every GPU step above on NVIDIA, AMD and Intel, DX12 and Vulkan; WARP in CI | results per adapter in `docs/phases/M4-report.md`; an AMD row marked "pending hardware" blocks the close |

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
| V | Vendor matrix (R-15): repeat every GPU step above on NVIDIA, AMD and Intel, DX12 and Vulkan; WARP in CI | results per adapter in `docs/phases/M5-report.md`; an AMD row marked "pending hardware" blocks the close |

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

- [ ] **M6-10 Composite page shell and node editor.** Node-based compositor page (ADR-0009): two viewers, node editor (add-tool context menu by category, find, arrange, thumbnails, pipe routing, groups), Inspector with Tools and Modifiers tabs, Effects library, Spline and Keyframes editors, clip-input and output nodes bound to the current timeline clip; the composition compiles to render-graph passes like Stage scenes. Umbra tool names and original icons only (UI_TOKENS 8.3). Original page icon. Spec: ADR-0009, SPEC_STAGE 12 (shared graph), Composite spec section added with this task. Accept: UI script builds media-in, transform, merge, media-out; the rendered frame equals the CPU reference within max 1; layout PAR for the Composite page.
- [ ] **M6-11 Composite node set.** Generators (background, noise, gradient, text), Blur family, colour correction, Merge with the 29 composite modes, Transform/Crop/Resize, Masks (rectangle, ellipse, polygon, B-spline, wand), Matte (chroma, luma, delta-style difference key using M6-07), Tracker (point and planar), Warp (grid, displace), Particles (emitter, forces, render), and Stage scene as a node; 3D nodes (image plane, camera, light, renderer) arrive with M7-05 and stay `Unsupported` with that task id until then. Spec: Composite spec section. Accept: one golden per node at default and one changed parameter, GPU vs CPU max 1; STATUS lists any node still `Unsupported`.

### M6 Verification Gate

| # | Command | Pass criterion |
|---|---|---|
| 1 | `.\tools\ci.ps1 -Full` | `ALL GATES PASSED` |
| 2 | `cargo test -p umbra-stage -p umbra-app -- --include-ignored stage` | VG-STG-002 to 007 pass |
| 3 | `cargo run -p umbra-app --release -- --render-test tests/scenes/wayang_two_lamps_colored.umbra --frame 24 --backend gpu --out target/m6.png` | exit 0; matches blessed golden |
| 4 | `cargo run -p umbra-app --release -- --playback-bench tests/scenes/stage_bench.umbra --seconds 30` (new flag) | 1080p 24p, 3 video tracks + 2 Stage layers with penumbra and fog in real time, 0 dropped frames |
| V | Vendor matrix (R-15): repeat every GPU step above on NVIDIA, AMD and Intel, DX12 and Vulkan; WARP in CI | results per adapter in `docs/phases/M6-report.md`; an AMD row marked "pending hardware" blocks the close |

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
- [ ] **M7-18 Windows packaging.** Installer (WiX or MSIX, decided in an ADR) and a portable zip: `umbra-app.exe`, FFmpeg as separate DLLs (LGPL dynamic linking, with the FFmpeg source offer and configure line in `THIRD_PARTY_NOTICES.md`), OCIO config, fonts with OFL texts, shaders, presets, keymaps; no models (downloaded on demand, ADR-0008); file associations for `.umbra`; per-user settings folder; uninstall keeps user data. Spec: ADR-0005, README Getting started. Accept: clean Windows 11 VM (no SDKs) installs, opens the GUI on WARP, renders the golden scene, and uninstalls cleanly; `THIRD_PARTY_NOTICES.md` lists every shipped binary.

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
| V | Vendor matrix (R-15): repeat every GPU step above on NVIDIA, AMD and Intel, DX12 and Vulkan; WARP in CI | results per adapter in `docs/phases/M7-report.md`; an AMD row marked "pending hardware" blocks the close |

---

## M8 — Studio parity: classical image, audio and delivery features

Every feature below is marked "Studio Version Only" in the Resolve manuals (UMBRA-SPEC-STUDIO section 1). Each Resolve FX gets a CPU reference and a GPU/CPU parity test (VG-STU-002) and a PAR comparison item.

- [ ] **M8-01 Video clean feed.** Borderless full-screen output window on a chosen monitor with the display transform, no UI; follows the viewer. Spec: STUDIO 1.1. Accept: `--gui-smoke --clean-feed 1` shows the frame on monitor 1 equal to the viewer texture (read back) bit-exactly.
- [ ] **M8-02 HDR output and light level reports.** HDR10 / scRGB swapchain on HDR-capable Windows displays, PQ and HLG viewer output, MaxCLL/MaxFALL analysis over a range exported to CSV and XML, HDR10 metadata into Deliver. Spec: STUDIO 1.1, SPEC_COLOR HDR sections. Accept: light level report of a generated PQ ramp equals the analytic MaxCLL/MaxFALL; HDR swapchain presents without clipping on the developer laptop display when HDR is on.
- [ ] **M8-03 External scripting API and workflow integrations.** Local JSON-RPC over a named pipe / socket exposing the scripting API of M7-17 (projects, media pool, timelines, render queue); network mode opt-in with a random token; workflow integration panels written in Rhai/Lua. Spec: STUDIO 1.1, EMAD 12.5. Accept: a Python test client imports media, builds a timeline, queues a render and receives completion; unauthenticated network calls are rejected.
- [ ] **M8-04 Remote monitor.** Low-latency viewer stream encoded with the hardware H.264/HEVC encoder (M2-11) over the network to a second Umbra or a browser client (WebCodecs). Spec: STUDIO 1.1. Accept: end-to-end latency <= 150 ms on a LAN measured with an embedded frame counter; the stream stops when the token is revoked.
- [ ] **M8-05 Large formats, high frame rates, second GPU.** Timelines up to 32768 px per side through tiling (ME-4), rates up to 120 fps, render-queue jobs and background analysis on a second adapter. Spec: STUDIO 1.1, ARCH 9.5. Accept: 16K and 32K renders of the golden scenes equal the tiled reference; a render job on the Intel adapter while the viewer plays on NVIDIA completes and matches.
- [ ] **M8-06 Stereoscopic 3D and MV-HEVC.** Stereo clip pairs, side-by-side and top-bottom decode, eye-specific grades, convergence, stereo viewer modes, MV-HEVC encode where probed. Spec: STUDIO 1.1. Accept: SBS round trip exact; MV-HEVC output decodes both views in FFmpeg.
- [ ] **M8-07 Multi-layer EXR, PSD layers, Cryptomatte.** Multi-part EXR and layer selection, PSD layer import, Cryptomatte ID matte picker. Spec: STUDIO 1.1. Accept: Cryptomatte sample files (downloaded at test time) give mattes equal to the reference within 1e-6.
- [ ] **M8-08 Scene cut detection.** Histogram and edge-change detector with adaptive threshold, cut list review UI, apply cuts to the timeline and media page. Spec: STUDIO 1.2. Accept: on a generated 20-shot test film, all 19 cuts found, 0 false positives.
- [ ] **M8-09 IMF and DCP CPL to timeline.** Parse CPL, PKL and ASSETMAP (SMPTE ST 2067, ST 429) into a timeline. Spec: STUDIO 1.2. Accept: the public IMF sample package builds the timeline with exact durations and reel order.
- [ ] **M8-10 Beat detection and music retiming.** Onset strength and dynamic-programming beat tracker (Ellis 2007), beat markers, music editor that retimes a cue to a target duration at beat boundaries with crossfades. Spec: STUDIO 1.2, 1.4. Accept: beat F-measure >= 0.85 on a generated click-track set; retimed cue duration within 1 frame of the target.
- [ ] **M8-11 Motion effects.** Motion-compensated temporal NR and spatial NR, flow-based motion blur, Motion Trails, Smear, Resolve FX Noise Reduction. Spec: STUDIO 1.3. Accept: PSNR gain >= 6 dB on synthetic noisy sequences with known motion; GPU vs CPU parity.
- [ ] **M8-12 Lens distortion and warping.** Brown-Conrady correction with line analysis, Resolve FX Lens Distortion and Warper (mesh pins, shared with M7-02). Spec: STUDIO 1.3. Accept: distortion of a synthetic grid recovered within 0.1 px RMS.
- [ ] **M8-13 Colour and refine Resolve FX.** Lens Blur, Color Compressor, Color Stabilizer, Contrast Pop, Dehaze, False Color, Gamut Mapping, Color Palette, Alpha Matte Shrink and Grow, Sharpen, Sharpen Edges, Soften and Sharpen. Spec: STUDIO 1.3. Accept: VG-STU-002 for each effect; PAR items recorded.
- [ ] **M8-14 DCTL support.** Parser for the DCTL subset (transform and transition kernels, built-ins mapped to WGSL), translation to WGSL validated by naga, errors with line and column. Spec: STUDIO 1.3. Accept: a set of original DCTL test files (written for the test, no third-party DCTL committed) render equal to hand-written WGSL twins within 1e-6.
- [ ] **M8-15 Light and stylise Resolve FX.** Aperture Diffraction, Halation, Lens Flare, Lens Reflections, Abstraction, Pencil Sketch, Stylize, Tilt-Shift Blur, Watercolor, Analog Damage, Detail Recovery, Film Grain, Texture Pop. Spec: STUDIO 1.3. Accept: VG-STU-002 for each effect.
- [ ] **M8-16 Restoration Resolve FX.** Automatic Dirt Removal, Dust Buster, Dead Pixel Fixer, Chromatic Aberration Removal, Deband, Deflicker, Frame Replacer, Patch Replacer. Spec: STUDIO 1.3. Accept: synthetic defects (dust, dead pixels, flicker, banding, lateral CA) reduced by the documented metric per effect.
- [ ] **M8-17 Surface tracker, Match Move, Camera Shake.** Deformable mesh tracker on top of M5-04, match move of a graphic onto a tracked surface, procedural camera shake. Spec: STUDIO 1.3. Accept: tracked mesh error <= 0.5 px on a synthetic warped texture sequence.
- [ ] **M8-18 Patch warping and VR 180.** Vector warp patch tool on the Stage page, VR 180 equirectangular viewer and reframing. Spec: STUDIO 1.3. Accept: reframing of an equirectangular test pattern equals the analytic projection within 0.25 px.
- [ ] **M8-19 Immersive audio.** Channel buses up to 22.2 and 9.1.6, VBAP panning, B-chain monitoring (room EQ, delays), ADM BWF metadata writing (ITU-R BS.2076). Dolby Atmos and Auro-3D renderers stay licence-gated. Spec: STUDIO 1.4. Accept: VBAP gains match the analytic solution; ADM XML validates against the BS.2076 schema.
- [ ] **M8-20 Dialogue matcher and audio assistant.** EQ and reverb matching by spectral envelope, rule-based mix suggestions from loudness and classification. Spec: STUDIO 1.4. Accept: matched EQ reduces the long-term spectral distance by >= 80 % on a synthetic pair.
- [ ] **M8-21 IMF and DCP delivery.** JPEG 2000 (OpenJPEG) with DCI profiles, XYZ conversion, SMPTE ST 429 DCP and IMF App 2E packaging, unencrypted. Spec: STUDIO 1.5. Accept: packages validate with an open DCP/IMF validator; round trip decode equals the source within the codec's PSNR target.
- [ ] **M8-22 Codec plugin interface.** Stable C ABI for third-party encoder plugins, discovery and sandboxed loading; no proprietary encoder shipped. Spec: STUDIO 1.5. Accept: a test plugin (raw YUV writer) appears in Deliver and produces correct output.

### M8 Verification Gate

| # | Command | Pass criterion |
|---|---|---|
| 1 | `.\tools\ci.ps1 -Full` | `ALL GATES PASSED` |
| 2 | `python tools/check_gates.py` | VG-STU-001: every task id in UMBRA-SPEC-STUDIO exists in TASKS.md |
| 3 | `cargo test --workspace --release -- --include-ignored studio_` | VG-STU-002 for every M8 effect |
| 4 | PAR session against Resolve Studio 20 | VG-STU-PAR items recorded in `docs/phases/M8-report.md` |
| V | Vendor matrix (R-15): repeat every GPU step above on NVIDIA, AMD and Intel, DX12 and Vulkan; WARP in CI | results per adapter in `docs/phases/M8-report.md`; an AMD row marked "pending hardware" blocks the close |

---

## M9 — Studio parity: Umbra Neural Engine features

Models, licences and runtime per UMBRA-SPEC-STUDIO section 3 and ADR-0008. Every model: VG-STU-003.

- [ ] **M9-00 Neural runtime spike.** New crate `umbra-neural` with the `NeuralRuntime` trait; implementations with `ort` (Windows ML / DirectML / vendor providers and CPU) and with Burn on wgpu; benchmark segmentation, depth and speech models on each vendor; record the decision in ADR-0008; `assets/models/models.toml` with URL, SHA-256, licences; consent dialog and verified download. Spec: STUDIO 3, ADR-0008, ARCH ME-9. Accept: GPU vs CPU provider within the recorded tolerances on all available vendors; tampered download rejected.
- [ ] **M9-01 Speech recognition and subtitles from audio.** Word-timestamped transcription, subtitle segmentation rules (characters per line, lines, duration, gaps). Spec: STUDIO 1.2. Accept: word error rate on a public-domain speech test set within 2 points of the model's published figure; subtitle rules never violated.
- [ ] **M9-02 Transcript panel and text-based editing.** Transcript view, search, select text to set In/Out, delete text to ripple-delete, append to timeline. Spec: STUDIO 1.2. Accept: deleting a sentence removes exactly its word-time range (frame-accurate).
- [ ] **M9-03 Magic Mask.** Promptable segmentation with temporal propagation, stroke prompts, refinement controls, mask output to the node key input. Spec: STUDIO 1.3. Accept: IoU >= 0.85 on a public-licence segmentation test clip set.
- [ ] **M9-04 Super Scale and Speed Warp.** Super-resolution 2x/3x/4x with tiling; neural frame interpolation for retime (Speed Warp). Spec: STUDIO 1.1. Accept: PSNR above bicubic by the model's documented margin; tiled output equals untiled within 1e-3.
- [ ] **M9-05 Depth Map and Relight.** Monocular depth (commercially licensed weights only), depth-derived normals, virtual lights. Spec: STUDIO 1.3. Accept: depth ordering accuracy on a synthetic rendered scene >= 0.9.
- [ ] **M9-06 Object Removal.** Clean-plate temporal fill from optical flow plus neural inpainting for unseen pixels. Spec: STUDIO 1.3. Accept: removal of a synthetic moving object on a static background reconstructs within PSNR 35 dB.
- [ ] **M9-07 Audio classification.** Dialogue, music, effects, ambience tags into clip metadata; inputs for the audio assistant (M8-20). Spec: STUDIO 1.2. Accept: accuracy >= 0.9 on a CC0 test set.
- [ ] **M9-08 Faces: people keywords, Beauty, Face Refinement.** Face detection and embedding clustering, user-named clusters, landmarks and skin mask for retouching. Spec: STUDIO 1.2, 1.3. Accept: clustering purity >= 0.95 on a consented or synthetic face set.
- [ ] **M9-09 Neural shot boundary detection.** Quality mode of M8-08. Spec: STUDIO 1.2. Accept: F1 above the classical detector on the dissolve test set.
- [ ] **M9-10 Smart Reframe.** Saliency and object tracking, smoothed reframing path to a target aspect, editable keyframes. Spec: STUDIO 1.2. Accept: tracked subject stays inside the frame for 100 % of a synthetic test sequence.
- [ ] **M9-11 IntelliScript.** Align takes' transcripts to a script, build the assembly timeline with best takes. Spec: STUDIO 1.2. Accept: a generated three-take test project assembles in script order.
- [ ] **M9-12 Animated subtitles.** Word-timed subtitle styles driven by transcript timestamps. Spec: STUDIO 1.2. Accept: highlight timing equals the word timestamps within one frame.
- [ ] **M9-13 IntelliCut and multicam SmartSwitch.** Voice activity, silence removal, speaker diarisation, active-speaker angle switching. Spec: STUDIO 1.2. Accept: diarisation error rate within the model's published range on a test set; switch points within 2 frames of speaker changes.
- [ ] **M9-14 Voice Isolation and Dialogue Leveler.** Source separation as a real-time-safe track FX with latency reporting, dialogue leveler as VAD-gated loudness rider. Spec: STUDIO 1.4. Accept: SDR improvement on a mixed speech/music set within the model's published range; plugin delay compensated.
- [ ] **M9-15 Voice Convert.** Only voice models with documented consent shipped by the Licensor; no import of arbitrary voice models. Spec: STUDIO 1.4, ADR-0008. Accept: conversion runs offline; the UI refuses models without a consent record.

### M9 Verification Gate

| # | Command | Pass criterion |
|---|---|---|
| 1 | `.\tools\ci.ps1 -Full` | `ALL GATES PASSED` |
| 2 | `cargo test -p umbra-neural --release -- --include-ignored` | VG-STU-003 for every model on each available vendor |
| 3 | `cargo run -p umbra-app --release -- --mem-report --neural-bench 8k` | peak memory within the Neural Engine budget (ARCH 9.3) at 4K and 8K |
| 4 | PAR session against Resolve Studio 20 | VG-STU-PAR items recorded in `docs/phases/M9-report.md` |
| V | Vendor matrix (R-15): repeat every GPU step above on NVIDIA, AMD and Intel, DX12 and Vulkan; WARP in CI | results per adapter in `docs/phases/M9-report.md`; an AMD row marked "pending hardware" blocks the close |
