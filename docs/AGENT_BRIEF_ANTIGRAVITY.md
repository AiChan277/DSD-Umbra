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

* every page of EMAD 1.2 working as specified (EMAD, SPEC_COLOR, SPEC_STAGE, ADR-0009), Resolve layout and shortcuts,
  tear-off panels and workspace presets;
* every Studio feature of UMBRA-SPEC-STUDIO implemented or listed as licence-gated in STATUS;
* hardware decode and encode per the codec matrix (EMAD 7.6), zero-copy on Path A;
* the memory targets of ARCHITECTURE 9.5 and the performance targets of ARCHITECTURE 12 measured and
  recorded;
* a Windows installer and portable build that run on a clean machine (M7-18);
* `docs/STATUS.md` whose Open Stubs table contains only optional runtime features.

## 2. Where the project stands

The single source for progress is `docs/STATUS.md` (milestones, open stubs, missing hardware) with the
checkboxes in `TASKS.md`; the latest autonomous run is `docs/phases/RUN-<date>-report.md`. This brief
does not repeat the state, so it cannot go stale.

## 3. Read order

1. This brief.
2. `AGENTS.md` (rules R-01 to R-20, definition of done, when blocked).
3. `TASKS.md` (the plan; each task names its spec sections and its Accept check).
4. `docs/ARCHITECTURE.md` (threads, GPU, vendor rules GV-1 to GV-10, memory rules ME-1 to ME-11,
   hard rules HR-01 to HR-15).
5. The spec of the task: `docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md`, `docs/SPEC_COLOR_PAGE.md`,
   `docs/SPEC_STAGE_PAGE.md`, `docs/SPEC_STUDIO_FEATURES.md`, `docs/UI_TOKENS.md`.
6. `docs/adr/0001` to `0009` (decisions you must not undo without a new ADR).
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

The setup steps live in one place: README section "Getting started" (toolchains, vcpkg, GPU drivers,
reference documents, first run). Agent-specific notes: use Windows PowerShell for `tools\ci.ps1`
(not Git Bash, whose MinGW `ld.exe` can poison the CMake cache; if that happens delete
`build\windows-debug` and rerun), and run Python scripts with `python -I`.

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

## 7. GPU vendors: NVIDIA, AMD and Intel

Decision: ADR-0006. Rules GV-1 to GV-10: ARCHITECTURE 6.1.1. Vendor matrix, minimum classes, test
machines and the per-task test protocol: ARCHITECTURE 15.1. Process rule: AGENTS R-15. The
developer laptop has no AMD GPU (STATUS.md); ask the Licensor before the first milestone close that
needs it.

## 8. Hardware decode and encode

Decision: ADR-0007. Rule: HR-13 (ARCHITECTURE 16) and AGENTS R-16. Zero-copy paths and interop
rules: ARCHITECTURE 9.1 to 9.4. Codec-by-vendor matrix and gates VG-HW-001 to VG-HW-006: EMAD 7.6
(the only codec table; ARCHITECTURE 15.1 refers to it). FilmCraft code for codecs: REFERENCES 3.1.1.

## 9. Memory efficiency

Budgets, rules ME-1 to ME-11 and memory targets: ARCHITECTURE 9.3 to 9.5. Rule: HR-14 and AGENTS
R-17. Gates VG-MEM-001 to VG-MEM-003: EMAD 13. Measure with `umbra-app --mem-report` (M2-14).

## 10. Reusing FilmCraft

Everything about FilmCraft (licence, commit, clone commands, rules, exclusions, module map) is in
REFERENCES 3.1.1; the general reuse policy is REFERENCES section 2.

## 11. Online sources to fetch

All sources are listed once in REFERENCES: parity documents (section 1), model licences (3.4),
hardware and runtime sources (3.5), standards (5) and the per-task source list (6). Fetch the
version current at the time of the task and record what you relied on in the commit body.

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
   docs/AGENT_BRIEF_ANTIGRAVITY.md sections 12 to 14, AGENTS.md (R-01 to R-20), docs/UI_TOKENS.md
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
