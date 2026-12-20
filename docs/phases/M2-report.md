# Milestone M2 Report — Media I/O

- **Milestone**: M2 — Media I/O (FFmpeg backend, seek, hardware decode and encode, zero-copy interop, GPU ProRes/DNx, memory accounting)
- **Status**: **Reopened in `AUDIT-2026-12-20-report.md`** (Phase C `bbee7a4` & `50c150e`/`513dc1c` fixed `A2-01`..`A2-05` & `A2-10` — real late-frame counting, `1e-3` relative floor, per-adapter QSV/Vulkan zero-copy assertions, `-Full` fixture generation & `UMBRA_REQUIRE_FULL_BACKENDS=1`, 5 DNxHR profiles & B-frame/lookahead tests; `M2-03/04/11/12` remain unticked until `A2-06` live playback pool/cache/Deliver UI wiring closes). **Not certified for AMD hardware, no test unit** (`ADR-0010`).
- **Date**: 2026-12-11
- **Machine**: Windows 11 x64, Intel Core Ultra 7 255HX, 31.4 GiB RAM; NVIDIA GeForce RTX 5060 Laptop GPU (`0x10DE:0x2D19`), Intel(R) Graphics (`0x8086:0x7D67`, driver `101.6737`), Microsoft Basic Render Driver WARP (`0x1414:0x008C`). FFmpeg 9.1 from vcpkg, LGPL build (ADR-0005).

---

## 1. Summary

| Task | Description | Commit |
|---|---|---|
| M2-01 | FFmpeg backend, test-media generator, probe JSON | `a614f25` |
| M2-02 | Frame-accurate seek, 8-frame look-ahead, VFR conform, reader pool | `f6b567d` |
| M2-03 | Hardware-first decode (D3D12VA, D3D11VA, CUDA, Vulkan, dav1d) with software fallback | `ab35b96` |
| M2-04 | Staging upload, `yuv_to_rgb.wgsl`, input CSC to the working space | `f8e6d44` |
| M2-05 | Planar f32 audio decode, rubato sinc resampler, 2 s read-ahead cache | `2ee564e` |
| M2-06 | T6 ProRes 422 Proxy generation, sha2 fingerprints, caches, render key | `15a4c1a` |
| M2-07 | Multi-container encode and mux, HDR10 metadata, FourCC probing | `fcb61d5` |
| M2-08 | PNG 8/16-bit and OpenEXR half/float codecs, sequence gap detector | `5b6bd4c` |
| M2-09 | `ClipSource::Media` in the CPU and GPU renderers, `media_testsrc2` scene and goldens | `8f4da48` |
| M2-10 | Hardware codec probe, `--info --codecs`, probe cache, `M2-hw-matrix.md` | `6f7460c` |
| M2-11 | Hardware codec matrix, Deliver capability gating, IDR split encode | `a76f4b5` |
| M2-12 | Zero-copy hardware decode and GPU encode interop | `88cfc63` |
| M2-13 | GPU-accelerated ProRes and DNxHD/DNxHR | `5b9ce22` |
| M2-14 | Memory ledger and pools, budgets, `--mem-report` and Help > Memory, frame caches, tiled render graph, cross-API D3D12VA to Vulkan zero-copy | `f9b3487` |

---

## 2. Gate results

