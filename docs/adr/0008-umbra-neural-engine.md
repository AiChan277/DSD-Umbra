# ADR-0008: Umbra Neural Engine (Studio AI Features)

- **Status**: Accepted, runtime choice finalised by spike task M9-00
- **Date**: 2026-12-11
- **Spec Reference**: `UMBRA-SPEC-STUDIO` sections 1 and 3; `UMBRA-ARCH-001` rule ME-9

## Context

About a third of the DaVinci Resolve Studio features (Magic Mask, Depth Map, Super Scale, Voice
Isolation, transcription, Smart Reframe, Object Removal, face features, IntelliCut and others) are
driven by neural networks. Umbra must provide them on NVIDIA, AMD and Intel GPUs, within the memory
budget, with models whose licences allow redistribution in a commercial product.

Microsoft has moved new development from DirectML to Windows ML, which runs ONNX Runtime and picks a
vendor execution provider per machine (NVIDIA TensorRT for RTX, Intel OpenVINO, AMD providers), with
DirectML and CPU as the general fallbacks. A pure-Rust alternative (Burn with its wgpu backend) could
share Umbra's wgpu device and textures without copies.

## Decision

1. Models are stored as ONNX. The runtime interface is a Rust trait `NeuralRuntime` in a new crate
   `umbra-neural` with two implementations evaluated in M9-00: (a) ONNX Runtime through the `ort`
   crate with Windows ML / DirectML / vendor execution providers and the CPU provider; (b) Burn on
   the wgpu backend. The spike measures correctness against the CPU provider, speed and peak memory
   on the three vendors for three representative models (segmentation, depth, speech recognition)
   and records the choice in this ADR. The CPU provider stays as the reference oracle in both cases.
2. Models are not committed. `assets/models/models.toml` lists, per model, the download URL, SHA-256,
   size, licence of code and of weights, input sizes and the tile overlap. Models are downloaded on
   first use (with the user's consent in the UI) into the user data folder and verified.
3. A model is admitted only when it is open-source and its code **and** weights licences permit
   commercial redistribution (`MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `CC0-1.0`, and
   `CC-BY-4.0` when attributed per `THIRD_PARTY_NOTICES.md`); non-commercial or research-only weights
   are rejected even if the code is permissive. Forbidden: InsightFace, Ultralytics YOLO, ProPainter,
   Depth Anything Base/Large, separate face-parsing models, AST, SepFormer-WHAMR. Training-data
   licence provenance and full SHA-256 / model-card URLs are recorded in `docs/REFERENCES.md` §3.4
   and `assets/models/models.toml`.
4. Inference respects ME-9: tiles with overlap and feathered blending, lazy load, unload after the
   job, results cached per clip and parameters in the project's cache folder.
5. Voice conversion ships only with voice models created with the documented consent of the voice
   owner; there is no feature to clone an arbitrary third-party voice.

## Consequences

- One new crate (`umbra-neural`) and one new allowlisted dependency family (`ort` or `burn`).
- Neural features depend on GPU speed; integrated GPUs get a quality/speed selector and run
  analysis in the background (T6) with progress, never on the playback thread.
- Results can differ slightly between execution providers; tolerances are recorded per model
  (VG-STU-003) and analysis results are cached so a project re-opened on another machine shows the
  same masks.
