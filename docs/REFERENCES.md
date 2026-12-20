# UMBRA-REF-001 — References, Prior Art and Reuse Policy

| Field | Value |
|---|---|
| Document ID | UMBRA-REF-001 |
| Version | 1.1 |
| Date | 2026-12-11 |
| Owner / Licensor | Rachel (AiChan277) |
| Status | Normative for the reuse policy (section 2); informative for the lists |
| Machine-readable companions | `docs/reference/MANIFEST.toml` (documents and standards with SHA-256), `docs/dependencies_allowlist.toml` (crates and native libraries) |
| Licence | DSD Umbra Source-Available, No-Derivatives, No-AI License v1.0 |

---

## 1. Official documentation (parity sources)

These Blackmagic Design documents define the behaviour Umbra reproduces. They are copyrighted and
**never committed**: `tools/fetch_references.ps1` downloads them into the gitignored
`docs/reference/_external/` and verifies the SHA-256 pinned in `MANIFEST.toml`, so every contributor
and agent reads byte-identical sources. Specs cite them as `[ID p.N]` (printed page number, which
equals the PDF page index in these files). Quotations in the repository are limited to short phrases.

| ID | Document | Used for |
|---|---|---|
| DWG-DI | DaVinci Resolve 17 Wide Gamut Intermediate (information note) | UWG primaries and matrices, Umbra Intermediate OETF constants (SPEC_COLOR 3.2, 3.3) |
| RM18 | DaVinci Resolve 18 Reference Manual | page behaviour, palettes, defaults, node shortcuts, order of operations ch. 141 (p.3168, p.3169) |
| BG20 | The Beginner's Guide to DaVinci Resolve 20 | page layouts and workflows of the current version |
| EG20 | The Editor's Guide to DaVinci Resolve 20 | Edit page workflows, trimming, keyboard |
| NF20 | DaVinci Resolve 20 New Features Guide | deltas between 18 and 20 to check during PAR tasks |
| NF21 | DaVinci Resolve 21 New Features Guide | Photo page (p.8 to 37: album, Inspector, shortcuts p.35, native RAW stills p.35), other Resolve 21 deltas |

RM18 is used as the primary reference because it is the most recent complete reference manual with a
stable public URL; NF20 lists the Resolve 19/20 changes that PAR tasks must check.

Facts verified against these documents during the specification work (examples; the specs carry the
full citations): Blur Radius neutral 0.50 and H/V Ratio 0.50 [RM18 p.3376]; Key Output Gain default
1.00, range to 2.00 [RM18 p.3177, p.3198]; Saturation 50 unity, 100 doubles [RM18 p.2925]; Lum Mix
default 100 [RM18 p.2925]; Offset processed as part of the Log controls [RM18 p.2935]; LUTs applied
after Log adjustments within a node [RM18 p.2932]; node shortcuts Option-S, Shift-S, Option-K,
Option-P, Option-L [RM18 p.3158], Option-O [RM18 p.3179], Option-Y [RM18 p.3204], Option-C/Q/G/B
[RM18 p.3038], Command-D and Option-D [RM18 p.3155], Shift-H and Option-Shift-H [RM18 p.3020]; scope
Low/High Range defaults 0.30/0.70 and 2X Zoom [RM18 p.2880]; edit keys F9 to F12 [RM18 p.704].

### 1.1 UI reference renders

`tools/render_reference_pages.py` renders the interface overview pages of RM18 (application
interface p.48 to 49, Media p.345 to 346, Edit p.599 to 600, Color p.2828 to 2829, Fairlight
p.3568 to 3569, Deliver p.4023 to 4024, image processing order p.3168 to 3169) into the gitignored
`docs/reference/_external/ui/`. They are the layout reference for M1-09 to M1-12 and for
`docs/design/ui-mockup-resolve-style.html`; they are never committed or redistributed.

### 1.2 Installed DaVinci Resolve 21.1.1 (clean-room study, normative)

The Licensor's machine has DaVinci Resolve 21.1.1.10 installed:

