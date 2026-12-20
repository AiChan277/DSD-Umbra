# Third-Party Notices

DSD Umbra adapts selected permissive modules under the policy in `docs/REFERENCES.md` section 2.
The adapted files retain an origin header, and the required upstream notices are carried here.
When packaged with `tools/package_windows.ps1`, `dist/latest/licenses/` includes the verbatim
upstream copyright/licence texts for all native vcpkg ports (`vcpkg/`), the FFmpeg LGPLv2.1 notice
(`COPYING.LGPLv2.1.txt`), the exact FFmpeg configure line (`ffmpeg-configure.txt`), and the full
locked Rust dependency inventory (`rust-crates-notices.txt`).

## 1. Adapted Permissive Code Modules

### FilmCraft (`storytold/filmcraft`)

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

### craft-libs (`storytold/craft-libs`)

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

## 2. Native Dynamic and Linked Libraries (M7-18, ADR-0005)

All native libraries shipped beside `umbra-app.exe` are dynamically linked or permissively licensed.
Packaging ships only the runtime DLLs reachable in the static PE import tree of `umbra-app.exe`
(plus `licenses/vcpkg/*.txt` and `licenses/ffmpeg-configure.txt`).

### FFmpeg (LGPL-2.1-or-later)

- DLLs shipped: `avcodec-63.dll`, `avformat-63.dll`, `avutil-61.dll`, `swresample-7.dll`,
  `swscale-10.dll`.
- Configured **without** `--enable-gpl` and **without** `--enable-nonfree` (enforced by
  `tests/cpp/test_backends.cpp`, `umbra-app --info`, and `tools/collect_notices.py`).
- Standard vcpkg LGPL configure profile (exact build flags are written to `BUILD-INFO.txt` and
  `licenses/ffmpeg-configure.txt` on every package and printed by `umbra-app --info`):
  dynamic libraries, `--enable-nvenc --enable-nvdec --enable-amf --enable-libvpl --enable-vulkan
  --enable-d3d11va --enable-d3d12va --enable-libdav1d --enable-libopenh264 --enable-libsvtav1
  --enable-libopus --enable-libvpx`, no `--enable-gpl`, no `--enable-nonfree`.
- Dynamic linking replacement & written source offer: users may replace the FFmpeg DLLs beside
  `umbra-app.exe`. Complete corresponding FFmpeg source code and exact configuration flags are
  available upon request from the Licensor (`ramzyhaidar20@gmail.com`) and match the upstream release
  pinned in `vcpkg.json` and `vcpkg_installed/x64-windows/share/ffmpeg/copyright`.

### Other Shipped Native Runtime DLLs & Codec Components

| Binary / Component | Upstream Project | Licence |
|---|---|---|
| `OpenColorIO_2_6.dll` | OpenColorIO | BSD-3-Clause |
| `yaml-cpp.dll` | yaml-cpp | MIT |
| `libexpat.dll` | Expat | MIT |
| `libminizip.dll` | minizip-ng (`libminizip`) | Zlib |
| `Imath-3_2.dll` | Imath | BSD-3-Clause |
| `assimp-vc143-mt.dll` | Assimp | BSD-3-Clause |
| `kubazip.dll` | kubazip (`miniz`) | MIT / Unlicense |
| `poly2tri.dll` | jhasse-poly2tri | BSD-3-Clause |
| `pugixml.dll` | pugixml | MIT |
| `fastfeat.dll` | fastfeat (Edward Rosten) | BSD-3-Clause |
| `ozz_animation.dll`, `ozz_animation_offline.dll`, `ozz_base.dll` | ozz-animation | MIT |
| `openh264-8.dll` | OpenH264 (Cisco) | BSD-2-Clause |
| `SvtAv1Enc.dll` | SVT-AV1 (AOM) | BSD-3-Clause-Clear |
| `dav1d.dll` | dav1d (VideoLAN) | BSD-2-Clause |
| `opus.dll` | Opus (Xiph.Org) | BSD-3-Clause |
| `libvpl.dll` | oneVPL (Intel) | MIT |
| `libvpx` (statically linked into `avcodec-63.dll`) | libvpx (WebM Project) | BSD-3-Clause (ASM macros ISC) |
| `bz2.dll` | bzip2 / libbzip2 | bzip2-1.0.6 |
| `liblzma.dll` | XZ Utils (`liblzma`) | 0BSD |
| `libz.dll` | zlib | Zlib |
| `zstd.dll` | Zstandard (BSD option of BSD/GPLv2 dual licence) | BSD-3-Clause |
| `ffnvcodec` / `amd-amf` (header-only SDK interfaces in FFmpeg) | NVIDIA / AMD | MIT |

## 3. Vendored C / Scripting Runtimes Inside Rust Crates

