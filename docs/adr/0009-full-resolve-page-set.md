# ADR-0009: Full Resolve Page Set (Photo, Cut and Composite pages)

- **Status**: Accepted
- **Date**: 2026-12-12
- **Spec Reference**: `UMBRA-SPEC-EMAD` section 1.2; `docs/UI_TOKENS.md` UI-P1 and section 8.3;
  survey `docs/phases/RESOLVE21-UI-SURVEY.md`

## Context

Until now Umbra reproduced six pages: Media, Edit, Stage (in the slot of Resolve's Fusion page),
Color, Audio and Deliver. Resolve's Cut page was intentionally left out (EMAD 1.2) and Resolve 21
added a Photo page that no spec covered. The clean-room survey of Resolve 21.1.1 (R-19) showed that
users who know Resolve expect all eight pages: Media, Photo, Cut, Edit, Fusion, Color, Fairlight and
Deliver. The Licensor decided on 2026-12-12 that every Resolve page is reproduced ("semua").

Stage (2.5D multiplane, shadow-puppet optics) is an Umbra page with no Resolve equivalent. It was
placed in Fusion's slot because Umbra had no node compositor. With a node compositor of its own,
Stage no longer replaces anything.

## Decision

1. Umbra reproduces all eight Resolve 21 pages, with Umbra names where section 8.3 of UI_TOKENS
   requires them, and keeps Stage as an additional Umbra page:

   | Order | Umbra page | Resolve equivalent |
   |---|---|---|
   | 1 | Media | Media |
   | 2 | Photo | Photo (new in Resolve 21) |
   | 3 | Cut | Cut |
   | 4 | Edit | Edit |
   | 5 | Composite | Fusion (node-based compositor) |
   | 6 | Stage | none (Umbra extension, UI-M6) |
   | 7 | Color | Color |
   | 8 | Audio | Fairlight |
   | 9 | Deliver | Deliver |

   Stage sits right after Composite, so Resolve's own pages keep their relative order.
2. The Composite page is a node-based compositor with Umbra's own node set, named Umbra tools and
   original icons. It reproduces the function and layout of Resolve's Fusion page (viewers, node
   editor, Inspector with Tools and Modifiers, Effects library, Spline and Keyframes editors) but
   never its tool names where those are product-specific, its macros, templates, file format or
   artwork. Stage scenes can be used as a node inside Composite, and Composite compositions can be
   used as a clip on Stage; both run on the same render graph (ARCH 2).
3. Cut and Photo pages operate on the same project model as Edit and Media: Cut is a second view of
   the current timeline (source tape, sync bin, dual timeline), Photo is a still-image grading and
   album view that uses the Color page's corrector math.
4. Page shortcuts follow the DaVinci keymap preset where Resolve assigns one (EMAD 1.2). A page with
   no verified Resolve shortcut has none in that preset until M3-PAR records it; Stage never takes a
   shortcut that a Resolve page uses.

## Consequences

* EMAD 1.2, UI_TOKENS UI-P1 and 8.3, README and the GUI smoke checks change from six to nine pages.
* New tasks: M3-00a to M3-00d (Project Manager, settings dialogs, command catalog, panel content),
  M3-16 Cut page, M3-17 Photo page, M6-10 Composite page shell and node editor, M6-11 Composite
  node set. Each new page needs original page icons (R-09).
* `--gui-smoke` (VG-UI-003) visits all nine pages once the pages exist; until then the missing
  pages are listed as stubs in `docs/STATUS.md`.
* The amount of UI work grows; the milestone order is unchanged, the new pages are added to the
  milestones whose engines they reuse.