| Item | Path |
|---|---|
| Program | `D:\BlackMagicDesign\` (`Resolve.exe`, `fuscript.exe`, DLLs, `Fusion\`, `Plugins\`) |
| Reference manual [RM21] (4 351 pages) | `D:\BlackMagicDesign\Documents\DaVinci Resolve.pdf`, copied by `tools/fetch_references.ps1 -Id RM21` into `_external/` |
| Licence (EULA) and third-party licence list | `D:\BlackMagicDesign\Documents\License.html`, `Third Party Licenses.rtf` |
| Developer SDK [DEV] | `C:\ProgramData\Blackmagic Design\DaVinci Resolve\Support\Developer\` (`Scripting\README.md`, `DaVinciCTL\README.txt`, `OpenFX\README.txt`, `CodecPlugin\README.txt`, `Workflow Integrations\README.txt`, `LUT\README.txt`, `Fusion Fuse\Fusion Fuse SDK.pdf`) |

Clause 8(a) of the EULA forbids users to "reverse engineer, decompile, disassemble, or create
derivative works" of the Software, and forbids using or enabling an "Automated Controller" to do so,
which includes an AI coding agent. Umbra therefore uses the installation **only as a black box and
through its published interfaces**. This also keeps the public repository free of Blackmagic code
and assets.

Allowed:

| Activity | How | What may enter the repository |
|---|---|---|
| Read the manual and the Developer READMEs | cite `[RM21 p.N]`, `[DEV Scripting/README.md]` | specs in our own words, quotations of at most 15 words |
| Use the GUI and observe | layouts, menus, shortcuts, defaults, panel behaviour, timings; screenshots of the running app go to `docs/reference/_external/ui-r21/` | descriptions and measurements in specs (R-05); never the screenshots |
| Drive Resolve through its documented scripting API | `fuscript.exe` or Python with the `DaVinciResolveScript` module per `[DEV Scripting/README.md]`; external scripting needs Preferences > System > General > External scripting using = Local (Studio), otherwise use Workspace > Console | PAR scripts written by us (they contain no Blackmagic code) under `tools/par/`; results as numbers and hashes |
| Black-box measurement | feed generated test media (ramps, charts, `testsrc2`) through one control at a time, render, compare or fit the response (Lift/Gamma/Gain, Offset, curves, blend modes, scopes, retime, NR strength) | PAR items with measured tolerances; the fitted maths documented in the spec; reference renders stay in `docs/reference/_external/par/` |
| Interchange test cases | export our own test timelines from Resolve to open formats (FCPXML, EDL, AAF, OTIO, ALE) | small exported files of our own content as test fixtures, after review |
| Compatibility with published plugin interfaces | write original DCTL, OpenFX, Fuse and codec-plugin test files against the documented interfaces (OpenFX headers from the upstream BSD project, not from the install) | our own test files only |
| Learn which open-source libraries Resolve uses | read `Third Party Licenses.rtf` | then take those libraries from their upstream projects under their own licences |

Forbidden (no exceptions, also not "just to look"):

* disassembling, decompiling or debugging any `.exe` or `.dll` of the installation (Ghidra, IDA,
  Binary Ninja, x64dbg, dnSpy, `dumpbin /disasm`), API hooking, DLL injection, memory dumps, tracing
  its GPU command streams to recover shaders;
* extracting resources: icons, images, QML, shaders, fonts, translations, presets, LUTs, UI strings in
  bulk, or the private resource files (`CrmRsc*.bin`, `AfResources\`);
* reverse engineering undocumented formats (`.drp`, `.drx`, `.dra`, the project database); interchange
  uses documented formats only, and a native-format importer needs an ADR and the Licensor's legal
  review first;
* copying any file from `D:\BlackMagicDesign\` or the Developer folder into the repository (including
  the sample `.dctl` files, ACES DCTLs, LUTs, OpenFX samples and `DaVinciResolveScript.pyi`);
* loading Blackmagic's or bundled third-party DLLs from Umbra (`BlackmagicRawAPI.dll`,
  `ArriImageSdk*.dll`, `DNxSDK*.dll`, `DolbyAtmosBridge.dll`, `DirectML.dll` from that folder);
* touching activation or licensing, inspecting network traffic, circumventing any protection,
  modifying the installation.

Workflow: observation first goes into the spec as a PAR item or a behaviour description (R-05), then
the code implements the spec. A behaviour that can only be learned by a forbidden method is recorded
as an open PAR question for the Licensor instead.

## 2. Reuse policy (normative)

1. **Permissive code** (MIT, Apache-2.0, BSD-2/3-Clause, Zlib, ISC, CC0, MPL-2.0 file-level) MAY be
   adapted into Umbra. The adapted file MUST carry a header comment naming the origin project, file,
   commit or version, and licence, and `THIRD_PARTY_NOTICES.md` MUST list it (created with the first
   adaptation).
2. **GPL / AGPL / LGPL code MUST NOT be copied or translated** into Umbra, not even in modified form.
   These projects are *study-only*: reading them to understand an algorithm or a UI behaviour is
   allowed; the implementation is then written from the published paper or this spec.
3. **LGPL libraries** are used only as dynamically linked binaries without modification (FFmpeg,
   ADR-0005). FFmpeg MUST be built without `--enable-gpl` and `--enable-nonfree`; libx264 and libx265
   are forbidden.
4. **Proprietary SDKs and formats** (Live2D Cubism, Spine runtimes under the Spine Runtimes License,
   Blackmagic RAW SDK, Resolve's DRP format) are not used in v1. Any of them needs an ADR.
5. **Blackmagic material**: no artwork, icons, screenshots, fonts or text are copied; Umbra icons are
   original (`docs/design/icons/`). "DaVinci Resolve" is named only to describe compatibility.
6. **Test assets** with Creative Commons licences (glTF sample models, EBU test signals) are downloaded
   by scripts at test time into `_external` folders and are not committed; their licences are listed
   in the manifest.

## 3. External projects (prior art)

Licences as published by each project at the time of writing; re-check before adapting anything.

### 3.1 Reusable (permissive)

| Project | Licence | What it gives Umbra |
|---|---|---|
| OpenColorIO | BSD-3-Clause | colour management engine (dependency), built-in configs, camera log transforms |
| OpenTimelineIO | Apache-2.0 | interchange schema (M3-14); its adapters as behavioural reference for EDL/FCPXML |
| aces-dev / ACES output transforms | Academy licence (permissive, attribution) | ACEScct, RRT/ODT reference CTL |
| colour-science (Python) | BSD-3-Clause | test oracle values for transfer functions and gamut matrices (generated offline, values pasted into tests with attribution) |
| libebur128 | MIT | loudness algorithm reference; K-weighting derivation used in `umbra-audio::loudness` (credited in the file) |
| W3C Audio EQ Cookbook (R. Bristow-Johnson) | W3C note, public formulas | biquad design (`umbra-audio::biquad`) |
| wgpu / naga | MIT OR Apache-2.0 | GPU API and shader validation (dependencies) |
| Dear ImGui (docking branch), dear-imgui-rs | MIT | UI toolkit with multi-viewport tear-off (ADR-0002) |
| egui, egui_dock | MIT OR Apache-2.0 | fallback UI stack (ADR-0002) |
| Bevy (bloom, tonemapping modules) | MIT OR Apache-2.0 | reference implementation of the CoD:AW dual-filter bloom used in `bloom.wgsl` |
| Godot (Skeleton2D, FABRIK, Polygon2D skinning) | MIT | 2D skeleton and IK reference (M7-03) |
| OpenToonz (Plastic tool) | BSD-3-Clause | 2D mesh deformation workflow reference (M7-02) |
| DragonBones runtimes | MIT | 2D skeletal animation data model reference |
| UniVRM / three-vrm (MToon) | MIT | toon shading parameters for VRM materials (M7-06) |
| ozz-animation | MIT | animation runtime (dependency) |
| Assimp | BSD-3-Clause | 3D import (dependency) |
| spade, lyon, kurbo | MIT OR Apache-2.0 | Delaunay triangulation, vector tessellation, Bezier math (dependencies) |
| OpenH264, SVT-AV1 | BSD-2-Clause, BSD-3-Clause-Clear | software encode fallbacks through FFmpeg |
| Tracy profiler | BSD-3-Clause | optional frame profiling during M1-07 onward |

### 3.1.1 FilmCraft (primary code source, adapt to Umbra's specs)

[storytold/filmcraft](https://github.com/storytold/filmcraft), inspected at commit
`ec446e4e42a601818c766c46b484a215b1394601` (2026-12-10): a non-linear video editor written in Rust,
**MIT OR Apache-2.0** (workspace `license` field, `LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE`), with
pure-Rust containers and codecs from [storytold/craft-libs](https://github.com/storytold/craft-libs)
(Apache-2.0 per GitHub, MIT OR Apache-2.0 per crate manifests). Same GPU stack as Umbra: **wgpu 30.0.1,
naga 30.0.1**, Rust edition 2024 (MSRV 1.95). UI is egui 0.37 (forked) with a Premiere-style layout,
so its UI is **not** reused (Umbra is Dear ImGui with a Resolve layout, ADR-0002).

Getting the code: clone it **outside** the Umbra repository at the commit above
(`git clone https://github.com/storytold/filmcraft D:\Project\_ext\filmcraft`, then
`git checkout ec446e4e42a601818c766c46b484a215b1394601`); a newer commit may be used if it is recorded
here in the commit that uses it.

