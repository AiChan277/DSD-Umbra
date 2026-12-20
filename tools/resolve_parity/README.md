# Clean-Room DaVinci Resolve 21.1.1 Parity Checklist and Scripts

Clean-room parity workspace for interactive Licensor sessions against the local
DaVinci Resolve install (`D:\BlackMagicDesign`) using ONLY the documented
`DaVinciResolveScript` API and visual observation (`AGENTS.md` R-19,
`docs/REFERENCES.md` §1.2).

Rules:
- NEVER copy binaries, QML, LUTs, presets, icons, or shaders out of `D:\BlackMagicDesign`.
- Keep all Resolve-rendered stills, timeline exports, and screenshots in the gitignored folder
  `docs/reference/_external/resolve21-parity/`. Record only SHA-256 hashes and clean-room metric
  summaries in `docs/reference/MANIFEST.toml` and `docs/phases/M*-report.md`.
- Note on Resolve Scripting API coverage (`C:\ProgramData\Blackmagic Design\DaVinci Resolve\Support\Developer\Scripting\DaVinciResolveScript.pyi`):
  The API automates project/timeline creation, media import, `SetCDL`, `GetCDL`, `SetLUT`, `GetToolsInNode`,
  `GrabStill`, `ExportCurrentFrameAsStill`, `ExportStills`, `ExportLUT`, `Export` (FCPXML/OTIO/EDL),
  and Deliver jobs. Parameters not exposed via scripting (Contrast S-curve `k`, Log Range sliders,
  HDR zone sliders, Matte Finesse sliders, RCM Input/Output DRT toggles, interactive Edit trim UI)
  pause and prompt the Licensor with exact manual UI instructions before capturing the output frame.

---

## Quick Start (PowerShell)

Run Resolve first (`D:\BlackMagicDesign\Resolve.exe`), then ensure
Preferences -> System -> General -> External scripting using = `Local`.

```powershell
$env:PYTHONPATH = "$env:PROGRAMDATA\Blackmagic Design\DaVinci Resolve\Support\Developer\Scripting\Modules"
python tools/resolve_parity/run_parity_session.py --suite m3
python tools/resolve_parity/run_parity_session.py --suite m4-primaries
python tools/resolve_parity/run_parity_session.py --suite m4-hdr
python tools/resolve_parity/run_parity_session.py --suite m4-rcm
python tools/resolve_parity/run_parity_session.py --suite m5-finesse
python tools/resolve_parity/run_parity_session.py --suite studio
```

Compare any captured Resolve frame against Umbra's render (`VG-CLR-PAR`: mean CIELAB `dE2000 < 1.0`, `p99 < 2.0`):

```powershell
python tools/resolve_parity/run_parity_session.py --compare-de2000 <resolve_frame.png> <umbra_frame.png>
```

---

## Open Parity Checklist (`M3-PAR`, `M4-PAR`, `M5`, `VG-STU-PAR`)

### 1. M3-PAR (Edit, Photo, Interchange)
- [ ] **PAR-PHO-3 (`SPEC_EDIT_MEDIA_AUDIO_DELIVER` 2.5)**: Confirm whether Resolve 21.1.1 exposes Photo page clip adjustments under a menu bar item or Inspector tabs only (`Clip > Photo` naming parity).
- [ ] **PAR-PHO-1**: Compare still Photo Contrast/Lift/Gamma/Gain in Resolve Color/Photo against Umbra Photo (`tests/golden/expected/photo/`) on a 21-step ramp (`mean dE2000`, display-referred vs scene-linear grading space).
- [ ] **PAR-EDT-2**: Create V1/V2/A1 with a middle gap, lock V2, press `Backspace` / `Delete` (Ripple Delete) over the gap and record whether Resolve blocks the ripple or shifts only unlocked tracks.
- [ ] **PAR-EDT-3 / EDT-6 / EDT-7**: Check Transition over insufficient handles dialog wording, Speed Change Ease/Ramp handles, and Freeze Frame duration vs trim behaviour.
- [ ] **M3-09 Interchange (`Export`)**: Script exports `fcpxml_1_10`, `otio`, `edl` from Resolve; import each into `umbra-app` and verify clip ranges, markers, and timecode match (`0` frame drift).

