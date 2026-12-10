# UMBRA-BRIEF-001 — Implementation Brief for the Antigravity Agent

| Field | Value |
|---|---|
| Document ID | UMBRA-BRIEF-001 |
| Version | 1.0 |
| Date | 2026-12-11 |
| Owner / Licensor | Rachel (AiChan277) |
| Audience | The autonomous implementation agent (Google Antigravity or any other coding agent) |
| Status | Normative for the way of working; the technical truth stays in the specs it points to |
| Licence | DSD Umbra Source-Available, No-Derivatives, No-AI License v1.0 (the Licensor commissions this agent to implement the product; this does not grant any other use) |

---

## 0. The message to paste into Antigravity

Copy everything inside the block below into Antigravity as the first message.

```text
You are the implementation agent for DSD Umbra: a DaVinci Resolve Studio-class post-production
suite (pages Media, Edit, Stage, Color, Audio, Deliver) in Rust, C++20 and WGSL.
Repository: D:\Project\DSD-Umbra (remote https://github.com/AiChan277/DSD-Umbra, branch main).

START
1. Read, in this order: docs/AGENT_BRIEF_ANTIGRAVITY.md (all of it), AGENTS.md, TASKS.md,
   docs/ARCHITECTURE.md, docs/STATUS.md, docs/REFERENCES.md. The specs in docs/ are normative:
   implement what they say, do not invent behaviour; if something is missing, add it to the spec
   first (R-05).
2. Set up the environment of brief section 5 (Rust from rust-toolchain.toml, VS 2022 Build Tools
   with C++ at D:\VS2022\BuildTools, CMake, Python, vcpkg with VCPKG_ROOT for milestone M2).
   Use Windows PowerShell, not Git Bash, for the native build.
3. Run .\tools\fetch_references.ps1 (copies the Resolve 21.1 manual from the local install and
   downloads the other manuals into the gitignored docs\reference\_external\).
4. Run .\tools\ci.ps1. It must print ALL GATES PASSED before you change anything.
5. Start at the first unchecked task in TASKS.md (M1-07) and continue strictly in order.

HOW TO WORK
- One task id per commit, message "M1-07: <what>" with a body listing the commands you ran and
  their results. Every gate green before every commit (.\tools\ci.ps1). Tick a task box only when
  its Accept check and the gate pass on this machine.
- No fake implementations, no todo!/unimplemented!, no weakened tests or tolerances, no
  re-blessed golden images without a root cause, no emoji anywhere, no secrets.
- Dependencies only from docs/dependencies_allowlist.toml. Never copy GPL code (ADR-0005).
- At the end of each milestone run its Verification Gate, write docs/phases/M<n>-report.md,
  update docs/STATUS.md, push, and stop for my review before the next milestone.
- When blocked (missing hardware, unclear spec, licence question): stop and ask me with options
  and your recommendation (AGENTS.md section 5).

PRODUCT REQUIREMENTS YOU MUST HOLD THROUGHOUT
- Every DaVinci Resolve Studio feature in docs/SPEC_STUDIO_FEATURES.md (milestones M8, M9).
- NVIDIA, AMD and Intel GPUs, DX12 and Vulkan (ADR-0006, rules GV-1..GV-10). Test every GPU task
  on the NVIDIA and Intel GPUs of this laptop and on WARP; there is no AMD GPU yet, so mark AMD
  rows "pending hardware" and tell me.
- Hardware decode and encode first, zero-copy, with a software twin (ADR-0007, EMAD 7.6).
- Memory efficiency: budgets and rules ME-1..ME-11 (ARCHITECTURE 9.3 to 9.5).

SOURCES YOU MAY USE
- FilmCraft (MIT OR Apache-2.0): clone https://github.com/storytold/filmcraft into
  D:\Project\_ext\filmcraft (outside this repository) and adapt modules per REFERENCES 3.1.1,
  with attribution headers and THIRD_PARTY_NOTICES.md. Do not take its UI, brand, icons or fonts.
- DaVinci Resolve 21.1.1 is installed at D:\BlackMagicDesign. Use it to learn the behaviour we
  need, clean-room only (REFERENCES 1.2, rule R-19):
    * read its manual (docs\reference\_external\DaVinci_Resolve_21.1_Reference_Manual.pdf, cite
      [RM21 p.N]) and the Developer READMEs in
      C:\ProgramData\Blackmagic Design\DaVinci Resolve\Support\Developer\;
    * run Resolve, observe and measure the GUI and its results with our own generated test media;
    * automate parity tests through its documented scripting API (fuscript.exe or Python
      DaVinciResolveScript); keep renders and screenshots in docs\reference\_external\;
    * write what you learn into the specs in your own words, then implement the spec.
  Its licence forbids reverse engineering, decompiling and disassembling, explicitly also by an
  automated agent. So never disassemble, decompile, debug, hook or inject into its binaries, never
  extract icons, shaders, QML, LUTs, presets or other resources, never reverse its .drp/.drx or
  database formats, never copy any file from D:\BlackMagicDesign or the Developer folder into the
  repository, never load its DLLs, never touch its activation. If a behaviour can only be learned
  that way, record it as an open PAR question for me instead.
- Online sources: brief section 11 and REFERENCES sections 3.4 and 3.5.

Begin now with steps 1 to 4, report the gate result and the environment you found, then
implement M1-07.
```

