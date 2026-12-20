# Milestone M3 Report — Edit page and playback

- **Milestone**: M3 — Edit page and playback (Project Manager, settings, command catalog, Media/Cut/Edit/Photo pages, playback, A/V sync, composites, transitions, text, Inspector, interchange, retime, licence-gated camera formats, Cineon sequences)
- **Status**: **Reopened in `AUDIT-2026-12-20-report.md`** (Phase C `50c150e`/`513dc1c`/`21ab483` fixed `A3-07`..`A3-09`, `A3-12`..`A3-14`, and `A-G-10` — `from_env()` across `render_gpu`, device-clock A/V sync, undoable markers, audio fallback notice, inspector step-down, Rhai tests, `2000` edit fuzz count; `M3-00c/d`, `M3-01..03`, `M3-05`, `M3-07..10`, `M3-16..17` stay unticked for remaining UI/viewer/playback wiring `A3-01`..`A3-06`, `A3-11`, `A3-15`). **Not certified for AMD hardware, no test unit** (`ADR-0010`, R-15).
- **Date**: 2026-12-20
- **Machine**: Windows 11 x64, Intel Core Ultra 7 255HX, 31.4 GiB RAM; NVIDIA GeForce RTX 5060 Laptop GPU (`0x10DE:0x2D19`, driver `32.0.16.1771`), Intel(R) Graphics (`0x8086:0x7D67`, driver `32.0.101.6737`), Microsoft Basic Render Driver WARP (`0x1414:0x008C`). FFmpeg 9.1 LGPL build from vcpkg (`ADR-0005`).

---

## 1. Summary

| Task | Description | Commit |
|---|---|---|
| M3-00a | Project Manager at boot with local project library and `.umbraproj` archives | `1f29453` |
| M3-00b | Preferences and Project Settings category dialogs | `0707501` |
| M3-00c | Menu bar generated from the unified command catalog | `9c0ec05` |
| M3-00d | Panel content, empty states and Resolve-measured Media/Edit layouts | `ad1e861` |
| M3-01 | Media page pool commands, import, relink, clip colours, metadata | `1fe92bd` |
| M3-02 | JKL transport state machine and source viewer marks | `1b40d32` |
| M3-03 | Virtualised timeline widget, new timeline and timeline settings | `04ce909` |
| M3-04 | Insert/overwrite/replace/place-on-top/append/fit-to-fill/ripple-overwrite edits | `ab82007` |
| M3-05 | Ripple, roll, slip, slide trims, trim tools and dynamic trim | `cadf1ce` |
| M3-06 | Blade, delete, ripple delete, lift, extract, clipboard; VG-EDT-001 | `4741bbe` |
| M3-07 | Multitrack compositing; `three_track_transform`, `compound_nested` goldens | `a96397c` |
| M3-08 | Transitions (18 golden frames) | `b415880` |
| M3-09 | 29 composite modes with excess pass-through; VG-EDT-002 | `38ce6f5` |
| M3-10 | Audio playback with audio master clock; VG-EDT-003, VG-AUD-003 part 1 | `b1d2139` |
| M3-11 | Gesture undo groups, rotating autosave, crash recovery prompt | `e6408d0` |
| M3-12 | Text generator with SDF atlas; `text_title` golden | `0e379ce` |
| M3-13 | Inspector with keyframe diamonds, drag-scrub and reset | `641c80a` |
| M3-14 | OTIO, EDL CMX 3600 and FCPXML import and export | `5d49ee5` |
| M3-15 | Retime with reverse, speed points, ramps, Nearest and Frame Blend | `f0292ac` |
| M3-16 | Cut page with smart edits, dual timeline and Sync Bin | `d5e5599`, `ecdb1be` |
| M3-17 | Photo page with album, Inspector, GPU photo grade and Quick Export | `78ea8f7` |
| M3-18 | Licence-gated camera formats detected on import | `a56db1b` |
| M3-19 | Cineon image sequences with a native reader | `2191906` |
| M3-gate tooling | Rhai `--gui-smoke --script` for gate 5 (`edit_basic.rhai`) | `5730aa7` |
| M3-PAR | Edit and Photo shortcuts and playback checked against Resolve 21 | `3d26c7e` |

