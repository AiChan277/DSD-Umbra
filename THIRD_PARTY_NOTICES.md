# Third-Party Notices

DSD Umbra adapts selected permissive modules under the policy in `docs/REFERENCES.md` section 2.
The adapted files retain an origin header, and the required upstream notices are carried here.

## FilmCraft (`storytold/filmcraft`)

- Repository: https://github.com/storytold/filmcraft
- Commit: `ec446e4e42a601818c766c46b484a215b1394601`
- Licence: MIT OR Apache-2.0
- Adapted files:
  - `crates/gpu/src/adapter.rs` -> `crates/umbra-gpu/src/device.rs` (Intel Gen 9 to Gen 11 Vulkan
    workaround device-id table and duplicate driver-entry tie-breaker)
- Upstream notice excerpt (`NOTICE`):
  > FilmCraft
  > Copyright (c) 2026 ArtCraft Team and the FilmCraft contributors.
  > Licensed under the MIT License or the Apache License, Version 2.0, at your option
  > (LICENSE-MIT, LICENSE-APACHE).
  > The ArtCraft name, wordmark and logos in docs/brand/ are trademarks of the ArtCraft Team.

## craft-libs (`storytold/craft-libs`)

- Repository: https://github.com/storytold/craft-libs
- Commit: `f9bc79a98c309c908380f4b75015384ba6ccc324`
- Licence: MIT OR Apache-2.0
- Adapted files:
  - `crates/video/src/prores/` (`mod.rs`, `bits.rs`, `header.rs`, `tables.rs`, `dct.rs`,
    `decode.rs`, `encode.rs`) -> `crates/umbra-app/src/codec/prores/` & `crates/umbra-app/src/codec/dct.rs`
    (clean-room SMPTE RDD 36 ProRes CPU twins and T4 entropy/header split pipeline)
  - `crates/video/src/dnx/` (`mod.rs`, `bits.rs`, `header.rs`, `tables.rs`, `spec_tables.rs`,
    `dct.rs`, `decode.rs`, `encode.rs`) -> `crates/umbra-app/src/codec/dnx/` &
    `crates/umbra-app/src/codec/dct.rs` (clean-room SMPTE ST 2019-1 VC-3 DNxHD/DNxHR CPU twins
    and T4 entropy/header split pipeline)
- Upstream notice excerpt (`NOTICE`):
  > craft-libs
  > Copyright (c) 2026 ArtCraft Team and the craft-libs contributors.
  > Licensed under the MIT License or the Apache License, Version 2.0, at your option
  > (LICENSE-MIT, LICENSE-APACHE).

## Native Dynamic Libraries (M7-18, ADR-0005)

All native libraries shipped beside `umbra-app.exe` are dynamically linked or permissively licensed.
The exact dependency list and versions are pinned in `docs/dependencies_allowlist.toml` and `vcpkg.json`.

- **FFmpeg** (`avformat`, `avcodec`, `avutil`, `swscale`, `swresample`, `avfilter`, `avdevice`):
  - Licence: **LGPL-2.1-or-later** (dynamic DLL linking — users may replace these DLLs freely).
  - Configured **without** `--enable-gpl` and **without** `--enable-nonfree` (verified in `tests/cpp/test_backends.cpp` and `umbra-app --info`).
  - Written source offer: complete corresponding FFmpeg source code and build configuration line are available upon request from the Licensor (`ramzyhaidar20@gmail.com`) and match the upstream release built by vcpkg (`vcpkg.json`).
  - Exact runtime configure line on any build is printed by `umbra-app --info`.
- **OpenColorIO** (`OpenColorIO.dll`): BSD-3-Clause.
- **Assimp** (`assimp-vc143-mt.dll`): BSD-3-Clause.
- **ozz-animation** (`ozz_animation.dll`, `ozz_animation_offline.dll`, `ozz_base.dll`): MIT.
- **OpenH264** (via FFmpeg): BSD-2-Clause.
- **SVT-AV1** (via FFmpeg): BSD-3-Clause-Clear.
- **dav1d** (via FFmpeg): BSD-2-Clause.
- **nv-codec-headers / amf-headers / libvpl**: MIT.

## Bundled Fonts (`assets/fonts/`)

- **Open Sans** and **Noto Sans JP**: SIL Open Font License 1.1 (`OFL.txt` distributed alongside the fonts in `assets/fonts/`).

## Neural Model Weights (ADR-0008)

- **No neural model weights are bundled** with the installer or portable archive. Models are downloaded on demand only after explicit user consent and SHA-256 verification.