Rules for using it (in addition to section 2):

* Adapt module by module; every adapted file starts with the header of section 2 naming
  `storytold/filmcraft`, the commit, the original path and "MIT OR Apache-2.0"; add the entry to
  `THIRD_PARTY_NOTICES.md` and carry the relevant parts of FilmCraft's `NOTICE` (Apache-2.0 section 4).
* Excluded: the ArtCraft and FilmCraft names, logos and app icons (`docs/brand/`, `assets/app-icon/`;
  trademark terms in `docs/brand/LICENSE-brand.txt`), its screenshots and demo media, its i18n
  catalogues, its fonts (Umbra ships its own per UI_TOKENS), and its emoji font features.
* Adapted code must be brought to Umbra's contracts: `Rgba32Float` premultiplied scene-linear in UWG
  (HR-05), Umbra's error types and `Unsupported` policy (HR-03, HR-09), the vendor rules GV-1 to GV-10,
  memory rules ME-1 to ME-11, Umbra's crate layering (ARCHITECTURE 3.1), and Umbra's tests and goldens.
  FilmCraft's own tests may be ported with their fixtures only when the fixture licence allows it
  (its `ATTRIBUTION.md` lists each one).

Module map (FilmCraft path, size in lines of Rust, Umbra target, use):

| FilmCraft | Lines | Umbra target | Use |
|---|---|---|---|
| `crates/platform` (`nvenc/`, `nvdec/`, `amf/`, `media_foundation/`, `hybrid.rs`, `hardware_encode.rs`) | 21 600 | `umbra-gpu/src/interop`, `cpp/media_io` hardware paths (M2-11, M2-12) | Direct FFI to NVENC, NVDEC, AMF and Media Foundation/DXVA with a hybrid decoder that falls back to software mid-stream: reference for ADR-0007 option 3 and for the software-twin fallback (`HybridDecoder`). No QSV module: Intel encode goes through Media Foundation there; Umbra keeps QSV through FFmpeg. |
| `crates/gpu/src/adapter.rs` | (part of 6 900) | `umbra-gpu::device` (M1-07, M1-13) | Adapter ranking and the documented Intel Gen 9 to Gen 11 exception (use DX12, not Vulkan, on those iGPUs): adopt as a GV-6 rule after verifying on hardware. |
| `crates/gpu` (`composite.wgsl`, `fx.wgsl`, `lut.wgsl`, `mask.wgsl`, `transition.wgsl`) | 6 900 | `shaders/compositing`, `shaders/color` | Compare blend and LUT maths with Umbra's CPU references; port only what passes Umbra's parity tests. |
| `crates/codecs` (H.264, HEVC, ProRes, DNxHR, VP9, AV1 parsing, `gop/`, `stream_color.rs`) and craft-libs codecs | 19 800 | `umbra-ffi` software twins, M2-13 | Pure-Rust ProRes and DNxHR (decode and encode) are the starting point for the GPU-accelerated intra codecs: keep the entropy stage, move dequantisation and DCT to WGSL. `stream_color.rs` for colour tag handling. |
| `crates/export` (`encoders.rs`, `presets.rs`, `pipeline.rs`, `mxf_out.rs`, `determinism_tests.rs`) | 13 300 | Deliver (M7-15, M2-07) | Preset model, MXF OP1a/OP-Atom writing, determinism tests as a pattern. |
| `crates/interchange` (`aaf/`, `omf/`, `edl.rs`, `fcp7.rs`, `fcpxml.rs`, `otio.rs`, `ale.rs`) | 17 000 | interchange (M3-14) | Largest time saver: AAF, OMF, EDL, FCP 7 XML, FCPXML, OTIO and ALE import/export. Map to Umbra's timeline model (EMAD 9). |
| `crates/audio-dsp` (`biquad`, `loudness`, `resample`, `stretch`, `ducking`, `oversample`, `fft`) | 15 200 | `umbra-audio` (M2-05, M7-11 to M7-14) | Cross-check against Umbra's CPU references; `stretch` and `ducking` cover Fairlight features. |
| `crates/scopes` | 1 400 | `shaders/scopes` (M4-09) | Compare scope definitions (waveform, parade, vectorscope). |
| `crates/color` (`log.rs`, `lut.rs`, `spaces.rs`, `grade.rs`) | 3 000 | `umbra-color` | Cross-check camera log curves and LUT parsing; Umbra's colour science stays per SPEC_COLOR. |
| `crates/time`, `crates/edit`, `crates/project` | 19 000 | `umbra-core` | Integer-time edit operations as a test oracle for EMAD 4 (ripple, roll, slip, slide). |
| `crates/captions`, `crates/text`, `crates/tts*` | 10 900 | M3-12, M9-01, M9-12 | Caption formats (SRT, WebVTT, SCC); TTS is out of Umbra's scope. |
| `crates/ui-egui`, `crates/engine`, `apps/*` | 196 000 | none | Different UI toolkit and product layout; study only for behaviour. |