## 1. Mission and what "finished" means

DSD Umbra is finished when **all milestones M1 to M9 in `TASKS.md` are checked and every Verification
Gate passes on the vendor matrix** (NVIDIA, AMD, Intel; DX12 and Vulkan; WARP in CI), with:

* the six pages working as specified (EMAD, SPEC_COLOR, SPEC_STAGE), Resolve layout and shortcuts,
  tear-off panels and workspace presets;
* every Studio feature of UMBRA-SPEC-STUDIO implemented or listed as licence-gated in STATUS;
* hardware decode and encode per the codec matrix (EMAD 7.6), zero-copy on Path A;
* the memory targets of ARCHITECTURE 9.5 and the performance targets of ARCHITECTURE 12 measured and
  recorded;
* a Windows installer and portable build that run on a clean machine (M7-18);
* `docs/STATUS.md` whose Open Stubs table contains only optional runtime features.

## 2. Where the project stands (2026-12-11)

* Done: M1-01 to M1-06. Cargo workspace (8 crates, toolchain 1.100.0, edition 2024), CMake + cxx
  bridge, core data model, CPU reference maths for colour, Stage optics and audio, 28 WGSL shaders
  validated by naga 30, CPU reference renderer with golden images, command registry, keymaps,
  themes, workspace presets. 77 Rust tests, 28 shaders, CTest 1/1, all gates green locally and on
  GitHub Actions.
* Not started: GPU device and render graph (M1-07), GUI (M1-08 to M1-12), vendor matrix (M1-13), and
  everything from M2 on.
* Stubs: every unimplemented entry point returns `Unsupported` with its task id (STATUS.md).

## 3. Read order

1. This brief.
2. `AGENTS.md` (rules R-01 to R-19, definition of done, when blocked).
3. `TASKS.md` (the plan; each task names its spec sections and its Accept check).
4. `docs/ARCHITECTURE.md` (threads, GPU, vendor rules GV-1 to GV-10, memory rules ME-1 to ME-11,
   hard rules HR-01 to HR-15).
5. The spec of the task: `docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md`, `docs/SPEC_COLOR_PAGE.md`,
   `docs/SPEC_STAGE_PAGE.md`, `docs/SPEC_STUDIO_FEATURES.md`, `docs/UI_TOKENS.md`.
6. `docs/adr/0001` to `0008` (decisions you must not undo without a new ADR).
7. `docs/REFERENCES.md` (what may be reused and how; FilmCraft plan in section 3.1.1; sources).
8. `docs/STATUS.md`, `docs/dependencies_allowlist.toml`.

## 4. My assessment: how I would build it, and the risks

This section is the reasoning behind the plan. It is advice; the specs are the rules.

