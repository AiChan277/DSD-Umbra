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

### 14.2 Message for the run of 2026-12-20 (M3 gate to M9-15)

Licensor decisions of 2026-12-20 for this run, in addition to section 14:

* **Testing at the end of each milestone.** Per task the agent writes the code, the tests and the
  goldens the task asks for, and checks only that the workspace builds (`cargo build --workspace`,
  `cargo fmt --check`, `cargo clippy` on the touched crates). It runs no tests and no full CI per
  task. After the last task of a milestone (for example after M4-PAR-03) it runs `cargo clean`,
  then the milestone's Verification Gate row by row starting with `.\tools\ci.ps1 -Full`, plus every
  task's Accept check, and fixes every failure there. This replaces R-03 ("every gate before every
  commit") and the per-task test part of R-01 for this run only. The boxes of a milestone are ticked
  in the gate commit, once their Accept checks pass.
* **Ten-minute limit per test.** A single test, test binary or test-type gate row that runs longer
  than 10 minutes is terminated at once (compilation and the full `ci.ps1` run as a whole are not
  counted; every test step inside it is). The agent then fixes the cause (hang, deadlock, missing fence or
  timeout) or changes how the test runs, without reducing what it verifies.
* **Online solutions are allowed** (libraries, algorithms, papers, sample code) when they keep to
  the specs and the ADRs; the conditions are in the message below.

