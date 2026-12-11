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