**Order matters more than speed.** The product is large (131 tasks). The critical path is
M1-07 (GPU render graph) -> M1-09 (GUI shell) -> M2 (media) -> M3 (playback). Everything visual
depends on the render graph and every page depends on the GUI shell, so finish M1 properly before
touching media. Do not start a page's UI before its engine part passes its parity tests.

**The CPU reference is the safety net.** Every GPU pass already has, or must get, a CPU twin. When a
GPU result looks wrong, compare against the CPU reference before changing tolerances. Most bugs on
other vendors (Intel and AMD) show up as NaN, out-of-range loads or uninitialised memory: GV-4.

Risks and how to handle them:

| Risk | Why | Mitigation |
|---|---|---|
| Dear ImGui multi-viewport on wgpu | Tear-off windows need one swapchain per OS window and correct DPI per monitor; the Rust bindings are young | Build the smoke test (`--gui-smoke`) first in M1-09; if a blocking bug is found in `dear-imgui-*`, the fallback of ADR-0002 (egui + egui_dock) needs a new ADR and the Licensor's approval |
| Zero-copy hardware interop (M2-12) | Needs `wgpu-hal` raw resource import, decoder fences, plane views; driver differences | Do the spike (M2-10) first and write down which surface type each vendor accepts; keep Path B working at all times; `unsafe` only in `umbra-gpu/src/interop/` |
| No AMD machine | R-15 blocks milestone close without AMD results | Tell the Licensor at the start of M1-13; meanwhile run Vulkan and DX12 on NVIDIA and Intel and WARP in CI; never assume AMD works because the others do |
| Intel Gen 9 to Gen 11 Vulkan driver problems | Documented by FilmCraft (`crates/gpu/src/adapter.rs`) | Default those iGPUs to DX12 (verify on hardware, then record as a GV-6 sub-rule) |
| Integrated GPU memory | `Rgba32Float` is 16 bytes per pixel; 4K frame is 132.7 MB | ME rules: aliasing, `Rgba16Float` caches, proxies at Half on iGPUs, tiling; measure with `--mem-report` from M2-14 on |
| Studio scope (M8, M9) | About 80 features, many research-level | Each feature has its own task with a measurable Accept; ship classical features first (M8), neural ones (M9) after the runtime spike |
| Neural model licences | Several popular models have non-commercial weights | Only models listed in REFERENCES 3.4 after re-verification; record weight hashes; never commit weights |
| FFmpeg licence | `--enable-gpl` or `--enable-nonfree` would break the licence | vcpkg features are pinned; `--info` prints the configure line; gate checks it (M2-10) |
| Golden images drifting | Tempting to re-bless | R-07: find the root cause; the CPU reference decides |

## 5. Environment setup (Windows 11 x64)

Do these once, in this order. Use Windows PowerShell; `pwsh` is not required and not installed on
the developer laptop.

1. **Git** and the repository: `git clone https://github.com/AiChan277/DSD-Umbra D:\Project\DSD-Umbra`.
2. **Rust**: install rustup; the pinned toolchain in `rust-toolchain.toml` (1.100.0, with
   `rustfmt` and `clippy`) installs itself on the first `cargo` call.
3. **Visual Studio 2022 Build Tools** with "Desktop development with C++" (MSVC v143, Windows 11
   SDK). On the developer laptop they are at `D:\VS2022\BuildTools`.
4. **CMake 3.28 or newer** (the laptop has 4.1.2) and Ninja (bundled with VS).
5. **Python 3.12 or newer** for `tools/check_gates.py` and `tools/render_reference_pages.py`
   (`pip install pymupdf` only for the latter). Run Python scripts with `python -I`.
6. **vcpkg** for the full native build (M2 on): clone `https://github.com/microsoft/vcpkg`, run
   `bootstrap-vcpkg.bat`, set the user environment variable `VCPKG_ROOT`. The `windows-full` CMake
   preset uses the manifest `vcpkg.json`. FFmpeg must be built with LGPL features only (ADR-0005);
   M2-10 adds the hardware features listed in ADR-0007.
7. **GPU drivers**: latest NVIDIA Studio or Game Ready driver, latest Intel graphics driver, latest
   AMD Adrenalin driver on the AMD test machine. Optional: Vulkan SDK (validation layers) from
   LunarG for debugging the Vulkan backend.