```text
Today's run: work through EVERYTHING that is still open, from the M3 Verification Gate to
M9-15, in autonomous run mode (brief section 14), without waiting for me.

WHERE WE ARE (from TASKS.md and docs/STATUS.md, current main 3d26c7e)
- Done: M1-01..M1-13, M2-01..M2-14 (M2 closed), M3-00a..M3-19 and M3-PAR.
- Not done: the M3 Verification Gate and docs/phases/M3-report.md sections 1 to 6; all of M4
  (14 tasks), M5 (9), M6 (11, including M6-10/M6-11 Composite page of ADR-0009), M7 (18),
  M8 (22) and M9 (16), each with its Verification Gate and report.

START
1. Re-read docs/AGENT_BRIEF_ANTIGRAVITY.md sections 12 to 14 (including this section 14.2),
   AGENTS.md, docs/STATUS.md, docs/adr/0001..0010, docs/UI_TOKENS.md section 8 and
   docs/phases/RUN-REPORT-TEMPLATE.md.
2. Create docs/phases/RUN-2026-12-20-report.md from the template and update it after every task.
3. Leave the untracked notes/ folder and DSD-Umbra-Feature-Showcase.pdf alone: do not commit,
   move or delete them. notes/ are advisory; implement only what TASKS.md and the specs say
   (the camera-RAW proposal in notes/ is not a task yet).

ORDER
1. M3 Verification Gate: cargo clean, then rows 1 to 7 of TASKS.md M3 gate. Two watch items from
   M3-PAR: m2_12_vg_hw_003_300_frames_zero_copy_decode_and_encode hung once (55 min) and
   vg_med_002_seek_lookahead_vfr_and_pool failed once while other GPU tests ran in parallel.
   Find the root cause (shared device or decoder contention, a missing fence or timeout);
   do not skip, ignore or loosen them. Close M3 as "not certified for AMD hardware, no test unit"
   (ADR-0010), write M3-report sections 1 to 6, and fix the M1 line in STATUS that still says
   "awaiting AMD" to the ADR-0010 wording.
   Open PAR items you may settle with the installed Resolve 21.1.1 (clean-room only, R-19,
   brief section 12): PAR-EDT-10, PAR-PHO-3, PAR-EDT-2 and the M3-09 composite-mode comparison.
   If you cannot drive Resolve, leave them open with the question written down.
2. Then M4, M5, M6, M7, M8, M9, each strictly in task order, each ending with its gate.

TESTING (Licensor decision 2026-12-20, replaces R-03 for this run)
- Per task: implement every bullet, write its tests, goldens and the gate tooling it needs
  (for example --scope-bench and tests/ui/color_nodes.rhai for M4). Before the commit check only
  cargo build --workspace, cargo fmt --check and cargo clippy on the touched crates. Do not run
  tests or ci.ps1 per task. Commit body: what was built, and "Accept: run at the M<n> gate".
  Do not tick the box yet.
- At the end of each milestone (after its last task, e.g. after M4-PAR-03, M5-09, M6-11, M7-18,
  M8-22, M9-15): cargo clean, then .\tools\ci.ps1 -Full and every other gate row, plus every
  task's Accept check. Fix every failure at its root cause (three real attempts per failure,
  brief section 14 item 4). New goldens get -UpdateGolden only after you checked the image
  against the CPU reference and explained it in the commit body (R-04, R-07). Then tick the boxes,
  update STATUS, write docs/phases/M<n>-report.md, build dist\latest\, push main (fast-forward).
- A milestone whose gate is not green stays open in STATUS; record what fails and continue with
  the next milestone only for tasks that do not depend on the failing part.
- Never weaken a gate, tolerance or test (R-13), never #[ignore], never fake a result.
- TEN-MINUTE LIMIT: run every test command under a timer. Compilation and the whole ci.ps1 run
  are not counted, but every test step inside ci.ps1 is. If one test, one test binary or one
  test-type gate row (for example --av-sync-test, --scope-bench, --gui-smoke) runs longer than
  10 minutes, terminate it immediately (kill the process tree, including umbra-app and cargo test
  children; never wait it out). Then either:
  (a) fix it: find why it is slow or stuck (hang, deadlock, a missing fence or GPU wait, decoder
      or device contention between parallel GPU tests, an endless loop) and repair the code; or
  (b) change how it is tested: split it into smaller tests, run GPU and hardware-codec tests with
      --test-threads=1 or in their own step, give it an internal timeout that fails with a clear
      message, or move a long soak to a separate release-mode command.
  Option (b) must keep the same coverage and the same pass criterion: no fewer frames than the
  spec asks for, no looser tolerance, no skipped adapter. Record each terminated test in the run
  report section 2 (command, how long it ran, cause, what you changed), and re-run it to show it
  now finishes under 10 minutes. m2_12_vg_hw_003 (hung 55 min in M3-PAR) is the first case.

ONLINE SOLUTIONS (allowed)
You may use libraries, algorithms, papers and sample code from the internet when all of these hold:
- the behaviour stays as the spec says; if a solution would change specified behaviour or an ADR,
  keep the spec and write the deviation as a PAR item or an ADR proposal for me;
- licence per ADR-0005: MIT, Apache-2.0, BSD, Zlib, ISC, CC0, MPL-2.0 file-level; LGPL only as an
  unmodified dynamically linked library; never copy or translate GPL, AGPL or LGPL source;
- a new crate or library gets an entry in docs/dependencies_allowlist.toml (pinned version,
  licence, purpose) and passes cargo deny; a new licence needs an ADR first;
- adapted code carries a header with origin, version and licence and is listed in
  THIRD_PARTY_NOTICES.md; the commit body names the source URL and version you relied on;
- nothing from Blackmagic Design (no files from D:\BlackMagicDesign, no leaked SDKs, no
  imitation of Dolby, Auro, EasyDCP or Blackmagic RAW; licence-gated features stay gated, R-18);
- neural models only with code and weights that allow commercial redistribution (ADR-0008,
  REFERENCES 3.4); weights are never committed; a model behind an account or a terms click is
  recorded for me.

STANDING DECISIONS (do not ask again)
- AMD: every milestone closes "not certified for AMD hardware, no test unit" (ADR-0010).
- Always cargo clean before the full CI; a disk-full error looks like a code error.
- When the GPU path of the Photo histogram and export arrives (M4-10 scopes), the CPU path stays
  for machines without a discrete NVIDIA or Radeon GPU.

STILL IN FORCE
Spec first (R-05), one task id per commit (R-06), allowlist (R-08), no emoji (R-09), real-time and
memory rules (R-10, R-17), vendor rules (R-15), clean-room Resolve (R-19), one source per topic
(R-20), brief section 14 items 3 to 9 (blocked is not a reason to stop, build after each milestone,
push, UI 1:1 with Resolve plus Umbra identity, no accounts, terms, purchases or credentials).

When you finish (or must stop): cargo clean, .\tools\ci.ps1 -Full, build to dist\latest\, push,
and reply with (1) the checklist of what you changed and what you thought, (2) what failed,
(3) what is new, (4) where the build is, (5) what needs me, plus the path of
docs/phases/RUN-2026-12-20-report.md.
```