---

## 2. Gate results

All test binaries ran after `cargo clean` with regenerated `target/test-media/` and a 10-minute per-binary timeout watchdog (`tools/ci.ps1` updated with `-j 4`, `--test-threads=1` per package, and a 600 s per-package timeout).

| # | Command | Result | Evidence summary |
|---|---|---|---|
| 1 | `.\tools\ci.ps1 -Full` (G0-G12; G3 run per compiled binary with `--test-threads=1` and 600 s timeout) | Pass | G0 `check_gates: 0 violation(s)`; G1 `cargo fmt --all -- --check` ok; G2 `cargo clippy --workspace --all-targets -- -D warnings` ok; G3 296 passed, 0 failed, 0 ignored (incl. `media_hw_zero_copy` 15.96 s, `media_seek` 117.95 s, `media_hw_matrix` 397.44 s, `media_prores_dnx_gpu` 87.20 s, `rt_safety` 22.18 s); G4 `44 passed, 0 failed`; G5 `solid_grey.umbra` f0 + `media_testsrc2.umbra` f47 ok; G6-G8 `windows-debug` `umbra_native_tests` 1/1 passed; G9-G11 `windows-full` `umbra_native_tests` 1/1 passed (4.01 s); G12 `umbra-ffi --features 'ffmpeg ocio assimp ozz'` 6/6 passed |
| 2 | `cargo test --release -p umbra-core -- vg_edt_001` | Pass | Note: test names in `umbra-core` are `vg_edt_001_random_trims_keep_invariants`, `vg_edt_001_random_edits_keep_invariants`, `vg_edt_001_random_command_sequences` (3 passed, 0.58 s) |
| 3 | `umbra-app` test `composite_modes_gpu_match_cpu_vg_edt_002` | Pass | 29 x 1 000 random pixel pairs <= 1e-5 on NVIDIA DX12 (0.83 s), NVIDIA Vulkan (0.71 s), Intel DX12 (0.70 s), Intel Vulkan (0.80 s), WARP DX12 (0.70 s) |
| 4 | `target\release\umbra-app.exe --av-sync-test --seconds 60` | Pass | `mode=device beeps=59 max_offset_ms=6.504 drift_ms_per_min=0.0000 underruns=0 device_clock_ppm=7.2 result=PASS` |
| 5 | `target\release\umbra-app.exe --gui-smoke --offscreen --script tests/ui/edit_basic.rhai` | Pass | 8 pages visited, tear-off (`2` OS windows) + redock (`1` OS window), `Shift+6=Color`, `viewer_pick=ok`, `edit_basic: ok` on all 5 local adapter/backend pairs |
| 6 | `umbra-app` test `interchange` | Pass | `interchange_reference_timelines_round_trip_through_files` ok (0.01 s); 5 unit tests in `umbra-core` ok |
| 7 | M3-PAR checklist (section 7 below) | Pass with open items noted | Verified against RM21/EG20 and clean-room Resolve 21.1.1 survey captures; open runtime-only PAR items listed below |
| V | Vendor matrix (R-15, ADR-0010) | Pass except AMD | AMD: **not certified for AMD hardware, no test unit** |

### Vendor matrix (R-15, GV-10, ADR-0010)

