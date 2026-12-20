# ADR-0002: UI Toolkit — Dear ImGui Docking with Multi-Viewport Tear-off

- **Status**: Accepted
- **Date**: 2026-12-10 (amended 2026-12-20: bumped `dear-imgui-wgpu` and `dear-imgui-winit` to `0.24.0` matching `Cargo.lock`)
- **Spec Reference**: `UMBRA-ARCH-001` section 10; `UMBRA-SPEC-EMAD` sections 1, 12.1

## Context

The product requires a DaVinci Resolve style interface with a page switcher, where **every panel can
be docked, tabbed and torn off into its own operating system window** (second and third monitors for
scopes, viewers and graph editors), and the layout is saved in workspace presets. The UI draws large
numbers of custom widgets (timelines with thousands of clips, node graphs, scopes, curve editors) at
120 Hz, and must share the wgpu device with the renderer so viewer textures are displayed without
copies.

Candidates evaluated:

| Option | Docking | Real OS-window tear-off | wgpu 30 | Custom widget cost |
|---|---|---|---|---|
| Dear ImGui (docking branch) via dear-imgui-rs 0.24 + dear-imgui-wgpu 0.24 + dear-imgui-winit 0.24 | yes, mature | yes (multi-viewport, `multi-viewport-winit` feature) | yes | low (immediate mode, draw lists) |
| egui 0.38 + egui_dock 0.23 | yes | partial (deferred viewports; tab drag to a new window is limited) | yes | low |
| Slint / Iced | limited | no standard tear-off | varies | medium |
| Qt (C++) | yes | yes | no (separate GPU context) | high, adds a large C++ surface |

## Decision

Use **Dear ImGui (docking branch) through dear-imgui-rs 0.24**, renderer **dear-imgui-wgpu 0.24**
with `multi-viewport-winit`, platform **dear-imgui-winit 0.24**. Umbra keeps its own layout model
(`umbra-ui::workspace`) as the source of truth and translates it to and from ImGui's dock builder and
viewport state, so presets are toolkit-independent TOML.

Fallback: if the ImGui stack blocks M1-09 for more than one milestone (for example a multi-viewport
defect on a backend), switch to egui 0.38 + egui_dock 0.23 with a new ADR. The command registry, theme
tokens and workspace model do not depend on the toolkit, so only the rendering layer changes.

## Consequences

- Tear-off is native: dragging a tab out of the main window creates an OS window; Umbra records its
  monitor and rect in the workspace preset.
- Immediate-mode UI requires the app to keep all state in Umbra types (no hidden widget state that
  matters); this matches the single-writer project model (ARCHITECTURE section 4).
- ImGui's default look is replaced completely by theme tokens (`docs/UI_TOKENS.md`); custom widgets
  (timeline, node editor, scopes, wheels) are drawn with ImGui draw lists.
- The ImGui ini file is not used for persistence; Umbra regenerates the dock layout from presets at
  startup (prevents layout drift between machines).