### 14.3 Correction run after the run of 2026-12-20 (Antigravity)

The Licensor's review of the run of 2026-12-20 (main at `c4c089f`) against the repository found:

* M3, M5 (apart from the Intel row) and M6 hold up: the full CI ran and the reports carry the output.
* M4 and M5 are written "Done" in STATUS although gate rows fail on Intel and WARP, and M4-PAR-01..03
  are open.
* M7 is ticked 18/18, but its report shows no `ci.ps1 -Full` run, gate row 3 fails (ProRes 422 HQ at
  0.19x real time against >= 2x), VG-STG-009 (M7-09) was not run, M7-18's clean-VM check was not
  done, and gate row 7 requires an Open Stubs table with only optional runtime features.
* M8 is ticked 22/22 from one commit (`5086b11`, about 1500 lines for 22 tasks) that holds helper
  functions only: no GPU kernels, no UI panels, no server, no JPEG 2000 encode, no second-GPU job.
  Its own report lists that work as follow-up, and none of its Accept checks or gate rows ran. This
  breaks R-01, R-02 and R-06.
* The run ended without `.\tools\ci.ps1` because the disk filled.
* M9 was reported honestly (contracts only, boxes unchecked).

Section 14.2 stays in force (testing at the end of each milestone, ten-minute limit per test, online
solutions under the listed conditions). The message below adds the corrections.