### 3.2 Study-only (copyleft)

| Project | Licence | What to study |
|---|---|---|
| Olive Video Editor | GPL-3.0 | node-based NLE with OCIO, GPU render pipeline, cache design |
| Natron | GPL-2.0 | compositing node graph, roto, tracker |
| Kdenlive / MLT | GPL / LGPL-2.1 | timeline editing operations, proxy workflow |
| Shotcut | GPL-3.0 | scopes, filters UI |
| OpenShot / libopenshot | LGPL-3.0 / GPL-3.0 | keyframe and clip model |
| Blender (VSE, compositor, Grease Pencil) | GPL-2.0-or-later | VSE strip operations, compositor nodes, 2D animation tools |
| Glaxnimate, Friction | GPL-3.0 | vector motion graphics, Lottie-style animation UI |
| Synfig | GPL-3.0 | vector animation with bones |
| Gyroflow | GPL-3.0 | wgpu + FFmpeg pipeline in Rust, hardware decode paths |
| obs-color-monitor | GPL-2.0 | GPU waveform, vectorscope and histogram |
| Krita, Pencil2D | GPL-3.0 / GPL-2.0 | 2D drawing and animation tooling |

### 3.3 Not usable

| Project | Reason |
|---|---|
| Live2D Cubism SDK | proprietary licence |
| Spine runtimes | Spine Runtimes License requires a Spine editor licence |
| libx264, libx265 | GPL-2.0 (ADR-0005) |
| Blackmagic RAW SDK | proprietary; post-v1 ADR at the earliest |

### 3.4 Neural Engine model candidates (ADR-0008)