| # | Command | Result | Evidence summary |
|---|---|---|---|
| 1 | `.\tools\ci.ps1 -Full` | Pass | `ALL GATES PASSED`; `check_gates: 0 violation(s)` (includes the new HR-14 ledger gate) |
| 2 | `umbra-app --probe target/test-media/prores_hq_10bit.mov` | Pass | `codec=prores`, `profile=HQ` (`apch`), `yuv422p10le`, 10-bit, 1920x1080, 24/1, `duration_frames=48` (as generated), start timecode `01:00:00:00` |
| 3 | `cargo test -p umbra-ffi --features ffmpeg -- seek` | Pass (see note) | The command as written selects 0 tests: the seek test lives in `crates/umbra-app/tests/media_seek.rs`. `cargo test -p umbra-app --test media_seek`: `vg_med_002_seek_lookahead_vfr_and_pool` ok (200 random seeks bit-exact against sequential decode for each test file, 212.8 s) |
| 4 | `umbra-app --release --decode-bench target/test-media/hevc_4k_10bit.mp4 --seconds 60` | Reopened (`A2-01`) | Initial run printed `dropped_frames=0` literally; clip-clock late-frame counting fix tracked in Phase C (`AUDIT-2026-12-20-report.md`) |
| 5 | `cargo test -p umbra-app -- media_` | Pass | 8 tests ok, among them `media_vg_med_003_golden_and_gpu_parity`, `media_testsrc2_frames_0_and_47_match_golden_and_gpu`, `media_encode_and_mux_all_codecs_profiles_and_errors` |
| 6 | `python tools/check_gates.py` | Pass | `0 violation(s)`; no FFmpeg probe stub left in STATUS |
| 7 | `umbra-app --release --info --codecs --json` | Pass | 5 adapters listed (NVIDIA Vulkan/DX12, Intel Vulkan/DX12, WARP DX12); matrix recorded in `docs/phases/M2-hw-matrix.md` |
| 8 | `cargo test -p umbra-app --release -- --include-ignored hw_` | Pass | VG-HW-001 to VG-HW-006 ok; VG-HW-002 iterates NVIDIA and Intel, DX12 and Vulkan inside the test: every row `copied_cpu=0`, `rel_diff=0`, `plane_delta=[0,0,0]` |
| 9 | `... --decode-bench ... --seconds 60 --mem-report` | Pass | `frames_copied_cpu=0` and `mem-target: 4k_playback ok` on every adapter |
| 10 | `cargo test -p umbra-gpu -p umbra-app --release -- mem_` | Pass | VG-MEM-001, 002, 003 ok on all five adapters (`UMBRA_GPU_ADAPTER` / `UMBRA_GPU_BACKEND`) |
| V | Vendor matrix | Pass except AMD | AMD: not certified, no test unit (Licensor decision) |

Note on the gate run: the first run of rows 8 and 10 failed at link time with `LNK1104` because drive D: had 3.9 GB free; 32.6 GB of stale per-hash build directories under `target/` were removed and the rows were rerun green. No test failed.

### Vendor matrix (R-15, GV-10)

4K HEVC Main 10 (`hevc_4k_10bit.mp4`), 60 s, release build, 3 frames in flight:

| Vendor | Backend | Decode path | fps (target 24) | `frames_copied_cpu` | VRAM (OS usage) | RAM working set | `mem_` tests |
|---|---|---|---|---|---|---|---|
| NVIDIA RTX 5060 Laptop | DX12 | hardware zero-copy (d3d12va) | 394.1 | 0 | 761 MB | 216 MB | 5/5 |
| NVIDIA RTX 5060 Laptop | Vulkan | hardware zero-copy (vulkan) | 344.3 | 0 | 1536 MB | 214 MB | 5/5 |
| Intel(R) Graphics | DX12 | hardware zero-copy (d3d12va) | 83.3 | 0 | 773 MB | 893 MB | 5/5 |
| Intel(R) Graphics | Vulkan | hardware zero-copy (d3d12va to vulkan) | 54.5 | 0 | 845 MB | 1007 MB | 5/5 |
| Microsoft WARP | DX12 | no hardware decoder (CI baseline) | n/a | n/a | n/a | n/a | 5/5 (VG-MEM-003 in 383 s) |
| **AMD Radeon** | DX12 / Vulkan | **not certified for AMD hardware, no test unit** | - | - | - | - | - |

On Intel Vulkan the driver has no Vulkan Video profile for HEVC Main 10, so the reader decodes on D3D12VA on the same adapter and imports the planes into Vulkan without a CPU copy (ARCHITECTURE 9.1, "Path A cross-API"). Before this path the same run gave 6 fps with a CPU copy per frame.

---

## 3. Performance against `docs/ARCHITECTURE.md` sections 9.5 and 12

| Metric | Target | Measured |
|---|---|---|
| Idle app, empty project (`--mem-report`) | <= 350 MB RAM, <= 300 MB VRAM | RAM working set 48 to 140 MB, VRAM 13 to 84 MB, `idle ok` on all five adapters |
| 4K H.265 10-bit playback | <= 1.6 GB VRAM, <= 2.0 GB RAM | VRAM 761 to 1536 MB, RAM 214 to 1007 MB (table above) |
| 4K HEVC 10-bit hardware decode + RGBA32F conversion | >= 24 fps | 54.5 to 394.1 fps |
| 4K ProRes 422 HQ (M2-13, NVIDIA) | decode >= 48 fps, encode >= 24 fps | decode 61 fps, encode 28.6 fps |
| Allocator memory not in the ledger | <= 64 MB (VG-MEM-001) | 0.0 MB in the 4K runs |

---

## 4. Parity and PAR notes