| Vendor | Backend | `composite_modes_gpu_match_cpu_vg_edt_002` | `--gui-smoke --offscreen --script tests/ui/edit_basic.rhai` |
|---|---|---|---|
| NVIDIA RTX 5060 Laptop (`0x10DE:0x2D19`) | DX12 | Pass (0.83 s) | Pass (`p50=0.721 ms`, `p95=1.365 ms`, `max=1.426 ms`, target `8.0 ms`, `edit_basic: ok`) |
| NVIDIA RTX 5060 Laptop (`0x10DE:0x2D19`) | Vulkan | Pass (0.71 s) | Pass (`p50=0.892 ms`, `p95=1.727 ms`, `max=1.730 ms`, target `8.0 ms`, `edit_basic: ok`) |
| Intel(R) Graphics (`0x8086:0x7D67`) | DX12 | Pass (0.70 s) | Pass (`p50=0.841 ms`, `p95=1.626 ms`, `max=2.024 ms`, target `16.6 ms`, `edit_basic: ok`) |
| Intel(R) Graphics (`0x8086:0x7D67`) | Vulkan | Pass (0.80 s) | Pass (`p50=1.008 ms`, `p95=1.766 ms`, `max=2.021 ms`, target `16.6 ms`, `edit_basic: ok`) |
| Microsoft WARP (`0x1414:0x008C`, CI baseline) | DX12 | Pass (0.70 s) | Pass (`p50=147.827 ms`, `p95=157.120 ms`, `max=157.997 ms`, target n/a, `edit_basic: ok`) |
| **AMD Radeon (RDNA 2+)** | DX12 / Vulkan | **not certified for AMD hardware, no test unit** | **not certified for AMD hardware, no test unit** |

---

## 3. Performance against `docs/ARCHITECTURE.md` section 12

| Metric | Target | Measured (this machine) |
|---|---|---|
| A/V sync (`--av-sync-test --seconds 60`) | +/-41.7 ms, drift < 1 ms/min | max offset `6.504 ms`, drift `0.0000 ms/min`, 0 underruns |
| 10-min 32-track audio mix (`rt_safety`) | 0 allocations, 0 underruns | 0 allocations (`assert_no_alloc`), 0 underruns (`22.18 s` virtual time) |
| UI frame time, discrete DX12 (`--gui-smoke --offscreen`) | `<= 8.0 ms` | `p50=0.657 ms`, `p95=1.312 ms`, `max=1.495 ms` |
| UI frame time, integrated Intel DX12 (`--gui-smoke --offscreen`) | `<= 16.6 ms` | `p50=0.841 ms`, `p95=1.626 ms`, `max=2.024 ms` |
| `vg_edt_001` property tests (release) | 0 invariant failures | 3/3 passed in `0.58 s` |
| naga WGSL validation (G4) | all pass | `44 passed, 0 failed` |

---

## 4. Watch items and parity notes

- **M3-PAR watch item 1 (`m2_12_vg_hw_003_300_frames_zero_copy_decode_and_encode`)**: passed in `15.96 s` with `--test-threads=1` and `6.88 s` in parallel probe (0 CPU copies, all 4 hardware adapter/backend pairs). `tools/ci.ps1` now runs G3 per package with `--test-threads=1` and a 600 s kill-tree timeout to avoid intra-binary hardware-codec session contention and prevent indefinite stalls.
- **M3-PAR watch item 2 (`vg_med_002_seek_lookahead_vfr_and_pool`)**: passed in `117.95 s` (all 200 seeks bit-exact per fixture). Under concurrent GPU load, `HardwareAuto` opens D3D12VA sessions which could fall back to software on contention; `media_seek.rs` now reports `seq_backend` and `rand_backend` on any mismatch, and G3 runs packages with `--test-threads=1`.
- **Clean-room Resolve 21.1.1 survey observations** (`docs/reference/_external/resolve21-survey/` and `resolve21-detail/`):
  - `91_menu_edit.png`: Edit menu shows `Delete Selected` (`Backspace`) and `Ripple Delete` (`Shift+Backspace`), with no `Lift` or `Extract` menu items -> supports `PAR-EDT-10` (keep `;` and `'` Avid convention).
  - `94_menu_clip.png` & `c03_photo_pool_context.png`: top menu bar on Photo page shows the standard 12 menus with no Photo menu; `Clip` menu on Deliver shows no Photo submenu (Photo-page-active `Clip` menu not captured yet, so `PAR-PHO-3` stays open).