Open-source models only. Code **and** weight licences must permit commercial redistribution (`MIT`,
`Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `CC0-1.0`, or attributed `CC-BY-4.0`); model-card URL,
download URL, pinned SHA-256, and training-data licence provenance are recorded below and mirrored in
`assets/models/models.toml`.

| ID | Task | Model card URL | Artifact URL | SHA-256 | Code / Weight licence | Training data provenance / notes |
|---|---|---|---|---|---|---|
| `whisper-base-en-encoder` | M9-01 | https://huggingface.co/openai/whisper-base.en | https://huggingface.co/onnx-community/whisper-base.en/resolve/main/onnx/encoder_model.onnx | `1cc86302d480b061452d348638064383ab41b6f3333ddd0e423532d14edaf535` | `MIT` / `Apache-2.0` | 680k hrs weakly supervised web audio |
| `whisper-base-en-decoder` | M9-01 | https://huggingface.co/openai/whisper-base.en | https://huggingface.co/onnx-community/whisper-base.en/resolve/main/onnx/decoder_model_merged.onnx | `e98d168e2d82e7fb4fabcceabc4ec8ef986c864ddd5fc66ff3ef1410cd2c5cff` | `MIT` / `Apache-2.0` | 680k hrs weakly supervised web audio |
| `sam2-tiny-encoder` | M9-03 | https://huggingface.co/vietanhdev/segment-anything-2-onnx-models | https://huggingface.co/vietanhdev/segment-anything-2-onnx-models/resolve/main/sam2_hiera_tiny.encoder.onnx | `4cc015ee18520e93f8c7ddfeaca7436039daaaaf19721b4b96a8810a805e82f7` | `Apache-2.0` / `Apache-2.0` | SA-1B / SA-V (`facebook/sam2-hiera-tiny`) |
| `sam2-tiny-decoder` | M9-03 | https://huggingface.co/vietanhdev/segment-anything-2-onnx-models | https://huggingface.co/vietanhdev/segment-anything-2-onnx-models/resolve/main/sam2_hiera_tiny.decoder.onnx | `f5a4bd656c143899fb7f52d64ed81e6f6aeb37d477a0b6da50146ac7cf2187bf` | `Apache-2.0` / `Apache-2.0` | SA-1B / SA-V (`facebook/sam2-hiera-tiny`) |
| `rife-v4.25-lite` | M9-04 | https://huggingface.co/t9749/rife-4.25-lite-onnx | https://huggingface.co/t9749/rife-4.25-lite-onnx/resolve/main/rife_v425lite.onnx | `702802d0862ab78f2d72133c6bc3768e7e89b81756f7cd51d1055a2fe3d06577` | `MIT` / `MIT` | **Flagged**: Vimeo90K (non-commercial dataset terms); `Practical-RIFE` MIT weights |
| `realesrgan-x2plus` | M9-04 | https://huggingface.co/swyrocks/unfade-realesrgan-x2plus-onnx | https://huggingface.co/swyrocks/unfade-realesrgan-x2plus-onnx/resolve/main/realesrgan-x2plus.onnx | `4f17d96ebe9ece84257464c574d93a3cc3e7604da2097815e02952a1c84c1cb9` | `BSD-3-Clause` / `BSD-3-Clause` | **Flagged**: DF2K (DIV2K + Flickr2K) + OST (academic/non-commercial datasets); BSD-3-Clause weights |
| `depth-anything-v2-small` | M9-05 | https://huggingface.co/onnx-community/depth-anything-v2-small | https://huggingface.co/onnx-community/depth-anything-v2-small/resolve/main/onnx/model.onnx | `afb6a5c28f3b6bf1618c6e43f02073ef9dfdc70e937502d51603e57b0a1df10c` | `Apache-2.0` / `Apache-2.0` | 595K synthetic labeled + 62M unlabeled images |
| `lama` | M9-06 | https://huggingface.co/Carve/LaMa-ONNX | https://huggingface.co/Carve/LaMa-ONNX/resolve/main/lama_fp32.onnx | `1faef5301d78db7dda502fe59966957ec4b79dd64e16f03ed96913c7a4eb68d6` | `Apache-2.0` / `Apache-2.0` | **Flagged**: Places2/Places365 (non-commercial research dataset terms); Apache-2.0 weights |
| `panns-cnn14` | M9-07 | https://huggingface.co/Rukosenpa/soundwalker-panns-cnn14-onnx | https://huggingface.co/Rukosenpa/soundwalker-panns-cnn14-onnx/resolve/main/cnn14-wave-fp32.onnx | `b9dc11d2921ef2a58a2f3d2d18792e6dbfcdb316731001250f5f2943f573b4e0` | `MIT` / `CC-BY-4.0` | AudioSet (`CC-BY-4.0` metadata/Zenodo 3987831 weights, attribution required; 2048-d embedding export, classifier head at M9-07) |
| `yunet` | M9-08 | https://huggingface.co/opencv/face_detection_yunet | https://huggingface.co/opencv/face_detection_yunet/resolve/main/face_detection_yunet_2023mar.onnx | `8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4` | `MIT` / `MIT` | **Flagged**: WIDER FACE (non-commercial research dataset terms); OpenCV Zoo MIT |
| `sface` | M9-08 | https://huggingface.co/opencv/face_recognition_sface | https://huggingface.co/opencv/face_recognition_sface/resolve/main/face_recognition_sface_2021dec.onnx | `0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79` | `Apache-2.0` / `Apache-2.0` | **Flagged**: OpenCV Zoo card omits dataset; upstream `zhongyy/SFace` paper cites CASIA-WebFace/MS1MV2/VGGFace2 |
| `mediapipe-face-landmarker` | M9-08 | https://huggingface.co/t9749/mediapipe-face-landmarker-onnx | https://huggingface.co/t9749/mediapipe-face-landmarker-onnx/resolve/main/face_landmarks_detector.onnx | `3cdfb2d9d9b3cfea1420e399e4a580b020083f91440ca68d3682bd0f2626a2e3` | `Apache-2.0` / `Apache-2.0` | Skin mask derived geometrically from 478 landmarks (no face-parsing model). Official `.task` bundle SHA `64184e229b263107bc2b804c6625db1341ff2bb731874b0bcc2fe6544e0bc9ff` |
| `transnetv2` | M9-09 | https://huggingface.co/elya5/transnetv2 | https://huggingface.co/elya5/transnetv2/resolve/main/transnetv2.onnx | `c4d54a682bace32f25136ef83ca2c9d403e8f8193775efeb995172a0d95a8e0c` | `MIT` / `MIT` | Synthetic transitions over ClipShots / TRECVID IACC.3 (research corpora noted) |
| `rtdetr-r18vd` | M9-10 | https://huggingface.co/PekingU/rtdetr_r18vd | https://huggingface.co/onnx-community/rtdetr_r18vd/resolve/main/onnx/model.onnx | `11843b02455cc24009aed24d4c40db721b1093be5ccd6bbe7b9c441abb1d0558` | `Apache-2.0` / `Apache-2.0` | COCO 2017 (`CC-BY-4.0` annotations, Flickr provenance) |
| `silero-vad` | M9-13 | https://github.com/snakers4/silero-vad | https://raw.githubusercontent.com/snakers4/silero-vad/master/src/silero_vad/data/silero_vad.onnx | `f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31` | `MIT` / `MIT` | Silero public + internally compiled clean audio corpora |
| `pyannote-seg-3` | M9-13 | https://huggingface.co/pyannote/segmentation-3.0 | https://huggingface.co/pyannote/segmentation-3.0/resolve/main/pytorch_model.bin | `VERIFY_AFTER_HF_GATED_DOWNLOAD_AND_ONNX_EXPORT` | `MIT` / `MIT` | **HF account gated** (`gated=auto`, 5,905,440 B): Licensor must accept card terms on Hugging Face, download, and export to ONNX; trains on AMI/DIHARD/VoxConverse/Ego4D |
| `demucs-htdemucs` | M9-14 | https://huggingface.co/jackjiangxinfa/demucs-onnx | https://huggingface.co/jackjiangxinfa/demucs-onnx/resolve/main/model.onnx | `0cf9f378b3a736efacafe09b8c07aafbb3109568c274ffb7b963b540aa1978d2` | `MIT` / `Apache-2.0` | **Flagged**: MUSDB18-HQ (non-commercial research dataset) + internal stems |
| `deepfilternet3` | M9-14 | https://huggingface.co/soniqo/DeepFilterNet3-ONNX | https://huggingface.co/soniqo/DeepFilterNet3-ONNX/resolve/main/deepfilter.onnx | `e1157049059434ae0d5857e32c812abea227b975e946b2eb64d001abbce156d3` | `MIT` / `MIT` | DNS-4 Challenge (`CC-BY-4.0`; paired alongside Demucs for M9-14) |
| `openvoice-v2` | M9-15 | https://huggingface.co/myshell-ai/OpenVoiceV2 | https://huggingface.co/myshell-ai/OpenVoiceV2/resolve/main/converter/checkpoint.pth | `9652c27e92b6b2a91632590ac9962ef7ae2b712e5c5b7f4c34ec55ee2b37ab9e` | `MIT` / `MIT` | **Consent-gated (`VoiceModelConsent` required)**; MyShell internal corpus; ONNX conversion at M9-15 |

**Explicitly forbidden models (`R-18`, `ADR-0008`, Licensor policy)**:
- **InsightFace** (non-commercial pre-trained weights / restrictive license terms)
- **Ultralytics YOLO** (AGPL-3.0)
- **ProPainter** (non-commercial license)
- **Depth Anything V2 Base / Large** (CC BY-NC)
- Separate face-parsing models for `M9-08` (skin mask derived geometrically from MediaPipe Face Landmarker points)
- `AST` and `SepFormer-WHAMR` (replaced by `PANNs CNN14` and `Demucs htdemucs` + `DeepFilterNet3`)

### 3.5 Hardware video and runtime sources (fetch at task time)

| Source | URL | Used by |
|---|---|---|
| NVIDIA Video Encode and Decode GPU Support Matrix | https://developer.nvidia.com/video-encode-and-decode-gpu-support-matrix-new | EMAD 7.6, M2-10 |
| NVIDIA Video Codec SDK documentation | https://docs.nvidia.com/video-technologies/video-codec-sdk/ | M2-11 |
| AMD AMF SDK | https://github.com/GPUOpen-LibrariesAndSDKs/AMF | M2-11 |
| Intel Video Processing Library (oneVPL) | https://github.com/intel/libvpl | M2-11 |
| FFmpeg hardware acceleration overview | https://trac.ffmpeg.org/wiki/HWAccelIntro | M2-03, M2-12 |
| FFmpeg legal (LGPL build rules) | https://ffmpeg.org/legal.html | ADR-0005, M2-10 |
| FFmpeg Vulkan ProRes decoder source | https://ffmpeg.org/doxygen/trunk/vulkan__prores_8c_source.html | M2-13 |
| vcpkg FFmpeg port (features) | https://github.com/microsoft/vcpkg/tree/master/ports/ffmpeg | M2-10 |
| Direct3D 12 video overview | https://learn.microsoft.com/en-us/windows/win32/medfound/direct3d-12-video-overview | M2-12 |
| DXGI `QueryVideoMemoryInfo` | https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_4/nf-dxgi1_4-idxgiadapter3-queryvideomemoryinfo | M1-13, M2-14 |
| Windows Advanced Rasterization Platform (WARP) | https://learn.microsoft.com/en-us/windows/win32/direct3darticles/directx-warp | M1-13 |
| NVIDIA Optimus rendering policies | https://docs.nvidia.com/gameworks/content/technologies/desktop/optimus.htm | M1-13 |
| AMD PowerXpress high-performance export | https://gpuopen.com/learn/amdpowerxpressrequesthighperformance/ | M1-13 |
| Windows ML overview and execution providers | https://learn.microsoft.com/windows/ai/new-windows-ml/overview | M9-00 |
| ONNX Runtime DirectML execution provider | https://onnxruntime.ai/docs/execution-providers/DirectML-ExecutionProvider.html | M9-00 |

## 4. Papers and technical references

| Topic | Reference | Used in |
|---|---|---|
| Normalised primary matrix | SMPTE RP 177-1993 | `gamut.rs` |
| Chromatic adaptation | Lam (1985), Bradford transform | `gamut::bradford` |
| CCT to chromaticity | Kim et al., "Design of advanced color temperature control system for HDTV applications" (2002) | `gamut::cct_to_xy` |
| Dynamic range compression | Giannoulis, Massberg, Reiss, JAES 60(6), 2012 | `dynamics.rs` |
| Loudness | ITU-R BS.1770-5, EBU R 128, EBU Tech 3341/3342 | `loudness.rs`, M7-13 |
| Bloom | Jimenez, "Next Generation Post Processing in Call of Duty: Advanced Warfare", SIGGRAPH 2014 | `bloom.wgsl` |
| Light shafts | Mitchell, "Volumetric Light Scattering as a Post-Process", GPU Gems 3 ch. 13 | `god_rays.wgsl` |
| Phase function | Henyey and Greenstein (1941) | `atmosphere.rs` |
| Hash noise | Jarzynski and Olano, "Hash Functions for GPU Rendering", JCGT 2020 (PCG) | `noise.rs`, `noise.wgsl` |
| Monotone splines | Fritsch and Carlson (1980) | Custom curves, M4-09 |
| Feature tracking | Lucas-Kanade / KLT, Shi and Tomasi "Good Features to Track" (1994) | Tracker, M5-04 |
| Image alignment | Evangelidis and Psarakis, ECC (2008) | planar tracker, M5-04 |
| IK | Aristidou and Lasenby, FABRIK (2011) | M7-03 |
| Compositing | W3C Compositing and Blending Level 1; Porter and Duff (1984) | `blend_modes.wgsl` |
| Gamut compression | ACES Reference Gamut Compression (2021) | SPEC_COLOR 4.4 |

## 5. Standards

The single list of standards Umbra implements or reads. Each row names the spec section that turns
it into behaviour; `docs/reference/MANIFEST.toml` (`[[standard]]`) holds URLs for the ones with a
public document.

| Area | Standard | Used for | Specified in |
|---|---|---|---|
| Colour | ITU-R BT.709-6, BT.601 | HD primaries and matrix, SD matrix | SPEC_COLOR 3 |
| Colour | ITU-R BT.1886 | reference EOTF for SDR displays | SPEC_COLOR 3, 4 |
| Colour | ITU-R BT.2020-2 | UHD primaries and matrix | SPEC_COLOR 3 |
| Colour | ITU-R BT.2100-2 (PQ and HLG), SMPTE ST 2084 | HDR transfer functions | SPEC_COLOR 3, 4 |
| Colour | SMPTE ST 2086, MaxCLL / MaxFALL (HDR10) | mastering display metadata on PQ export | EMAD 6, EMAD 7.5 |
| Colour | IEC 61966-2-1 (sRGB), SMPTE EG 432-1 (P3-D65), DCI-P3 | display and delivery spaces | SPEC_COLOR 3 |
| Colour | SMPTE RP 177, CIE 1931, Bradford adaptation | primary matrices and white point adaptation | SPEC_COLOR 3, REFERENCES 4 |
| Colour | ACES (ST 2065-1 AP0, ACEScct, AP1), ACES gamut compression | ACES workflows and gamut mapping | SPEC_COLOR 4 |
| Colour | OpenColorIO v2 | colour management configs | SPEC_COLOR 4, M4-01 |
| Colour | Adobe Cube LUT 1.0, ASC CDL | LUT files, colour decision lists | SPEC_COLOR 9, EMAD 9 |
| Colour | Umbra Wide Gamut / Intermediate (own, published constants) | working space | ADR-0004, SPEC_COLOR 3 |
| Time | SMPTE ST 12-1 | timecode including drop-frame | EMAD 2 |
| Media | Kodak Cineon Image File Format 4.5 draft (1990); MANIFEST `CIN45` | Cineon header fields and packing | EMAD 7.3 |
| Media | SMPTE RDD 54:2022 (ARRIRAW in MXF), RDD 61:2025 (ARRICORE in MXF); MANIFEST `RDD54`, `RDD61` | essence container labels for licence-gate detection | EMAD 3.6 |
| Audio | ITU-R BS.1770-5, EBU R 128, EBU Tech 3341 / 3342 | loudness and true-peak metering | EMAD 5 |
| Audio | ITU-R BS.775 | 5.1 and surround channel layouts | EMAD 5 |
| Audio | ITU-R BS.2076 (ADM) in BWF | immersive audio metadata export (renderers of Dolby and Auro are licence-gated) | SPEC_STUDIO 1.4, M8-19 |
| Video codecs | H.264, HEVC (incl. MV-HEVC), AV1, VP9, ProRes, DNxHR / DNxHD, JPEG 2000 | decode and encode | EMAD 7.6 |
| Containers | MP4, MOV, MKV (incl. FFV1), MXF OP1a, OpenEXR, PNG; DPX and TIFF read | media I/O and delivery | EMAD 6.3, EMAD 7 |
| Delivery | SMPTE ST 429 (DCP), SMPTE ST 2067 incl. 2067-21 (IMF App 2E) | cinema and mastering packages | SPEC_STUDIO 1.5, M8-21 |
| Interchange | CMX 3600 EDL, FCPXML 1.10+, OpenTimelineIO (AAF after v1) | timeline exchange | EMAD 9 |
| Captions | SRT | subtitles import and export (after v1) | EMAD 6, EMAD 9 |
| Plug-ins | OpenFX, DCTL (as a language Umbra compiles to WGSL) | effects and custom colour tools | SPEC_STUDIO 1.2, M8 |
| 3D | glTF 2.0, VRM 1.0 | flattened 3D characters | SPEC_STAGE 9 |
| GPU | WebGPU, WGSL, D3D12 video (d3d12va), Vulkan Video | rendering, shaders, hardware video | ARCHITECTURE 6, 9 |
| Numbers | IEEE 754 binary32 | `Rgba32Float` pipeline | ARCHITECTURE 6 |

## 6. Sources to fetch at task time

Checked on 2026-12-11. Hardware and runtime sources are in 3.5 and are not repeated here.

### 6.1 GPU, shaders, UI, bridge

| Source | URL | For |
|---|---|---|
| wgpu changelog | https://github.com/gfx-rs/wgpu/blob/trunk/CHANGELOG.md | M1-07, M2-12 |
| wgpu 30 API docs | https://docs.rs/wgpu/30.0.1/wgpu/ | M1-07 |
| WebGPU specification | https://www.w3.org/TR/webgpu/ | limits, storage formats (GV-2) |
| WGSL specification | https://www.w3.org/TR/WGSL/ | all shaders |
| Dear ImGui docking wiki | https://github.com/ocornut/imgui/wiki/Docking | M1-09, M1-11 |
| Dear ImGui multi-viewports wiki | https://github.com/ocornut/imgui/wiki/Multi-Viewports | M1-09 |
| dear-imgui-rs (0.24.0, repo `Latias94/dear-imgui-rs`) | https://docs.rs/dear-imgui-rs/ | M1-09 (crates.io blocks scripted page loads; its API answered `max_version 0.24.0`) |
| egui_dock (fallback of ADR-0002) | https://docs.rs/egui_dock/ | only with a new ADR |
| cxx | https://cxx.rs/ | bridge changes |
| W3C Compositing and Blending | https://www.w3.org/TR/compositing-1/ | M3-09 |

### 6.2 Hardware video (in addition to 3.5)

| Source | URL | For |
|---|---|---|
| FFmpeg codecs documentation | https://ffmpeg.org/ffmpeg-codecs.html | encoder options (M2-11) |
| Media Foundation H.264 encoder | https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder | MF fallback |

### 6.3 Colour and audio

| Source | URL | For |
|---|---|---|
| OpenColorIO | https://opencolorio.readthedocs.io/ | M4-01 |
| ACES documentation | https://docs.acescentral.com/ | M4-02 |
| colour-science | https://www.colour-science.org/ | test oracles |
| ITU-R BS.1770 | https://www.itu.int/rec/R-REC-BS.1770 | M7-13 |
| EBU Tech 3341 and 3342 | https://tech.ebu.ch/publications/tech3341 and https://tech.ebu.ch/publications/tech3342 | M7-13; the site answers HTTP 403 to scripts, so download the PDFs in a browser into `docs/reference/_external/` |
| Audio EQ Cookbook | https://www.w3.org/TR/audio-eq-cookbook/ | M7-11 |
| libebur128 | https://github.com/jiixyj/libebur128 | M7-13 cross-check |

### 6.4 3D, interchange, scripting, prior art

| Source | URL | For |
|---|---|---|
| glTF 2.0 | https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html | M7-09 |
| VRM specification | https://github.com/vrm-c/vrm-specification | M7-09 |
| glTF sample assets | https://github.com/KhronosGroup/glTF-Sample-Assets | M7-09 tests (downloaded at test time) |
| ozz-animation | https://guillaumeblanc.github.io/ozz-animation/ | M7-08 |
| Assimp documentation | https://the-asset-importer-lib-documentation.readthedocs.io/ (repository https://github.com/assimp/assimp) | M7-10 |
| OpenTimelineIO | https://opentimelineio.readthedocs.io/ | M3-14 |
| FCPXML reference | https://developer.apple.com/documentation/professional-video-applications/fcpxml-reference | M3-14 |
| Rhai book | https://rhai.rs/book/ | M7-17 |
| mlua | https://docs.rs/mlua/ | M7-17 |
| GPU Gems 3, volumetric light scattering | https://developer.nvidia.com/gpugems/gpugems3/part-ii-light-and-shadows/chapter-13-volumetric-light-scattering-post-process | M6 |
| Next-gen post-processing (Jimenez) | https://www.iryoku.com/next-generation-post-processing-in-call-of-duty-advanced-warfare | M6 bokeh, motion blur |
| FilmCraft | https://github.com/storytold/filmcraft | REFERENCES 3.1.1 |
| craft-libs | https://github.com/storytold/craft-libs | containers and codecs |
