# Design assets

| Path | Content |
|---|---|
| `umbra-icon.svg` | Application icon: a lamp in lantern amber (`#E39A3B`) behind a puppet, with its umbra (sharp) and penumbra (blurred) |
| `icons/pages/page-*.svg` | Page switcher icons: media, edit, stage, color, audio, deliver |
| `icons/tools/*.svg` | Tool and panel icons (selection, trim, blade, slip, hand, zoom, transport, markers, keyframes, nodes, windows, qualifier, tracker, scopes, lamp, puppet, bone, camera, fog, mixer, EQ, render, gallery) |
| `ui-mockup-resolve-style.html` | Static, dependency-free layout mock-up of all six pages with the bottom page switcher (Shift+2 to Shift+8 switch pages in the mock-up). Open it in a browser. |

All icons are original artwork made for DSD Umbra: 24 x 24 grid, 1.5 px stroke, round caps and joins,
`stroke="currentColor"` so the theme colours them (`docs/UI_TOKENS.md` section 6). No third-party
icon set is used; a third-party set may only be added under the licence rule in UI_TOKENS section 6.

The layouts follow the DaVinci Resolve default page layouts. Local reference renders of the
Resolve manual's interface pages are produced (not committed) by:

```powershell
.\tools\fetch_references.ps1
python -I tools/render_reference_pages.py
```

which writes PNG files to `docs/reference/_external/ui/` (see `docs/REFERENCES.md` section 1).
