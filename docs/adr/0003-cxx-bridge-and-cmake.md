# ADR-0003: Rust/C++ Bridge with cxx, Native Build with CMake from build.rs

- **Status**: Accepted
- **Date**: 2026-12-10
- **Spec Reference**: `UMBRA-ARCH-001` section 8; HR-04, HR-09

## Context

Media I/O, colour management and 3D import are implemented in C++20 on top of FFmpeg, OpenColorIO,
Assimp and ozz-animation. The Rust application must call them safely, from multiple threads, without
spreading C ABI details and raw pointers through the codebase, and the native code must stay testable
on its own.

Options: raw `bindgen` over C headers; a hand-written C ABI with `extern "C"`; `cxx`; `autocxx`.

## Decision

- Use **`cxx`** for the bridge: shared plain-data structs, opaque types owned by `UniquePtr`, and
  `Result` mapping of C++ exceptions. The bridge is exactly two files:
  `crates/umbra-ffi/src/lib.rs` and `cpp/bridge/umbra_bridge.{hpp,cc}`.
- Native modules (`cpp/media_io`, `cpp/color_ocio`, `cpp/model_3d`, `cpp/common`) have no knowledge
  of Rust and expose `umbra::Result<T>` APIs with `umbra::Status` codes.
- `crates/umbra-ffi/build.rs` drives the root `CMakeLists.txt` through the `cmake` crate with
  `UMBRA_BUILD_FOR_CARGO=ON`, matching the MSVC runtime (`/MD`), and links the static module
  libraries. Backends are switched by Cargo features mapped to `UMBRA_WITH_FFMPEG`, `UMBRA_WITH_OCIO`,
  `UMBRA_WITH_ASSIMP`, `UMBRA_WITH_OZZ` (all OFF by default so a clean checkout builds without
  vcpkg).
- Native unit tests run with CTest (`tests/cpp`, `umbra_native_tests`) independently of Cargo.

## Consequences

- No `unsafe` at Rust call sites; type mismatches between the two sides fail at compile time.
- Every compiled-out backend returns `Status::Unsupported` with the option name and owning task, and
  is listed in `docs/STATUS.md` (HR-09).
- The first `cargo build` of `umbra-ffi` runs CMake (about 30 s); incremental builds reuse the CMake
  build directory in `target/`.
- Panics must not cross the bridge: Rust callbacks into C++ catch panics and return errors (HR-04).