```text
Correction run. Start from main at c4c089f in D:\Project\DSD-Umbra. Brief section 14.2 still
applies in full (testing at milestone end, ten-minute limit per test, online-solution rules,
standing decisions). Read brief sections 14.2 and 14.3 and AGENTS.md R-01, R-02, R-06 first.
Create docs/phases/RUN-<start date>-report.md (add "-b" if that name exists) and update it after
every task.

WHAT WENT WRONG LAST RUN (do not repeat)
- Boxes were ticked for work whose Accept check failed or never ran (M7-09, M7-15, M7-18, all of
  M8). A box is ticked only when the task's own Accept check ran on this machine and passed, and the
  milestone report has a row for that task with the exact command and its numbers.
- M8's 22 tasks went into one commit as helper functions. A task is every bullet of its TASKS.md
  line and the spec sections it cites: CPU reference, GPU kernel with parity test where the spec
  has a GPU path, UI panel where the spec has one, CLI or service where the spec has one. Helper
  math alone is not a task. One task id per commit (R-06).
- Milestones were written "Done" with failing gate rows. A milestone is closed only when every gate
  row passes except the AMD row (ADR-0010). Otherwise STATUS says "open" and lists the failing rows.
- The final full CI was skipped for lack of disk. Skipping a gate is not allowed: free the disk
  (steps below) or stop and tell me.

STEP 1 - HONEST STATUS (first commit, docs only, message "status: reopen M4 M5 M7 M8 after review")
- TASKS.md: untick M8-01..M8-22, M7-09, M7-15 and M7-18.
- docs/STATUS.md: M4 "open: Intel/WARP rows of primaries_parity, curves_parity, scope-bench;
  M4-PAR-01..03 open"; M5 "open: Intel row of color_warper"; M7 "open" with the failing rows;
  M8 "open: helper modules only, tasks not done". Keep M3 and M6 as they are.
- M7-report.md and M8-report.md: mark them "superseded, gate not passed" with the reason above.
- Push this commit.

STEP 2 - DISK AND A BASELINE FULL CI
- Free space: cargo clean, delete build\windows-debug and build\windows-full (CMake rebuilds them).
  Do not delete anything else on D: (not dist\, not vcpkg caches, not D:\Project\_ext, not notes\).
  Aim for at least 45 GB free. If you cannot reach that, stop and tell me how much is free.
- To keep target\ smaller for this run you may set, in the shell only (not in Cargo.toml):
  CARGO_PROFILE_DEV_DEBUG=line-tables-only and CARGO_PROFILE_TEST_DEBUG=line-tables-only.
  This changes debug info only, not what the tests check.
- Run .\tools\ci.ps1 -Full once on c4c089f plus the step 1 commit. Quote its last line in the run
  report. Fix every failure at its root cause before step 3.

STEP 3 - CLOSE THE OPEN ROWS OF M4, M5 AND M7 (then rerun those gates)
- Intel/WARP precision (M4 primaries_parity 6.07e-5, curves_parity 2.03e-5, WARP 2.38e-5;
  M5 color_warper 1.52e-5; tolerance 1e-5): the same fix that worked for atan2_exact in
  shaders/common/color.wgsl. Write accurate shared WGSL functions for the transcendentals these
  shaders use (pow via exp2/log2 with range reduction and a minimax polynomial, sin/cos with range
  reduction), each with a CPU twin and a unit test of its own maximum error, and use them on every
  adapter (no vendor if, GV rules). Do not loosen the 1e-5 tolerance. If after three real attempts
  a row still fails, record the measured error per adapter and an ADR proposal for me, and leave the
  milestone open.
- M4 --scope-bench on Intel (p95 35.6..43.4 ms, target 2.0 ms): privatise the histograms per
  workgroup in var<workgroup> memory, merge once per workgroup into the global bins, and reduce the
  bins written per pixel. Keep VG-CLR-007 bin-exact. Rerun the bench on every local adapter.
- M7-15 (ProRes 422 HQ >= 2x real time): route the Deliver ProRes path through the M2-13 GPU split
  encoder (crates/umbra-app/src/codec/, pipelined multi-frame encoder, about 28 fps at 4K measured
  in M2), not prores_ks. Gate row 3 must show apch, 1920x1080, exact frame count and >= 2x.
- M7-09 (VG-STG-009): download Khronos glTF-Sample-Assets Fox and CesiumMan at test time into a
  gitignored cache, check their SHA-256 against hashes you record, never commit them.
- M7-18: the clean-VM check needs a VM this Windows 11 Home machine may not have. Check whether
  Windows Sandbox or Hyper-V is available without changing system settings. If not, leave M7-18
  unchecked and record it for me; do not enable Windows features yourself.
- M7 gate row 7: the Open Stubs row "effects and grades on adjustment clips, custom WGSL
  transitions" must be implemented by its owning task or shown to belong to a later task in
  TASKS.md. Fix the row so it names its owning task id.
- Then run the M4, M5 and M7 gates again row by row and update their reports and STATUS.

STEP 4 - M8 FOR REAL, M8-01 TO M8-22 IN ORDER
- Read each task's TASKS.md line and UMBRA-SPEC-STUDIO section. Build what it says, write its
  Accept test, one commit per task. Replace the helper modules from 5086b11 where they fall short;
  keep what is correct.
- Accept checks that need things this machine has: do them (Python test client for M8-03; Intel
  adapter job while NVIDIA plays for M8-05; generated test media; public Cryptomatte and IMF sample
  files downloaded at test time with recorded hashes; an open DCP/IMF validator run as an external
  tool for M8-21, not linked). Open-source codecs such as OpenJPEG (BSD-2-Clause) need an allowlist
  entry first.
- Accept checks that need things it lacks (a second LAN machine for M8-04, an HDR-capable display
  for M8-02, an MV-HEVC hardware encoder for M8-06 if the RTX 5060 driver does not expose one,
  Resolve Studio 20 for the M8 PAR row): do everything the machine can test (loopback latency,
  analytic reports, the encoder probe), leave the box unchecked, and record exactly what is missing
  for me.
- Licence-gated items stay gated (R-18).
- End of M8: cargo clean, .\tools\ci.ps1 -Full, every M8 gate row, every Accept check, report with
  one row per task.

STEP 5 - M9
Do not start the M9 runtime, model downloads or weights until I decide ort or burn and approve the
models (run report section 5). Keep the M9 contracts as they are.

END
cargo clean, .\tools\ci.ps1 -Full (quote the last line), build dist\latest\, push main
(fast-forward only), and reply with the five run-report sections plus a table of every task you
ticked or unticked in this run with its Accept command and result.
```