8. **Reference documents**: `.\tools\fetch_references.ps1` downloads the Resolve manuals into the
   gitignored `docs/reference/_external/` and verifies SHA-256 against `docs/reference/MANIFEST.toml`.
   Never commit those files.
9. **First run**: `.\tools\ci.ps1` must print `ALL GATES PASSED`. `.\tools\ci.ps1 -Full` adds the
   vcpkg backends once vcpkg is set up.

## 6. Execution order

Work strictly in task order inside a milestone unless the task says otherwise. Stop at each milestone
gate for the Licensor's review.

| Step | Milestone | Tasks | Outcome you must be able to demonstrate |
|---|---|---|---|
| 1 | M1 | M1-07 to M1-13 | GPU render graph equal to the CPU reference; GUI with six pages, tear-off, presets, viewer; vendor selection, Optimus/PowerXpress exports, DXGI budget, WARP CI |
| 2 | M2 | M2-01 to M2-14 | FFmpeg probe/decode/seek, hardware probe matrix, hardware decode and encode on every vendor, zero-copy Path A, GPU ProRes/DNxHR, memory accounting |
| 3 | M3 | M3-01 to M3-15 + PAR | Media and Edit pages, playback with A/V sync, all edit and trim modes, 29 composite modes, text, interchange |
| 4 | M4 | M4-01 to M4-11 + PAR | OCIO, node graph, Primaries, Log, HDR, Curves, LUTs, GPU scopes |
| 5 | M5 | M5-01 to M5-09 | Qualifiers, windows, tracker, optical flow, gallery, grade management |
| 6 | M6 | M6-01 to M6-09 | Stage page: multiplane, shadow optics, atmosphere, keying |
| 7 | M7 | M7-01 to M7-18 | Rigging, flattened 3D, Audio page, Deliver, hot reload, scripting, installer |
| 8 | M8 | M8-01 to M8-22 | Classical Studio features |
| 9 | M9 | M9-00 to M9-15 | Neural Engine features |

Inside each milestone, the gate table lists the exact commands. Row **V** is the vendor matrix.

## 7. GPU vendors: NVIDIA, AMD and Intel (ADR-0006)

* Rules GV-1 to GV-10 (ARCHITECTURE 6.1.1). In short: no vendor branches, write-only `Rgba32Float`
  storage with ping-pong, no subgroup assumptions, `u32`/`i32` atomics only, clamp loads, sanitise
  NaN, optional features never change pixels, enumerate adapters, export the hybrid-laptop symbols,
  budget from DXGI, recover from device loss, test on all vendors.
* Test protocol for every task that touches the GPU:
  1. `cargo test` on the default adapter.
  2. Repeat with `--gpu-adapter nvidia`, `--gpu-adapter intel`, `--gpu-adapter amd` (when available),
     each on `--gpu-backend dx12` and `--gpu-backend vulkan`.
  3. CI repeats the GPU tests on WARP (`--gpu-adapter warp`).
  4. Record adapter name, driver version and results in the milestone report.
* Developer laptop: NVIDIA GeForce RTX 5060 Laptop GPU and Intel integrated graphics. No AMD GPU:
  ask the Licensor for an RDNA 2 or newer machine (discrete RX 6000/7000/9000, or a Ryzen laptop
  with Radeon 680M/780M/890M) before the first milestone close that needs it.

## 8. Hardware decode and encode (ADR-0007)

* Hardware is the default for every stream the video engine supports (HR-13); software is the twin
  and fallback. The matrix is EMAD 7.6; actual support is probed per adapter and driver
  (`umbra-app --info --codecs`), never hard-coded from GPU names.
* Decoders and encoders are created on the renderer's own device: DX12 backend through FFmpeg
  `d3d12va`, Vulkan backend through Vulkan Video; NVENC, AMF, QSV and Media Foundation encoders
  through FFmpeg with GPU frames.
* ProRes and DNxHR: GPU compute for dequantisation and (I)DCT in WGSL, entropy coding on worker
  threads. FilmCraft's pure-Rust ProRes and DNxHR code is the recommended starting point.
