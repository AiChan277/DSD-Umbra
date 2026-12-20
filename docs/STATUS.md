# DSD Umbra Implementation Status (`HR-09`)

Updated with every task that changes what works. Every entry point that is not implemented yet returns
`Status::Unsupported` (C++ and the cxx bridge), `RenderError::Unsupported` (CPU reference renderer) or
CLI exit code `3` (`EXIT_UNSUPPORTED`), with a message that names the owning task. It never returns a
wrong result. `tools/check_gates.py` fails if a source file containing `Status::Unsupported` or
`EXIT_UNSUPPORTED` is not listed in the Open Stubs table below.

## Audit & Phase C status (2026-12-20)

This section summarizes the repository state after `AUDIT-2026-12-20-report.md` and Phase C verification (`50c150e..29845a5` + packaging script hardening):

- M2, M3, M4, M5, M6, M7, M8, and M9 remain **reopened / open** in `TASKS.md` (`R-01`): although Phase C (`cec7f00..58f29eb`) resolved shader precision, SLM scopes, Stage shadow/noise/bench/keying, Deliver CLI/GPU ProRes/presets, glTF `VG-STG-009`, media/sync/audio-RT/Studio/licence/packaging fixes and clean `cargo clean -> .\tools\ci.ps1 -Full` (`ALL GATES PASSED` in one cumulative run across all 50 G3 binaries + G0..G12), missing UI panels, live playback pool/cache/audio/rig/3D wiring, M8 UI rebuild, M9 weights/consent, clean VM install, and live Resolve parity sessions stay open.
- Hosted GitHub Actions workflow `.github/workflows/ci.yml` runs on Windows (`UMBRA_WITH_FFMPEG=OFF`, WARP DX12); commit `9bbd01e` fixed `deliver_presets` (`Main` timeline audio decode exits `3`) and wired explicit `skip_unless_full_backends` `SKIPPED` notices in `deliver_presets` and `flat3d_toon_gpu`.

## Milestone Progress

- **M1 — Foundation (workspace, native build, core model, shader library, CPU reference, GUI shell)**: Done (`M1-01`..`M1-13`) on NVIDIA, Intel and WARP; **not certified for AMD hardware, no test unit** (ADR-0010, R-15; `docs/phases/M1-report.md`).
  - Done (M1-01 to M1-13): Cargo workspace with lints; CMake + cxx bridge with the `.cube` LUT parser
    and tetrahedral evaluator; `umbra-core` data model, time and timecode, Bezier keyframes, undo
    stack and RON `.umbra` I/O; colour, stage and audio CPU reference math; 31 WGSL shaders validated
    by naga 30; CPU and wgpu RGBA32F renderers (`umbra-app --render-test`); Open Sans + Noto Sans JP
    fonts, build-time SDF icon atlas, themes; Dear ImGui docking + multi-viewport GUI shell with six
    pages, custom panel chrome tear-off and bottom page switcher; unified command dispatcher with
    page context (`EMAD 12.4`), runtime keymap preset switching, `<data>/keymap.toml` overlay,
    fuzzy Command Palette (`Ctrl+Shift+P`), Keyboard Customisation dialog with visual keyboard and
    conflict highlighting; live bidirectional `WorkspacePreset` docking/viewport export and load
    (four built-ins, `<data>/workspaces/` user presets, missing-monitor primary fallback, `VG-UI-003`);
    GPU viewer and ARCH 7 display transform (`color/csc.wgsl` + `color/viewer_blit.wgsl` ->
    `Rgba8UnormSrgb`, zoom/pan/checkerboard/safe-area, `UWG Lin`/`UWG/UI`/`ACEScct` to `Rec.709 2.4`/
    `sRGB`, scene-linear + display pixel picker verified against `solid_grey`); GPU vendor matrix
    support (`--gpu-adapter`, `Preferences > Hardware`, rich `--info` adapter/limits/budget listing,
    `NvOptimusEnablement` & `AmdPowerXpressRequestHighPerformance` exports, native C++20 DXGI
    `QueryVideoMemoryInfo` & `RegisterVideoMemoryBudgetChangeNotificationEvent` across `cpp/common`
    + `umbra-ffi`, live device-loss recovery with Viewer notice + `--debug-lose-device-after 30`,
    and CI WARP job).
- **M2 — Media I/O**: **Reopened** in `docs/phases/AUDIT-2026-12-20-report.md` (`M2-03`, `M2-04`, `M2-11`, `M2-12` unticked; see `A2-01`..`A2-10`); **not certified for AMD hardware, no test unit** (`ADR-0010`, `docs/phases/M2-report.md`).
  - M2-14: `MemoryLedger` with seven labelled pools (`umbra-gpu/src/memory.rs`); every buffer and
    texture through `GpuDevice::alloc_buffer` / `alloc_texture` (checked by `check_gates.py`), imported
    decoder surfaces registered as `video_surfaces`; budgets from the OS budget applied on change;
    `umbra-app --mem-report` (renderer without GUI window yet, `A2-08`) and Help > Memory panel; `GpuFrameCache` (`Rgba16Float`, LRU, pinning,
    budget-following) and `RamFrameCache` (`umbra-gpu/src/cache.rs`, unwired in playback); tiled render graph executor
    (`TileInfo`, `--debug-force-tiles N`, automatic tiling under budget pressure); wgpu
    `MemoryHints::MemoryUsage`. 4K HEVC Main 10 playback (60 s, 3 frames in flight): NVIDIA DX12 VRAM
    761 MB, NVIDIA Vulkan 1536 MB, Intel DX12 773 MB, Intel Vulkan 845 MB (target 1.6 GB). On a Vulkan
    renderer without a Vulkan Video profile for the stream, D3D12VA frames are imported without a CPU
    copy (`interop/dx12_vk.rs`, ARCHITECTURE 9.1). Neither `GpuFrameCache`, `RamFrameCache`, nor `MediaReaderPool` has a live playback caller yet (`A2-06`).
  - M2-13: ProRes and DNxHD/DNxHR split codec (`crates/umbra-app/src/codec/`, adapted from
    `craft-libs` `f9bc79a` under MIT OR Apache-2.0): T4 slice entropy decode and encode, `shaders/codec/`
    (`idct8x8`, `fdct8x8`, `prores_dequant`, `dnx_dequant`, `prores_slice_bits`) with CPU twins on
    every adapter, GPU slice bit counting for ProRes rate control (exact against the CPU writer),
    and a pipelined multi-frame encoder. 4K ProRes 422 HQ on the RTX 5060 Laptop GPU: decode about
    60 fps, encode about 28 fps (release). FFmpeg `prores_vulkan` stays skipped (EMAD 7.6).
