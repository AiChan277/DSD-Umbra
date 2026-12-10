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
