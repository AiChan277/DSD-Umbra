# ADR-0004: Umbra Wide Gamut and Umbra Intermediate Equal DaVinci Wide Gamut and DaVinci Intermediate

- **Status**: Accepted
- **Date**: 2026-12-10
- **Spec Reference**: `UMBRA-SPEC-COLOR` sections 1, 3.2, 3.3, 4.1; [DWG-DI]

## Context

Umbra's Color page reproduces the Resolve Color page. Resolve's colour-managed default timeline space
is DaVinci Wide Gamut with the DaVinci Intermediate encoding; all Resolve grading defaults (wheel
response, Pivot 0.435, Log ranges) are tuned for it. Blackmagic published the primaries, matrices and
the complete OETF/EOTF with constants in an information note [DWG-DI], which allows an exact
reimplementation. Designing a new working space would make every default and every parity test
diverge from Resolve.

## Decision

- **Umbra Wide Gamut (UWG)** is defined by exactly the DaVinci Wide Gamut chromaticities: R (0.8000,
  0.3130), G (0.1682, 0.9877), B (0.0790, -0.1155), white D65 (0.3127, 0.3290).
- **Umbra Intermediate** is exactly the DaVinci Intermediate OETF with A = 0.0075, B = 7.0,
  C = 0.07329248, M = 10.44426855, LIN_CUT = 0.00262409, LOG_CUT = 0.02740668.
- Umbra uses its own names in its UI and docs (product identity) and writes the industry names
  "DaVinci Wide Gamut" / "DaVinci Intermediate" into interchange metadata (EXR, OCIO aliases) so other
  tools recognise the encoding.
- Constants exist in `crates/umbra-color/src/transfer.rs`, `gamut.rs` and
  `shaders/common/color.wgsl` and are checked against the published matrix (1e-6) and the grey check
  value 0.336043.

## Consequences

- Umbra projects interchange with Resolve projects graded in DWG/DI without conversion.
- Defaults copied from Resolve behave the same, which is the precondition for the PAR tasks.
- Naming a third-party colour space requires care: Umbra never claims to be Blackmagic software; the
  names appear only to identify an encoding.
