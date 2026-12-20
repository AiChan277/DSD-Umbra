# UMBRA-DOCMAP — Document map

| Field | Value |
|---|---|
| Document ID | UMBRA-DOCMAP |
| Version | 1.0 |
| Date | 2026-12-11 |
| Owner / Licensor | Rachel (AiChan277) |
| Status | Normative (AGENTS R-20) |
| Licence | DSD Umbra Source-Available, No-Derivatives, No-AI License v1.0 |

Every topic has exactly one owner. Other documents link to the owner's section and do not restate its
values, tables, rules, lists, status or steps (AGENTS R-20). If two documents disagree, the precedence
is: ADR > ARCHITECTURE and the page specs > UI_TOKENS > TASKS > REFERENCES lists > README, the
agent brief, reports and the showcase. The lower one is then corrected in the same commit.

## 1. Owners

| Topic | Owner (single source) | Not here |
|---|---|---|
| Product scope, page list, Resolve parity principle | README "What is DSD Umbra?" (summary) and each page spec | feature details (page specs) |
| Decisions and their reasons | `docs/adr/0001` to `0013` | |
| Threads, queues, real-time rules | ARCHITECTURE 4 | |
| Data model, persistence, project format | ARCHITECTURE 5, EMAD 2 | |
| GPU pipeline, `Rgba32Float`, limits, render graph | ARCHITECTURE 6 | |
| GPU vendor rules GV-1 to GV-10 | ARCHITECTURE 6.1.1 | |
| Vendor matrix, test machines, vendor test protocol | ARCHITECTURE 15.1 | |
| Frames, zero-copy, memory budgets, ME-1 to ME-11, memory targets | ARCHITECTURE 9 | |
| Hardware codec matrix per vendor, VG-HW gates | EMAD 7.6 | ARCHITECTURE 15, ADR-0007 (decision only) |
| Code hard rules HR-01 to HR-15 | ARCHITECTURE 16 | |
| Agent process rules R-01 to R-20 | AGENTS.md | |
| Verification tolerances (global), CPU oracle | ARCHITECTURE 11 | |
| Performance targets | ARCHITECTURE 12 (integrated GPUs: 15.1) | |
| Colour science, colour management, Color page | SPEC_COLOR_PAGE | |
| Stage page: optics, camera, atmosphere, rigging, 3D | SPEC_STAGE_PAGE | |
| Media, Edit, Audio, Deliver pages, media I/O, interchange, keymaps, workspace presets | SPEC_EDIT_MEDIA_AUDIO_DELIVER (EMAD) | |
| Studio-only features and their mapping to tasks, Neural Engine | SPEC_STUDIO_FEATURES | feature behaviour (page specs) |
| Theme tokens, icons, Resolve parity vs Umbra identity, UI names | UI_TOKENS (section 8 for parity and names) | |
| Standards implemented | REFERENCES 5 | |
| Sources, manuals, prior art, reuse policy, FilmCraft, model licences | REFERENCES 1 to 4 and 6 | |
| Dependencies and versions | `docs/dependencies_allowlist.toml` | |
| Milestones, tasks, gates | TASKS.md | |
| Progress, open stubs, missing hardware, licence-gated features | `docs/STATUS.md` | README, brief, reports (link only) |
| Setup and build steps | README "Getting started" | |
| How the implementation agent works, paste-ready messages | `docs/AGENT_BRIEF_ANTIGRAVITY.md` (no normative content of its own) | |
| Milestone and run reports | `docs/phases/` | |
| Showcase (feature overview, standards, accuracy claims) | `docs/showcase/` (informative, generated from the owners) | |