### 2. M4-PAR-01 (Primaries, Log Wheels, Order, Shortcuts)
- [ ] **Offset UI scale**: Measure pixel delta of Offset `25.00 -> 30.00` vs Umbra `0.00 -> 0.05` on neutral 0.5 grey patch (confirm `(ui - 25.0) / 100.0` vs other scale).
- [ ] **Contrast S-curve `k` (`SPEC_COLOR` 7.1.3)**: Contrast `1.0 -> 1.4` at Pivot `0.435` with S-curve toggled ON vs OFF on 21-step grey ramp (`dE2000` curve fit of `k`).
- [ ] **Log Low/High Range & Soft (`0.333 / 0.550`)**: Apply Log Shadow `-0.10` / Highlight `+0.10` with defaults on 21-step ramp; export frame and compare against `log_wheels.wgsl`.
- [ ] **CDL / Lift-Gamma-Gain (`SetCDL` automated)**: Run automated Slope/Offset/Power/Sat `SetCDL` ladder via script and verify `dE2000 < 1.0`.
- [ ] **Color Warper & Node LUT position (`A4-07`, `A5-12`)**: In one node, apply a non-identity 3D `.cube` LUT + Lift `+0.05` + Color Warper + RGB Mixer (`PAR-COL-ORDER`); observe whether LUT runs at Row 16 (before Color Warper/RGB Mixer per RM18 p.3169) and check `SetLUT` parity.
- [ ] **Shortcuts (`PAR-COL-KEY-1/2`)**: Verify `Ctrl+1..8` Memory load/save and `Alt+Shift+C` Auto Color in Resolve Keyboard Customization.

### 3. M4-PAR-02 (HDR Palette & Tone Mapping)
- [ ] **PAR-COL-HDR-1**: Measure HDR Black/Dark/Shadow/Light/Highlight/Specular default zone curves (`Dark -1.50 / Shadow +1.00 / Light -1.00`) on 21-step EXR ramp from `-8 EV` to `+8 EV`; determine whether UI displays threshold offsets relative to adjacent zones or absolute EV (`SPEC_COLOR` 7.3).
- [ ] **PAR-COL-DRT-1**: Compare DaVinci YRGB Color Managed **DaVinci Tone Mapping** vs Umbra `OutputDrt::UmbraToneMap` vs `OutputDrt::None` on `0.005 .. 16.0` scene-linear ramp.

### 4. M4-PAR-03 (Color Management & OCIO)
- [ ] Capture Resolve Color Managed / RCM output on `ARRI LogC4`, `Sony S-Log3 S-Gamut3.Cine`, `RED Log3G10 RedWideGamutRGB`, `ACEScct` test frames into `Rec.709 Gamma 2.4` and measure `mean dE2000 < 1.0`, `p99 < 2.0` vs Umbra OCIO `builtin://umbra-studio-v1`.
- [ ] **PAR-COL-LUT-1**: Measure 17x17x17 saturated `.cube` LUT under Resolve `Trilinear` default vs Umbra `Tetrahedral`.

### 5. M5 Matte Finesse & Windows
- [ ] **M5-02/M5-03**: Apply HSL Qualifier + Clean Black `0.15` + Clean White `0.15` + Matte Blur `4.0` + `In/Out Ratio` and export Highlight (Mode 1/2) still; compare softness kernel sigma & pre/post order vs Umbra `qualifier.rs` / `qualifier.wgsl`.
- [ ] **PAR-COL-WIN**: Two overlapping circular Power Windows (`0.5` each, softness `50%`); verify union vs sum clamp behaviour (`M4-PAR-01` / `M5-03`).

### 6. VG-STU-PAR (Resolve Studio Features — M8 / M9)
- [ ] **M8-08 / M9-09 Scene Cut Detection**: Run Resolve Scene Cut Detect on `transitions.umbra` / `vg_med_003` concatenation and compare cut timestamps.
- [ ] **M8-11 Noise Reduction / Motion Blur**: Capture Resolve Temporal/Spatial NR + Motion Blur frames on synthetic noisy moving chart; inspect sigma/haloing limits cleanly.
- [ ] **M8-20 Loudness / True Peak**: Compare Resolve Fairlight LUFS-I, LUFS-S, and dBTP readout on EBU Tech 3341 test WAVs.
- [ ] **M9 NE clip set**: Record reference masks (Magic Mask), depth map grey ramp parity (`dE` / relative Spearman), Smart Reframe crop centers, and Voice Isolation SNR cleanly outside the repo (`docs/reference/_external/resolve21-parity/`).