* Gates VG-HW-001 to VG-HW-006 (EMAD 7.6) must pass on every vendor.

## 9. Memory efficiency (ARCHITECTURE 9.3 to 9.5)

* All GPU memory through labelled pools; budgets from the OS (DXGI, `VK_EXT_memory_budget`) with
  change notifications; `--mem-report` from M2-14 on.
* Transient textures aliased by lifetime (ME-1); long-lived frames as `Rgba16Float` or compressed
  (ME-2); decoded frames stay YUV until used (ME-3); tiling for big frames or tight budgets (ME-4);
  Half/Quarter playback resolution (ME-5); graceful eviction (ME-6); no per-frame allocation on hot
  paths (ME-8); tiled neural inference (ME-9).
* Targets: idle <= 350 MB RAM and <= 300 MB VRAM; 4K H.265 10-bit with 6 nodes <= 1.6 GB VRAM;
  8 GB integrated-GPU laptops play 4K at Half resolution without swapping.

## 10. Reusing FilmCraft (REFERENCES 3.1.1)

The Licensor supplied `https://github.com/storytold/filmcraft` as a code source. It is MIT OR
Apache-2.0, uses the same wgpu 30 / naga 30, and contains working Rust code for hardware codecs
(NVENC, NVDEC, AMF, Media Foundation/DXVA), pure-Rust ProRes/DNxHR/H.264/HEVC, interchange (AAF,
OMF, EDL, FCP 7 XML, FCPXML, OTIO, ALE), audio DSP and scopes.

How to use it:

1. Clone it **outside** the Umbra repository at the commit recorded in REFERENCES 3.1.1
   (`git clone https://github.com/storytold/filmcraft D:\Project\_ext\filmcraft` then
   `git checkout ec446e4e42a601818c766c46b484a215b1394601`, or a newer commit recorded in the same
   section in the commit that uses it).
2. Port module by module into the Umbra target named in the module map; adapt to Umbra's contracts
   (`Rgba32Float` scene-linear UWG, error and `Unsupported` policy, crate layering, GV and ME rules).
3. Put the attribution header of REFERENCES section 2 on every adapted file, add the entry to
   `THIRD_PARTY_NOTICES.md` and carry FilmCraft's `NOTICE` text (Apache-2.0 section 4).
4. Do not take its UI (egui, Premiere-style), brand names, icons, screenshots, fonts, translations or
   emoji fonts.
5. Port its tests only with fixtures whose licence allows it (`ATTRIBUTION.md` in FilmCraft).

## 11. Online sources to fetch

All URLs below were checked on 2026-12-11 (HTTP 200 unless noted). Fetch the version current at the
time of the task and record anything you rely on in the task's commit body.

### 11.1 GPU, shaders, UI, bridge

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

### 11.2 Hardware video, GPU vendors, memory

See REFERENCES 3.5 (NVIDIA matrix and SDK, AMD AMF, Intel oneVPL, FFmpeg HWAccel and legal pages,
FFmpeg Vulkan ProRes decoder, vcpkg FFmpeg port, Direct3D 12 video, DXGI budget, WARP, Optimus,
PowerXpress). Also:

| Source | URL | For |
|---|---|---|
| FFmpeg codecs documentation | https://ffmpeg.org/ffmpeg-codecs.html | encoder options (M2-11) |
| Media Foundation H.264 encoder | https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder | MF fallback |

### 11.3 Colour, audio, standards

| Source | URL | For |
|---|---|---|
| OpenColorIO | https://opencolorio.readthedocs.io/ | M4-01 |
| ACES documentation | https://docs.acescentral.com/ | M4-02 |
| colour-science | https://www.colour-science.org/ | test oracles |
| ITU-R BS.1770 | https://www.itu.int/rec/R-REC-BS.1770 | M7-13 |
| EBU Tech 3341 and 3342 | https://tech.ebu.ch/publications/tech3341 and https://tech.ebu.ch/publications/tech3342 | M7-13; the site answers HTTP 403 to scripts, so download the PDFs in a browser into `docs/reference/_external/` |
| Audio EQ Cookbook | https://www.w3.org/TR/audio-eq-cookbook/ | M7-11 |
| libebur128 | https://github.com/jiixyj/libebur128 | M7-13 cross-check |

