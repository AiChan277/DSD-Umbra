# UMBRA-ARCH-001 — DSD Umbra System Architecture

| Field | Value |
|---|---|
| Document ID | UMBRA-ARCH-001 |
| Version | 1.0 |
| Date | 2026-12-10 |
| Owner / Licensor | Rachel (AiChan277) |
| Status | Normative build contract; implementation progress is tracked only in `docs/STATUS.md` |
| Companion specs | `SPEC_COLOR_PAGE.md` (UMBRA-SPEC-COLOR), `SPEC_STAGE_PAGE.md` (UMBRA-SPEC-STAGE), `SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` (UMBRA-SPEC-EMAD) |
| Licence | DSD Umbra Source-Available, No-Derivatives, No-AI License v1.0 |

Normative words: **MUST** / **MUST NOT** are binding, **SHOULD** is the default unless a recorded reason
exists (an ADR or a note in the task), **MAY** is optional. Every performance figure is a **target to be
validated** on the reference machine (section 12) unless it cites a test.

---

## Table of contents

1. [Purpose and product scope](#1-purpose-and-product-scope)
2. [System overview](#2-system-overview)
3. [Repository layout and module layering](#3-repository-layout-and-module-layering)
4. [Threads, queues and real-time rules](#4-threads-queues-and-real-time-rules)
5. [Data model and persistence](#5-data-model-and-persistence)
6. [GPU architecture and the RGBA32F pipeline](#6-gpu-architecture-and-the-rgba32f-pipeline)
7. [Colour pipeline placement](#7-colour-pipeline-placement)
8. [Rust and C++ split, and the cxx contract](#8-rust-and-c-split-and-the-cxx-contract)
9. [Frames, memory and zero-copy](#9-frames-memory-and-zero-copy)
10. [UI architecture](#10-ui-architecture)
11. [Determinism, verification and the CPU oracle](#11-determinism-verification-and-the-cpu-oracle)
12. [Performance targets and reference hardware](#12-performance-targets-and-reference-hardware)
13. [Errors, logging, exit codes](#13-errors-logging-exit-codes)
14. [Security and robustness](#14-security-and-robustness)
15. [Platform matrix](#15-platform-matrix)
16. [Hard rules HR-01 to HR-15](#16-hard-rules-hr-01-to-hr-15)

---

## 1. Purpose and product scope

DSD Umbra is a desktop post-production application in the DSD (Digital Sustained Design) product
line. It combines, in one project and one timeline:

| Area | Page | Summary |
|---|---|---|
| Ingest and organisation | **Media** | Storage browser, media pool, bins, smart bins, metadata, proxies |
| Still grading and albums | **Photo** | Albums, rating/flag filters, still grading, Quick Export (ADR-0009) |
| Fast assembly | **Cut** | Source tape, dual timeline, sync bin and multiview, smart edit buttons (ADR-0009) |
| Editing | **Edit** | Multitrack NLE: insert/overwrite/replace, ripple/roll/slip/slide, transitions, retime, text, 29 composite modes |
| Node compositing | **Composite** | Flow node graph compositor (reproducing Resolve's Fusion slot, ADR-0009) |
| 2.5D motion and puppetry | **Stage** | Multiplane camera compositor, optical shadow-puppet simulator, anime atmosphere, keying, 2D bone/mesh rigging, Flattened 3D layers |
| Grading | **Color** | 1:1 functional model of the DaVinci Resolve Color page (node graph, palettes, scopes) with Umbra extensions |
| Sound | **Audio** | Mixer, parametric EQ, dynamics, buses, automation, BS.1770 loudness |
| Output | **Deliver** | Render queue: MP4, MOV, MKV, ProRes, DNxHR, PNG/EXR sequences, with audio |

The page model, colour science defaults and keyboard layout intentionally follow DaVinci Resolve so that
a colourist or editor can work without retraining ("1:1 clone with modifications"). Umbra does not reuse
any Blackmagic code, artwork, trademark or file format; parity is defined by published documentation
(see `docs/REFERENCES.md`) and by measurement tasks tagged `PAR` in `TASKS.md`.

Out of scope for v1: collaboration server, cloud rendering, third-party OpenFX hosting (post-v1 ADR).

---

## 2. System overview

```mermaid
flowchart LR
  subgraph Native[C++20 native libraries]
    MIO[media_io<br/>FFmpeg demux/decode/encode]
    OCIO[color_ocio<br/>OCIO + .cube LUTs]
    M3D[model_3d<br/>Assimp + ozz-animation]
  end
  FFI[umbra-ffi<br/>cxx bridge]
  CORE[umbra-core<br/>project model, time, undo, .umbra]
  GPU[umbra-gpu<br/>wgpu device, render graph,<br/>RGBA32F pool, WGSL library]
  COL[umbra-color<br/>grading math, CPU reference]
  STG[umbra-stage<br/>2.5D optics, rigging]
  AUD[umbra-audio<br/>mixer, DSP, loudness]
  UI[umbra-ui<br/>docking, themes, commands, scripting]
  APP[umbra-app<br/>GUI + headless CLI]
  MIO --- FFI
  OCIO --- FFI
  M3D --- FFI
  FFI --> APP
  CORE --> COL & STG & UI & APP
  GPU --> APP
  COL --> APP
  STG --> APP
  AUD --> APP
  UI --> APP
```

Data flows one way per frame. The order mirrors the published DaVinci Resolve order of operations
([RM18 p.3168], see `docs/REFERENCES.md`), with Composite in Fusion's slot and Stage beside it (ADR-0009):

```text
SOURCE PROCESSING (per media item)
  media file --(FFmpeg, C++)--> decoded planes (YUV 8/10/12-bit or RGB)
  --(upload, one copy)--> GPU --(yuv_to_rgb.wgsl)--> RGBA32F
  --> input colour space conversion (camera log / display-referred -> UWG scene-linear) or ACES IDT
  --> input LUT (optional, per clip) --> deinterlace --> super scale
COMPOSITE / STAGE COMPOSITING (per clip, scene-linear UWG)
  --> Composite node graph and/or Stage multiplane / shadow puppet / Flattened 3D render
TIMELINE PROCESSING (per clip, then per track)
  --> edit sizing --> input sizing --> Stage effects on the clip
  --> Pre-Clip grade (group) --> Edit page FX --> Clip grade --> Post-Clip grade (group)
  --> speed effects (retime)
  --> track compositing: composite modes, opacity, transitions (bottom track to top)
  --> Timeline grade
PROCESSING AFTER THE TIMELINE
  --> subtitles --> output sizing (pan/tilt/zoom, blanking) --> output LUT
  --> output colour space conversion or ACES RRT+ODT --> data burn-in
  --> viewer: Color page display LUT + monitor transform    /    Deliver: encode (C++)
```

Grades (Pre-Clip, Clip, Post-Clip, Timeline) run in grading space: the node graph converts from
scene-linear UWG into the grading space (Umbra Intermediate by default) at its input and back at its
output, so compositing always sees scene-linear data (HR-05).

---

## 3. Repository layout and module layering

```text
DSD-Umbra/
  Cargo.toml              Rust workspace (9 crates), pinned dependencies, lints
  CMakeLists.txt          Native build root (C++20), options UMBRA_WITH_*
  CMakePresets.json       windows-debug, windows-relwithdebinfo, windows-full (vcpkg), ci
  vcpkg.json              FFmpeg (LGPL feature set), OpenColorIO, Assimp, ozz-animation, OpenEXR
  crates/
    umbra-core/           data model, time, keyframes, colour node graph model, undo, .umbra I/O
    umbra-gpu/            wgpu device, render graph, texture pool, WGSL preprocessor + naga gate
    umbra-color/          transfer functions, gamuts, Primaries/Log/HDR math (CPU reference)
    umbra-stage/          optics, lens, atmosphere, noise, rigging (CPU reference)
    umbra-audio/          units, biquads, dynamics, BS.1770 loudness
    umbra-ffi/            cxx bridge + build.rs driving CMake
    umbra-ui/             pages, panels, themes, keymaps, commands, workspace presets, scripting
    umbra-app/            binary: GUI shell and headless CLI (verification gate)
    umbra-neural/         Neural Engine contracts, SHA-256 consent gate, tiling (M9-00..M9-15)
  cpp/
    common/               status.hpp (Status, Result<T>)
    media_io/             FFmpeg probe/decode/encode
    color_ocio/           OCIO backend, .cube parser and evaluator
    model_3d/             Assimp import, ozz skeleton
    bridge/               umbra_bridge.{hpp,cc}: the only C++ code cxx sees
  shaders/
    common/               include-only libraries (colour, noise, bindings, fullscreen)
    color/ stage/ compositing/ scopes/ user_fx_examples/
  assets/                 themes, keymaps, workspace presets, OCIO configs
  tests/                  scenes, golden images, LUTs, native C++ tests
  tools/                  ci.ps1, check_gates.py, fetch_references.ps1
  docs/                   this document, page specs, ADRs, references, status, UI tokens
```

### 3.1 Crate dependency rules

| Crate | MAY depend on | MUST NOT depend on |
|---|---|---|
| `umbra-core` | serde, ron, glam, ulid, thiserror | any other workspace crate, wgpu, UI crates |
| `umbra-color` | `umbra-core`, glam | `umbra-gpu`, UI crates |
| `umbra-stage` | `umbra-core`, glam, spade, lyon, kurbo | `umbra-gpu`, UI crates |
| `umbra-audio` | `umbra-core`, cpal, rubato | `umbra-gpu`, UI crates |
| `umbra-gpu` | wgpu, naga, bytemuck, slotmap | UI crates, `umbra-ffi` |
| `umbra-ffi` | cxx | every other workspace crate |
| `umbra-ui` | `umbra-core`, dear-imgui-*, winit, toml, mlua, rhai, notify | `umbra-ffi` |
| `umbra-app` | everything | (top of the graph) |

Rationale: the math crates (`color`, `stage`, `audio`) are pure and testable without a GPU or native
libraries; they are the CPU oracles for the shaders. `umbra-ffi` is a leaf so the C++ build is
isolated and can be feature-gated. `umbra-ui` holds no GPU device; it receives texture ids from
`umbra-app`.

The dependency allowlist with licences and the milestone of first use is
`docs/dependencies_allowlist.toml`. Adding a dependency outside it requires an ADR (HR-10).

---

## 4. Threads, queues and real-time rules

| Thread | Priority | Owns | Talks to |
|---|---|---|---|
| **T0 UI / event loop** | normal | winit event loop, ImGui frame, all OS windows, `Project` (single writer) | T1 via `RenderRequest` queue; T3 via `AudioCommand` ring |
| **T1 Render** | above normal | wgpu `Device`/`Queue`, render graph, texture pool, frame cache | T0 via `RenderResult` (texture handle + timing); T2 via decode requests |
| **T2 Decode pool** (N = physical cores / 2, min 2) | normal | FFmpeg contexts (one per open media item and reader) | T1 via `DecodedFrame` channel |
| **T3 Audio callback** | real-time (cpal) | mixer graph snapshot, DSP state | T0 via lock-free SPSC rings (commands in, meters out) |
| **T4 Audio prepare** | above normal | decode + resample audio ahead of the playhead into ring buffers | T3 via SPSC ring of 48 kHz f32 blocks |
| **T5 Encode** (Deliver only) | normal | FFmpeg encoder + muxer | T1 via bounded queue (depth 4) of read-back frames |
| **T6 I/O** | below normal | autosave, proxy generation, thumbnail cache, shader hot reload watcher | T0 via message channel |

Rules:

1. **Single writer.** Only T0 mutates `Project`. Every mutation is a `Command` on the `UndoStack`
   (`umbra-core::command`). Other threads receive immutable snapshots (`Arc<ProjectSnapshot>`), produced
   after each committed command (structural sharing; the snapshot cost is O(changed objects)).
2. **Render requests are idempotent.** A `RenderRequest { snapshot_version, timeline_id, frame, purpose }`
   is keyed; T1 drops superseded viewer requests (scrubbing renders only the latest frame) but never
   drops Deliver requests.
3. **Real-time audio (T3).** The callback MUST NOT allocate, lock, log, perform I/O or call into
   FFmpeg. It reads a pre-built `MixerGraph` through an atomic pointer swap (epoch-reclaimed on T0)
   and parameter changes through an SPSC ring of `(param_id, value, sample_offset)` events.
   Violations are a release blocker (HR-02).
4. **Clocks.** The audio device clock is the master during playback. T1 renders the frame
   `floor(audio_position_samples * fps / 48000)`; video frames that arrive late are dropped, never
   the audio. When playing without audio the clock is `std::time::Instant` with drift correction.
5. **Back-pressure.** All cross-thread queues are bounded. A full queue blocks the producer only on
   non-real-time threads; T3 never blocks.

---

## 5. Data model and persistence

The model is defined in `crates/umbra-core` and is the single source of truth for every page.

| Type | File | Notes |
|---|---|---|
| `Project`, `ProjectSettings`, `MediaPool`, `Bin`, `SmartRule`, `MediaItem` | `project.rs` | Resolution, frame rate, sample rate, colour science, OCIO config id |
| `Timeline`, `Track`, `Clip`, `ClipSource`, `ClipTransform`, `Transition`, `Marker`, `CompositeMode` | `timeline.rs` | Clips never overlap on a track (I-TL-1) |
| `Rational`, `FrameRange`, timecode | `time.rs` | Integer frames at a rational rate; 128-bit rescale, round half to even |
| `Curve`, `Key`, `Interp`, `Extrapolation` | `keyframe.rs` | Cubic Bezier with Newton + bisection solve, auto tangents |
| `StageScene`, `SceneNode`, `Light`, `Diffuser`, `Camera`, `Rig2d`, `Flat3d` | `scene.rs` | World units are centimetres, +Y up, camera looks down -Z |
| `NodeGraph`, `ColorNode`, `Corrector`, `Primaries`, `LogWheels`, `HdrWheels`, `Curves`, `Qualifier`, `PowerWindow` | `color_graph.rs` | Resolve-equivalent node kinds and palettes |
| `Command`, `UndoStack`, `SetValue<T>` | `command.rs` | Grouping, merging (slider drags), limit, clean marker |
| `UmbraFile`, `save`, `load` | `io.rs` | RON, magic `"UMBRA"`, `format_version`, atomic save via `.umbra.tmp` and rename |

### 5.1 Identity

Every addressable object has a ULID-based id (`ids.rs`). Ids are stable across save/load, copy/paste
between projects regenerates them, and they are the keys of every cache (decode cache, render cache,
thumbnail cache, grade cache).

### 5.2 Time

All timeline positions are `i64` frames of the timeline rate. Media positions are frames of the media
rate. Conversion uses `Rational::rescale` (exact 128-bit integer arithmetic, round half to even). Audio
positions are `i64` samples at the project sample rate (default 48 000 Hz). Floating point seconds are
used only for display and for keyframe curves (which are evaluated at `frame / fps`).

Timecode follows SMPTE ST 12-1 including drop-frame for 29.97 and 59.94 (tests in `time.rs`:
frame 1800 at 29.97 DF is `00:01:00;02`, frame 17982 is `00:10:00;00`).

### 5.3 Project files

* Format: RON, UTF-8, LF. Human-readable on purpose: diffs of project files are reviewable and the
  golden scenes in `tests/scenes/` are plain text.
* `format_version` increments on any incompatible change. `load` MUST reject a newer version with
  `CoreError::FutureVersion` and MUST migrate older versions through explicit, tested migration
  functions `migrate_vN_to_vN+1` (one per version step, never in place).
* Save is atomic (write `name.umbra.tmp`, fsync, rename). Autosave writes
  `name.umbra.autosave-<n>` every 2 minutes on T6 from a snapshot, keeping the last 10.
  Interval, count and on/off come from Preferences (EMAD 2.6); a write happens only when the
  undo revision changed since the last save or autosave (M3-11, `umbra-core::autosave`).
* A save removes the project's autosaves, so autosaves found when a project is opened hold changes
  that were never saved (a crash, or an exit without saving). The shell then asks to recover the
  newest one: Recover loads it as the open, unsaved project; Discard deletes the autosaves.
* Undo grouping: every command executed between a left-button press and its release is one undo
  step, labelled by its first command (`UndoStack::begin_gesture`); timeline drags apply once at
  the release.
* Media references are stored as absolute path + relative-to-project path + content fingerprint
  (size, mtime, SHA-256 of the first and last 1 MiB). Relink uses the fingerprint.

---

## 6. GPU architecture and the RGBA32F pipeline

### 6.1 Device

* API: **wgpu 30** (`naga` 30 for WGSL). Backends: DX12 (Windows default), Vulkan (Windows fallback,
  Linux), Metal (macOS). The backend is selectable with `--gpu-backend dx12|vulkan|metal` and in
  Preferences.
* Required features: `TIMESTAMP_QUERY` (profiling; optional at runtime), `TEXTURE_FORMAT_16BIT_NORM`
  (10/12-bit uploads, optional with a fallback path), `FLOAT32_FILTERABLE` (optional: every core
  pass uses `textureLoad` and manual filtering so it is not required; see `shaders/common/bindings.wgsl`).
* Required limits: the WebGPU default limits (`wgpu::Limits::default()`) plus
  `max_texture_dimension_2d >= 16384`. Everything else MUST work within the defaults
  (`max_storage_buffer_binding_size` 128 MiB, which holds one 3840x2160 `Rgba32Float` frame of
  132 710 400 bytes; `max_compute_workgroup_storage_size` 16 KiB; 4 bind groups; 4 storage textures
  per stage). Larger adapter limits MAY be requested to go faster, never to be correct.

### 6.1.1 GPU vendor neutrality (normative, ADR-0006)

Umbra MUST run correctly on **NVIDIA, AMD and Intel** GPUs, discrete and integrated, on both the DX12
and the Vulkan backend. Rules:

| Id | Rule |
|---|---|
| GV-1 | No vendor-specific code path in WGSL or in the render graph. Vendor differences are handled only by optional features with a tested fallback. |
| GV-2 | Storage textures in `Rgba32Float` are **write-only** (`texture_storage_2d<rgba32float, write>`); a pass that needs to read and write the same image ping-pongs between two textures. `read_write` storage access is used only for `r32float`, `r32uint`, `r32sint` (WebGPU core). |
| GV-3 | No assumption about subgroup size (NVIDIA 32, AMD 32 or 64, Intel 8 to 32). Subgroup operations are not used in v1. Reductions use workgroup memory and `u32`/`i32` atomics only (no 64-bit or float atomics). |
| GV-4 | No reliance on behaviour that differs between drivers: out-of-range `textureLoad` (clamp coordinates explicitly), NaN and infinity propagation (sanitise inputs at decode and after every user FX with `select(x, 0.0, x != x)`), division by zero (guard), uninitialised variables, denormals. |
| GV-5 | `TIMESTAMP_QUERY`, `TEXTURE_FORMAT_16BIT_NORM`, `FLOAT32_FILTERABLE`, `SHADER_F16` are optional. Missing features change speed or the available profiling, never pixels. |
| GV-6 | Adapter selection: enumerate all adapters (`Instance::enumerate_adapters`), prefer `DeviceType::DiscreteGpu`, then `IntegratedGpu`; never pick a CPU adapter unless `--gpu-adapter warp` is given. The user can force an adapter by index or name substring (`--gpu-adapter`, Preferences > Hardware). `umbra-app --info` lists every adapter with vendor id (`0x10DE` NVIDIA, `0x1002` AMD, `0x8086` Intel, `0x1414` Microsoft WARP), device id, backend, driver name and version, and limits. |
| GV-7 | Hybrid laptops (NVIDIA Optimus, AMD switchable graphics): `umbra-app.exe` exports `NvOptimusEnablement = 1` and `AmdPowerXpressRequestHighPerformance = 1` (linker `/EXPORT`, verified with `dumpbin /exports` in the M1-13 gate) so the driver starts it on the discrete GPU. |
| GV-8 | Memory budget: on Windows the budget comes from DXGI `QueryVideoMemoryInfo` for the adapter matched by vendor and device id (queried in `cpp/common`, exposed through the bridge). Integrated GPUs share system memory: the default budget is 50 % of the reported shared budget, proxies default to on above 1080p, and the render cache uses `Rgba16Float` frames only. |
| GV-9 | Device loss (driver reset, TDR, adapter removed) is recovered: the render graph and pools are rebuilt on a new device, the project is untouched, the viewer shows a notice. |
| GV-10 | Every GPU-vs-CPU parity test and golden test runs on the vendor matrix of section 15.1 before a milestone is closed. |

### 6.2 Pixel format contract

Every image between decode and output transform is **`Rgba32Float`**, premultiplied alpha,
scene-referred:

| Stage | Encoding of RGB | Gamut |
|---|---|---|
| After input transform | scene-linear (1.0 = diffuse white, 0.18 = mid grey) | Umbra Wide Gamut (UWG), D65 |
| Stage page rendering, compositing, transitions | scene-linear | UWG |
| Colour grading (node graph) | grading-space code values: Umbra Intermediate (default) or ACEScct | UWG or ACES AP1 |
| After output transform | display-referred code values | output colour space |

Bytes per texel are 16 (`PIPELINE_BYTES_PER_TEXEL` in `umbra-gpu`). A 3840x2160 frame is
132 710 400 bytes. `Rgba16Float` MAY be used only for caches of final viewer frames and proxies,
never as an input to a grading or compositing pass (HR-05).

### 6.3 Bind group and dispatch conventions

All image passes are compute shaders with `@workgroup_size(8, 8, 1)` (scopes use 16x16) dispatched as
`ceil(w / 8) x ceil(h / 8)`. Bindings:

| Group | Binding | Resource | Declared in |
|---|---|---|---|
| 0 | 0 | `src_img: texture_2d<f32>` (input A) | `shaders/common/bindings.wgsl` |
| 0 | 1 | `dst_img: texture_storage_2d<rgba32float, write>` | `shaders/common/bindings.wgsl` |
| 1 | 0 | pass parameters `var<uniform>` (vec4-packed struct) | each shader |
| 1 | 1..n | extra inputs (B image, LUTs, masks, storage buffers) | each shader |

Parameter structs are packed as arrays of `vec4<f32>` so the Rust side writes them with `bytemuck`
without padding rules surprises. Each shader documents the field meaning of every `vec4` lane.

### 6.4 Shader system

* Source of truth: `shaders/**/*.wgsl`. Files under `shaders/common/` are libraries and are only
  compiled through an include.
* Include directive: a line `//!include "common/color.wgsl"` (path relative to `shaders/`) is
  replaced by the file content once per entry file (`umbra-gpu::shader_lib::preprocess`), cycles are
  errors.
* Validation: every non-library shader MUST pass `naga` parsing and validation with all flags
  (gate VG-SHD-001, `crates/umbra-gpu/tests/shader_validation.rs`, and
  `umbra-app --validate-shaders`).
* Pipeline cache: compiled pipelines are cached per `(shader path, content hash, entry point,
  specialisation)`; `wgpu::PipelineCache` is used where the backend supports it.
* Hot reload (M7-16): a file watcher re-preprocesses, validates and swaps the pipeline atomically
  between frames. A failing shader keeps the previous pipeline and shows the naga error in the UI;
  it never crashes the app (HR-08).
* CPU twins: shaders whose math has a CPU reference (colour transfer functions, Primaries, noise,
  LUT interpolation, optics) MUST keep identical constants and operation order; the parity tests
  compare GPU output with the CPU reference (section 11).

### 6.5 Render graph

`umbra-gpu` builds a directed acyclic graph per requested frame:

1. **Build.** Nodes are passes (`compute` or `render`) with declared reads and writes of virtual
   images (`ImageDesc { w, h, format = Rgba32Float }`) and buffers.
2. **Cull.** Passes that do not contribute to the requested outputs are removed.
3. **Schedule.** Topological order; ties broken by declaration order (deterministic).
4. **Allocate.** Virtual images are mapped to pooled textures. Two virtual images share a physical
   texture when their lifetimes do not overlap (interval colouring; `budget.rs` computes the peak).
5. **Record and submit.** One command encoder per graph; wgpu inserts barriers.

The pool is bounded by the render graph budget (section 9.3, rules ME-1 and ME-4).
When the budget would be exceeded the graph is split into tiles (vertical strips with an overlap equal
to the largest filter radius in the graph) instead of failing.

Tiling rules (M2-14):

* A pass binds an input as `SampledTexture` when it reads at its own pixel (within the filter radius
  the graph declares through `note_filter_radius`), or as `SampledTextureWhole` when it resamples at
  arbitrary positions (layer transforms). Images read whole, images of another size than the output,
  and every image they are computed from are computed once at full size; all other passes run once
  per strip on strip-sized textures, and each finished strip is copied into the assembled output.
* Passes whose result depends on frame coordinates (generators, transforms) include
  `shaders/common/tile.wgsl` and bind `TileInfo` at `@group(2) @binding(0)`: the strip origin and
  the frame size. Untiled, the origin is zero, so tiled and untiled renders compute every pixel from
  the same coordinates and are bit-identical (VG-MEM-002).
* Automatic tiling starts when the compiled peak does not fit the pool's free budget; the strip count
  leaves room for one strip plus the assembled output. `--debug-force-tiles N` (and
  `RenderGraph::set_forced_tiles`) forces N strips for tests.

### 6.6 Caches

| Cache | Key | Location | Eviction |
|---|---|---|---|
| Decoded frame cache | (media id, frame, decode params) | decoder surfaces (GPU) or RAM (YUV planes) | LRU, budget per 9.3 |
| Clip render cache | (clip id, frame, clip hash) | VRAM, spills to RAM as `Rgba16Float` | LRU |
| Node cache (Color page "Node Cache") | (node id, frame, upstream hash) | VRAM as `Rgba16Float` | LRU, user can pin |
| Thumbnail and waveform cache | (media id, frame or block) | disk `<cache>/thumbs` | size-bounded |

Hashes are computed from the immutable snapshot (content hash of every parameter that affects the
pixels, including referenced curves and LUT file fingerprints).

---

## 7. Colour pipeline placement

Detailed math is in `SPEC_COLOR_PAGE.md`; this section fixes **where** each step runs.

| Step | Where | Implementation |
|---|---|---|
| YUV to RGB (matrix, range, chroma siting) | GPU | `yuv_to_rgb.wgsl` (M2-04), matrix from container VUI or user override |
| Input transform (camera log or display-referred to UWG linear) | GPU | analytic (`csc.wgsl`) or OCIO-baked LUT (`lut3d.wgsl`, 65^3 + 1D shaper) |
| Clip/Stage/Edit processing (sizing, effects, retime) | GPU | scene-linear UWG |
| Pre-Clip, Clip, Post-Clip grades | GPU, per clip, before track compositing | per-node shaders in grading space (Umbra Intermediate or ACEScct) |
| Track compositing, transitions | GPU | scene-linear UWG |
| Timeline grade | GPU, once per timeline frame | grading space |
| Output sizing, output LUT | GPU | `layer_transform.wgsl`, `lut3d.wgsl` |
| Output transform | GPU | analytic or OCIO-baked |
| Viewer display transform | GPU | output space to monitor (sRGB, BT.1886, P3, PQ) |
| Scopes | GPU | on the viewer image (display-referred), section 11 of SPEC_COLOR_PAGE |

The colour science presets (`ColorScience::UmbraManaged`, `AcesCct`, `Unmanaged`) and every transform
are evaluated on the CPU once per configuration change (OCIO processor, matrices, baked LUTs) and
uploaded as uniforms or 3D textures. No colour transform is computed by the CPU per pixel at runtime;
the CPU reference functions are for tests and the oracle renderer only.

---

## 8. Rust and C++ split, and the cxx contract

### 8.1 Why C++ at all

FFmpeg (libav*), OpenColorIO, Assimp and ozz-animation are C/C++ libraries with no Rust equivalent of
the same maturity. Their wrappers live in `cpp/` as small, testable C++20 modules with a narrow API.
Everything else (data model, UI, GPU, DSP, colour math) is Rust.

### 8.2 Why cxx (and not raw bindgen)

ADR-0003. `cxx` generates both sides of a typed bridge, checks the declarations at compile time, maps
`rust::String`, `rust::Vec`, `rust::Slice`, `std::unique_ptr` and C++ exceptions to `Result`, and
requires no `unsafe` at call sites. Raw `bindgen` would expose FFmpeg structs directly to Rust, which
spreads ownership rules and ABI assumptions through the codebase.

### 8.3 The contract

The bridge is `crates/umbra-ffi/src/lib.rs` (Rust side) and `cpp/bridge/umbra_bridge.{hpp,cc}`
(C++ side). Rules:

1. **Only the bridge files see both languages.** `cpp/media_io`, `cpp/color_ocio`, `cpp/model_3d`
   know nothing about Rust; `umbra-app` and other crates know nothing about C++ types.
2. **Shared structs are plain data.** Allowed field types: integers, `f32`/`f64`, `bool`,
   `rust::String`/`String`, `rust::Vec<T>`/`Vec<T>` of shared structs or primitives. Field order MUST
   match the C++ aggregate initialiser order in `umbra_bridge.cc` (reviewed in the same commit).
3. **Opaque handles for native objects.** Long-lived native objects (`CubeLutHandle`, decoders,
   encoders, model assets) are `type X;` opaque types owned by `UniquePtr<X>` on the Rust side and
   wrapped in a safe Rust type with a `Drop`.
4. **Errors.** C++ functions that can fail are declared `-> Result<T>` and throw
   `std::runtime_error` (message prefixed with the `Status` name). They MUST NOT throw anything else.
   Probe-style functions that report a status return a shared struct with a `status: i32` field
   mirrored by `umbra_ffi::Status`.
5. **No panics across the bridge.** Rust callbacks invoked from C++ (`extern "Rust"`) MUST catch
   panics and convert them to an error value. `panic = "unwind"` is required in every profile (HR-04).
6. **Threads.** Bridge functions are reentrant unless documented otherwise. A native object is used
   by one thread at a time (decoders are owned by one T2 worker).
7. **Backends compiled out.** When a `UMBRA_WITH_*` option is OFF, every entry point of that module
   returns `Status::Unsupported` with a message naming the CMake option and the owning task, and the
   path is listed in `docs/STATUS.md` (HR-09). Cargo features `ffmpeg`, `ocio`, `assimp`, `ozz` of
   `umbra-ffi` switch the options on.

### 8.4 Build integration

`crates/umbra-ffi/build.rs`:

1. Runs CMake on the repository root through the `cmake` crate with `UMBRA_BUILD_FOR_CARGO=ON`,
   profile `RelWithDebInfo`, MSVC runtime `MultiThreadedDLL` (matches Rust's default `/MD`), and the
   `UMBRA_WITH_*` values from the enabled Cargo features.
2. Links `umbra_media_io`, `umbra_color_ocio`, `umbra_model_3d` statically and the backends'
   libraries as CMake reports them (vcpkg `x64-windows` triplet, dynamic FFmpeg DLLs).
3. Compiles the cxx bridge with `/std:c++20 /EHsc /utf-8 /Zc:__cplusplus`.

Native unit tests run separately through CTest (`tests/cpp`, `cmake --preset windows-debug`).

---

## 9. Frames, memory and zero-copy

"Zero-copy" in Umbra has a precise, testable meaning: **between the decoder's output surface and the
first GPU shader that reads the frame there is no copy through CPU memory.** Hardware decode and
hardware encode are the default for every stream the adapter's video engine supports, on NVIDIA,
AMD and Intel (ADR-0007, codec matrix in UMBRA-SPEC-EMAD 7.6). Software decode is the fallback and
the correctness oracle, never the primary path.

### 9.1 Decode to GPU paths (M2-02 to M2-04, M2-12)

Two paths produce **identical** `Rgba32Float` output (VG-HW-002); the path is chosen per reader when
the clip is opened and reported in the clip's Media page attributes.

**Path A, hardware zero-copy (default, ADR-0007).** The hardware decoder runs on the **same adapter
and the same device** as the renderer: Rust gives the raw device of the wgpu device to `media_io`
through the bridge (`wgpu-hal` `as_hal`), and the FFmpeg hardware device context is created from it
instead of creating a second device.

```text
packet --> FFmpeg hwaccel on the renderer's device
   DX12 backend:   d3d12va  --> ID3D12Resource (NV12 / P010 / P016 / Y210 / Y410 / AYUV)
   Vulkan backend: vulkan (Vulkan Video) --> VkImage (multi-planar)
   --> direct texture_from_raw wrap OR GPU-VRAM copy into clean plane textures (D3D12
       CopyTextureRegion when !ALLOW_SIMULTANEOUS_ACCESS / array slice != 0; Vulkan
       vkCmdCopyImageToBuffer in TRANSFER_SRC_OPTIMAL -> copy_buffer_to_texture so decoder DPB
       images on decode-only queues are never left in SHADER_READ_ONLY_OPTIMAL), decoder fence
       or timeline semaphore synchronized on the renderer's queue, 0 CPU bytes copied
   --> yuv_to_rgb.wgsl reads the plane views --> Rgba32Float
   --> the surface returns to the decoder pool via lease unlock / fence completion
```

**Path A cross-API (Vulkan renderer, stream without a Vulkan Video profile).** When the Vulkan
driver cannot decode the stream (no Vulkan Video profile, or AV1 without
`VK_KHR_video_maintenance1`), the reader opens D3D12VA on the **same adapter**, selected by the
renderer's LUID (`VkPhysicalDeviceIDProperties::deviceLUID` mapped to the DXGI adapter index), with
FFmpeg's own `ID3D12Device`. `umbra-gpu/src/interop/dx12_vk.rs` copies both planes of each decoded
texture GPU to GPU (`CopyTextureRegion` into placed footprints) into a shared D3D12 buffer that is
imported into the renderer's `VkDevice` (`VK_KHR_external_memory_win32`, handle type
`D3D12_RESOURCE`), ordered by a shared `ID3D12Fence` imported as a Vulkan timeline semaphore
(`VK_KHR_external_semaphore_win32`, `D3D12_FENCE`); the renderer then runs `copy_buffer_to_texture`
into the plane textures. At most 8 shared buffers per layout, recycled when the renderer's
submission completes; the module keeps its own reference to `d3d12.dll` because FFmpeg unloads the
library when its device context is freed. 0 CPU bytes copied; the clip shows "Decode: hardware
zero-copy (d3d12va to vulkan)". Condition to use it: the device enables both win32 external
extensions (`can_import_d3d12_into_vulkan`), otherwise Path B.

**Path B, upload.** Software decode (or a stream whose profile the video engine does not support):
planes are written with `av_image_copy_plane` directly into a mapped wgpu staging buffer slice lent
by Rust (row pitch 256), `copy_buffer_to_texture`, then the same `yuv_to_rgb.wgsl`. Exactly one copy,
counted by the `frames_copied_cpu` metric.

**Intra-frame codecs** (ProRes, DNxHR/DNxHD) have no fixed-function engine on PC GPUs. They are
GPU-accelerated as a split: entropy decoding of the independent slices on the T4 worker threads,
dequantisation, inverse DCT and colour conversion in WGSL compute (`shaders/codec/idct8x8.wgsl`,
`shaders/codec/prores_dequant.wgsl`, `shaders/codec/dnx_dequant.wgsl`); encode mirrors it (forward DCT
and quantisation on the GPU, entropy coding on T4). On the Vulkan backend the FFmpeg Vulkan compute
ProRes decoder MAY be used instead when the probe finds it; both must pass the same parity test.

### 9.2 Encode from the GPU (M2-07, M2-12)

Deliver renders into `Rgba32Float`, applies the output transform and `rgb_to_yuv.wgsl` (8/10/12-bit,
4:2:0/4:2:2/4:4:4). The packed planes are written by the shader into a GPU buffer and copied on the
GPU (`CopyTextureRegion` or `vkCmdCopyBufferToImage`) into a surface of the hardware encoder's frame
pool, which is allocated on the renderer's adapter (`ID3D11Texture2D` opened on `ID3D12Device` via
`OpenSharedHandle` + shared `ID3D12Fence` / `ID3D11Fence` for `NVENC`/`QSV`/`AMF`, or `AVVkFrame`
`VkImage` on Vulkan, whichever the encoder accepts per the probe). No read-back to
CPU memory on Path A. Software encoders and image sequences read back with `MAP_READ` buffers (one
copy). EXR output reads back `Rgba32Float` (or `Rgba16Float` when the user selects half).

### 9.3 Memory budgets (defaults, overridable in Preferences > Memory)

Budgets are computed from the adapter at start-up and whenever the OS budget changes (DXGI
`RegisterVideoMemoryBudgetChangeNotificationEvent`, Vulkan `VK_EXT_memory_budget` when present).

| Pool | Discrete GPU default | Integrated GPU default | Notes |
|---|---|---|---|
| Render graph (transient textures) | 50 % of the OS video memory budget | 30 % of the shared budget | aliasing (ME-1), tiles when exceeded (ME-4) |
| Hardware decoder surface pools | 8 surfaces per open reader, max 6 readers playing | 6 surfaces, max 4 readers | NV12/P010 at 1.5 to 3 bytes per pixel |
| GPU frame caches (clip, node) | 20 % of the budget | 10 % | `Rgba16Float` (ME-2) |
| RAM frame caches | 15 % of system RAM | 10 % | compressed YUV, never RGBA float |
| Audio ahead of playhead | 2 s per track at 48 kHz f32 | same | ring buffers |
| Undo history | 500 entries or 128 MiB | same | parameter diffs, never pixels |
| Neural Engine (M9) | 25 % of the budget, released after each job | 15 % | tiled inference (ME-9) |

### 9.4 Hardware interop rules

* The decoder and encoder use the renderer's device; a second device is never created for video
  (one device means no cross-adapter copies and one memory budget).
* Hybrid laptops: if the hardware video engine needed by a stream exists only on the other adapter
  (for example an Intel iGPU decoding a codec the discrete GPU cannot), the reader falls back to
  Path B on the renderer's adapter; cross-adapter sharing is not used in v1.
* Every hardware session has a software twin used by the parity tests and as the automatic fallback
  on error (logged and shown as a notice, the codec never changes silently).
* Surface formats are probed, never assumed: `umbra-app --info --codecs` prints, per adapter, every
  codec, profile, bit depth, chroma format and maximum size for decode and encode, the zero-copy
  path that works, and the session limit (JSON with `--json`).

### 9.5 Memory efficiency rules (normative)

Umbra must stay usable on an 8 GB laptop with an integrated GPU and scale to 8K on a workstation.

| Id | Rule | Verified by |
|---|---|---|
| ME-1 | Render graph textures are transient and aliased: a physical texture is reused by every virtual image whose lifetime does not overlap (interval colouring), and textures are pooled by `(w, h, format)` across frames. Peak memory equals the largest live set, not the sum of the nodes. | test: 20 serial nodes at 4K use at most 3 frame-sized textures (`budget.rs` report) |
| ME-2 | `Rgba32Float` is the processing format only (HR-05). Anything kept beyond one frame (clip cache, node cache, viewer cache, thumbnails, proxies) is stored as `Rgba16Float` on the GPU or compressed YUV / EXR half in RAM and on disk. | code review + cache unit tests |
| ME-3 | Decoded frames stay in YUV (decoder surfaces or planes) until the graph consumes them; RGBA expansion happens once, inside the graph, at the processing resolution. | metric `bytes_per_decoded_frame` |
| ME-4 | Tiling: when a graph would exceed its budget, or a frame exceeds `max_texture_dimension_2d` (up to 32K timelines), the graph runs in tiles with an overlap equal to the largest filter radius; output is identical to the untiled render (golden test with forced tiling). | VG-MEM-002 |
| ME-5 | Resolution-aware playback: the viewer renders at the viewer's pixel size when Playback > Timeline Proxy Resolution is Half or Quarter (as in Resolve); spatial parameters (blur radius, grain size, tracking) are scaled so the look matches full resolution. Deliver always renders full resolution. | parity test full vs half within the documented tolerance |
| ME-6 | Eviction under pressure: caches are LRU with a byte budget, shrink first when the OS budget drops, and the renderer never allocates past the budget (it tiles or lowers the playback resolution and shows a notice). Out-of-memory is never a crash (HR-08). | VG-MEM-003 (budget halved at runtime during playback) |
| ME-7 | Streaming I/O: media files are never loaded whole; demuxers read with bounded buffers; audio waveforms use pre-computed peak files; still images above 64 MP are decoded in tiles. | code review |
| ME-8 | No per-frame heap allocation on the playback hot path (T1, T3 audio callback): frame-scoped arenas and pre-allocated parameter buffers; GPU uniform data uses a ring buffer. | `assert_no_alloc` tests (HR-02) and allocation counter test on 300 played frames |
| ME-9 | Neural Engine models run on tiles with overlap and feathered blending, load weights lazily, and unload after the job; at most one model is resident unless the budget allows more. | VG-STU-003 |
| ME-10 | Accounting: every GPU allocation goes through the pool with a label; `umbra-app --mem-report` and the Help > Memory panel show per-pool usage, peak, and budget. Allocations are made only through `GpuDevice::alloc_buffer` / `alloc_texture` (or registered in the ledger for imported hardware surfaces and imported external-memory buffers), with a `umbra-` label, checked by `check_gates.py`. The device uses wgpu `MemoryHints::MemoryUsage` so allocator blocks track the pooled textures instead of reserving large blocks. | VG-MEM-001 |
| ME-11 | Project data is compact: clips reference media by id, keyframes store only changed parameters, undo stores command diffs, analysis results (tracking, transcripts, depth) live in the project's cache folder, not in the project file. | project file of a 1 000 clip timeline <= 5 MB |

Memory targets (validated in M3 and M8 on the vendor matrix):

| Scenario | Target |
|---|---|
| Idle app, empty project | <= 350 MB RAM, <= 300 MB VRAM |
| 4K UHD timeline, one H.265 10-bit track, 6 serial nodes, playing | <= 1.6 GB VRAM, <= 2.0 GB RAM |
| Same on an integrated GPU with 8 GB system RAM | plays at Half proxy resolution without swapping |
| 8K timeline, 3 nodes, Deliver | completes within the budget through tiling (ME-4) |

---

## 10. UI architecture

* Toolkit: **Dear ImGui (docking branch) through `dear-imgui-rs` 0.24**, renderer
  `dear-imgui-wgpu` 0.24 with `multi-viewport-winit`, platform `dear-imgui-winit` 0.24 (ADR-0002).
  Multi-viewport gives real OS windows for torn-off panels: any panel can be dragged out of the main
  window onto another monitor and docked again.
* Layout model: `umbra-ui::workspace` (`WorkspacePreset` with per-page dock trees, page-specific
  windows and floating windows; invariants I-WS-1 to I-WS-3; built-in presets in
  `assets/workspaces/`).
* Theme and density: `umbra-ui::theme` loads `assets/themes/*.toml` (colours, metrics, fonts); panel
  code never contains literal colours or pixel sizes (HR-07, `docs/UI_TOKENS.md`).
* Commands: every user action is a registered command id (`umbra-ui::commands::COMMANDS`); menus,
  buttons, keyboard shortcuts, the command palette and scripts all dispatch command ids. Keymaps are
  TOML presets (`davinci`, `premiere`, `blender`) plus a user overlay.
* Scripting (M7-17): Lua 5.4 (`mlua`, sandboxed) and Rhai. Scripts call the same command API and
  read the project snapshot; mutations go through commands, so they are undoable.
* Viewer textures: `umbra-app` registers the render result texture with the ImGui wgpu renderer and
  passes the texture id to `umbra-ui`; the UI never owns a GPU device.

Fallback (if the ImGui stack blocks M1-09 for more than one milestone): egui 0.38 + `egui_dock` 0.23
(multi-viewport through `egui` deferred viewports). The command registry, workspace model and theme
files are toolkit-independent so the fallback replaces only the rendering layer.

---

## 11. Determinism, verification and the CPU oracle

### 11.1 Test pyramid

| Level | What | Where | Gate |
|---|---|---|---|
| Unit | math, parsing, invariants | `#[cfg(test)]` in every crate, `tests/cpp` | `cargo test`, `ctest` |
| Property | invariants over random inputs (time, undo, timeline edits) | `proptest` | `cargo test` |
| Shader | parse + validate every WGSL file | `umbra-gpu/tests/shader_validation.rs` | VG-SHD-001 |
| Parity | GPU vs CPU reference on fixed inputs | per milestone (M1-07 onward) | listed in TASKS.md |
| Golden | full frame through the CLI | `umbra-app/tests/render_test.rs`, `tests/golden/` | VG-CLI-001 and later |
| Bridge | Rust to C++ round trips | `umbra-ffi/tests/bridge.rs` | `cargo test` |

### 11.2 The CPU reference renderer

`crates/umbra-app/src/render_ref.rs` renders a project frame entirely on the CPU with the same math as
the shaders (generators, composite, colour conversion, display encode). It is slow and complete only
for what the current milestone supports; anything else returns `RenderError::Unsupported` (exit code 3)
and never a wrong image. It is the oracle that the GPU renderer is compared to.

### 11.3 Tolerances

| Output | Metric | Limit |
|---|---|---|
| 8-bit PNG golden (same renderer) | max abs diff | 0 |
| 8-bit PNG, GPU vs CPU reference | max abs diff / mean abs diff | 1 / 0.05 |
| `Rgba32Float` GPU vs CPU reference | max relative error (values > 1e-3) | 1e-4 |
| 3D LUT tetrahedral GPU vs C++ | max abs diff per channel | 1e-5 |
| Audio DSP vs reference implementation | max abs diff | 1e-6 (f64 path), 1e-4 (f32 path) |

### 11.4 Sources of non-determinism and their rules

* Random numbers come only from `umbra-stage::noise` / `shaders/common/noise.wgsl` (PCG hash, seeded
  from object ids and frame numbers). `rand` with OS entropy is forbidden in render code.
* Parallel reductions on the GPU (scopes, histograms) use integer atomics only.
* Floating point: WGSL has no fast-math switch; tolerances above absorb backend differences.

---

## 12. Performance targets and reference hardware

Reference machine: Windows 11, 8-core CPU (Ryzen 7 5800X class), 32 GB RAM, RTX 3060 12 GB class GPU,
NVMe SSD. All figures are targets to be validated in the milestone that introduces the feature.

| Scenario | Target |
|---|---|
| UI frame time (idle, all panels) | <= 8 ms (120 Hz capable), never > 16.6 ms while scrubbing |
| 4K 24p H.265 10-bit playback, 1 track, 6 serial nodes | real time, 0 dropped frames over 60 s |
| 1080p 24p, 3 video tracks, 2 Stage layers with penumbra and fog | real time |
| GPU scopes, all five at 1920x1080 input | <= 2.0 ms total, 60 Hz update |
| Audio output latency | <= 10 ms buffer at 48 kHz (480 samples), 0 xruns in 10 min |
| Project open, 1 000 clips | <= 1 s |
| Undo/redo of any single command | <= 5 ms |
| Deliver ProRes 422 HQ 1080p | >= 2x real time |

---

## 13. Errors, logging, exit codes

* Library crates use `thiserror` enums; `anyhow` only in `umbra-app`.
* Errors shown to users name the object (clip name, file path) and the action that failed.
* Logging uses `tracing` with `RUST_LOG`-style filters; a rolling file log to `<data>/logs/` and
  automated fuzz targets remain open items in `docs/STATUS.md` (currently `tracing_subscriber` writes
  structured logs and `.umbra`/`.cube` parser bounds are unit-tested). The audio callback never logs.
* CLI exit codes (stable, used by gates): `0` success, `1` error, `2` usage error, `3` feature not
  available yet (listed in `docs/STATUS.md`).

---

## 14. Security and robustness

* Media files are untrusted input. FFmpeg runs in-process in v1; every probe and decode call has a
  timeout and frame-size limits (max 16384x16384, max 64 audio channels). A fuzzing target for the
  `.cube` parser and the `.umbra` loader is part of M2 (cargo-fuzz on Linux CI, libFuzzer on clang).
* `.umbra` loading bounds every collection (clips per track <= 1 000 000, nodes per graph <= 4096,
  keyframes per curve <= 1 000 000) and rejects files over 2 GiB.
* Scripts run sandboxed: Lua without `io`, `os.execute`, `require` of native modules; Rhai with
  operation and memory limits. Scripts can only reach the project through the command API.
* User shaders (hot-reload FX) are validated by naga before pipeline creation and run with the same
  bind group layout as built-in effects; they cannot access files.

---

## 15. Platform matrix

| Platform | GPU backend | Hardware video API | Status |
|---|---|---|---|
| Windows 10 22H2 / 11 x64 | DX12 (default), Vulkan | D3D12 video (`d3d12va`), Vulkan Video; vendor encoders through FFmpeg (ADR-0007) | primary, CI |
| Linux x64 (Ubuntu 24.04+) | Vulkan | Vulkan Video, VAAPI | secondary (builds in M2) |
| macOS 14+ arm64 | Metal | VideoToolbox | tertiary (builds in M4) |

Which codec runs on which vendor and generation is defined only in EMAD 7.6 (codec matrix and gates
VG-HW-001 to VG-HW-006); support is probed at runtime, never derived from GPU names.

### 15.1 GPU vendor matrix (Windows)

| Vendor | Minimum class (targets) | Test machine |
|---|---|---|
| NVIDIA | GeForce GTX 10 series (Pascal) and newer, including laptop GPUs | developer laptop: GeForce RTX 5060 Laptop GPU (Blackwell) |
| AMD | Radeon RX 5000 (RDNA 1) and newer; Radeon 680M/780M integrated | **no local machine yet**: under ADR-0010 milestones close flagged `"not certified for AMD hardware, no test unit"` until an RDNA 2+ unit is tested |
| Intel | Iris Xe (Gen12) integrated, Arc discrete, Core Ultra integrated | developer laptop: Intel integrated GPU (`--gpu-adapter intel`) |
| Microsoft WARP | software DX12 rasteriser | GitHub Actions runners (no GPU) |

Test protocol for every task that touches the GPU (row V of each gate in TASKS.md):

1. `cargo test` on the default adapter.
2. Repeat with `--gpu-adapter nvidia`, `--gpu-adapter intel` and `--gpu-adapter amd` (when available),
   each with `--gpu-backend dx12` and `--gpu-backend vulkan`.
3. CI repeats the GPU tests on WARP (`--gpu-adapter warp`).
4. The milestone report records adapter name, driver version and result per row.

Performance targets for integrated GPUs (Intel Iris Xe / Core Ultra, AMD 680M/780M): UI <= 16.6 ms,
1080p 24p playback of one H.264/HEVC track with 3 serial nodes in real time, all five scopes <= 4 ms.

---

## 16. Hard rules HR-01 to HR-15

| Id | Rule | Enforced by |
|---|---|---|
| HR-01 | No `unwrap`, `expect`, `panic!`, `todo!`, `unimplemented!`, `dbg!` in non-test Rust code | workspace clippy lints (deny), `check_gates.py` |
| HR-02 | The audio callback does not allocate, lock, log or do I/O | code review + `assert_no_alloc` test harness (M3-10) |
| HR-03 | No fake implementations: a feature either works and is tested, or returns `Unsupported` | AGENTS.md, `check_gates.py`, STATUS.md |
| HR-04 | `panic = "unwind"` in every profile; no panic crosses the cxx bridge | `Cargo.toml`, bridge review |
| HR-05 | All grading/compositing intermediates are `Rgba32Float`, premultiplied, scene-referred | render graph asserts (`ImageDesc` format check) |
| HR-06 | Every WGSL file validates with naga; CPU twins share constants with their shader | VG-SHD-001, parity tests |
| HR-07 | No literal colours or pixel sizes in panel code; everything from theme tokens | `check_gates.py` (M1-08 adds the rule) |
| HR-08 | User content (media, projects, LUTs, shaders, scripts) can never crash the app | bounds checks and error-path tests (fuzz targets listed in STATUS) |
| HR-09 | Every `Unsupported` path and every to-do marker carries its owning task id in the form `TODO(M4-07)` and is listed in STATUS.md | `check_gates.py` |
| HR-10 | Dependencies only from `docs/dependencies_allowlist.toml`; no GPL code or crates | `cargo deny check licenses bans sources`, ADR-0005 |
| HR-11 | No emoji or pictographs anywhere in the repository | `check_gates.py` |
| HR-12 | Every milestone ends with its verification gate green, recorded in `docs/phases/` | `tools/ci.ps1`, AGENTS.md |
| HR-13 | Hardware decode and encode are the default wherever the adapter supports the stream (EMAD 7.6); every hardware path has a software twin with a parity test, and a fallback is visible to the user | VG-HW-001 to VG-HW-005 |
| HR-14 | Memory budgets of section 9.3 are enforced by the pools; nothing allocates GPU memory outside a pool; rules ME-1 to ME-11 hold | VG-MEM-001 to VG-MEM-003 |
| HR-15 | GPU vendor neutrality rules GV-1 to GV-10 | vendor matrix runs (15.1) |
