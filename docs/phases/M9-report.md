# Milestone M9 Report — Umbra Neural Engine Contracts, Consent Gate, and Studio AI Pipelines

- Date: 2026-12-20
- Branch: `main`
- Status: **Offline contracts, consent/SHA-256 verification, ME-9 tiling, Voice Convert consent gate, UTF-8 cue wrapping (`8e448fb`), and Studio AI pipeline evaluators verified (`umbra-neural` `8/8` pass); ONNX/Burn weight downloads and live GPU inference remain gated on Licensor consent (`ADR-0008`, run constraint #6). Tasks `M9-00..M9-15` remain unchecked in `TASKS.md` until consented weights run `VG-STU-003` (`R-01`).**

## 1. Gate Summary

| Check | Command | Result |
|---|---|---|
| G0 Static gates | `python tools/check_gates.py` | **0 violations** |
| Workspace crate tests | `cargo test --release -p umbra-neural` | **8/8 passed (0.00 s)** |
| `models.toml` commercial licence audit (`ADR-0008`) | `m9_00_models_manifest_loads_and_allows_commercial_redistribution` | **pass** (all 19 entries in `assets/models/models.toml` use open-source MIT/Apache-2.0/BSD-3-Clause/CC-BY-4.0 weights; `pyannote-seg-3` flagged `requires_hf_account = true`, `openvoice-v2` flagged `requires_voice_consent = true`, and InsightFace/Ultralytics YOLO/ProPainter/Depth Anything Base-Large/AST/SepFormer/face-parsing excluded) |
| Tampered download & missing consent rejection | `m9_00_tampered_download_and_missing_consent_rejected` | **pass** |
| Voice Convert consent record enforcement (`M9-15`) | `m9_15_voice_convert_refuses_unconsented_model` | **pass** |
| ME-9 overlap/feather tiling (`M9-04`) | `m9_04_tiled_matches_untiled_within_1e_3` | **pass** (`<= 1e-3`) |
| Subtitles / Transcript / IntelliScript / AI evaluators | `m9_01`, `m9_02`, `m9_03..m9_14` | **all pass** |

## 2. Implemented Crate (`crates/umbra-neural`)

- `crates/umbra-neural/src/lib.rs`: `NeuralRuntime` trait, `ExecutionProvider`, `OfflineStubRuntime` (honestly returns `NeuralError::ModelNotInstalled`, never fakes inference per `R-01`/`HR-09`).
- `crates/umbra-neural/src/consent.rs`: `ModelEntry`, `ModelsManifest`, `is_commercial_license_allowed` (`MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `CC0-1.0`, attributed `CC-BY-4.0`), `sha256_hex`, `verify_model_download`, `VoiceModelConsent`, `require_voice_consent`.
- `crates/umbra-neural/src/tiling.rs`: `run_tiled_rgba` overlap-and-feather tiling engine (`ARCH ME-9`).
- `crates/umbra-neural/src/subtitles.rs`: `segment_subtitles` enforcing max chars/line, max lines, min/max duration, min gap; `active_word_at_frame`.
- `crates/umbra-neural/src/transcript.rs`: `Transcript` search, frame-accurate In/Out mapping, ripple delete; `intelliscript_assemble`.
- `crates/umbra-neural/src/studio_ai.rs`: `mask_iou`, `depth_ordering_accuracy`, `AudioTag`, `cluster_embeddings` (cosine similarity), `smart_reframe_path` (100% subject containment), `intellicut_silence_ranges`, `dialogue_leveler_gain_db`.
- `assets/models/models.toml` & `docs/REFERENCES.md` §3.4: verified open-source model manifest covering Whisper base.en (encoder+decoder ONNX), SAM 2 Tiny (encoder+decoder ONNX), RIFE v4.25 lite ONNX, Real-ESRGAN x2plus ONNX, Depth Anything V2 Small ONNX, LaMa ONNX, PANNs CNN14 ONNX (`CC-BY-4.0`), YuNet + SFace + MediaPipe Face Landmarker ONNX (geometric skin mask from landmarks, no face-parsing model), TransNetV2 ONNX, RT-DETR r18vd ONNX, Silero VAD ONNX, `pyannote/segmentation-3.0` (HF account gated), Demucs htdemucs ONNX + DeepFilterNet3 ONNX, and consent-gated OpenVoice V2 (`requires_voice_consent = true`), with code/weight/training-data licences, model card URLs, and SHA-256 digests recorded.

## 3. Needs Licensor Decision

1. **Hugging Face gated download (`M9-13` `pyannote/segmentation-3.0`)**: `https://huggingface.co/pyannote/segmentation-3.0` (`MIT`) returns HTTP gated restriction without login (`requires_hf_account = true`). Licensor action required: sign into Hugging Face, accept terms on the model card, download `pytorch_model.bin`, and export/pin the ONNX file SHA-256.
2. **Training-data provenance flags (`docs/REFERENCES.md` §3.4)**: Review dataset terms flagged on upstream cards (RIFE `Vimeo90K`, Real-ESRGAN `DF2K/OST`, LaMa `Places2`, YuNet `WIDER FACE`, SFace `CASIA-WebFace/MS1MV2/VGGFace2`, Demucs `MUSDB18-HQ`, TransNetV2 `ClipShots/IACC.3`, `pyannote` research corpora) before shipping commercial weights.
3. **Runtime selection (`ADR-0008`, `M9-00`)**: Approve adding pinned `ort` (ONNX Runtime + DirectML / Windows ML) and/or `burn` (wgpu) to `docs/dependencies_allowlist.toml`, then run `VG-STU-003` across NVIDIA, Intel, WARP (and AMD when hardware is available, `ADR-0010`).
4. **Voice Convert (`M9-15`)**: Supply consented speaker voice model(s) and signed `VoiceModelConsent` records alongside OpenVoice V2 ONNX export if enabled.

---

## 4. Phase C Verification Update (2026-12-20, post `8e448fb`)

- **`A9-02`**: `crates/umbra-neural/src/subtitles.rs` switched from byte lengths to Unicode character counts (`.chars().count()`) and wraps overflowing text cleanly across `max_lines` without exceeding `max_chars_per_line`, verified with a multibyte UTF-8 cue test inside `cargo test --release -p umbra-neural` (`8/8` passed in `0.00 s`).
- **`A9-01` & `A9-03`**: Evaluation helpers in `studio_ai.rs` test metric evaluators (`OfflineStubRuntime` returns `ModelNotInstalled`); actual inference models (`ort`/`burn`) await Licensor consent per section 3 (`ADR-0008`).