### 14.4 Audit-and-fix run for Claude Code

A Claude Code session checks the whole repository for errors and inaccuracies left by the runs so
far and fixes them. It runs **instead of** steps 1 to 3 of section 14.3 and never at the same time
as an Antigravity run (both write `TASKS.md`, `docs/STATUS.md` and the reports). The M8 rebuild
(14.3 step 4) and M9 stay for a later run unless the Licensor says otherwise.

```text
You are Claude Code working on DSD Umbra in D:\Project\DSD-Umbra, on behalf of the Licensor
(Rachel / AiChan277). The AI notice in AGENTS.md does not restrict agents acting for the Licensor
(LICENSE 4.5(b)); the implementation rules in AGENTS.md section 2 do apply to you.

GOAL
Find every error and inaccuracy in the repository and fix it: false task ticks, fake or partial
implementations, weakened gates, failing tests, and documents that do not match the code or each
other. Leave the repository with honest status, green gates and a report that lists every finding.

READ FIRST
AGENTS.md (all), docs/AGENT_BRIEF_ANTIGRAVITY.md sections 12 to 14.4, docs/README.md (which
document owns which fact, R-20), TASKS.md, docs/STATUS.md, docs/adr/0001..0011,
docs/phases/M1-report.md .. M9-report.md, docs/phases/RUN-2026-12-20-report.md,
docs/dependencies_allowlist.toml. Leave notes/ and DSD-Umbra-Feature-Showcase.pdf untouched.

KNOWN FINDINGS (from the Licensor's review; confirm each, then fix)
F1 M8-01..M8-22 ticked from one commit (5086b11) holding helper functions only; no Accept check
   ran. Untick them; STATUS M8 "open: helper modules only".
F2 M7 ticked 18/18 with failing or missing rows: no ci.ps1 -Full in M7-report; gate row 3 ProRes
   422 HQ at 0.19x (needs >= 2x); M7-09 VG-STG-009 not run; M7-18 clean-VM check not done; gate
   row 7 needs Open Stubs with only optional runtime features.
F3 M4 and M5 written "Done" in STATUS with failing Intel/WARP rows (primaries_parity 6.07e-5,
   curves_parity 2.03e-5, WARP 2.38e-5, color_warper 1.52e-5 against 1e-5; scope-bench Intel p95
   35.6..43.4 ms against 2.0 ms) and M4-PAR-01..03 open.
F4 docs/dependencies_allowlist.toml pins notify 9.0.0, Cargo.lock has 9.0.1 (R-08).
F5 docs/README.md lists ADRs "0001 to 0010"; ADR-0011 exists.
F6 RUN-2026-12-20-report.md sections went stale during the run (last update, milestone table,
   next steps).
F7 The run ended without a full .\tools\ci.ps1 because D: filled (target\debug 29 GB).

PHASE A - BASELINE
1. Disk: cargo clean, delete build\windows-debug and build\windows-full. Delete nothing else.
   Need about 45 GB free; if not reachable, stop and tell the Licensor. You may set
   CARGO_PROFILE_DEV_DEBUG=line-tables-only and CARGO_PROFILE_TEST_DEBUG=line-tables-only in the
   shell for this run (not in Cargo.toml).
2. Run .\tools\ci.ps1 -Full on current main. Run long commands in the background and wait for the
   notification; do not poll. Ten-minute rule (section 14.2): a single test or test binary over
   10 minutes is killed (whole process tree) and then fixed or restructured with the same coverage.
3. Record the result as the baseline in docs/phases/AUDIT-<date>-report.md.

PHASE B - AUDIT (read-only; you may use subagents, one per milestone, since this brief asks)
For every task ticked [x] in TASKS.md (M1 to M8) and every milestone marked closed in STATUS:
a. Scope: does the code implement every bullet of the task line and the spec sections it cites
   (CPU reference, GPU path with parity test, UI, CLI or service, as the spec says)?
b. Accept: run the task's own Accept check and each gate row of its milestone. Record command and
   numbers. Testing is done per milestone in one batch, as section 14.2 says.
c. Honesty (R-02): look for hard-coded results, stubs that return success, tests that pass
   without asserting the Accept criterion, silent skips when hardware or FFmpeg is missing,
   #[ignore], Unsupported paths missing from the STATUS Open Stubs table, to-do markers without a task id.
d. Gates (R-13, R-07): read the git history of tools/ci.ps1, tools/check_gates.py, test
   tolerances and tests/golden since M3 (git log -p). Each change needs a reason in its commit; a
   loosened tolerance, removed check or re-blessed golden without a root cause is a finding.
   (Per-binary 600 s watchdog, --test-threads=1 for GPU tests and -j 4 were Licensor-accepted
   ways to run tests, not weakening, provided coverage is unchanged.)
e. Documents (R-20): STATUS, TASKS, the M-reports, the run report, README, docs/README.md,
   allowlist, THIRD_PARTY_NOTICES.md and the specs must agree with the code and with each other.
   Every number in a report must come from a command you can rerun; spot-check at least the
   performance and memory numbers of M2 to M7. A fact restated outside its owner document is a
   finding.
f. Licences and clean room: every dependency in Cargo.lock and vcpkg.json in the allowlist at its
   pinned version and allowed by ADR-0005; adapted code has origin headers and a
   THIRD_PARTY_NOTICES entry; nothing from D:\BlackMagicDesign; no model weights; no emoji (G0).
Write every finding into the audit report table: id, area, file:line, what is claimed, what is
true, evidence (command and output), severity (blocker / wrong status / doc / minor), fix.

PHASE C - FIX
- Status first: one docs commit that unticks every box whose Accept check fails or never ran,
  reopens milestones with failing gate rows (AMD row excepted, ADR-0010), and corrects the
  reports. Push it.
- Then fix findings, smallest and safest first. One finding or one task id per commit, message
  "audit: <finding id> <what>" or "<task id>: <what>", body with the commands you ran.
  Spec first where behaviour is missing (R-05). Never weaken a gate, tolerance or test.
- Fixes known to be needed (details in section 14.3 step 3): accurate shared WGSL
  transcendentals with CPU twins for the Intel/WARP rows (like atan2_exact in
  shaders/common/color.wgsl); workgroup-privatised histograms for scope-bench on Intel; Deliver
  ProRes through the M2-13 GPU split encoder for >= 2x; VG-STG-009 with Khronos Fox and CesiumMan
  downloaded at test time to a gitignored cache with recorded hashes; M7-18 VM check only if
  Windows Sandbox or Hyper-V is already available (do not enable Windows features).
- A fix that is really a missing task (the M8 rebuild, M9) is not done here: untick it, record it
  in the audit report, and propose it to the Licensor.
- After three real attempts on one finding, record it with the evidence and move on.
- Per commit check only cargo build --workspace, cargo fmt --check and cargo clippy on touched
  crates; rerun a milestone's gate rows once all fixes for that milestone are in.
- Re-tick a box only when its Accept check passed in this run and the report row shows it.

STANDING DECISIONS
AMD: "not certified for AMD hardware, no test unit" (ADR-0010). Always cargo clean before the full
CI. The CPU paths of the Photo histogram and export stay next to the GPU path. Licence-gated
features stay gated (R-18). Resolve 21.1.1 clean-room only (R-19). No accounts, terms, purchases,
credentials or system-setting changes; record those for the Licensor.

END
cargo clean, .\tools\ci.ps1 -Full (quote the last line in the audit report), cargo build
--release -p umbra-app, refresh dist\latest\ with BUILD-INFO.txt, push main (fast-forward only).
Reply with: the number of findings by severity, what you fixed (commit list), what you unticked
or re-ticked with the Accept evidence, what is still open, and what needs the Licensor, plus the
path of the audit report.
```
