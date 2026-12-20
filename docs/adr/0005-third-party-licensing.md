# ADR-0005: Third-Party Licensing and the GPL Boundary

- **Status**: Accepted
- **Date**: 2026-12-10
- **Spec Reference**: `UMBRA-REF-001` section 2; `docs/dependencies_allowlist.toml`; HR-10

## Context

DSD Umbra is distributed under the DSD Umbra Source-Available, No-Derivatives, No-AI License, which is
not compatible with the GPL. Much open-source video software is GPL (Olive, Natron, Kdenlive, Shotcut,
Blender, Gyroflow), FFmpeg becomes GPL when built with `--enable-gpl` (for example with libx264 or
libx265), and some animation runtimes are proprietary (Spine, Live2D).

## Decision

1. Dependencies are limited to `docs/dependencies_allowlist.toml`: permissive licences (MIT,
   Apache-2.0, BSD including test-only BSD-1-Clause for `assert_no_alloc`, Zlib, ISC, CC0, MPL-2.0
   file-level) and LGPL **only** for dynamically linked, unmodified libraries.
2. **FFmpeg** is built LGPL: without `--enable-gpl` and `--enable-nonfree`, dynamically linked, with
   only LGPL-compatible components. **libx264 and libx265 are forbidden.** H.264/HEVC/AV1 encode use
   hardware encoders (NVENC, AMF, QSV, Media Foundation) and permissive software fallbacks (OpenH264
   BSD-2-Clause, SVT-AV1 BSD-3-Clause-Clear). The vcpkg manifest selects only these features.
3. GPL, AGPL and LGPL **source** is never copied or translated into the repository. Those projects
   are study-only (`docs/REFERENCES.md` section 3.2).
4. Permissive code that is adapted carries a header with origin, version and licence and is listed in
   `THIRD_PARTY_NOTICES.md`.
5. `cargo deny check licenses bans sources` (`deny.toml`) enforces the crate licence list and
   workspace ban rules locally and in CI (`A-L-04`, `A-L-05`); a new licence requires an ADR.
6. Copyrighted reference documents are not committed (`docs/reference/_external/` is gitignored,
   hashes are pinned in `MANIFEST.toml`).

## Consequences

- No software H.264 encoder of x264 quality is available; users without a hardware encoder get
  OpenH264 quality for H.264 and must use ProRes/DNxHR for masters, which is the professional norm.
- Distributing FFmpeg DLLs requires shipping the LGPL text, the FFmpeg configure line and a way to
  replace the DLLs (they are separate files next to the executable).
- Reviewers check every new dependency against the allowlist before merging (HR-10).