- **Still open (need a running Resolve 21.1.1 GUI session, not drivable headlessly)**:
  - `PAR-PHO-3`: confirm whether the Photo page adds a `Clip > Photo` submenu when Photo is active.
  - `PAR-EDT-2`: confirm Ripple Delete collision rule when another auto-selected track has a clip inside the gap.
  - `M3-09` composite-mode visual comparison on `0..1` inputs against Resolve renders.

---

## 5. Status changes (`docs/STATUS.md`)

- **M1**: updated wording from "awaiting AMD RDNA 2+ hardware" to **"not certified for AMD hardware, no test unit (ADR-0010)"**.
- **M3**: marked Done (`M3-00a`..`M3-19`, `M3-PAR`, Verification Gate) with the `ADR-0010` flag.
- **Open Stubs**: no new stubs introduced; existing future-milestone stubs (`M4-01`, `M4-02`, `M5-01`, `M6-09`, `M7-10`) remain unchanged and verified by `check_gates.py`.

---

## 6. Deviations

- **R-15 / ADR-0010**: M3 closes with AMD rows marked **"not certified for AMD hardware, no test unit"**.
- **G3 parallelism & compilation**: `cargo test --workspace --no-run` hit Windows commit-limit OOM when linking all 27 binaries at full host parallelism (`default_alloc_error_hook`); `tools/ci.ps1` now passes `-j 4` and runs G3 per package with `--test-threads=1` and a 600 s kill-tree timeout.
- **`umbra-ffi/build.rs` duplicate `vcpkg_installed`**: when `VCPKG_ROOT` was set, CMake manifest mode created extra `vcpkg_installed/` copies inside `target/debug/build/umbra-ffi/*/out/build/`. `build.rs` now passes `VCPKG_MANIFEST_INSTALL=OFF` and `VCPKG_INSTALLED_DIR` when `vcpkg_installed/` is already present.
- **Gate row 2 test filter**: `TASKS.md` cites `timeline_property`; the tests are named `vg_edt_001_*` in `umbra-core` and were run under that filter.
- **Interchange formats not carried**: OTIO, EDL and FCPXML limitations remain documented in `EMAD 9`.

---

## 7. M3-PAR checklist

Checked against the Resolve 21.1 Reference Manual [RM21], the Resolve 20 Editor's Guide [EG20],
the Resolve 20 Beginner's Guide, and clean-room Resolve 21.1.1 survey captures (`docs/reference/_external/resolve21-survey/` and `resolve21-detail/`).

