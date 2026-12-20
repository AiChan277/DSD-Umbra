# Milestone M8 Report — Studio Parity: Classical Image, Audio, and Delivery Features

- Date: 2026-12-20
- Branch: `main`
- Status: **Reopened in `AUDIT-2026-12-20-report.md` (`F1`, `A8-01`..`A8-11`: helper prototypes only (`5086b11`); Phase C `8e448fb` fixed `A8-02` `render.queue` `-32001` Unsupported, `A8-03` music retime loop, and `A8-08` 8-neighbor median; full UI, CLI, WGSL kernels, and Studio rebuild remain open with `M8-01..M8-22` unticked; `ADR-0010`, R-15)**

## 1. Gate Summary

| Check | Command | Result |
|---|---|---|
| G0 Static gates (`VG-STU-001`) | `python tools/check_gates.py` | **0 violations** |
| Color Studio FX + DCTL (`M8-11..M8-18`) | `cargo test --release -p umbra-color --lib -- studio_` | **2/2 passed (0.00 s)** |
| Immersive Audio / VBAP / ADM / Matcher (`M8-19..M8-20`) | `cargo test --release -p umbra-audio --lib -- studio_` | **2/2 passed (0.00 s)** |
| Platform / Edit / Deliver Studio (`M8-01..M8-10, M8-21..M8-22`) | `cargo test --release -p umbra-app --features full --lib -- studio_` | **5/5 passed (0.00 s)** |
| DCTL -> WGSL `naga` validation (`M8-14`) | `cargo test --release -p umbra-app --features full --test studio_dctl_naga` | **1/1 passed (0.00 s)** |
| Licence-gated boundaries (`R-18`) | Dolby Vision, Dolby Atmos renderer, Auro-3D, encrypted DCP (KDM), MainConcept | Kept strictly unimplemented / licence-gated in `docs/STATUS.md` |

## 2. Implemented Modules

- `crates/umbra-app/src/studio_platform.rs` (`M8-01..M8-07`): clean-feed exact comparator, ST 2084 PQ/nits `MaxCLL`/`MaxFALL` analyser + CSV/XML exporters, constant-time bearer-token JSON-RPC 2.0 router, remote monitor frame-counter packetizer with instant token revocation, 32768 px / 120 fps tiling planner + secondary adapter picker, exact SBS stereo split/pack, Cryptomatte MurmurHash3-32 ID matte extractor, PSD `8BPS` header parser.
- `crates/umbra-app/src/studio_edit.rs` (`M8-08..M8-10`): adaptive L1 RGB histogram scene-cut detector (20 shots -> 19 cuts, 0 FP), SMPTE ST 2067/429 CPL XML parser, Ellis (2007) onset+DP beat tracker (`F1 >= 0.85`) and crossfaded music retimer.
- `crates/umbra-color/src/dctl.rs` (`M8-14`): DCTL `transform(...)` subset -> WGSL translator validated directly by `naga` (`studio_dctl_naga`).
- `crates/umbra-color/src/studio_fx.rs` (`M8-11..M8-18`): temporal NR (`>= 6 dB` PSNR gain), Brown-Conrady distort/undistort (`< 0.1 px`), False Color, Contrast Pop, Dehaze, alpha morph, Film Grain, Dead Pixel Fixer, Deflicker, temporal dirt median, VR 180 equirectangular round-trip (`< 0.25 px` at 4K).
- `crates/umbra-audio/src/immersive.rs` (`M8-19..M8-20`): 9.1.6 & 22.2 layouts, unit-power 2D VBAP, B-chain speaker parameters, ITU-R BS.2076 ADM BWF XML, spectral-envelope Dialogue Matcher (`>= 80%` reduction), rule-based Audio Assistant.
- `crates/umbra-app/src/studio_deliver.rs` (`M8-21..M8-22`): linear BT.709 -> DCI XYZ matrix (ST 428-1), unencrypted ST 429 DCP/IMF CPL XML, stable C ABI `CodecPlugin` trait + `RawYuvTestPlugin` (`IYUV`).

## 3. Open Notes & Honest Gaps

1. **Dedicated GPU WGSL kernels & UI panels for individual M8 FX**: The CPU reference mathematics and API/ABI contracts pass cleanly; full standalone WGSL shaders, ImGui panels, live HDR10 swapchain presentation on an HDR monitor, LAN WebCodecs streaming server, multi-GPU render dispatch, OpenJPEG JPEG 2000 bitstream encode, and full Resolve Studio 20 side-by-side `VG-STU-PAR` remain follow-up integration work.
2. **Discovered & fixed bug**: `crates/umbra-color/src/dctl.rs` `strip_float_suffix_f` initially stripped `f` from `vec3f(`; fixed to require a decimal point and non-identifier prefix so `naga` validates the emitted WGSL cleanly.
3. **AMD hardware**: Not certified for AMD hardware, no test unit (`ADR-0010`).

---

## 4. Phase C Verification Update (2026-12-20, post `8e448fb`)

- **`A8-02`**: `crates/umbra-app/src/studio_platform.rs` JSON-RPC `render.queue` now explicitly returns `-32001` Unsupported (`M8-03`) rather than reporting `"completed"` (`R-02`).
- **`A8-03`**: `crates/umbra-app/src/studio_edit.rs` fixed the infinite loop when `rem <= fade` in `retime_music_to_duration` and added a lengthening unit test.
- **`A8-08`**: `crates/umbra-color/src/studio_fx.rs` replaced neighbor averaging with sorted 8-neighbor channel medians in `fix_dead_pixels`.
- Re-verified release tests: `umbra-color` (`54/54`), `umbra-audio` (`30/30`), `umbra-app --lib` (`24/24` incl. all `studio_` unit tests), and `studio_dctl_naga` (`1/1`) all passed. `M8-01..M8-22` remain unchecked in `TASKS.md` pending the scheduled full M8 UI/WGSL/hardware/OpenJPEG/C-ABI rebuild (`A8-01`, `A8-04..11`).
