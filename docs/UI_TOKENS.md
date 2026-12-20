# UMBRA-UI-TOKENS — Design Tokens

| Field | Value |
|---|---|
| Document ID | UMBRA-UI-TOKENS |
| Version | 1.1 |
| Date | 2026-12-11 |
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
* Page icons: `docs/design/icons/pages/page-{media,photo,cut,edit,composite,stage,color,audio,deliver}.svg`.
* Tool icons: `docs/design/icons/tools/*.svg`.
* Third-party icon sets (for example Flaticon) MAY be used only with a licence that allows
  redistribution inside the application binary and source tree; the attribution goes to
  `THIRD_PARTY_NOTICES.md`. v1 uses original icons only.

## 7. Motion

UI transitions are short and functional: hover 80 ms, panel open/close 120 ms ease-out, page switch
without animation (instant, like Resolve). No animation runs while playback is active except the
viewer itself. "Reduce motion" (OS setting) disables all UI transitions.

## 8. Resolve parity and Umbra identity (normative)

The Licensor's rule: the UI is **1:1 with DaVinci Resolve in function and layout, with a small set of
deliberate modifications so it is recognisably Umbra and never an exact copy**. Users who know Resolve
must find every panel, control and shortcut where they expect it; nobody must mistake a screenshot of
Umbra for Resolve. The reference is Resolve 21.1.1 observed clean-room (REFERENCES 1.2, R-19).

### 8.1 Same as Resolve (1:1)

| Id | What matches | Verified by |
|---|---|---|
| UI-P1 | Page set and order: all Resolve 21 pages (Media, Photo, Cut, Edit, Fusion as Composite, Color, Fairlight as Audio, Deliver) plus Stage after Composite (ADR-0009), bottom page switcher, page shortcuts of the DaVinci keymap preset | M1-10, M3-PAR |
| UI-P2 | Default dock layout of every page: which panels exist, their position, relative size (within 5 % of the window at 1920x1080) and toolbar placement | layout PAR per page (section 8.4) |
| UI-P3 | Panel contents: controls, their order, grouping, ranges, defaults, units and reset behaviour as documented in [RM21] (for example the Primaries wheels, Log wheels, Curves, Qualifier, Window palette, Inspector sections, Mixer strips, Render settings) | SPEC_COLOR, EMAD, PAR items |
| UI-P4 | Interaction: mouse and keyboard behaviour of the timeline, trim modes, node editor, viewers, wheels (drag, Alt and Shift modifiers, double-click reset), scopes, JKL, In/Out | EMAD 4, SPEC_COLOR, M3-PAR |
| UI-P5 | Generic industry terminology where Resolve uses it (Timeline, Media Pool, Inspector, Lift, Gamma, Gain, Offset, Node, Qualifier, Keyframe, Render Queue) so manuals and habits transfer | review of `assets/i18n/en.toml` |
| UI-P6 | Information density: Resolve-like compact dark surfaces, the same amount of content visible at 1920x1080 and at 3840x2160 with 200 % scaling | screenshots per page |

### 8.2 Deliberately different (Umbra identity)

| Id | Modification | Rule |
|---|---|---|
| UI-M1 | Accent colour | Lantern amber `accent` (section 3) for active page, selection highlights, focused controls and playhead-related accents; Resolve's accent colours are not used |
| UI-M2 | Icons | Only Umbra's original icons (section 6); never traced or redrawn from Resolve icons; the page switcher shows Umbra page icons with an amber underline for the active page |
| UI-M3 | Typography | The fonts of section 5; never Blackmagic's UI fonts or glyph assets |
| UI-M4 | Panel chrome | Panel headers use `panel_lo` with a 2 px amber focus bar on the left of the focused panel's title, and a tear-off button in every header (Resolve has neither) |
| UI-M5 | Names and branding | No Blackmagic trademarks or product names anywhere in the UI, help texts or file formats (section 8.3); Umbra wordmark and lamp icon in the title bar, splash and About |
| UI-M6 | Umbra extensions | Command palette (Ctrl+Shift+P), tear-off of every panel, workspace presets, hideable and reorderable page switcher, UI density setting, the Stage page; these are visible differences, not hidden settings |
| UI-M7 | Splash, project manager, preferences | Own layout and visuals (Umbra identity); the options themselves follow Resolve where they exist |

Not allowed in either column: copying Resolve's bitmaps, icons, colour values measured from its UI,
its splash or About artwork, its UI strings in bulk, or its help text.

### 8.3 Feature names in the UI

`SPEC_STUDIO_FEATURES.md` uses Resolve's names only to map features. The UI uses these names
(trademarked or product-specific names on the left are never shown; DCTL, OpenFX and other file or
interface formats may be named for compatibility, for example "Import DCTL"):

| Resolve name | Umbra UI name |
|---|---|
| DaVinci Resolve, Blackmagic | DSD Umbra |
| Fusion page | Composite page (ADR-0009; Stage is a separate Umbra page) |
| Fairlight page | Audio page |
| Resolve FX | Umbra FX |
| DaVinci Neural Engine | Umbra Neural Engine |
| DaVinci Wide Gamut / Intermediate | Umbra Wide Gamut / Umbra Intermediate (ADR-0004) |
| Power Window | Shape Window |
| Magic Mask | Subject Mask |
| Super Scale | Detail Upscale |
| Speed Warp | Neural Retime |
| Smart Reframe | Auto Reframe |
| IntelliScript | Script Assembly |
| IntelliCut | Silence Cut |
| SmartSwitch | Speaker Switch |
| Smart Cache | Render Cache |
| DaVinci Remote Monitor | Umbra Remote Monitor |

New names are added here before they appear in code (R-05). Allowed exceptions (nominative use, to
describe compatibility): keymap preset names ("DaVinci Resolve", "Premiere Pro", "Blender"),
import/export format names (DCTL, DRX only if an ADR allows it), and PAR documentation. M1-09 adds a
`check_gates.py` rule that rejects "DaVinci", "Resolve FX", "Fairlight", "Blackmagic", "Magic Mask",
"Super Scale" and "Speed Warp" in UI strings (`assets/i18n/`, `crates/umbra-ui/src/`) outside those
exceptions.

### 8.4 Layout PAR per page

For each page (M1-09 shell, then the page's milestone): capture Resolve 21.1.1 and Umbra at
1920x1080 with the default workspace, store both in `docs/reference/_external/ui-par/`, and record in
the milestone report a table of regions (panel name, Resolve rectangle, Umbra rectangle, difference in
% of the window) plus the list of UI-M differences visible on that page. Pass: every UI-P2 region
within 5 %, every applicable UI-M item present.

The Media, Edit (M3-00d) and Cut (M3-16) regions measured on Resolve 21.1.1 are checked by the unit
test `workspace::tests::layout_par_media_edit_and_cut_within_five_percent`, which lays out the
default dock tree in Umbra's 1920x1080 dock area.

### 8.5 Panel content and empty states

A panel never shows placeholder text. A panel without content shows a centred two-line empty state:
a headline in `text_mid` saying what is missing and a hint in `text_dim` saying how to fill it (Resolve
wording where the survey records it: "No clips in media pool" / "Add clips from Media Storage to get
started", "Nothing to inspect"). Panel toolbars are rows of catalog commands; a command whose task is
not done is drawn disabled with the task id in its tooltip (EMAD 12.4). The strings and toolbar lists
live in `crates/umbra-ui/src/panel_content.rs`.

