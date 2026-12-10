# ADR-0001: Toolchain and Technology Stack

- **Status**: Accepted
- **Date**: 2026-12-10
- **Spec Reference**: `UMBRA-ARCH-001` sections 3, 6, 8, 15; HR-04, HR-10

## Context

DSD Umbra is a GPU-heavy desktop application (editing, compositing, grading, audio) that must be
deterministic enough for pixel-exact golden tests, safe against untrusted media files, and buildable by
an autonomous agent from a clean Windows machine. It needs mature native libraries (FFmpeg,
OpenColorIO, Assimp, ozz-animation) that only exist in C/C++, and a portable GPU API with a shading
language that can be validated offline.

## Decision

| Area | Choice | Pin |
|---|---|---|
| Application language | Rust (edition 2024) | `rust-toolchain.toml`: 1.100.0, components rustfmt and clippy, target `x86_64-pc-windows-msvc` |
| Native language | C++20 | CMake >= 3.28, MSVC 14.44 (Visual Studio 2022 Build Tools), Ninja; `/W4 /WX /permissive- /utf-8` |
| Native dependencies | vcpkg manifest (`vcpkg.json`), triplet `x64-windows` | FFmpeg (LGPL feature set), OpenColorIO, Assimp, ozz-animation, OpenEXR |
| Rust/C++ bridge | `cxx` 1.0.206 + `cmake` crate from `umbra-ffi/build.rs` | ADR-0003 |
| GPU API | wgpu 30 (DX12 default on Windows, Vulkan, Metal) | `naga` 30 for WGSL validation |
| Shading language | WGSL with a `//!include` preprocessor | VG-SHD-001 |
| UI | Dear ImGui docking + multi-viewport through dear-imgui-rs 0.24 | ADR-0002 |
| Serialisation | serde + RON (projects), TOML (themes, keymaps, workspaces, presets) | |
| Math | glam 0.34 (f32 and f64) | |
| Audio I/O | cpal 0.18, rubato 5 | |
| Scripting | mlua 0.12 (Lua 5.4, vendored), rhai 1.27 | |
| CI | GitHub Actions `windows-2022`, `tools/ci.ps1` gates G0 to G8 (G9 to G12 with `-Full`) | |

All versions are pinned in the root `Cargo.toml` (`[workspace.dependencies]`, reserved pins
commented out until their first task) and listed with licences in
`docs/dependencies_allowlist.toml`. `panic = "unwind"` in every profile (HR-04).

## Consequences

- One language owns all application logic, threads and memory (Rust); C++ is confined to four
  modules behind a typed bridge.
- wgpu 30 forces the matching naga and constrains the UI stack to crates built against wgpu 30
  (ADR-0002).
- Updating any pin is a task of its own: change `Cargo.toml` or `vcpkg.json`, the allowlist, run the
  full gate, and record the result in the milestone report.
- Windows is the primary platform in v1; Linux and macOS builds follow (ARCHITECTURE section 15).
