# UMBRA-UI-TOKENS — Design Tokens

| Field | Value |
|---|---|
| Document ID | UMBRA-UI-TOKENS |
| Version | 1.0 |
| Date | 2026-12-10 |
| Owner / Licensor | Rachel (AiChan277) |
| Status | Normative. Source of truth for the values: `assets/themes/umbra-dark.toml` and `assets/themes/umbra-dark-compact.toml`; this document explains them |
| Licence | DSD Umbra Source-Available, No-Derivatives, No-AI License v1.0 |

DSD Umbra shares the DSD product line's Resolve-style neutral dark surfaces with DSD Aether and has
its own accent: **lantern amber** `#E39A3B`, the colour of an oil lamp behind a shadow-puppet screen.
Panel code MUST NOT contain literal colours or pixel sizes (HR-07); it reads tokens through
`umbra-ui::theme::Theme`. A token added here MUST be added to both theme files in the same commit.

## 1. Surface colours

| Token | Hex | Use |
|---|---|---|
| `line` | `#18181B` | 1 px separators, splitter lines, window background behind panels |
| `bar` | `#1F1F23` | menu bar, page switcher bar, toolbars |
| `panel` | `#28282E` | panel body |
| `panel_lo` | `#232328` | panel headers and secondary areas (palette sidebars) |
| `selected` | `#1C1C20` | selected row/tab background (darker than panel, Resolve convention) |
| `hover` | `#2F2F35` | hovered row, button, tab |
| `well` | `#1A1A1E` | input fields, viewers' surround, timeline track area |
| `well_edge` | `#121215` | inner border of wells |
| `tile` | `#36363C` | thumbnails' frames, node bodies' highlight, buttons |

## 2. Text

| Token | Hex | Contrast on `panel` | Use |
|---|---|---|---|
| `text_hi` | `#F1F1F3` | 12.99:1 | titles, active values, selected text |
| `text` | `#C9C9CD` | 8.88:1 | body text, labels |
| `text_mid` | `#9A9AA1` | 5.24:1 | secondary labels, units, timecode in inactive viewers |
| `text_dim` | `#6A6A72` | 2.73:1 | disabled controls and decorative tick labels only, never for information the user must read |

All text that carries information meets WCAG 2.2 AA (4.5:1) on `panel`, `bar` and `well`.
`text_mid` on `tile` is 4.29:1, so secondary text on buttons uses `text`.

## 3. Semantic colours

| Token | Hex | Contrast on `panel` | Use |
|---|---|---|---|
| `accent` | `#E39A3B` | 6.25:1 | current page in the page switcher, focused control outline, active toggle, slider fill, selected node outline |
| `scope` | `#B99A4A` | | monochrome scope traces (waveform in luma mode, vectorscope) |
| `playhead` | `#E2563F` | 3.93:1 | playhead line and handle (graphic object, 3:1 rule) |
| `warning` | `#E3B23B` | 7.46:1 | warnings, offline media badge |
| `error` | `#E2563F` | 3.93:1 | error icons and outlines; error text uses `text_hi` with the icon, never red text alone |
| `track_video` | `#3B5B8C` | | video clips on the timeline |
| `track_audio` | `#3D6B4F` | | audio clips |
| `track_stage` | `#6B4F8C` | | Stage clips |
| `node_corrector` | `#3A3A42` | | Corrector node body |
| `node_mixer` | `#4A4030` | | mixer node bodies (parallel, layer, key) |
| `rgb_port` | `#8FD1A0` | | RGB ports and edges in the Node Editor (green, as Resolve) |
| `key_port` | `#7FA7D9` | | key ports and edges (blue, as Resolve) |

Text on an `accent` fill uses `line` (`#18181B`, 7.55:1).

## 4. Metrics

| Token | Regular (`umbra-dark`) | Compact (`umbra-dark-compact`) |
|---|---|---|
| `density` | 1.0 | 0.85 |
| `font_body_px` | 14 | 13 |
| `font_title_px` | 15 | 14 |
| `menu_bar_h_px` | 36 | 32 |
| `toolbar_h_px` | 50 | 42 |
| `page_bar_h_px` | 50 | 44 |
| `panel_header_h_px` | 36 | 30 |
| `row_h_px` | 34 | 28 |
| `padding_px` | 8 | 6 |
| `rounding_px` | 2 | 2 |
| `splitter_px` | 1 | 1 |

All metrics are multiplied by the OS scale factor of the window's monitor (per-monitor DPI; a panel
torn off to a 150 % monitor is laid out at 1.5x). Minimum hit target: 24 x 24 logical pixels in both
densities.

## 5. Typography

| Token | File | Licence | Notes |
|---|---|---|---|
| `ui` | `OpenSans-Regular-tnum.ttf` | SIL OFL 1.1 | Open Sans with tabular figures enabled (timecode and numeric fields do not jitter) |
| `ui_semibold` | `OpenSans-SemiBold-tnum.ttf` | SIL OFL 1.1 | titles, active page label |
| `cjk_fallback` | `NotoSansJP-Subset.ttf` | SIL OFL 1.1 | Japanese/CJK glyphs in names and metadata |
| `icons` | `UmbraIcons-Regular.ttf` | project (original artwork) | built from `docs/design/icons/**/*.svg` in M1-08 (or rasterised into an SDF atlas) |

Font binaries are fetched by `tools/fetch_fonts.ps1` (M1-08) from the upstream Google Fonts
repositories with pinned SHA-256, and their licence files are installed next to them.

## 6. Icons

* Original line icons on a 24 x 24 grid, 1.5 px stroke, round caps and joins, `currentColor` stroke so
  the theme colours them (`text` normal, `accent` active, `text_dim` disabled).
* Page icons: `docs/design/icons/pages/page-{media,edit,stage,color,audio,deliver}.svg`.
* Tool icons: `docs/design/icons/tools/*.svg`.
* Third-party icon sets (for example Flaticon) MAY be used only with a licence that allows
  redistribution inside the application binary and source tree; the attribution goes to
  `THIRD_PARTY_NOTICES.md`. v1 uses original icons only.

## 7. Motion

UI transitions are short and functional: hover 80 ms, panel open/close 120 ms ease-out, page switch
without animation (instant, like Resolve). No animation runs while playback is active except the
viewer itself. "Reduce motion" (OS setting) disables all UI transitions.