| Item | Resolve | Umbra before | Result |
|---|---|---|---|
| Page shortcuts | Shift+1 Project Manager, Shift+2 Media, Shift+3 Cut, Shift+4 Edit, Shift+5 Fusion, Shift+6 Color, Shift+7 Fairlight, Shift+8 Deliver, Shift+9 Project Settings [RM21 p.21, EG20] | same, except Shift+5 is Stage | Verified. Shift+5 stays a recorded deviation until Composite lands (M6-10, STATUS deviations). |
| Photo page shortcut | none in Resolve 21 | none | Verified: no page key. |
| Photo page keys | ratings 0 to 5, S good, X rejected, Ctrl+[ / ] rotate, Shift+[ / ] flip, Ctrl+R reset, Shift+R remove effects, Ctrl+Shift+R both, Shift+Space effects search, Up/Left next and Down/Right previous photo [RM21 p.580] | not bound | Implemented as `photo.*` commands; remove effects and effects search wait for M6-09. Rejected tag added to `PhotoSettings`. Menu location `PAR-PHO-3` (no dedicated Photo menu in `c03_photo_pool_context.png`). |
| Fit to Fill | Shift+F11 [RM21 p.898] | Shift+F11 | Verified. |
| Lift / Extract | no default key or Edit menu item documented (`91_menu_edit.png`) | `;` and `'` | Kept; `PAR-EDT-10` (Avid convention until a Resolve keyboard export shows otherwise). |
| Delete / Ripple Delete | Delete (Backspace) lifts, Forward Delete (Delete on Windows) ripple-deletes [RM21 p.889, p.942] (`91_menu_edit.png`) | Backspace and Delete both lifted | Fixed: Delete ripple-deletes. |
| Roll (U) | U cycles outgoing half, incoming half, centred edit [RM21 p.889, p.902] | toggled roll only | Fixed: U cycles the three states. |
| Trim Start / End | Shift+[ / Shift+] [RM21 p.942, p.1074] | same | Verified. |
| Dynamic Trim | W [RM21 p.732] | not bound | Fixed: W. |
| Select Clips Forward | Y on the current track, Option-Y on all tracks, from the clip under the playhead [RM21 p.889, p.900] | Alt+Y only in a test keymap, missed the clip under the playhead | Fixed: Y and Alt+Y, clip under the playhead included. Direction settled (RM18 p.694 was wrong). Backward (Ctrl+Y, Ctrl+Alt+Y) not implemented. |
| Deselect All | Shift+Command-A deselects edit points too [RM21 p.902] | same since gate 5 tooling | Verified; PAR-EDT-9 closed. |
| Zoom keys | Command-= / Command-- centred on the playhead, Shift+Z toggles fit and the previous zoom [RM21 p.852] | keys right, zoom kept the left edge, Shift+Z only fitted | Fixed: playhead stays in place, Shift+Z toggles. |
| JKL shuttle | repeated L / J up to 64x, K+L / K+J one frame [EG20 p.53] | capped at 32x | Fixed: 64x. Opposite-key behaviour stays PAR-MED-2 (not documented). |
| Other M3-00c keys | Option-V paste attributes, D enable, Command-R retime controls, P cinema viewer, Command-/ loop, Shift+Up/Down markers, Option-X clear In/Out, Command-\ split, N snapping, Command-Shift-L linked selection, E extend edit, A / T / B tools [RM21 p.612 to p.1218] | same | Verified. |

Not checked against a running Resolve: composite modes on 0..1 inputs (M3-09) and the Ripple Delete
collision rule (PAR-EDT-2) are not settled by the manuals or existing captures and stay open.

Gate watch items seen during M3-PAR: `m2_12_vg_hw_003_300_frames_zero_copy_decode_and_encode` (passed in `15.96 s` with `--test-threads=1` and `6.88 s` in parallel) and `vg_med_002_seek_lookahead_vfr_and_pool` (passed in `117.95 s`); both are now covered by the `--test-threads=1` per-package runner and 600 s watchdog in `tools/ci.ps1`, and `media_seek.rs` reports both readers' `decode_backend` on mismatch.

---

## 8. Phase C Verification Update (2026-12-20, post `21ab483` / `5449524`)

- `--av-sync-test --seconds 60` (release, live audio device clock vs wall clock check `A3-07`):
  - `mode=device beeps=59 max_offset_ms=5.095 drift_ms_per_min=-0.3569 underruns=0 device_clock_ppm=-0.1 result=PASS`
- Release `umbra-core` (`92/92`), `interchange` (`1/1`), `umbra-ui` (`71/71`, incl. all 6 `.rhai` smoke scripts), `render_test` (`9/9` across NVIDIA DX12/Vulkan, Intel DX12/Vulkan, WARP DX12), and `--gui-smoke --offscreen --script tests/ui/edit_basic.rhai` (`RTX 5060 DX12`: `p50=0.658 ms`, `p95=0.796 ms`, `max=0.898 ms`, `script: edit_basic: ok`) all passed.
- AMD Radeon: **not certified for AMD hardware, no test unit (`ADR-0010`)**.
- Open UI integration items (`A3-01`..`A3-06`, `A3-11`, `A3-15`) keep their `TASKS.md` boxes unchecked (`R-01`).