- **Dear ImGui & cimgui**: statically linked via `dear-imgui-sys 0.24.0` (`MIT OR Apache-2.0`).
  - Upstream Dear ImGui: `Copyright (c) 2014-2026 Omar Cornut`, **MIT License**
    (`third-party/cimgui/imgui/LICENSE.txt`).
  - cimgui wrapper: `Copyright (c) 2015 Stephan Dilly`, **MIT License**
    (`third-party/cimgui/LICENSE`).
- **Lua 5.4**: statically linked and compiled from source via `mlua 0.12.3` (`vendored`, `MIT`) and
  `lua-src 551.1.1` (`MIT`, `Copyright (c) 2020 Aleksandr Orlenko`; PUC-Rio Lua 5.4 **MIT License**).

## 4. Direct Rust Workspace Dependencies (`Cargo.toml` / `Cargo.lock`)

Full resolved transitive tree (494 locked packages across `Cargo.lock`) is written to
`licenses/rust-crates-notices.txt` when packaging with `tools/package_windows.ps1`.

| Crate | Version | Licence |
|---|---|---|
| `anyhow` | `1.0.105` | `MIT OR Apache-2.0` |
| `ash` | `0.38.0+1.3.281` | `MIT OR Apache-2.0` |
| `assert_no_alloc` (dev/test only) | `1.1.2` | `BSD-1-Clause` |
| `biquad` (dev/test only) | `0.6.0` | `MIT OR Apache-2.0` |
| `bytemuck` | `1.25.2` | `Zlib OR Apache-2.0 OR MIT` |
| `clap` | `4.6.10` | `MIT OR Apache-2.0` |
| `cmake` | `0.1.58` | `MIT OR Apache-2.0` |
| `cpal` | `0.18.2` | `Apache-2.0` |
| `criterion` (bench only) | `0.8.2` | `MIT OR Apache-2.0` |
| `cxx`, `cxx-build` | `1.0.206` | `MIT OR Apache-2.0` |
| `dear-imgui-rs`, `-wgpu`, `-winit` | `0.24.0` | `MIT OR Apache-2.0` |
| `ebur128` (dev/test only) | `0.1.11` | `MIT` |
| `exr` | `1.74.3` | `BSD-3-Clause` |
| `glam` | `0.34.3` | `MIT OR Apache-2.0` |
| `half` | `2.7.1` | `MIT OR Apache-2.0` |
| `image` | `0.25.10` | `MIT OR Apache-2.0` |
| `indexmap` | `2.14.2` | `MIT OR Apache-2.0` |
| `insta` | `1.49.0` | `Apache-2.0` |
| `kurbo` | `0.13.1` | `Apache-2.0 OR MIT` |
| `lyon` | `1.0.19` | `MIT OR Apache-2.0` |
| `mlua` | `0.12.3` | `MIT` |
| `naga` | `30.0.2` | `MIT OR Apache-2.0` |
| `notify` | `9.0.1` | `CC0-1.0` |
| `png` | `0.18.1` | `MIT OR Apache-2.0` |
| `pollster` | `1.0.3` | `Apache-2.0 OR MIT` |
| `proptest` | `1.12.0` | `MIT OR Apache-2.0` |
| `quick-xml` | `0.41.0` | `MIT` |
| `resvg` | `0.51.0` | `Apache-2.0 OR MIT` |
| `rhai` | `1.27.0` | `MIT OR Apache-2.0` |
| `ron` | `0.12.3` | `MIT OR Apache-2.0` |
| `rubato` | `5.1.1` | `MIT OR Apache-2.0` |
| `rustybuzz` | `0.20.1` | `MIT` |
| `serde`, `serde_json` | `1.0` (`1.0.230`+) | `MIT OR Apache-2.0` |
| `sha2` | `0.10` | `MIT OR Apache-2.0` |
| `slotmap` | `1.1.1` | `Zlib` |
| `spade` | `2.15.1` | `MIT OR Apache-2.0` |
| `swash` | `0.2.11` | `Apache-2.0 OR MIT` |
| `thiserror` | `2.0.21` | `MIT OR Apache-2.0` |
| `toml` | `1.2.3` | `MIT OR Apache-2.0` |
| `tracing`, `tracing-subscriber` | `0.1.44`, `0.3.23` | `MIT` |
| `ulid` | `3.0.0` | `MIT` |
| `wgpu`, `wgpu-hal` | `30.0.2` | `MIT OR Apache-2.0` |
| `windows` | `0.62.2` | `MIT OR Apache-2.0` |
| `winit` | `0.30.13` | `Apache-2.0` |

## 5. Bundled Fonts (`assets/fonts/`)

- **Open Sans** and **Noto Sans JP**: SIL Open Font License 1.1 (`OFL.txt` distributed alongside the
  fonts in `assets/fonts/`). Raw upstream downloads in `assets/fonts/_upstream/` are excluded from
  packaging.

## 6. Neural Model Weights (ADR-0008)

- **No neural model weights are bundled** with the installer or portable archive. Models are
  downloaded on demand only after explicit user consent and SHA-256 verification.
