# UMBRA-SPEC-COMPOSITE — Composite Page Specification

| Field | Value |
|---|---|
| Document ID | UMBRA-SPEC-COMPOSITE |
| Version | 1.0 |
| Date | 2026-12-20 |
| Owner / Licensor | Rachel (AiChan277) |
| Status | Normative spec (`M6-10`, `M6-11`, 3D nodes `M7-05`); live implementation status in `docs/STATUS.md` (R-20) |
| Extends | UMBRA-ARCH-001 (`docs/ARCHITECTURE.md`), ADR-0009 (`docs/adr/0009-full-resolve-page-set.md`) |
| Licence | DSD Umbra Source-Available, No-Derivatives, No-AI License v1.0 |

The Composite page is Umbra's node-based 2D/2.5D compositor occupying the **5th page slot**
(`Shift+5` in the DaVinci keymap preset) per ADR-0009, moving Stage to slot 6. It reproduces the
functional layout of Resolve's Fusion page (dual viewers, node graph editor, Inspector with Tools
and Modifiers tabs, Effects Library, Spline / Graph Editor, Keyframes) using Umbra tool names,
original icons (`docs/design/icons/pages/page-composite.svg`), and the shared `RenderGraph` /
`Rgba32Float` scene-linear UWG pipeline.

---

## 1. Page layout and identity (ADR-0009, UI_TOKENS 8.3)

| Region | Umbra panel | Notes |
|---|---|---|
| Top left | `CompViewerA` (Viewer A) | Inspection viewer A (assign any node) |
| Top right | `CompViewerB` (Viewer B) | Inspection viewer B / final `ClipOut` |
| Right | `CompInspector` (Inspector) | **Tools** and **Modifiers** tabs for selected node |
| Left (toggle) | `EffectsLibrary` | Tool categories mirroring the add-tool context menu |
| Bottom | `CompNodeEditor` (Nodes) | Add-tool context menu by category, find box, auto-arrange, curved pipe routing, node thumbnails, groups |
| Bottom (toggle) | `GraphEditor` (Spline), `Keyframes` | Shared with Stage (`SPEC_STAGE_PAGE.md` §11) |

Every panel supports tear-off (`UI-M4`) and zero literal hex colours (`HR-07`).

## 2. Node categories and Umbra tool names (M6-11)

| Category | Umbra node (`CompNodeKind`) | Status |
|---|---|---|
| I/O | `ClipIn`, `ClipOut` | M6-10 / M6-11 |
| Generators | `Backdrop` (solid), `NoiseField`, `Ramp` (gradient), `Title` (text) | M6-11 |
| Blur | `SoftBlur` (Gaussian), `Glow` (dual-filter bloom), `MotionTrail` (directional) | M6-11 |
| Colour | `ToneAdjust` (gain/gamma/offset/sat) | M6-11 |
| Composite | `LayerMerge` (all 29 `CompositeMode`s + blend opacity) | M6-11 |
| Transform | `PlanarXf`, `CropRect`, `Resample` | M6-11 |
| Masks | `MaskRect`, `MaskEllipse`, `MaskPolygon`, `MaskBSpline`, `MaskWand` | M6-11 |
| Matte | `ChromaMatte`, `LumaMatte`, `DiffMatte` (shares `umbra-stage::keying`) | M6-11 |
| Tracking | `PointTrack`, `PlanarTrack` (shares `umbra-gpu::tracker`, M5-04) | M6-11 |
| Warp | `GridWarp`, `DisplaceWarp` | M6-11 |
| Particles | `ParticleEmit`, `ParticleForce`, `ParticleRender` | M6-11 |
| Stage | `StageLayer` (embeds a `StageScene` as a node) | M6-11 |
| 3D (M7-05) | `Plane3D`, `Camera3D`, `Light3D`, `Render3D` | Implemented in `M7-05` (`Render3D` scene eval still partial; see `AUDIT-2026-12-20-report.md`) |

## 3. Graph rules and clip binding

- Each timeline clip may hold a `CompGraph` in `Project::composites` (`#[serde(default)]`).
- Default graph links `ClipIn -> ClipOut` (identity pass-through).
- Evaluation walks topologically from `ClipOut` (rejecting cycles with an explicit error).
- Every active node family provides a CPU reference (`umbra-stage::composite`) and GPU compute
  implementation (`umbra-app::composite_gpu`) matching within `1/255` (8-bit max diff `1`).
- Remaining `Unsupported` nodes or CPU fallback paths are tracked in `docs/STATUS.md`.

## 4. Layout PAR (`UI_TOKENS 8.4`)

| Area | Resolve 21.1.1 Fusion page | Umbra Composite page | Status |
|---|---|---|---|
| Dual viewers | Viewer 1 / Viewer 2 above Node editor | `CompViewerA` / `CompViewerB` above `CompNodeEditor` | Implemented (M6-10) |
| Node editor | Flow area with pipe routing, search, arrange, groups | `CompNodeEditor` with category menu, find, arrange, groups | Implemented (M6-10) |
| Inspector | Right column, Tools + Modifiers tabs | `CompInspector`, Tools + Modifiers tabs | Implemented (M6-10) |
| Spline / Keyframes | Toggle panels above/over Flow | Shared `GraphEditor` + `Keyframes` | Implemented (M6-08/M6-10) |
| Shortcut slot | `Shift+5` | `page.composite = ["Shift+5"]` (`page.stage` moved off slot) | Implemented (ADR-0009) |
| Live screenshot diff | Capture against Resolve 21.1.1 Fusion | Pending Licensor interactive session | PAR open |
