# UMBRA-REF-001 — References, Prior Art and Reuse Policy

| Field | Value |
|---|---|
| Document ID | UMBRA-REF-001 |
| Version | 1.0 |
| Date | 2026-12-10 |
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

See `MANIFEST.toml` `[[standard]]` entries: BT.709, BT.1886, BT.2020, BT.2100, BS.1770, R128, ST 2084,
ST 12-1, ACES, OCIO, Cube LUT 1.0, glTF 2.0 (+ VRM), WGSL, OTIO.