### 11.4 3D, interchange, scripting, prior art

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
| FilmCraft | https://github.com/storytold/filmcraft | section 10 |
| craft-libs | https://github.com/storytold/craft-libs | containers and codecs |

### 11.5 Neural Engine (M9)

Windows ML overview and ONNX Runtime DirectML provider (REFERENCES 3.5); model repositories and
model cards of REFERENCES 3.4 (re-verify the licence of code and weights before use).

### 11.6 DaVinci Resolve parity documents

`.\tools\fetch_references.ps1` (RM18 reference manual, NF20 new features guide, BG20 beginner's guide,
EG20 editor's guide, DaVinci Wide Gamut white paper). Cite pages as `[RM18 p.N]`. UI reference
renders: `python -I tools/render_reference_pages.py` writes PNGs of key manual pages into
`docs/reference/_external/ui/`.

## 12. Using the installed DaVinci Resolve (REFERENCES 1.2, R-19)

DaVinci Resolve 21.1.1 at `D:\BlackMagicDesign` is the parity target you can run. Use it the way an
expert user and a test engineer would, never the way a reverse engineer would:

1. **Learn**: the manual [RM21] and the Developer READMEs (scripting API, DCTL, OpenFX, codec
   plugins, workflow integrations, LUT formats, Fuse SDK) describe behaviour and public interfaces.
2. **Observe**: open the pages, panels, menus and dialogs; note layouts, defaults, shortcuts and
   behaviour in the spec in your own words. Screenshots stay in `docs/reference/_external/ui-r21/`.
3. **Measure**: build small projects from generated test media, change one control, render, and
   compare or fit the response; record the result as a PAR item with tolerance.
4. **Automate**: PAR scripts under `tools/par/` use the documented `DaVinciResolveScript` API to
   create projects, apply settings, render and export, so a PAR run is repeatable.
5. **Stay clean**: nothing from the installation enters the repository; no disassembly, debugging,
   hooking or resource extraction; no undocumented formats. The EULA forbids it, including for
   automated agents, and the repository is public.

## 13. Commits, reports, and when to stop

* One task id per commit, message `M2-12: zero-copy D3D12 decode interop` plus a body with what was
  verified (commands and numbers). End every commit message with the co-author line the Licensor
  asks for, if any.
* Never push with failing gates; never use `--no-verify`; never rewrite published history.
* At each milestone gate: run every command of the gate table from a clean build, write
  `docs/phases/M<n>-report.md` (template in `docs/phases/README.md`) with gate output, performance
  and memory numbers, the vendor matrix, open PAR items and STATUS changes, then stop and ask the
  Licensor to review.
* When blocked (missing hardware, unclear spec, licence question, a gate that seems wrong): follow
  AGENTS.md section 5. Write the question with the options and your recommendation; do not guess and
  do not weaken the gate.
* Security: never commit secrets, tokens, personal data, the Resolve PDFs, model weights or
  third-party media.

## 14. Autonomous run mode

Used when the Licensor is away and asks the agent to work through everything that is left. These
rules replace "stop for review at each milestone" (section 0, AGENTS section 4) for that run only;
every other rule stays in force.

1. **Report first.** Copy `docs/phases/RUN-REPORT-TEMPLATE.md` to
   `docs/phases/RUN-<date>-report.md` and update it after every task (checklist with what changed
   and what you thought, failures, what is new, where the build is, what needs the Licensor).
2. **Keep going.** Work through `TASKS.md` in order. At a milestone gate: run it, write
   `docs/phases/M<n>-report.md`, and if everything except the AMD row passes, mark the milestone
   "green except AMD (pending hardware)" in STATUS and continue with the next milestone.
3. **Blocked is not a reason to stop.** If a task cannot be done (missing hardware, a licence, a
   decision only the Licensor can make, an external service), record it in section 5 of the run
   report with options and your recommendation, leave its box unchecked, keep any dependent path
   returning `Unsupported` with the task id, and continue with the next task that does not depend on
   it. Never fake a result to get past it.
4. **A failing task**: up to three real attempts at the root cause; then record it in section 2 of the
   run report (command, error, attempts), revert to the last green state if needed, and move on to an
   independent task. The repository must never be left with failing gates at a commit.
5. **Build after every milestone** (and at the end of the run): `cargo build --release -p umbra-app`,
   then copy `umbra-app.exe` with the runtime files it needs (shaders, assets, FFmpeg and other DLLs
   when enabled) to `dist\latest\` (gitignored) and write `dist\latest\BUILD-INFO.txt` (commit,
   date, enabled features, adapters tested). Before copying, check that `dist\latest\umbra-app.exe`
   starts with `--info`. After M7-18 also produce the installer and portable zip in
   `dist\installer\`.
6. **Push** `main` (fast-forward only, never force) after each green milestone gate and at the end of
   the run.
7. **UI**: every UI task follows UI_TOKENS section 8 (1:1 with Resolve in function and layout, with
   the Umbra identity modifications UI-M1 to UI-M7 and the names of 8.3) and records the layout PAR
   of section 8.4.
8. **Never**: create accounts, accept terms, buy anything, enter credentials, change system
   settings, or touch `D:\BlackMagicDesign` beyond REFERENCES 1.2. These need the Licensor.
9. **End of run** (all tasks done, or the run must end): final `.\tools\ci.ps1`, final build in
   `dist\latest\`, push, and reply with the run report's sections 1 to 5 in short form plus the path
   of the full report.


### 14.1 Message for an autonomous run

```text
Good work on M1-07. I am away now. Work through EVERYTHING that is still open in TASKS.md
(M1-08 onward to M9-15) in autonomous run mode, without waiting for me.

1. Pull nothing, rewrite nothing: start from the current main in D:\Project\DSD-Umbra. Re-read
   docs/AGENT_BRIEF_ANTIGRAVITY.md sections 12 to 14, AGENTS.md (R-01 to R-19), docs/UI_TOKENS.md
   section 8 and docs/phases/RUN-REPORT-TEMPLATE.md.
2. Create docs/phases/RUN-<today>-report.md from the template now, and update it after EVERY task:
   - a checklist of every task with what you changed and what you thought about it
     (design choice, alternatives, risks);
   - what failed (command, error, what you tried, state);
   - what is new (features, flags, files, dependencies, ADRs, removed stubs);
   - where the build is (absolute paths, how to run it);
   - what needs my decision.
3. Follow brief section 14 exactly: keep going past milestone gates when everything except the
   AMD row is green; when blocked, record it with options and a recommendation and continue with
   the next independent task; after three real attempts on a failing task, record it and move on;
   never leave a commit with failing gates; never fake a result.
4. UI must be 1:1 with DaVinci Resolve in layout, controls and behaviour, with the Umbra identity
   modifications of UI_TOKENS section 8 (amber accent, our own icons and fonts, panel chrome with
   tear-off button and focus bar, Umbra names instead of Blackmagic names, Umbra splash and
   About), so it is never an exact copy. Record the layout PAR per page (UI_TOKENS 8.4) using the
   installed Resolve 21.1.1, clean-room only (REFERENCES 1.2: observe, measure, script through the
   documented API; never disassemble, extract or copy anything from it).
5. After every milestone and at the end: cargo build --release -p umbra-app, copy the app with its
   runtime files to D:\Project\DSD-Umbra\dist\latest\ with BUILD-INFO.txt, check that
   dist\latest\umbra-app.exe --info runs, then push main (fast-forward only). After M7-18 also put
   the installer and portable zip in dist\installer\.
6. Do not create accounts, accept terms, buy anything, enter credentials or change system
   settings; note those in the report as needing me.

When you finish (or must stop), run .\tools\ci.ps1 one last time, build, push, and reply with:
(1) the checklist of what you changed and what you thought, (2) what failed, (3) what is new,
(4) where the build is, (5) what needs me, plus the path of the full run report.
```