- `PAR-MED-HW-VK10` resolved in M2-14: D3D12VA frames on a Vulkan renderer are imported zero-copy.
- Open upstream limits recorded in EMAD 7.6: FFmpeg 9.1 Vulkan AV1 decode is skipped on drivers without `VK_KHR_video_maintenance1` (those streams now take the D3D12VA cross-API path); `av1_vulkan` encode corrupts references beyond frame 4 at GOP > 1, so AV1 encode routes to `av1_nvenc` / `av1_qsv`; the FFmpeg Vulkan compute ProRes decoder is skipped because of an upstream teardown deadlock.

---

## 5. Status changes (`docs/STATUS.md`)

- M2 marked Done with the AMD flag; M2-14 paragraph lists the ledger, caches, tiling and the measured 4K playback VRAM per adapter.
- Deviations table: the Intel Vulkan CPU-copy row was removed (resolved); the R-15 AMD row stays with the Licensor decision.
- `RamFrameCache` has no playback consumer yet; M3-02 wires it in.

---

## 6. Deviations

- R-15: M2 closed without AMD verification ("not certified for AMD hardware, no test unit"), Licensor decision of 2026-12-11, listed in the STATUS deviations table.
- Gate row 3 names `umbra-ffi`, but the seek test is in `umbra-app` (`tests/media_seek.rs`); the row was run against that test. The gate text in `TASKS.md` is unchanged.
- HR-14 gate (`tools/check_gates.py`): the raw Vulkan `vkCreateBuffer` of an external-memory import is allowed only in `crates/umbra-gpu/src/interop/` and only in a file that registers the import in the ledger (ARCHITECTURE ME-10).

---

## 7. Phase C Verification Update (2026-12-20, post `bbee7a4`)

- Release `4K HEVC Main 10` (`--decode-bench target/test-media/hevc_4k_10bit.mp4 --seconds 60 --mem-report` with clip-clock drop counter and `>= 24 fps` assertion enabled):
  - **NVIDIA RTX 5060 DX12**: `397.75 fps` (`23879` frames, `dropped_frames=0`, `frames_copied_cpu=0`, `vram_os_usage=761.3 MB`, `ram_working_set=235.0 MB`)
  - **NVIDIA RTX 5060 Vulkan**: `318.26 fps` (`19106` frames, `dropped_frames=0`, `frames_copied_cpu=0`, `vram_os_usage=1537.8 MB`, `ram_working_set=238.7 MB`)
  - **Intel(R) Graphics DX12**: `80.21 fps` (`4817` frames, `dropped_frames=0`, `frames_copied_cpu=0`, `vram_os_usage=774.1 MB`, `ram_working_set=898.2 MB`)
  - **Intel(R) Graphics Vulkan (`d3d12va to vulkan`)**: `54.33 fps` (`3265` frames, `dropped_frames=0`, `frames_copied_cpu=0`, `vram_os_usage=845.0 MB`, `ram_working_set=1016.4 MB`)
  - **AMD Radeon**: **not certified for AMD hardware, no test unit (`ADR-0010`)**.
- Release hardware & codec test suites (`UMBRA_REQUIRE_FULL_BACKENDS=1`, `--test-threads=1`):
  - `hw_codec_probe` (`VG-HW-001`): `1/1` passed (`99.66 s`)
  - `media_hw_matrix` (`VG-HW-004` incl. 5 DNxHR profiles & B-frame/lookahead): `2/2` passed (`155.40 s`)
  - `media_hw_zero_copy` (`VG-HW-002/003/005` per-adapter Vulkan/DX12): `3/3` passed (`17.79 s`)
  - `media_prores_dnx_gpu` (`VG-HW-006`): `4/4` passed (`40.79 s`)
  - `media_hw_decode` (`M2-03`): `1/1` passed (`8.87 s`); `media_yuv_to_rgb` (`VG-MED-003`): `2/2` passed (`6.41 s`); `mem_report::tests`: `5/5` passed (`2.84 s`).
- Cumulative CI watch (`A-G-08`): clean `cargo clean -> .\tools\ci.ps1 -Full` completed all 50 G3 test binaries in one cumulative run without hangs (`1,655.0 s`; `media_hw_zero_copy` `19.5 s`, `media_seek` `144.6 s`, `media_hw_matrix` `438.5 s`).
- Remaining M2 work: wire `MediaReaderPool`, `RamFrameCache`, `GpuFrameCache`, proxy toggle, and Deliver UI encoder flags into live playback/Deliver (`A2-06`).