- **M3 — Edit page and playback**: **Reopened** in `docs/phases/AUDIT-2026-12-20-report.md` (`M3-00c`, `M3-00d`, `M3-01..03`, `M3-05`, `M3-07..10`, `M3-16`, `M3-17` unticked; see `A3-01`..`A3-15`); **not certified for AMD hardware, no test unit** (`ADR-0010`, `docs/phases/M3-report.md`).
  - M3-PAR: shortcuts and playback checked against RM21 and EG20; checklist in
    `docs/phases/M3-report.md` section 7. Fixed: Photo page keys (`photo.*`, rejected tag), U cycle,
    Y / Alt+Y Select Clips Forward, Delete ripple-deletes, W dynamic trim, zoom around the playhead
    with Shift+Z toggle, 64x shuttle. Open: PAR-EDT-10 (Lift/Extract keys), PAR-PHO-3 (Photo menu),
    PAR-EDT-2 and the M3-09 mode comparison need a running Resolve.
  - M3 gate 5 tooling: `--gui-smoke --script <FILE>` runs the Rhai smoke-test subset of EMAD 12.5
    (`umbra_ui::script`); `tests/ui/edit_basic.rhai` covers import, insert, ripple trim, blade,
    transition and undo on two committed golden PNGs. Stills probe natively when FFmpeg is absent.
    Lua, events, macros and the console stay M7-17. Deselect All also clears the selected edit
    (PAR-EDT-9).
  - M3-19: Cineon (`.cin`) frames and sequences import and play through a native reader
    (`image_seq::read_cineon`, Kodak Cineon 4.5): RGB 10-bit, packing 5, either byte order; other
    layouts report the unsupported header field. Log code values take the 16-bit display-referred
    path; PAR-CIN-1: "Cineon Film Log" input colour space with M4-01. Verified on a 542-frame
    4096x1716 sequence written by Resolve (`UMBRA_CINEON_SAMPLES`).
  - M3-18: licence-gated camera formats (EMAD 3.6). `umbra_core::licence_gate` recognises
    Blackmagic RAW (`.braw`, QuickTime FourCC `brvo`/`brlt`/`brpx`), ARRIRAW and ARRICORE (MXF
    essence container labels of SMPTE RDD 54 / RDD 61) and, by extension only, REDCODE RAW, Nikon
    N-RAW and Canon Cinema RAW Light. Such clips import marked "Licence required" and every render of
    them stops with `RenderError::LicenceRequired` and the user message. Confirmed on four BRAW
    compression variants and an ALEXA 35 ARRIRAW file (`UMBRA_GATED_SAMPLES`). No decoding.
  - M3-17: Photo page (EMAD 3.5): album with flag, rating and colour filters, viewer with Quick
    Export (PNG 8-bit, OpenEXR half), Inspector with RAW, Photo (histogram, rotate, flips, crop,
    Temp, Tint, Lift, Gamma, Gain, Contrast, Pivot, Midtone Detail, Shadows, Highlights,
    Saturation, Hue), Effects and File (rating, flag, colour tag, keywords). CPU reference
    `umbra_color::photo` with a three-pass GPU twin; 39 goldens (13 adjustments at three values)
    CPU exact, GPU within 1; metadata round-trips through `.umbra`; Photo layout within 5 % of
    Resolve. PAR-PHO-1: Photo grades in Gamma 2.4 code values; PAR-PHO-2: no camera raw controls.
    The histogram and Quick Export grade on the CPU (slow for stills above about 24 MP). Effects
    tab renders from M6-09. Resolve 21 has no Photo page shortcut.
  - M3-16: Cut page (Shift+3) with dual timeline, Smart Insert, Append, Ripple Overwrite, Close
    Up, Place On Top and Source Overwrite (core `edit::EditKind`), insert mode menu, Source Tape,
    Sync Bin angle grid and multiview, Transitions / Titles / Generators library (EMAD 4.9). The
    button sequence equals the Edit-page reference `tests/ui/cut_edits.ron`; Cut layout within 5 %
    of Resolve. PAR-EDT-8: Close Up zooms 150 % without face reframing. Filter effects in the
    library render from M6-09.
  - M3-15: constant speed with reverse (Change Clip Speed, Inspector), speed points with segment
    speeds and ramps (Inspector retime controls, Ctrl+R), Nearest and Frame Blend on CPU and GPU
    (GPU equals CPU within 1e-4 display-encoded). Acceptance passes: 50 % Nearest repeats each
    source frame, Frame Blend mid-frame equals the neighbour average within 1e-6. PAR-EDT-6:
    speed points are edited in the Inspector, not on the timeline clip; PAR-EDT-7: speed changes
    keep the clip length. Optical Flow renders as Nearest (M5-04); audio of speed-ramped clips is
    muted and constant-speed audio has no pitch correction.
  - M3-14: OTIO, EDL CMX 3600 and FCPXML 1.10 import and export (File menu), with the interchange
    report dialog; VG-EDT-004 passes (reference timelines round-trip through files). Exact
    drop-frame timecode parsing. Not carried: see EMAD 9. PAR-EDT-5: EDL import takes the rate
    of the project's first timeline instead of asking. No AAF, no FCP 7 XML; imported media is
    not probed (offline until relinked).
  - M3-13: Inspector (Transform, Cropping, Composite, Retime, Audio, Effects) on the selected clip;
    drag-scrub, Ctrl fine, label double-click reset, keyframe diamond with linear per-parameter
    curves evaluated in both renderers and the mixer; one undo step per change, `.umbra` round-trip
    tested; Paste Attributes copies every attribute. PAR-EDT-4: no Zoom link toggle and no
    attribute picker in Paste Attributes; text generator fields are not in the Inspector yet (text
    is edited in the `.umbra` file); Bezier keys and curve editing come with the Graph Editor.
  - M3-12: text generator on CPU and GPU (rustybuzz shaping, swash glyphs, SDF atlas, alignment,
    line spacing, tracking, kerning toggle, stroke, shadow, background box, display-referred
    colour); golden `text_title` (GPU vs CPU max 1). No right-to-left or vertical layout, no
    font fallback between families, no text editing UI.
  - M3-11: gesture undo groups (press to release is one step), autosave on a T6 thread every
    Preferences interval with rotating copies, cleared by a save, and the recovery prompt at open.
    Kill-and-recover test (child process aborted after two autosaves) restores the newest
    autosave; undo of a 500-clip drag well under 5 ms (debug).
  - M3-10: timeline audio playback through `cpal` (Preferences device and buffer size) with the
    audio master clock driving the record transport, clip gain, clip fades, transition crossfades,
    mute and solo; the record viewer renders the open project's timeline at the playhead (render
    errors show as a viewer notice); dropped frames counted and shown. VG-AUD-003 part 1 passes
    (10 min, 32 tracks, no allocation). VG-EDT-003 on the RTX 5060 laptop's default output: 60 s,
    max offset 7.5 ms, drift 0.0 ms/min, 0 underruns. Clip audio decodes whole at the first play
    (a long file stalls that first play; streaming through the M2-05 cache is open). Audio is not
    played while shuttling or scrubbing.
  - M3-09: all 29 composite modes on GPU and in the CPU twin (`umbra-app::blend`) with the excess
    pass-through rule; VG-EDT-002 passes (29 x 1 000 random pairs, 1e-5). Resolve comparison of
    the modes on 0..1 inputs needs a running Resolve (open after M3-PAR).
  - M3-08: transitions (Cross Dissolve, Dip to Colour, Wipe, Push, Slide, Iris) on CPU and GPU,
    Ctrl+T standard transition with handle check, timeline band; golden `transitions` (18 frames,
    progress 0, 0.5, 1 of each, GPU vs CPU max 1); equal-power audio crossfade gains (-3 dB at
    the midpoint) tested, audible with M3-10. PAR-EDT-3: missing handles shorten the transition
    instead of Resolve's trim prompt. Custom WGSL transitions render as unsupported (M6-09).
    `.umbra` files are now written with LF on every platform.
  - M3-07: multitrack compositing on CPU and GPU with input sizing, transform (Catmull-Rom),
    crop with softness, opacity, compound clips (nested) and adjustment clips; goldens
    `three_track_transform` and `compound_nested` (GPU equals CPU, max diff 0 on the RTX 5060).
    `media_testsrc2` goldens re-rendered: the source position is now the shared inverse matrix
    (14 and 12 of 691 200 values moved by 1). Effects and grades on adjustment clips are not
    rendered yet (unsupported error, M5-01/M6-09).
  - M3-06: Blade at playhead, Delete, Ripple Delete, Lift (;), Extract ('), Cut/Copy/Paste,
    Select Clips Forward, linked selection, Clip Enable; VG-EDT-001 complete: 10 000 random
    command sequences (edits, trims, blade, deletes, lift, extract) keep I-TL-1 and undo/redo
    restore the exact timeline (RON equality). PAR-EDT-2: ripple delete with a clip inside the gap
    on another auto-selected track is rejected.
  - M3-05: Selection, Trim and Blade tools; ripple, roll, slip, slide, nudge and extend edit with
    handle and lock limits (`umbra-core::trim`), dynamic trim on JKL, Shift+[ / ] ripple trim to
    playhead; unit test per EMAD 4.3 row and VG-EDT-001 part 2 (random trims keep I-TL-1 and
    handles). The trim viewer shows operation and offset only: the two edit frames come with the
    M3-10 decoded-frame path.
  - M3-04: Insert, Overwrite, Replace, Place on Top, Append, Fit to Fill, Ripple Overwrite with
    three-point rules, source patching (track header click), auto-select, select all; one unit
    test per EMAD 4.2 row and the VG-EDT-001 part 1 property test (500 random edits keep I-TL-1,
    undo restores the exact RON). PAR-EDT-1: auto-select toggle acts on the patched tracks.
  - M3-03: Edit page timeline widget (`umbra-ui::timeline_view`): headers, ruler, Ctrl+wheel and
    key zoom, virtualised clips, playhead, In/Out overlay, snapping indicator, selection;
    `timeline.new_timeline`, `timeline.settings`, `edit.snapping_toggle` and the zoom commands are
    active. `--bench-timeline`: 10 000 clips draw in 0.03 ms CPU per frame (debug build, RTX 5060).
    Clip thumbnails and audio waveforms on clips are not drawn yet: they need decoded frames and
    peak files from the M3-10 playback path.
  - M3-02: `umbra-core::transport` JKL state machine (EMAD 3.4) drives the source viewer: shuttle
    1x to 32x both ways, K+J/K+L step, K-hold slow play, Space, frame step, edit-point jumps, In/Out,
    markers and marker navigation; the viewer header shows clip, source timecode, speed and marks.
    The source viewer transport runs on the system clock; the record transport follows the M3-10
    audio clock.
  - M3-01: `umbra-core::media` pool commands (import with image-sequence grouping, new bin, move,
    clip colour, user metadata, relink), each one undo step; `app.import_media`, `media.new_bin`,
    `clip.color`, `media.relink`, `app.undo` and `app.redo` are active (gesture grouping and
    autosave arrived with M3-11). Metadata panel shows clip properties and edits Scene, Shot, Take,
    Keywords and Comments. Hover scrub shows the source frame under the cursor on pool tiles;
    decoded thumbnail images on tiles arrive with the M3-10 decode path. `indexmap` and
    `insta` enabled. Fingerprint mtime is now `i64` (RON cannot store `i128`, which made projects
    with fingerprinted media unsavable).
  - M3-00d: Media and Edit default layouts follow the measured Resolve 21.1.1 regions (unit test
    within 5 %, UI_TOKENS 8.4); panels show empty states and toolbars (UI_TOKENS 8.5); Media Storage
    lists volumes, folders and media files, Media Pool shows bins and Smart Bins in thumbnail and
    list view. Tiles show the media kind until decoded thumbnails and hover scrub arrive with M3-01.
    UI-P6 at 3840x2160 200 % is not captured: see the deviation table.
  - M3-00c: menu bar generated from `umbra-ui::menus::MENU_BAR` (14 menus); 36 catalog commands
    added, 33 of them disabled with their owning task in the tooltip (M3-01 to M3-15, M4-11,
    M7-11) and three active (`view.safe_area`, `help.memory`, `help.about`); DaVinci keymap gains the
    Resolve defaults for cut/copy/paste, paste attributes, select/deselect all, Fit to Fill, Ripple
    Overwrite, nudge, extend edit, clip enable, change speed, cinema viewer, loop, marker navigation
    and clear In/Out (checked with M3-PAR).
  - M3-00b: Preferences (EMAD 2.6) in `<data>/preferences.toml` (`umbra-ui::preferences`): System
    (Memory and GPU with the live adapter list, Media Storage, Decode Options, Audio I/O) and User
    (UI Settings, Project Save and Load, Playback, Keyboard) categories; Project Settings dialog
    (`Shift+9`) with Master Settings, Image Scaling, Color Management, General Options, Capture and
    Playback, saved through the library. Both dialogs edit a draft: Save validates and writes, Cancel
    writes nothing. "Reload last project at startup" now drives the boot path of M3-00a. Stored but
    not yet consumed: image scaling and resize filter (M3-07), render cache and show-all-frames
    (no task owns them yet; raised in the M3 report), decode toggles (read by the decoder with M3-10 playback) and RAM cache limit; the audio
    device and buffer size are used by M3-10.
  - M3-00a: Project Manager at boot (EMAD 2.5): folder-based local library at `<data>/projects/`
    (`umbra-core::library`: create, rename, open with a 10-entry recent list, restorable trash,
    sort and search, `.umbraproj` archive export and import that re-imports to an equal `.umbra`);
    `umbra-ui::project_manager` window with grid and list views, opened at boot in interactive
    runs without a project argument, with `Shift+1` / File > Project Manager, and by
    `app.new_project` (`Ctrl+N`); `app.save` (`Ctrl+S`) saves the loaded project. The "reload last
    project at startup" preference (off by default, as in Resolve) is stored by M3-00b. Project thumbnails
    arrive with the M3-01 thumbnail cache; archive paths are typed (no native file dialog yet). Open PAR items:
    PAR-PM-1 (no network or cloud libraries), PAR-PM-2 (trash instead of immediate delete).
- **M4 — Color page primaries, node graph, LUTs, scopes**: **Reopened** in `docs/phases/AUDIT-2026-12-20-report.md` (`ADR-0012` accepted integrated GPU `<= 4.0 ms` scope budget per `ARCHITECTURE 15.1` while keeping `<= 2.0 ms` on discrete GPUs; optimized `scope_resolve.wgsl` and `scope_accumulate.wgsl` pass all 4 local GPU backends: NVIDIA `0.194..0.218 ms`, Intel `2.113 ms` DX12 / `3.181 ms` Vulkan; Scopes/Curves/Viewer UI hooks, `A4-07`/`A4-10`/`A5-12` decisions, and `M4-PAR-01`..`03` live Resolve `dE2000` remain open via `tools/resolve_parity/`); **not certified for AMD hardware, no test unit** (`ADR-0010`, R-15; `docs/phases/M4-report.md`).
  - M4-01..M4-11 notes: OpenColorIO 2.6.0 (`builtin://umbra-studio-v1`, 17 camera-log round-trips `<= 1e-5`, `shaper_mode=2`); `BindingKind::SampledTexture3d`; output transforms (`OutputDrt::None` default under `PAR-COL-DRT-1`); Pre-Clip/Clip/Post-Clip/Timeline node graph (`CustomWgsl`, non-analytic CST, and deep compounds return `Unsupported`); ImGui Node Editor + Clip Strip + 16 commands; `.cube` LUT tetrahedral parity; Primaries/Log/HDR/Curves/Scopes (SLM `scope_accumulate.wgsl` kernels verified in `scopes_parity` & `--scope-bench`; `Scopes` panel graticule & `scope_resolve.wgsl` unwired to viewer framebuffer, `A4-01`); Color viewer wipe/highlight flags (`M4-11`). Local tone & node `.cube` LUTs landed in `M5-05` & `M5-08`.
- **M5 — Color page secondaries and grade management**: **Reopened** in `docs/phases/AUDIT-2026-12-20-report.md` (`M5-01..M5-09` remain unticked for missing UI/live-still callers `A5-01`..`A5-08` & uncommitted PNG goldens `A5-09`; Phase C `a3504bc` resolved Intel `color_warper` `sincos` drift, `qualifier.rs` Matte Finesse CPU order/sigma, per-channel sharpen, and per-channel node LUT domain so `secondaries_golden` passes `6/6` at `<= 1e-5` across all 5 local adapters); **not certified for AMD hardware, no test unit** (`ADR-0010`, R-15; `docs/phases/M5-report.md`).
  - M5-01..M5-09 notes: Color Warper 2D polar TPS solver & `256x64` field; HSL/Luma GPU qualifiers with `atan2_exact` (`1.4e-8` rad) and full spatial Matte Finesse CPU oracle (RGB/3D/spatial Matte Finesse `Unsupported` on multi-pass GPU graph until matte upload hook); Power Windows analytic SDFs; `umbra-gpu::tracker` + optical-flow retime; Blur/Sharpen/Mist (`blur_sharpen_mist.wgsl`) & local tone (`local_tone.wgsl`); Key Mixer (`SPEC_COLOR 6.6`); Gallery EXR/RON stores & PowerGrades; pure-Rust `.cube` LUT parse/eval/export & CDL XML; grade management (`color_edit.rs` callers pending UI).
- **M6 — Stage & Composite pages (`M6-01..M6-11`)**: **Reopened** in `docs/phases/AUDIT-2026-12-20-report.md` (Phase C `513dc1c`/`a3504bc`/`5449524` resolved integer-exact `2^-21` noise `0.0` diff, Henyey-Greenstein `1e-5` fog parity, `shadow_accum.wgsl` multi-caster product & zero-caster lit screen, duplicate light flicker, `stage_keying` edge check, `wayang_two_lamps_colored` golden compare, `stage_bench` 30 s 0-drop playback across NVIDIA & Intel DX12/Vulkan, and `.rhai` unit tests; Composite 20/28 CPU fallback `A6-01`, Stage timeline placeholder resolver `A6-05`, missing goldens `A6-09`, and UI/Graph Editor wiring remain open). **Not certified for AMD hardware, no test unit (`ADR-0010`)**.
- **M7 — Rigging, Flattened 3D, Audio page, Deliver, hot reload, scripting, packaging (`M7-01..M7-18`)**: **Reopened** in `docs/phases/AUDIT-2026-12-20-report.md` (`M7-07`/`M7-08` pass; Phase C `21ab483`/`29845a5` resolved `rt_safety` 10-min `BusRouter` allocation guard, 4x look-ahead `Limiter`, Deliver CLI timeline/audio/10-bit/alpha/atomic/`.part`/`prores_pack_rgba.wgsl` GPU ProRes `2.28x realtime`, `VG-DLV-001` all 10 presets, Assimp/`ozz` independent T/R/S channels, `VG-STG-009` glTF `Fox`/`CesiumMan`, and `A-L-01..09` notices + `package_windows.ps1` zip+MSI; `RenderQueue`, Stage rig/Flat3d app wiring, Audio/FX/Scripting UI, FBX/VRM samples, and clean VM install/signing remain open). **Not certified for AMD hardware, no test unit (`ADR-0010`)**.
- **M8 — Studio parity, classical features (`M8-01..M8-22`)**: **Open — helper prototypes only** (`5086b11`, `AUDIT-2026-12-20-report.md` `F1`, `A8-01`..`A8-11`; full WGSL kernels, UI panels, LAN/HDR10/OpenJPEG/C-ABI implementations are open rebuild work). Licence-gated features remain unimplemented (`R-18`). **Not certified for AMD hardware, no test unit (`ADR-0010`)**.
- **M9 — Studio parity, Neural Engine features (`M9-00..M9-15`)**: **Open — offline contracts & verified open-source manifest** (`crates/umbra-neural` 8/8 pass; `OfflineStubRuntime` returns `ModelNotInstalled`). `assets/models/models.toml` and `docs/REFERENCES.md` §3.4 pin 19 open-source entries (`Whisper`, `SAM 2` ONNX, `RIFE`, `Real-ESRGAN` ONNX, `Depth Anything V2 Small` ONNX, `LaMa`, `PANNs` `CC-BY-4.0`, `YuNet`, `SFace`, `MediaPipe Face Landmarker` ONNX, `TransNetV2`, `RT-DETR`, `Silero VAD`, HF-gated `pyannote/segmentation-3.0`, `Demucs`, `DeepFilterNet3`, consent-gated `OpenVoice V2`); weights, `ort`/`burn`, and `VG-STU-003` inference await Licensor consent (`ADR-0008`).

Test hardware (R-15): NVIDIA GeForce RTX 5060 Laptop GPU and Intel integrated graphics are available
on the developer laptop. **No AMD GPU is available yet**: AMD rows of every vendor-matrix gate are
"pending hardware" until the Licensor provides an RDNA 2 or newer GPU (discrete or Radeon 680M/780M).
M2 was closed without AMD rows by the Licensor's decision ("not certified for AMD hardware, no test
unit"), and ADR-0010 (2026-12-18) applies the same flag to every later milestone; the AMD rows stay
open and are run when a unit is available.

Gate results per milestone are recorded in `docs/phases/M<n>-report.md` (HR-12).

## Open Stubs (`Unsupported`)

| Symbol / Subsystem | File | Current Behaviour | Owning Task |
|---|---|---|---|
| Headless `--render-test` unsupported path | `crates/umbra-app/src/main.rs` | exits `3` (`EXIT_UNSUPPORTED`) when `render_ref` / `render_gpu` reports an unimplemented clip/colour feature or compiled-out native backend (behaviour, not a stub) | n/a |
| Disabled UI catalog commands (`DisabledUntil`) | `crates/umbra-ui/src/commands.rs`, `cut_page.rs`, `photo_page.rs` | 16 catalog commands (`edit.compound_clip`, `stage.*`, `deliver.*`, `view.cinema_mode`, `view.scopes`, `playback.*`, `audio.*`, `script.console`, `photo.*`) disabled with their reopened owning task id (`A2-07`, `A-D-01`) | M3-02, M3-07, M3-10, M4-11, M6-01, M6-02, M6-08, M6-09, M7-11, M7-15, M7-17 |
| Color node graph partial paths & unused UI hooks | `crates/umbra-app/src/color_graph_gpu.rs`, `color_palettes.rs`, `scopes_panel.rs`, `shell.rs` | `CustomWgsl`, non-analytic CST, deep compounds, and RGB/3D/spatial Matte Finesse return `Unsupported` (`A4-05`, `A5-02`); S-curve contrast off & `auto_balance_gains` unwired (`A4-09`); `Scopes` draws graticule only (`scope_resolve.wgsl` unused, `A4-01`); Color viewer wipe/highlight flags unused by renderer (`A4-02`); Gallery EXR still write/memory/Grade Mgmt/LUT export callers open (`A5-05..08`) | M4-03, M4-06, M4-10, M4-11, M5-02, M5-04, M5-07, M5-08, M5-09 |
| Edit/Media UI & playback consumers | `crates/umbra-app/src/media_source.rs`, `umbra-ui/src/panels.rs`, `timeline_view.rs`, `panel_content.rs`, `shell.rs`, `umbra-ui/src/deliver.rs` | `MediaReaderPool`, `RamFrameCache`, `GpuFrameCache`, proxy switch, and Deliver options not wired into live app playback/encode (`A2-06`); Dual viewer does not draw decoded source clip frame (`A3-01`); Compound/Adjustment clip UI creation, extra transitions, timeline thumbnails/waveforms, lock/mute/solo, storage hover scrub, Smart Bin creation, trim/Sync Bin images, and Photo crop overlay remain UI gaps (`A3-03..06`, `A3-11`, `A3-15`) | M2-03, M2-11, M3-01, M3-02, M3-03, M3-05, M3-07, M3-08, M3-16, M3-17 |
| Composite CPU fallback & Stage scene runtime gaps | `crates/umbra-app/src/composite_gpu.rs`, `render_gpu.rs`, `render_ref.rs`, `stage_gpu.rs`, `umbra-stage/src/render_cpu.rs` | 20 of 28 Composite tools evaluate via CPU fallback upload (`A6-01`); `Title`/`MaskBSpline`/trackers/`Render3D` partial (`A6-03`); `Project::composites` unwired (`A6-04`); Stage timeline clip media resolver returns placeholder (`A6-05`); Stage mattes & extra composite modes unimplemented (`A6-07`, `A6-14`); `Flat3d` / `Rig2d` / `DrawRig` UI & runtime hooks partial (`A7-07..10`) | M6-01, M6-03, M6-04, M6-08, M6-09, M6-10, M6-11, M7-01, M7-04, M7-05 |
| Rolling file log, fuzz targets, Studio & Neural stubs | `crates/umbra-app/src/main.rs`, `crates/umbra-app/src/studio_*.rs`, `crates/umbra-neural/src/lib.rs`, `crates/umbra-app/src/render_queue` | Rolling log file `<data>/logs/` & `cargo-fuzz` targets open (`A-D-06`); `render.queue` and `M8-01..M8-22` remain helper prototypes (`A8-01..11`); `OfflineStubRuntime` returns `ModelNotInstalled` (`M9-00..M9-15`, `ADR-0008`); `Audio` page EQ/dynamics/buses/hot-reload UI callers open (`A7-11`, `A7-15`, `A7-16`) | M7-11, M7-14, M7-15, M7-16, M7-17, M8-03, M9-00 |
| CPU and GPU render: effects and grades on adjustment clips, custom WGSL transitions | `crates/umbra-app/src/render_ref.rs`, `crates/umbra-app/src/render_gpu.rs`, `transitions.rs` | `RenderError::Unsupported(...)`, exit `3` (compound and adjustment clips render since M3-07, transitions since M3-08; all output spaces and ACEScct render since M4-02; Color node graph, secondaries, blur/local tone, and `.cube` LUTs render since M4-03/M5-01..08; Stage clips render since M6-09 with placeholder media resolver `A6-05`, and imported `Flat3d` model/bone rendering `A7-07` & `Rig2d` M7-01 stay partial/`Unsupported`; RGB/3D/spatial Matte Finesse on GPU node graph returns `Unsupported` with CPU oracle complete) | M6-09 |
| `umbra::media::probe` (CI fallback without `UMBRA_WITH_FFMPEG`) | `cpp/media_io/src/media_io.cpp` | `Status::Unsupported` when compiled without FFmpeg (`UMBRA_WITH_FFMPEG=OFF` / `UMBRA_FORCE_NO_NATIVE=1`); `windows-full` and local `vcpkg_installed/` builds enable FFmpeg 9.1 (`M2-01` done) | M2-01 |
| `umbra::media::VideoReader` (CI fallback without `UMBRA_WITH_FFMPEG`) | `cpp/media_io/src/video_reader.cpp` | `Status::Unsupported` when compiled without FFmpeg (`UMBRA_WITH_FFMPEG=OFF` / `UMBRA_FORCE_NO_NATIVE=1`); `windows-full` and local `vcpkg_installed/` builds decode cleanly (`M2-02` done) | M2-02 |
| `umbra::media::AudioReader` (CI fallback without `UMBRA_WITH_FFMPEG`) | `cpp/media_io/src/audio_reader.cpp` | `Status::Unsupported` when compiled without FFmpeg (`UMBRA_WITH_FFMPEG=OFF` / `UMBRA_FORCE_NO_NATIVE=1`); `windows-full` and local `vcpkg_installed/` builds decode planar `f32` (`M2-05` done) | M2-05 |
| `umbra::media::transcode_proxy` (CI fallback without `UMBRA_WITH_FFMPEG`) | `cpp/media_io/src/proxy_writer.cpp` | `Status::Unsupported` when compiled without FFmpeg (`UMBRA_WITH_FFMPEG=OFF` / `UMBRA_FORCE_NO_NATIVE=1`); `windows-full` and local `vcpkg_installed/` builds encode ProRes 422 Proxy / H.264 proxies (`M2-06` done) | M2-06 |
| `umbra::media::MediaWriter` (CI fallback without `UMBRA_WITH_FFMPEG`) | `cpp/media_io/src/media_writer.cpp` | `Status::Unsupported` when compiled without FFmpeg (`UMBRA_WITH_FFMPEG=OFF` / `UMBRA_FORCE_NO_NATIVE=1`) or when required HW encoder (`HEVC`) is missing (`M2-07`, `M2-11` done) | M2-07, M2-11 |
| `umbra::media::probe_adapter_codecs` (CI fallback without `UMBRA_WITH_FFMPEG`) | `cpp/media_io/src/codec_probe.cpp` | `Status::Unsupported` when compiled without FFmpeg (`UMBRA_WITH_FFMPEG=OFF` / `UMBRA_FORCE_NO_NATIVE=1`); `windows-full` builds run 64x64 sessions (retried at 256x256 per HW minExtent) (`M2-10` done) | M2-10 |
| `umbra::media::SharedHwDevice` (CI fallback without `UMBRA_WITH_FFMPEG`) | `cpp/media_io/src/hw_device.cpp` | `Status::Unsupported` when compiled without FFmpeg (`UMBRA_WITH_FFMPEG=OFF` / `UMBRA_FORCE_NO_NATIVE=1`); `windows-full` builds share renderer `ID3D12Device` / `VkDevice` (`M2-12` done) | M2-12 |
| `umbra::ocio::ocio_load` (CI fallback without `UMBRA_WITH_OCIO`) | `cpp/color_ocio/src/ocio_backend.cpp` | `Status::Unsupported` when compiled without OpenColorIO (`UMBRA_WITH_OCIO=OFF`); `windows-full` and local `vcpkg_installed/` builds load `assets/ocio/umbra-studio-v1/config.ocio` and bake 1D shaper + 65^3 LUTs (`M4-01`) | M4-01 |
| `umbra::model3d::import_model` (CI fallback without `UMBRA_WITH_ASSIMP` / `UMBRA_WITH_OZZ`) | `cpp/model_3d/src/model_3d.cpp` | `Status::Unsupported` when compiled without Assimp/ozz; `windows-full` and local `vcpkg_installed/` builds import FBX/OBJ/DAE/glTF/VRM and evaluate `ozz-animation` clips (`M7-08`..`M7-10`) | M7-08, M7-10 |
| Bridge mapping of `Status::Unsupported` | `crates/umbra-ffi/src/lib.rs` | maps native status `1` to `Status::Unsupported` in `FfiError::Native` (behaviour, not a stub; listed because it carries the status) | n/a |
| Bridge test of compiled-out backends | `crates/umbra-ffi/tests/bridge.rs` | asserts that `probe_media` reports `Unsupported` when FFmpeg is off | n/a (test) |
| Seek/pool test when FFmpeg is compiled out | `crates/umbra-app/tests/media_seek.rs` | asserts `MediaReader::open` and `MediaReaderPool::try_acquire` report `Unsupported` when FFmpeg is off | n/a (test) |
| Hardware decode test when FFmpeg is compiled out | `crates/umbra-app/tests/media_hw_decode.rs` | asserts `MediaReader::open_with_options` reports `Unsupported` when FFmpeg is off | n/a (test) |
| Audio decode test when FFmpeg is compiled out | `crates/umbra-app/tests/media_audio.rs` | asserts `AudioReader::open` reports `Unsupported` when FFmpeg is off | n/a (test) |
| Proxy transcode test when FFmpeg is compiled out | `crates/umbra-app/tests/media_proxies.rs` | asserts `transcode_proxy` reports `Unsupported` when FFmpeg is off | n/a (test) |
| Encode and mux test when FFmpeg is compiled out | `crates/umbra-app/tests/media_encode.rs` | asserts `MediaWriter::open` reports `Unsupported` when FFmpeg is off | n/a (test) |
| Deliver presets & glTF checks when native libs are off | `crates/umbra-app/tests/deliver_presets.rs`, `flat3d_toon_gpu.rs` | runs non-FFmpeg assertions (`exr-half-seq`, `png-alpha-seq`, `Alt` timeline, `NoSuchTimeline`, tokens, queue) and explicitly calls `skip_unless_full_backends` listing audio/muxed presets exiting `3` (`UMBRA_WITH_FFMPEG=OFF`) or missing Assimp/ozz (`M7-09`, `M7-15`) | n/a (test) |
| Timeline media FFI status mapper | `crates/umbra-app/src/media_source.rs` | maps FFmpeg `Status::Unsupported` to `MediaLoadError::Unsupported` when compiled without FFmpeg (behaviour, not a stub) | n/a |
| Codec matrix FFI status mapper | `crates/umbra-app/src/codec_matrix.rs` | maps FFmpeg `Status::Unsupported` to `CodecProbeError::Unsupported` when compiled without FFmpeg (`M2-10`, behaviour not a stub) | n/a |
| Headless media render test when FFmpeg is off | `crates/umbra-app/tests/render_test.rs` | asserts `EXIT_UNSUPPORTED` (`3`) when `media_testsrc2` renders without FFmpeg | n/a (test) |
| Hardware codec matrix test (`VG-HW-001`) | `crates/umbra-app/tests/hw_codec_probe.rs` | asserts `EXIT_UNSUPPORTED` (`3`) under `UMBRA_FORCE_NO_NATIVE=1` when FFmpeg is off | n/a (test) |
| Hardware encode/split test (`VG-HW-004`) | `crates/umbra-app/tests/media_hw_matrix.rs` | asserts `Status::Unsupported` when FFmpeg is off (`M2-11`) | n/a (test) |
| Zero-copy interop test (`VG-HW-002`, `003`, `005`) | `crates/umbra-app/tests/media_hw_zero_copy.rs` | asserts `Status::Unsupported` for `SharedHwDevice::create` when FFmpeg is off (`M2-12`) | n/a (test) |
| Native test of compiled-out backends | `tests/cpp/test_backends.cpp` | asserts `Unsupported` for compiled-out backends | n/a (test) |
| Status enum | `cpp/common/include/umbra/status.hpp` | defines `Status::Unsupported` | n/a |

## Optional runtime features

| Feature | Condition | Behaviour when absent |
|---|---|---|
| Hardware decode | FFmpeg built with the platform hwaccel and a capable GPU | software decode (Path B) with a notice in the clip attributes (M2-03, M2-12) |
| Hardware HEVC / AV1 encode | NVENC, AMF, QSV or Media Foundation encoder available | the Deliver job fails with a message naming the missing encoder (no silent codec change) |
| GPU timestamp queries | adapter supports `TIMESTAMP_QUERY` | performance overlays show "n/a"; gates that need timings run on the reference machine only |

## Licence-gated features (UMBRA-SPEC-STUDIO section 2)

Not implemented until the Licensor holds the licence; the UI states that the feature is unavailable.

| Feature | Licence holder |
|---|---|
| Dolby Vision analysis and trims | Dolby Laboratories |
| Dolby Atmos renderer and object authoring | Dolby Laboratories |
| Auro-3D renderer | Auro Technologies |
| Encrypted DCP (KDM) | certified DCP tooling vendor |
| MainConcept codecs | MainConcept |
| Blackmagic RAW, RED R3D, ARRIRAW and ARRICORE, Nikon N-RAW, Canon Cinema RAW Light SDK decoding | Blackmagic Design, RED, ARRI, Nikon, Canon (SDK terms to be reviewed); from M3-18 these clips import marked "Licence required" and the viewer states why (EMAD 3.6). Sony X-OCN / Sony RAW and Z CAM ZRAW are not yet detected (no sample or public label) |

## Deviations from the specs

Any deviation found during implementation is recorded here with the spec section, the reason and the
ADR or PAR task that resolves it.

| Spec | Deviation | Reason | Resolution |
|---|---|---|---|
| R-15 | Milestones close without AMD verification (M2 onward) | No AMD test unit, no budget for one | ADR-0010 (2026-12-18): "not certified for AMD hardware, no test unit"; AMD rows run when a unit exists |
| EMAD 1.2, UI_TOKENS UI-P1 | Nine pages live since M6-10 (Media, Photo, Cut, Edit, Composite, Stage, Color, Audio, Deliver; `Shift+5` moved from Stage to Composite) | ADR-0009 (2026-12-12) added the full Resolve 21 page set after the M1 shell was built | Implemented in shell; Composite/Cut/Photo runtime wiring reopened in `AUDIT-2026-12-20-report.md` |
| UI_TOKENS UI-P6 | Density at 3840x2160 with 200 % scaling not captured | No 200 % display on the build machine; `HiDpiMode::Locked` crashes in dear-imgui-winit 0.24 with viewports | Open: needs a 200 % display (not part of M3-PAR) |
| SPEC_STAGE 14 (`VG-STG-002`) | Intel `fbm` (`2.98e-7`) and WARP `value_noise` (`1.19e-7`) exceeded `1e-7` (`A-G-07`) | GPU float trig/FMA vs PCG evaluation order | Resolved in `5449524` (`2^-21` integer fixed-point noise; `0.0` diff across all 5 local adapters) |
| ARCHITECTURE 12 & 15.1 (`VG-CLR-008`) | Integrated GPU `--scope-bench` `2.113 ms` DX12 / `3.181 ms` Vulkan vs `<= 2.0 ms` discrete target | Integrated GPU atomic throughput vs discrete reference GPU (`ARCHITECTURE 15.1` sets `<= 4.0 ms`) | **Accepted (`ADR-0012`)**: `--scope-bench` applies `<= 4.0 ms` on `DeviceType::IntegratedGpu` and keeps `<= 2.0 ms` on discrete GPUs |
| SPEC_STAGE 14 (`VG-STG-009`) | `ozz::animation::AnimationBuilder` `f16` track compression gives `5.12e-4` rel delta on `Fox.glb` (`2^-11` ULP) vs `1e-4` spec | `ozz` offline clip builder quantizes T/S tracks to `f16` (`verify_ozz_runtime <= 1e-5` vs `ozz` jobs) | **Open (`Proposed ADR-0013`)**: `SPEC_STAGE 14` restored to `1e-4` (`R-13`); `M7-09` stays `[ ]` pending Option A vs B decision |
| SPEC_COLOR 10, 13 (`PAR-COL-KEY-2`) | Memory `Ctrl+1..8` and Auto Color (`Alt+Shift+C`) shortcuts unbound (`A-D-09`) | No command/keymap entries wired yet | Open in M5-07 / M4-06 |
