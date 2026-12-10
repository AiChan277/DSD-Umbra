# DSD Umbra Implementation Status (`HR-09`)

Updated with every task that changes what works. Every entry point that is not implemented yet returns
`Status::Unsupported` (C++ and the cxx bridge), `RenderError::Unsupported` (CPU reference renderer) or
CLI exit code `3` (`EXIT_UNSUPPORTED`), with a message that names the owning task. It never returns a
wrong result. `tools/check_gates.py` fails if a source file containing `Status::Unsupported` or
`EXIT_UNSUPPORTED` is not listed in the Open Stubs table below.

## Milestone Progress

- **M1 — Foundation (workspace, native build, core model, shader library, CPU reference, GUI shell)**: In progress.
  - Done (M1-01 to M1-06): Cargo workspace with lints; CMake + cxx bridge with the `.cube` LUT parser
    and tetrahedral evaluator; `umbra-core` data model, time and timecode, Bezier keyframes, undo
    stack and RON `.umbra` I/O; colour, stage and audio CPU reference math; 28 WGSL shaders validated
    by naga 30; CPU reference renderer and `umbra-app --render-test` with golden images; command
    registry, keymap presets, themes and workspace presets (data and tests).
  - Open: M1-07 (wgpu device, RGBA32F pool, render graph, GPU render-test backend) to M1-12 (GUI shell,
    docking, tear-off, page switcher, command dispatch, workspace restore, viewer).
- **M2 — Media I/O**: Not started.
- **M3 — Edit page and playback**: Not started.
- **M4 — Color page primaries, node graph, LUTs, scopes**: Not started (CPU reference for transfer
  functions, gamuts and Primaries already exists).
- **M5 — Color page secondaries and grade management**: Not started.
- **M6 — Stage page 2.5D, optics, atmosphere, keying**: Not started (CPU reference for optics, lens,
  atmosphere and noise already exists).
- **M7 — Rigging, Flattened 3D, Audio page, Deliver, hot reload, scripting**: Not started (CPU
  reference for biquads, dynamics curves and loudness constants already exists).
- **M8 — Studio parity, classical features**: Not started.
- **M9 — Studio parity, Neural Engine features**: Not started.

Test hardware (R-15): NVIDIA GeForce RTX 5060 Laptop GPU and Intel integrated graphics are available
on the developer laptop. **No AMD GPU is available yet**: AMD rows of every vendor-matrix gate are
"pending hardware" until the Licensor provides an RDNA 2 or newer GPU (discrete or Radeon 680M/780M).

Gate results per milestone are recorded in `docs/phases/M<n>-report.md` (HR-12).

## Open Stubs (`Unsupported`)

| Symbol / Subsystem | File | Current Behaviour | Owning Task |
|---|---|---|---|
| GUI shell | `crates/umbra-app/src/main.rs` | running without a headless flag prints "GUI shell not available yet" and exits `3` | M1-09 |
| `--render-test --backend gpu` | `crates/umbra-app/src/main.rs` | prints "gpu backend not available yet" and exits `3` | M1-07 |
| CPU reference: text generator | `crates/umbra-app/src/render_ref.rs` | `RenderError::Unsupported("text generator (M3-12)")`, exit `3` | M3-12 |
| CPU reference: output spaces other than Rec.709 Gamma 2.4 and sRGB | `crates/umbra-app/src/render_ref.rs` | `RenderError::Unsupported("output space ... (M4-02)")` | M4-02 |
| CPU reference: ACEScct colour science | `crates/umbra-app/src/render_ref.rs` | `RenderError::Unsupported("ACEScct project (M4-02)")` | M4-02 |
| CPU reference: composite modes other than Normal | `crates/umbra-app/src/render_ref.rs` | `RenderError::Unsupported("composite mode ... (M3-09)")` | M3-09 |
| CPU reference: media, compound, Stage, adjustment sources | `crates/umbra-app/src/render_ref.rs` | `RenderError::Unsupported("non-generator clip source (M2/M3)")` | M2-09, M3-07, M6-09 |
| `umbra::media::probe` (without `UMBRA_WITH_FFMPEG`) | `cpp/media_io/src/media_io.cpp` | `Status::Unsupported` naming the CMake option; `backend_info().ffmpeg_enabled == false` | M2-01 |
| `umbra::ocio::ocio_load` (without `UMBRA_WITH_OCIO`) | `cpp/color_ocio/src/ocio_backend.cpp` | `Status::Unsupported` naming the CMake option | M4-01 |
| `umbra::model3d::import_model` | `cpp/model_3d/src/model_3d.cpp` | always `Status::Unsupported` (import not implemented even when Assimp is enabled) | M7-10 |
| Bridge mapping of `Status::Unsupported` | `crates/umbra-ffi/src/lib.rs` | maps native status `1` to `Status::Unsupported` in `FfiError::Native` (behaviour, not a stub; listed because it carries the status) | n/a |
| Bridge test of compiled-out backends | `crates/umbra-ffi/tests/bridge.rs` | asserts that `probe_media` reports `Unsupported` when FFmpeg is off | n/a (test) |
| Native test of compiled-out backends | `tests/cpp/test_backends.cpp` | asserts `Unsupported` for compiled-out backends | n/a (test) |
| Status enum | `cpp/common/include/umbra/status.hpp` | defines `Status::Unsupported` | n/a |

## Optional runtime features

| Feature | Condition | Behaviour when absent |
|---|---|---|
| Hardware decode | FFmpeg built with the platform hwaccel and a capable GPU | software decode (Path B) with a notice in the clip attributes (M2-03, M2-12) |
| Hardware HEVC / AV1 encode | NVENC, AMF, QSV or Media Foundation encoder available | the Deliver job fails with a message naming the missing encoder (no silent codec change) |
| GPU timestamp queries | adapter supports `TIMESTAMP_QUERY` | performance overlays show "n/a"; gates that need timings run on the reference machine only |

## Licence-gated features (UMBRA-SPEC-STUDIO section 2)

Not implemented until the Licensor holds the licence; the UI states that the feature is unavailable.

| Feature | Licence holder |
|---|---|
| Dolby Vision analysis and trims | Dolby Laboratories |
| Dolby Atmos renderer and object authoring | Dolby Laboratories |
| Auro-3D renderer | Auro Technologies |
| Encrypted DCP (KDM) | certified DCP tooling vendor |
| MainConcept codecs | MainConcept |
| Blackmagic RAW, RED R3D, ARRIRAW SDK decoding | Blackmagic Design, RED, ARRI (SDK terms to be reviewed) |

## Deviations from the specs

None recorded. Any deviation found during implementation is recorded here with the spec section, the
reason and the ADR or PAR task that resolves it.
