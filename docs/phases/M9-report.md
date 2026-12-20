# Milestone M9 Report — Umbra Neural Engine Contracts, Consent Gate, and Studio AI Pipelines

- Date: 2026-12-20
- Branch: `main`
- Status: **Offline contracts, consent/SHA-256 verification, ME-9 tiling, Voice Convert consent gate, UTF-8 cue wrapping (`8e448fb`), and Studio AI pipeline evaluators verified (`umbra-neural` `8/8` pass); ONNX/Burn weight downloads and live GPU inference remain gated on Licensor consent (`ADR-0008`, run constraint #6). Tasks `M9-00..M9-15` remain unchecked in `TASKS.md` until consented weights run `VG-STU-003` (`R-01`).**

## 1. Gate Summary

| Check | Command | Result |
|---|---|---|
| G0 Static gates | `python tools/check_gates.py` | **0 violations** |
| Workspace crate tests | `cargo test --release -p umbra-neural` | **8/8 passed (0.00 s)** |
| `models.toml` commercial licence audit (`ADR-0008`) | `m9_00_models_manifest_loads_and_allows_commercial_redistribution` | **pass** (all 6 entries MIT / Apache-2.0 / BSD-3-Clause; Depth Anything V2 Base/Large excluded) |
| Tampered download & missing consent rejection | `m9_00_tampered_download_and_missing_consent_rejected` | **pass** |
| Voice Convert consent record enforcement (`M9-15`) | `m9_15_voice_convert_refuses_unconsented_model` | **pass** |
| ME-9 overlap/feather tiling (`M9-04`) | `m9_04_tiled_matches_untiled_within_1e_3` | **pass** (`<= 1e-3`) |
| Subtitles / Transcript / IntelliScript / AI evaluators | `m9_01`, `m9_02`, `m9_03..m9_14` | **all pass** |

## 2. Implemented Crate (`crates/umbra-neural`)

- `crates/umbra-neural/src/lib.rs`: `NeuralRuntime` trait, `ExecutionProvider`, `OfflineStubRuntime` (honestly returns `NeuralError::ModelNotInstalled`, never fakes inference per `R-01`/`HR-09`).
- `crates/umbra-neural/src/consent.rs`: `ModelEntry`, `ModelsManifest`, `is_commercial_license_allowed`, `sha256_hex`, `verify_model_download`, `VoiceModelConsent`, `require_voice_consent`.
- `crates/umbra-neural/src/tiling.rs`: `run_tiled_rgba` overlap-and-feather tiling engine (`ARCH ME-9`).
- `crates/umbra-neural/src/subtitles.rs`: `segment_subtitles` enforcing max chars/line, max lines, min/max duration, min gap; `active_word_at_frame`.
- `crates/umbra-neural/src/transcript.rs`: `Transcript` search, frame-accurate In/Out mapping, ripple delete; `intelliscript_assemble`.
- `crates/umbra-neural/src/studio_ai.rs`: `mask_iou`, `depth_ordering_accuracy`, `AudioTag`, `cluster_embeddings` (cosine similarity), `smart_reframe_path` (100% subject containment), `intellicut_silence_ranges`, `dialogue_leveler_gain_db`.
- `assets/models/models.toml`: declarative manifest (zero weights committed; SHA-256 placeholders marked `VERIFY_AT_CONSENT_DOWNLOAD`).

## 3. Needs Licensor Decision

1. **Runtime selection (`ADR-0008`, `M9-00`)**: approve adding pinned `ort` (ONNX Runtime + DirectML / Windows ML) and/or `burn` (wgpu) to `docs/dependencies_allowlist.toml`.
2. **Model weight download & consent**: authorize downloading each commercially licensed model, pin exact SHA-256 digests in `assets/models/models.toml`, and run `VG-STU-003` across NVIDIA, Intel, WARP (and AMD when hardware is available, `ADR-0010`).
3. **Voice Convert (`M9-15`)**: supply consented speaker voice model(s) and signed consent-document SHA-256 records if Voice Convert should ship enabled.

---

## 4. Phase C Verification Update (2026-12-20, post `8e448fb`)

- **`A9-02`**: `crates/umbra-neural/src/subtitles.rs` switched from byte lengths to Unicode character counts (`.chars().count()`) and wraps overflowing text cleanly across `max_lines` without exceeding `max_chars_per_line`, verified with a multibyte UTF-8 cue test inside `cargo test --release -p umbra-neural` (`8/8` passed in `0.00 s`).
- **`A9-01` & `A9-03`**: Evaluation helpers in `studio_ai.rs` test metric evaluators (`OfflineStubRuntime` returns `ModelNotInstalled`); actual inference models (`ort`/`burn`) await Licensor consent per section 3 (`ADR-0008`).
