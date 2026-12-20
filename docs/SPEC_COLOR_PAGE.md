# UMBRA-SPEC-COLOR — Color Page Specification

| Field | Value |
|---|---|
| Document ID | UMBRA-SPEC-COLOR |
| Version | 1.0 |
| Date | 2026-12-10 |
| Owner / Licensor | Rachel (AiChan277) |
| Status | Normative spec; live implementation status is tracked only in `docs/STATUS.md` (R-20) |
| Extends | UMBRA-ARCH-001 (`docs/ARCHITECTURE.md`) |
| Parity target | DaVinci Resolve Color page, Resolve 18/20 manuals ([RM18], [BG20], [NF20], see `docs/REFERENCES.md`) |
| Licence | DSD Umbra Source-Available, No-Derivatives, No-AI License v1.0 |

Citations in square brackets name an entry in `docs/reference/MANIFEST.toml` and a page number of that
document, for example [RM18 p.3169]. Values marked **PAR** are believed correct but not found verbatim
in a pinned document; the owning parity task (M4-PAR-01 to M4-PAR-03) measures them against Resolve and
corrects this spec, the code and the tests in one commit.

---

## Table of contents

1. [Scope and parity rules](#1-scope-and-parity-rules)
2. [Page layout](#2-page-layout)
3. [Colour science](#3-colour-science)
4. [Colour management and Color Space Transform](#4-colour-management-and-color-space-transform)
5. [Node graph](#5-node-graph)
6. [Node evaluation, keys and mixers](#6-node-evaluation-keys-and-mixers)
7. [Primary grading palettes](#7-primary-grading-palettes)
8. [Secondary grading palettes](#8-secondary-grading-palettes)
9. [LUTs](#9-luts)
10. [Gallery, stills, PowerGrades and grade management](#10-gallery-stills-powergrades-and-grade-management)
11. [Scopes](#11-scopes)
12. [Viewer](#12-viewer)
13. [Keyboard](#13-keyboard)
14. [Verification and tolerances](#14-verification-and-tolerances)

---

## 1. Scope and parity rules

1. **Functional 1:1.** Every control listed in this document MUST exist with the same name, range,
   neutral value, direction and interaction as its Resolve counterpart. A colourist who knows Resolve
   MUST be able to reach every control without documentation.
2. **Numerical parity where published.** Where Blackmagic publishes the math (DaVinci Wide Gamut,
   DaVinci Intermediate [DWG-DI]) Umbra MUST match it exactly. Where the math is not published
   (wheel curves, qualifier softness profiles, Color Warper interpolation) Umbra defines its own
   math in this document and parity is perceptual, checked by the PAR tasks against reference frames.
3. **Modifications.** Umbra deviates from Resolve only where listed in the "Umbra extension" notes of
   each section. Extensions never change the default behaviour of a Resolve-equivalent control.
4. **Naming.** Umbra Wide Gamut (UWG) and Umbra Intermediate (UI) are exactly DaVinci Wide Gamut and
   DaVinci Intermediate under Umbra names (ADR-0004). Files written by Umbra MAY label them
   `DaVinci Wide Gamut` / `DaVinci Intermediate` in interchange metadata (EXR chromaticities, OCIO
   colourspace aliases) because those are the industry names.

---

## 2. Page layout

The default Color page workspace (`assets/workspaces/umbra-default.toml`, page `color`) mirrors the
Resolve layout [BG20, Color page chapter]:

```text
+-------------------------------------------------------------------------------+
| Gallery | Viewer (with wipe/split, highlight)                 | Node Editor    |
| LUTs    |                                                     |                |
+---------+-----------------------------------------------------+----------------+
| Thumbnail timeline / mini timeline                                            |
+-------------------------------------------------------------------------------+
| Left palettes: Camera Raw | Color Match | Primaries | HDR | RGB Mixer | Motion Effects |
| Center palettes: Curves | Warper | Qualifier | Windows | Tracker | Magic Mask* | Blur | Key | Sizing | 3D* |
| Right: Scopes | Info  (Keyframes panel docks here when open)                   |
+-------------------------------------------------------------------------------+
| Page switcher: Media  Edit  Stage  Color  Audio  Deliver                       |
+-------------------------------------------------------------------------------+
```

`*` Magic Mask (neural segmentation) and 3D (stereo) are out of scope for v1; their palette slots are
reserved and show "Not available in this version" (exit path listed in `docs/STATUS.md` once a stub
exists). Every panel can be torn off into an OS window (ARCHITECTURE section 10); the
`dual-monitor-grading` preset moves Scopes to a second monitor.

---

## 3. Colour science

### 3.1 Spaces and code values

| Term | Meaning |
|---|---|
| Scene-linear | Relative scene light; 0.18 = mid grey, 1.0 = diffuse white. Values above 1 and below 0 are legal and preserved |
| Grading space | Encoding the node graph operates in: Umbra Intermediate (default) or ACEScct |
| Code value | A value in the grading space or in a display encoding, nominally 0..1, never clamped inside the pipeline |
| Display-referred | Output of the output transform, nominally 0..1 for SDR, PQ 0..1 = 0..10 000 nits |

Nothing in the grading pipeline clamps. Clamping happens only in the final encode to integer formats
and in the viewer swapchain.

### 3.2 Gamuts

Primaries are given as CIE 1931 xy chromaticities. RGB to XYZ matrices are **derived** from the
chromaticities with the normalised primary matrix method of SMPTE RP 177 (`umbra-color::gamut::rgb_to_xyz`)
and compared with published matrices in tests. Chromatic adaptation between different white points
uses Bradford (`gamut::bradford`); conversions between gamuts sharing a white point are a single
matrix (`gamut::conversion`, tolerance 1e-12 on the white point comparison).

| Gamut | R | G | B | White | Source |
|---|---|---|---|---|---|
| Umbra Wide Gamut (= DaVinci Wide Gamut) | 0.8000, 0.3130 | 0.1682, 0.9877 | 0.0790, -0.1155 | D65 0.3127, 0.3290 | [DWG-DI p.3] |
| Rec.709 / sRGB | 0.640, 0.330 | 0.300, 0.600 | 0.150, 0.060 | D65 | ITU-R BT.709-6 |
| DCI-P3 D65 (Display P3) | 0.680, 0.320 | 0.265, 0.690 | 0.150, 0.060 | D65 | SMPTE EG 432-1 |
| Rec.2020 | 0.708, 0.292 | 0.170, 0.797 | 0.131, 0.046 | D65 | ITU-R BT.2020-2 |
| ACES AP0 | 0.7347, 0.2653 | 0.0000, 1.0000 | 0.0001, -0.0770 | 0.32168, 0.33767 | SMPTE ST 2065-1 |
| ACES AP1 | 0.713, 0.293 | 0.165, 0.830 | 0.128, 0.044 | 0.32168, 0.33767 | S-2014-004 |

Check value (test `gamut::tests`): the derived UWG RGB to XYZ matrix MUST equal the published matrix
[DWG-DI p.3] within 1e-6:

```text
| 0.70062239  0.14877482  0.10105872 |
| 0.27411851  0.87363190 -0.14775041 |
|-0.09896291 -0.13789533  1.32591599 |
```

### 3.3 Transfer functions

All transfer functions exist twice: `crates/umbra-color/src/transfer.rs` (f64 reference) and
`shaders/common/color.wgsl` (f32). Constants MUST be byte-identical decimal literals in both.

**Umbra Intermediate (= DaVinci Intermediate)** [DWG-DI p.4]:

```text
A = 0.0075   B = 7.0   C = 0.07329248   M = 10.44426855
LIN_CUT = 0.00262409   LOG_CUT = 0.02740668
encode(L) = C * (log2(L + A) + B)   if L > LIN_CUT,   else L * M
decode(V) = 2^(V / C - B) - A       if V > LOG_CUT,   else V / M
```

Mid grey 0.18 encodes to 0.336043 (test value).

**ACEScct** (S-2016-001):

```text
X_BRK = 0.0078125   Y_BRK = 0.155251141552511
A = 10.5402377416545   B = 0.0729055341958355
encode(x) = A * x + B                 if x <= X_BRK,   else (log2(x) + 9.72) / 17.52
decode(y) = (y - B) / A               if y <= Y_BRK,   else 2^(y * 17.52 - 9.72)
```

**sRGB** (IEC 61966-2-1 piecewise), **BT.1886** (pure 2.4 power, Lw = 1, Lb = 0, as Resolve's
"Gamma 2.4"), **PQ** (SMPTE ST 2084, m1 = 2610/16384, m2 = 2523/4096 x 128, c1 = 3424/4096,
c2 = 2413/4096 x 32, c3 = 2392/4096 x 32; 1.0 = 10 000 nits, scene-linear 1.0 maps to 100 nits by
default; inverse EOTF clamps the signal domain to `[0, 1]` to guard the ST 2084 asymptote against
chroma upsampling overshoot), **HLG** (ITU-R BT.2100, a = 0.17883277, b = 0.28466892, c = 0.55991073).

Camera log curves (ARRI LogC3/LogC4, Sony S-Log3, Canon Log 2/3, Panasonic V-Log, RED Log3G10,
Blackmagic Film Gen 5, Fujifilm F-Log/F-Log2, Nikon N-Log, DJI D-Log) come from the OCIO config
(built-in config `builtin://umbra-studio-v1`, shipped as
`assets/ocio/umbra-studio-v1/config.ocio`, M4-01) and are baked into a 1D shaper + 65^3 LUT per input transform.
Each camera log MUST have a round-trip test (encode/decode, max error 1e-5 over its legal range)
in `tests/cpp/test_ocio.cpp`.

### 3.4 Luma coefficients

`LumaWeights` (`luma.rs`) selects Rec.709 (Kr 0.2126, Kg 0.7152, Kb 0.0722) for Rec.709, P3 and UWG
grading, and Rec.2020 (0.2627, 0.6780, 0.0593) for Rec.2020 and HDR timelines. Y'CbCr conversions
used by Saturation, Hue, qualifiers and scopes are
`Cb = (B - Y) / (2 (1 - Kb))`, `Cr = (R - Y) / (2 (1 - Kr))` without range scaling.

---

## 4. Colour management and Color Space Transform

### 4.1 Project colour science

`ProjectSettings.color_science` (`umbra-core::project`):

| Value | Timeline (working) space | Grading space | Equivalent in Resolve |
|---|---|---|---|
| `UmbraManaged` (default) | UWG scene-linear | Umbra Intermediate | DaVinci YRGB Color Managed, "DaVinci Wide Gamut Intermediate" preset |
| `AcesCct` | ACES AP1 linear | ACEScct | ACEScct |
| `Unmanaged` | as decoded (display-referred) | same | DaVinci YRGB |

The defaults of `UmbraManaged` (the Resolve "SDR Rec.709" output preset applied to a DWG/Intermediate
timeline):

| Setting | Default |
|---|---|
| Input colour space (per clip, overridable) | from media metadata (camera log from OCIO rules), else Rec.709 Gamma 2.4 |
| Timeline colour space | Umbra Wide Gamut / Umbra Intermediate |
| Output colour space | Rec.709 Gamma 2.4 |
| Input DRT | None |
| Output DRT | Umbra Tone Map (section 4.3); default `OutputDrt::None` until `M4-PAR-02` calibrates SDR white rolloff (`PAR-COL-DRT-1`) |
| Use inverse DRT for SDR to HDR conversion | on |
| Timeline working luminance | 1000 nits (HDR range for tone mapping) |
| Process node LUTs in | grading space (Resolve's "Process Node LUTs In" [RM18 p.1540], default "Timeline color space") |

Note `PAR-COL-DRT-1`: the closed-form extended Reinhard in section 4.3 anchors `0.18 -> 0.18` and
`10.0 -> 1.0`, which pulls SDR diffuse white `1.0` down to `~0.535`. `ProjectSettings.color_management`
therefore exposes `output_drt: OutputDrt` and `gamut_mapping: GamutMapping` defaulting to `None`
so existing SDR generators, text and Photo goldens preserve 1.0 white until `M4-PAR-02` measures
Resolve 21's DaVinci Tone Mapping ramp.

### 4.2 Input and output transforms

* Input: `decode(input_tf)` then 3x3 to UWG (`csc.wgsl` for analytic spaces, `lut3d.wgsl` with a 1D
  shaper for OCIO camera spaces).
* Output: UWG to output gamut 3x3, optional tone map (4.3), gamut compression (4.4), `encode(output_tf)`.
* The Color Space Transform node (`ColorNodeKind::ColorSpaceTransform`) exposes the same chain with
  explicit input/output gamut, gamma, tone mapping method and gamut mapping method, plus "Apply
  Forward OOTF" / "Apply Inverse OOTF" toggles.

### 4.3 Tone mapping

Resolve's DaVinci tone mapping curve is unpublished. Umbra defines **Umbra Tone Map** as a
documented curve with the same role:

```text
input: scene-linear luminance-preserving RGB, max per pixel m = max(r, g, b)
Lmax_in  = timeline working luminance / 100     (default 10.0, i.e. 1000 nits)
Lmax_out = output peak / 100                    (SDR: 1.0, PQ 1000: 10.0)
grey stays 0.18 (Adaptation 9.0 by default; slider range 0..20)
compressed m' = m * (1 + m / Lmax_in^2) / (1 + m)        (extended Reinhard)
scaled so that 0.18 maps to 0.18 and Lmax_in maps to Lmax_out, then
RGB' = RGB * (m' / m)                                    (hue-preserving ratio)
```

The PAR task M4-PAR-02 compares a 21-step exposure ramp against Resolve 20 and MAY replace the
compression function; the interface (inputs, adaptation, max luminance) is fixed.

### 4.4 Gamut compression

"Saturation Compression" method (Resolve gamut mapping option): distance from the achromatic axis
`d = (max(rgb) - c) / max(rgb)` per channel is compressed above threshold 0.8 with the ACES
Reference Gamut Compression parametric curve (power 1.2, limits per channel from the source gamut),
which is published (ACES RGC, S-2021-001 equivalent).

---

## 5. Node graph

### 5.1 Grade levels

Each clip has a **Clip** grade; clips in a group additionally share a **Pre-Clip** and a
**Post-Clip** group grade; every timeline has one **Timeline** grade [RM18 p.3166]. Evaluation order
and placement are fixed by ARCHITECTURE section 2: Pre-Clip, Clip, Post-Clip per clip before track
compositing; Timeline after compositing. The Node Editor shows the level being edited with the
Resolve dot selector (two dots: Clip / Timeline; four dots in a group: Pre-Clip / Clip / Post-Clip /
Timeline).

### 5.2 Node kinds

Model: `umbra-core::color_graph::ColorNodeKind`.

| Kind | Inputs | Outputs | Behaviour |
|---|---|---|---|
| `Source` | none | RGB, Key (alpha of the clip) | graph entry, grading-space image |
| `Output` | RGB, Alpha (optional) | | graph exit; Alpha input feeds clip alpha when "Alpha Output" is enabled [RM18 p.2861] |
| `Corrector` | RGB, Key | RGB, Key | all palettes in section 7 and 8 |
| `Outside` | RGB, Key | RGB, Key | Corrector whose Key Input Invert is on [RM18 p.3179] |
| `ParallelMixer` | N RGB | RGB | section 6.3 |
| `LayerMixer` | N RGB | RGB | section 6.4 |
| `KeyMixer` | N Key | Key | section 6.5 |
| `Splitter` | RGB | 3 RGB (R, G, B isolated) | each output carries one channel replicated |
| `Combiner` | 3 RGB | RGB | takes R from input 1, G from 2, B from 3 |
| `Shared` | as Corrector | | one Corrector state referenced by many grades; edits ripple; lockable [RM18 p.3137] |
| `Compound` | RGB, Key | RGB, Key | a collapsed sub-graph; open with Ctrl+double-click |
| `ColorSpaceTransform` | RGB | RGB | section 4.2 |
| `CustomWgsl` | RGB, Key | RGB, Key | Umbra extension: user FX shader (SPEC_EDIT_MEDIA_AUDIO_DELIVER section 12.2) |

### 5.3 Ports and edges

* Ports are typed: `Port::Rgb(i)` (green square in the UI) and `Port::Key(i)` (blue triangle).
  An edge MUST connect ports of the same type; the editor rejects mismatches.
* Exception: a Key output MAY connect to an RGB input; the key is replicated to R, G and B, as in
  Resolve [RM18 p.3182].
* One output may feed any number of inputs; one input accepts exactly one edge.
* The graph MUST be acyclic (`NodeGraph::topo_order` returns `None` for cycles; the editor refuses the
  edge that would create one).
* Nodes are numbered in creation order (`label_number`), shown in the node header with an optional
  label, exactly like Resolve.

### 5.4 Editing operations

| Operation | Command id | Effect on graph |
|---|---|---|
| Add Serial | `color.add_serial` | new Corrector after the selected node on its RGB path; key output of the selected node also routed to the new node's key input |
| Add Serial Before | `color.add_serial_before` | new Corrector before the selected node |
| Append Node | `color.append_node` | new Corrector before the Output node |
| Add Parallel | `color.add_parallel` | selected node and a new node fed by the same input, joined by a Parallel Mixer (existing mixer gains an input instead) |
| Add Layer | `color.add_layer` | same as parallel with a Layer Mixer; the new node is on the bottom (higher priority) input |
| Add Outside | `color.add_outside` | new Outside node after the selected node, its key input fed by the selected node's key output |
| Add Splitter/Combiner | `color.add_splitter_combiner` | Splitter, three Correctors, Combiner, inserted after the selected node |
| Add Serial + window | `color.add_serial_cpw` / `lpw` / `ppw` / `pcw` | serial node with a circular / linear / polygon / curve window enabled |
| Enable/Disable node | `color.toggle_node` | disabled node passes its RGB input through unchanged |
| Enable/Disable all nodes | `color.toggle_all_nodes` | toggles every node of the current grade |
| Bypass all grades | `color.bypass_all` | viewer shows ungraded image (colour management still applied) |
| Reset node | `color.reset_node` | node state back to defaults, keeps connections and label |

All operations are `Command`s (undoable, ARCHITECTURE section 4 rule 1).

---

## 6. Node evaluation, keys and mixers

### 6.1 Corrector order of operations

Inside one Corrector node the operations run in this order, which is the published Resolve order
[RM18 p.3169]. Rows marked "n/a v1" are reserved positions; rows 1 and 2 are Studio features (M8).

| # | Operation | Umbra implementation | Task |
|---|---|---|---|
| 1 | Motion Blur | Motion Effects pass (SPEC_STUDIO 1.3) | M8-11 |
| 2 | Noise Reduction (temporal/spatial) | Motion Effects pass (SPEC_STUDIO 1.3) | M8-11 |
| 3 | Effects (Resolve FX / OpenFX) | `CustomWgsl` user FX in this slot when hosted in a node | M7-16 |
| 4 | Auto Color / Shot Match | n/a v1 | |
| 5 | Chart Color Match | n/a v1 | |
| 6 | Shadow and Highlight recovery | primaries extras pass (7.1.6) | M4-06 |
| 7 | Midtone Detail | primaries extras pass (7.1.5) | M4-06 |
| 8 | Color Boost | primaries extras pass (7.1.7) | M4-06 |
| 9 | Temperature / Tint | primaries extras pass (7.1.4) | M4-06 |
| 10 | HDR palette | `hdr_wheels.wgsl` (7.3) | M4-08 |
| 11 | Lift / Gamma / Gain | `primaries.wgsl` (7.1) | M4-06 |
| 12 | Contrast / Pivot | `primaries.wgsl` | M4-06 |
| 13 | Custom Curves | `curves.wgsl` row 0 (7.4) | M4-09 |
| 14 | Log controls (Shadow/Midtone/Highlight and Offset) | `log_wheels.wgsl` (7.2) | M4-07 |
| 15 | Hue / Saturation | `primaries.wgsl` | M4-06 |
| 16 | 1D or 3D LUT | `lut3d.wgsl` (9) | M4-05 |
| 17 | HSL Curves | `curves.wgsl` rows 1 to 6 | M4-09 |
| 18 | Color Warper | `color_warper.wgsl` (8.1) | M5-01 |
| 19 | Channel Mix (RGB Mixer) | `primaries.wgsl` extras (7.5) | M4-06 |
| 20 | Soft Clip | `curves.wgsl` soft clip lanes (7.4.3) | M4-09 |
| 21 | Defocus (Blur / Sharpen / Mist) | `blur_sharpen_mist.wgsl` (8.5) | M5-05 |
| 22 | Node Sizing | `layer_transform.wgsl` | M4-03 |

The key of the node (qualifier, windows, key input, section 6.6) is computed from the node's **input**
image, before any of the operations above, and limits the result through the key output (6.7).

#### 6.1.1 Fused and split compilation

The render graph compiler (M4-03) emits one pass per non-neutral row. As an optimisation, rows 11,
12, 14 (Offset only) and 15 are fused into a single `primaries.wgsl` dispatch **only when** row 13 is
the identity curve and the Log Shadow/Midtone/Highlight wheels are zero; in that case the fused pass
applies Offset after Contrast exactly as row 14 would. Otherwise the compiler MUST split:

1. `primaries.wgsl` with offset 0, hue 50, saturation 50 (rows 11 and 12),
2. `curves.wgsl` (row 13),
3. `log_wheels.wgsl` with its contrast lane set to 1.0 (Contrast already applied) and the node's Offset (row 14),
4. `primaries.wgsl` with neutral Lift/Gamma/Gain, contrast 1, offset 0 and the node's Hue and Saturation (row 15).

Test M4-03-T2: for 1 000 random Corrector states with identity curves and zero log wheels, fused and
split compilation MUST agree within 1e-6.

### 6.2 LUT position inside a node

Resolve applies a node LUT after the Log controls ([RM18 p.2932]: "LUTs are applied after Log
control adjustments"), which is row 16. `LutPosition::Post` (default) implements that.
`LutPosition::Pre` is an Umbra extension that applies the LUT at row 0 (before all operations), useful
for normalising log footage in the same node; it is off by default. M4-PAR-03 confirms the default
against Resolve with a LUT plus Lift adjustment in one node.

### 6.3 Parallel Mixer

Inputs `I_1..I_n` all derive from the same upstream image `S`. Output:

```text
out = S + sum_i (I_i - S) / n        (n = number of connected inputs)
```

So the result equals the average of the inputs; a single connected input passes through. This matches
the Resolve behaviour that parallel nodes contribute equally [RM18 p.3172].

### 6.4 Layer Mixer

Inputs are stacked; the **bottom (highest-numbered) input has priority** [RM18 p.3174]:

```text
acc = I_1
for i in 2..n:  acc = composite(mode_i, acc, I_i, alpha = key_i * key_output_gain_i)
```

`composite` is one of the Layer Mixer composite modes (Normal, Add, Subtract, Multiply, Screen,
Overlay, Lighten, Darken, Difference, Color Dodge, Color Burn, Hard Light, Soft Light, Linear Light,
Vivid Light, Pin Light, Hue, Saturation, Color, Luminosity), implemented with the same functions as
the timeline composite modes (`shaders/compositing/blend_modes.wgsl`, SPEC_EDIT_MEDIA_AUDIO_DELIVER
section 4.6). `node_mixers.wgsl` folds the stack pairwise in input order. Converting a Layer Mixer to a
Parallel Mixer and back is a command that keeps all inputs.

### 6.5 Key Mixer

Each input `i` has Gain `g_i` (default 1.0), Offset `o_i` (default 0.0), Invert, and an operation
Add or Subtract [RM18 p.3198]. Output parameters: Invert, Gain, Offset.

```text
k_i' = clamp(g_i * (invert_i ? 1 - k_i : k_i) + o_i, 0, 1)
acc  = 0
for each input i in input order:
    Add:       acc = clamp(acc + k_i', 0, 1)
    Subtract:  acc = clamp(acc - k_i', 0, 1)
out  = clamp(gain * (invert ? 1 - acc : acc) + offset, 0, 1)
```

The Add operation is a saturating sum (PAR: Resolve documents Add/Subtract but not the formula;
M4-PAR-01 compares two overlapping soft circles).

### 6.6 Node key (Key palette)

Per Corrector node [RM18 p.3198]:

| Group | Control | Range | Default | Meaning |
|---|---|---|---|---|
| Key Input | Invert | bool | off | inverts the incoming key |
| Key Input | Matte / Mask | enum | Matte | Matte: intersect with internal key; Mask: add to it |
| Key Input | Gain | 0..2 | 1.00 | strength |
| Key Input | Offset | -1..1 | 0.00 | contrast/lift of the key |
| Key Input | Blur Radius / H/V Ratio | 0..100 / 0..1 | 0 / 0.50 | blur of the incoming key |
| Key Output | Invert | bool | off | inverts the final key |
| Key Output | Gain | 0..2 | 1.00 | strength of the node's whole contribution; 0 = node has no effect [RM18 p.3177] |
| Key Output | Offset | -1..1 | 0.00 | contrast of the output key |
| Qualifier | Invert | bool | off | inverts the qualifier key |
| Qualifier | Matte / Mask | enum | Matte | Matte: qualifier and windows intersect; Mask: they add |
| Qualifier | Gain / Offset | 0..2 / -1..1 | 1.00 / 0.00 | |

Internal key composition:

```text
q   = qualifier key (8.2) adjusted by Qualifier gain/offset/invert, or 1 if the qualifier is off
w   = union of enabled windows (8.3; each window inside/outside), or 1 if none
int = qualifier_matte ? q * w : clamp(q + w - q*w, 0, 1)          (Matte = intersection, Mask = union)
kin = key input adjusted by gain/offset/invert/blur, or 1 if unconnected
k   = input_matte ? int * kin : clamp(int + kin - int*kin, 0, 1)
key = clamp(out_gain * (out_invert ? 1 - k : k) + out_offset, 0, 1)
```

### 6.7 Applying the key

```text
node_rgb_out = mix(node_rgb_in, processed_rgb, key)      (key in 0..1, may exceed 1 when out_gain > 1
                                                          is applied to soft keys, then clamped)
node_key_out = key
```

`node_mixers.wgsl` implements the mix; the key is carried in the alpha channel of intermediate
textures between key-producing and key-consuming passes (the image alpha of the clip is carried
separately in a second texture so it is never overwritten).

---

## 7. Primary grading palettes

### 7.1 Primaries (Color Wheels and Primaries Bars)

CPU reference `crates/umbra-color/src/primaries.rs`, shader `shaders/color/primaries.wgsl`. All
values operate on grading-space code values.

#### 7.1.1 Controls

| Control | UI range | UI neutral | Internal | Source |
|---|---|---|---|---|
| Lift R/G/B/Y | -1.00..1.00 (wheel), bars -1..1 | 0.00 | additive, `L` | [RM18 p.2917] |
| Gamma R/G/B/Y | -1.00..1.00 | 0.00 | `p = 2^(-2 gamma)` | |
| Gain R/G/B/Y | 0.00..16.00 | 1.00 | multiplicative | |
| Offset R/G/B, master | 0..100 shown, neutral 25.00 | 25.00 | `offset = (ui - 25) / 100` (scale PAR, M4-PAR-01) | [RM18 p.2935] |
| Contrast | 0.000..2.000 | 1.000 | slope | [RM18 p.2924] |
| Pivot | 0.000..1.000 | 0.435 | code value | |
| Midtone Detail | -100..100 | 0 | 7.1.5 | [RM18 p.2924] |
| Color Boost | -100..100 | 0 | 7.1.7 | |
| Shadows / Highlights | -100..100 | 0 | 7.1.6 | |
| Saturation | 0..100 | 50 | `s = ui / 50` (100 doubles) | [RM18 p.2925] |
| Hue | 0..100 | 50 | rotation `(ui - 50) / 50 * 180 deg` | [RM18 p.2925] |
| Lum Mix | 0..100 | 100 | blend of YRGB and Y-only master | [RM18 p.2925] |
| Temp | -4000..4000 K offset | 0 | 7.1.4 | |
| Tint | -100..100 | 0 | 7.1.4 | [RM18 p.2924] |

Wheel interaction: dragging the colour ball changes R, G, B by a balanced amount (sum of changes
zero, so the master is unaffected); the ring below each wheel drags the Y (master) value; double-click
on a wheel's reset icon resets that wheel; Alt+drag on the ball is a fine adjustment (one tenth speed).

#### 7.1.2 Math (normative order)

```text
for each channel c in R, G, B:
  equal_c  = lgg(x_c, gamma_c + gamma_Y, lift_c + lift_Y, gain_c * gain_Y)          YRGB master
  chroma_c = lgg(x_c, gamma_c,           lift_c,          gain_c)                    no master
  lgg(x, g, l, k) = (l + sgn(x)|x|^(2^(-2g)) * (1 - l)) * k
y0 = luma(chroma), y1 = lgg(y0, gamma_Y, lift_Y, gain_Y)
lum_only_c = chroma_c + (y1 - y0)                                                   Y-only master
out_c = lum_only_c + (lum_mix / 100) * (equal_c - lum_only_c)
out_c = (out_c - pivot) * contrast + pivot
out_c = out_c + offset_c                       (Log stage, [RM18 p.3169]; Lum Mix never applies)
(Y, Cb, Cr) = ycbcr(out); rotate (Cb, Cr) by hue angle; scale by saturation; back to RGB
```

Properties enforced by tests in `primaries.rs`: neutral settings are the identity; Lift pins 1.0,
Gain pins 0.0, Gamma pins 0.0 and 1.0; Saturation 0 gives a grey of the same luma; Contrast pivots at
the pivot; Lum Mix 0 preserves the colour differences when only the master changes; Offset is applied
after Gain and Contrast.

"Use S-curve for contrast" (project setting, default on [RM18 p.2924]): when on, Contrast is applied
through the soft curve `s(x) = pivot + (x - pivot) * contrast / (1 + |x - pivot| * (contrast - 1) * k)`
with `k = 1.0` for contrast > 1 (no change for contrast <= 1), which avoids hard clipping of shadows
and highlights. PAR M4-PAR-01 measures Resolve's S-curve on a ramp and fixes `k`.

#### 7.1.3 Lum Mix and RGB

At Lum Mix 100, changing a single channel of a master-tied control causes compensation in the other
two channels to hold luma constant [RM18 p.2925]; the formula above implements this through the
`equal` branch because master Y is applied identically to the three channels. Offset is never
affected by Lum Mix [RM18 p.2936].

#### 7.1.4 Temperature and Tint

Temp shifts the white balance along the Planckian locus: target white
`xy = D65 + cct_to_xy(6500 + temp) - cct_to_xy(6500)` (relative to D65, so Temp 0 is the identity)
(`gamut::cct_to_xy`, Kim et al. cubic spline approximation, valid 1667..25000 K), adaptation matrix
`bradford(D65, target)^-1` applied in linear light (decode grading space, apply, encode). Tint moves
the target white perpendicular to the locus by `tint / 100 * 0.02` in uv (CIE 1960). Both are Gain
operations [RM18 p.2924] and pin black.

#### 7.1.5 Midtone Detail

Local contrast: `base = gaussian(Y, sigma = 0.01 * image_height)`, `detail = Y - base`,
`w = exp(-((Y - 0.5) / 0.25)^2)` (midtone weight), `Y' = Y + (md / 100) * 1.5 * w * detail * edge`, where
`edge = smoothstep(0, 0.05, |detail|)` for positive values (raises high-detail regions) and
`1 - smoothstep(0, 0.05, |detail|)` for negative values (softens low-detail regions), matching the
behaviour described in [RM18 p.2924]. RGB is scaled by `Y' / Y`. Midtone Detail and Shadows /
Highlights (7.1.6) both read `Y` and the blurs from the luma after Primaries, and the two tone terms
add into one `Y'`.

#### 7.1.6 Shadows and Highlights

Shadows (Resolve: "retrieves shadow detail") and Highlights ("retrieve blown-out highlight detail")
[RM18 p.2924] are tone operators on a blurred luma mask:
`m = gaussian(Y, sigma = 0.02 * image_height)`; shadows weight `ws = 1 - smoothstep(0.0, 0.4, m)`,
highlights weight `wh = smoothstep(0.6, 1.0, m)`;
`Y' = Y + (sh / 100) * 0.25 * ws * (1 - Y) - (hl / 100) * 0.25 * wh * Y` (signs follow the UI: positive
Shadows lightens, negative Highlights darkens, i.e. `hl` enters negated as in Resolve).

#### 7.1.7 Color Boost

Vibrance: `s = chroma magnitude sqrt(Cb^2 + Cr^2)`, `w = 1 - smoothstep(0, 0.25, s)`;
`factor = 1 + (boost / 100) * w`; Cb and Cr are multiplied by `factor` [RM18 p.2924].

### 7.2 Log wheels

Shader `log_wheels.wgsl`, model `LogWheels`. Controls: Shadow, Midtone, Highlight colour wheels and
masters, Offset (shared with 7.1), Low Range (default **0.333**, confirmed in Resolve 21.1.1 capture `g05_color_primaries_log.png`), High Range (default **0.550**,
confirmed in `g05_color_primaries_log.png`), Contrast and Pivot (shared with Primaries; applied once, see 6.1.1). Offset displays `25.00` neutral in both `g04_color_primaries_mode2.png` and `g05_color_primaries_log.png`.

```text
ws = 1 - smoothstep(0, low_range, x)
wh = smoothstep(high_range, 1, x)
wm = max(1 - ws - wh, 0)
x' = x + ws * shadow_c + wm * midtone_c + wh * highlight_c + offset_c
```

Low Range moves the shadow/midtone border and High Range moves the midtone/highlight border
[RM18 p.2935]; the overlap is fixed (the smoothstep widths), as in Resolve where "the amount of overlap
between each range cannot" be changed. Wheels are additive offsets in code-value space, designed for
log-encoded data (Resolve warns of solarisation on normalised images; Umbra does the same).

### 7.3 HDR palette

Shader `hdr_wheels.wgsl`, model `HdrWheels`. Zones Black, Dark, Shadow, Light, Highlight, Specular and
Global [RM18 p.2956]. Default ranges in stops relative to the zone pivot (0 = 18 % grey): Black -6,
Note `PAR-COL-HDR-1`: clean-room Resolve 21.1.1 capture `g06_color_hdr.png` displays Dark range `-1.50` / falloff `0.20`, Shadow `+1.00` / `0.22`, Light `-1.00` / `0.22`, Global Exp `0.00` Sat `1.00`. Live ramp measurement in a Resolve session is required to confirm whether Resolve displays zone thresholds relative to the adjacent zone or absolute EV before changing `HdrWheels::default()`.
Dark -4, Shadow -2, Light +2, Highlight +4 (Resolve: "The Specular zone starts at 4 stops" is the
Specular Min Range in Resolve 17+; Umbra uses Highlight +4, Specular +6 and M4-PAR-02 aligns these
defaults with the Resolve 20 Zone graph), Specular +6; Falloff 0.5 stop for each zone.

```text
work in scene-linear (the compiler brackets the pass with grading-space decode/encode)
c  = rgb + black_offset
s  = log2(max(luma(c), 1e-6) / 0.18)            stops from grey
for each enabled zone z:
  r = range_z + pivot
  w = (range_z < 0) ? 1 - smoothstep(r - fall, r + fall, s)     (Max Range zone, affects darker)
                    :     smoothstep(r - fall, r + fall, s)     (Min Range zone, affects brighter)
  Global: w = 1
  stops  += w * exposure_z
  chroma += w * (cb_z, cr_z)
  sat    *= mix(1, saturation_z, w)
c   = c * 2^stops
YCC = ycbcr(c);  Cb' = Cb * sat + chroma.x * Y;  Cr' = Cr * sat + chroma.y * Y
```

Each zone shows its Range value in stops and a preview toggle that renders affected pixels in colour
and others black (Viewer highlight path, 12.3).

### 7.4 Curves

Shader `curves.wgsl`; splines evaluated on the CPU (`umbra-color::curves`, M4-09) and baked into a
1024 x 9 `Rgba32Float` texture:

| Row | Curve | X | Y meaning | Neutral |
|---|---|---|---|---|
| 0 | Custom R, G, B, Y (packed rgba) | code value 0..1 | output code value | identity |
| 1 | Hue vs Hue | hue 0..1 (wraps) | hue offset in turns | 0 |
| 2 | Hue vs Sat | hue | saturation gain | 1 |
| 3 | Hue vs Lum | hue | luma offset | 0 |
| 4 | Lum vs Sat | luma | saturation gain | 1 |
| 5 | Sat vs Sat | saturation | saturation gain | 1 |
| 6 | Sat vs Lum | saturation | luma offset | 0 |

#### 7.4.1 Custom curves

Control points are interpolated with a monotone cubic Hermite spline (Fritsch-Carlson), which never
overshoots; Resolve's custom curves are visually monotone between points. Inputs outside 0..1 are
extrapolated linearly with the end tangents (no clipping). YRGB ganged editing (default) moves all
three; the Y curve is a luma-only change mixed through Lum Mix like 7.1.3. Curve intensity sliders
(0..100, default 100) scale each curve's deviation from identity.

#### 7.4.2 HSL curves

Periodic Catmull-Rom spline over hue with six default points at the primary and secondary hues
(R, Y, G, C, B, M) at neutral; the curve editor provides the Resolve swatch buttons that add those
points. Hue is computed with `luma::hue_turns(Cb, Cr)`; saturation is the chroma magnitude normalised
so that 100 % Rec.709 red equals 1.0.

#### 7.4.3 Soft clip

Per channel Low and High soft clip (0..100, default 0) and Low/High Softness: values beyond the
threshold are compressed with `t + (x - t) / (1 + (x - t) / soft)` on the high side and mirrored on the
low side.

### 7.5 RGB Mixer

3x3 matrix, rows R, G, B output, columns R, G, B input, neutral identity, each value -2..3, with
"Preserve Luminance" (on by default: the matrix is renormalised so luma of white is unchanged) and
Monochrome mode (single output row replicated). Applied at row 19 of 6.1.

---

## 8. Secondary grading palettes

### 8.1 Color Warper

Shader `color_warper.wgsl`, model `ColorWarper`. Two meshes:

* **Hue-Saturation**: polar grid, default 12 hue spokes x 4 saturation rings (Resolve default 6 x 4
  "Resolution" selectable 6 to 36 spokes; Umbra exposes 6, 12, 18, 24, 36 and defaults to 12, PAR),
  `max_sat` 1.0. Dragging a vertex moves hue (around the circle) and saturation (radially).
* **Chroma-Luma**: grid of chroma direction x luma, default resolution 8, moving luma at constant chroma.

Pinned vertices stay fixed; the CPU solves the displacement of free vertices with a thin-plate spline
over pinned and moved vertices and bakes a dense field (256 hue x 64 saturation) storing
`(delta_hue_turns, sat_gain, luma_offset)`, sampled bilinearly with hue wrap-around. Range selection,
"Rotate" and "Pinch" tools act on selected vertices.

### 8.2 Qualifier

Shader `qualifier.wgsl`, model `Qualifier`, `MatteFinesse`.

Modes: HSL (default), RGB, Luminance, 3D (point cloud picker, Umbra builds a 32^3 occupancy grid of
picked samples and softens with distance). HSL parameters (each with low, high, low soft, high soft;
hue uses centre, width, soft, symmetry): Hue, Saturation, Luminance, each enable-able. Picker tools:
Picker (replace), Picker Add (+), Picker Subtract (-), Feather Add/Subtract. Sampling with the picker
takes the 5x5 neighbourhood of the clicked pixel in the node's input image.

```text
range(x; lo, hi, slo, shi) = smoothstep(lo - slo, lo, x) * (1 - smoothstep(hi, hi + shi, x))
hue evaluated at h, h - 1, h + 1, max taken (circular)
key = hue_term * sat_term * lum_term       (disabled terms = 1)
```

**Matte Finesse** [RM18 p.3410], applied in this order after the raw key:

| Control | Range | Default | Operation |
|---|---|---|---|
| Pre-Filter | 0..100 | 0 | small Gaussian on the input before keying |
| Clean Black | 0..100 | 0 | morphological open on near-black regions of the key |
| Clean White | 0..100 | 0 | morphological close on near-white regions |
| Black Clip | 0..100 | 0 | `k = max(k - bc/100, 0) / (1 - bc/100)` |
| White Clip | 0..100 | 100 | `k = min(k / (wc/100), 1)` |
| Blur Radius | 0..100 | 0 | Gaussian, sigma = radius * 0.1 % of height |
| In/Out Ratio | -100..100 | 0 | blur biased inward (negative) or outward (positive) |
| Morph Operation | Shrink / Grow / Open / Close, radius 0..100, iterations 1..10 | radius 0, 1 | |
| Denoise | 0..100 | 0 | bilateral filter on the key |

**Highlight** (Shift+H) shows the key: grey background with the qualified area in colour; Alt+Shift+H
shows black and white [RM18 p.3020] (`highlight.wgsl`, display-only, 12.3).

### 8.3 Power Windows

Shader `power_window.wgsl`, model `PowerWindow`. Shapes: Linear (rectangle), Circle (ellipse),
Polygon, Curve (Bezier, editable points with Ctrl-click to add, drag tangents), Gradient. Each window
has Size, Aspect, Pan, Tilt, Rotate, Opacity, Invert, Inside/Outside Softness (Soft 1..4 for Linear
and Polygon edges in Resolve map to per-edge `soft_in`/`soft_out`), and can be tracked (8.4).

Evaluation: each shape is a signed distance function in normalised frame space (0..1, y down,
aspect-corrected); `matte = 1 - smoothstep(-soft_in, soft_out, sdf)`; multiple windows in one node are
combined by union (`max`) unless a window is set to "Mask" (subtract). Window presets are saved in the
Window palette library (`<data>/windows/*.ron`).

### 8.4 Tracker

Model and UI M5-04. Tracker modes: Cloud (default; KLT point tracking on a grid of up to 500 Shi-Tomasi
features inside the window, robust similarity fit with RANSAC, then Pan/Tilt/Zoom/Rotate/3D (perspective)
per frame as Resolve), Point (user points), and Planar (homography by KLT plus ECC refinement).
Track Forward, Track Backward, Track one frame forward/backward, Interrupt. Results are stored as
per-frame transform keyframes on the window and are editable in the tracker graph (separate curves
for each parameter, with Clear, Reverse and Smooth).

### 8.5 Blur, Sharpen, Mist

Shader `blur_sharpen_mist.wgsl`, model `BlurTab`. Modes per node: Blur (default), Sharpen, Mist
[RM18 p.3376].

| Control | Range | Default | Meaning |
|---|---|---|---|
| Radius R/G/B (ganged) | 0.00..1.00 | 0.50 | 0.50 = no effect; above blurs, below sharpens; 0.00 maximum sharpness [RM18 p.3376] |
| H/V Ratio R/G/B | 0.00..1.00 | 0.50 | 0.50 = equal; above horizontal, below vertical |
| Scaling (Sharpen) | 0.00..1.00 | 0.25 | multiplies sharpening amount; no effect at radius >= 0.50 [RM18 p.3377] |
| Coring Softness (Sharpen) | 0..1 | 0.00 | detail below this threshold is not sharpened |
| Level (Sharpen) | 0..100 | 0 | threshold for coring |
| Mix (Mist) | 0..100 | 100 | blend of mist with original |

Mapping: `d = radius - 0.5`. Blur: `sigma = (2d)^2 * 0.02 * image_height` (quadratic so small moves near
neutral are fine), separable Gaussian with `sigma_h = sigma * 2 * hv`, `sigma_v = sigma * 2 * (1 - hv)`.
Sharpen (radius < 0.5): unsharp mask `x + amount * (x - blur(x))`, `amount = (-2d) * 4 * scaling / 0.25`,
blur sigma 1.5 px, coring applied to `|x - blur(x)|`. Mist: `out = mix(x, screen(x, blur(x)), mix/100)`
with the blurred highlights only (`blur(max(x - 0.5, 0))`).

---

## 9. LUTs

### 9.1 Formats

* `.cube` (Resolve/Adobe): `LUT_1D_SIZE` (2..65536), `LUT_3D_SIZE` (2..256), `DOMAIN_MIN`,
  `DOMAIN_MAX`, `TITLE`, comments `#`; Resolve's combined 1D shaper + 3D form
  (`LUT_1D_SIZE` + `LUT_3D_SIZE` + `LUT_1D_INPUT_RANGE` / `LUT_3D_INPUT_RANGE`) MUST be accepted.
  Parser: `cpp/color_ocio/src/cube_lut.cpp` (implemented, M1-02), red varies fastest.
* Through OCIO (M4-01): `.3dl`, `.csp`, `.clf`/`.ctf`, `.spi1d`, `.spi3d`, `.cdl`/`.cc`/`.ccc`.

### 9.2 Locations

User LUT folders are listed in Preferences; the LUT browser (M5-08) scans them recursively, groups
by folder, shows a thumbnail of the current frame through each LUT (lazily, 128 px wide), supports
favourites and "Apply LUT to node" by drag or double-click.

### 9.3 Application sites

Clip input LUT (source processing), node LUT (6.2), timeline output LUT, Color page display LUT
(viewer only) [RM18 p.3168].

### 9.4 Interpolation

3D LUTs use **tetrahedral** interpolation (Umbra default); trilinear is available per LUT as an
option. Note `PAR-COL-LUT-1`: clean-room Resolve 21.1.1 capture `a3_project_settings_color_mgmt.png` shows `3D lookup table interpolation` defaulting to `Trilinear` (`Color science = DaVinci YRGB`, `Timeline/Output color space = Rec.709 (Scene)`). Umbra retains tetrahedral by default for higher chroma accuracy and exposes trilinear as an option. Given the cube cell containing the input, with fractional parts `fr, fg, fb`, the tetrahedron
is chosen by the ordering of the fractions:

| Condition | Vertices (c000 to c111) |
|---|---|
| fr > fg > fb | c000, c100, c110, c111 |
| fr > fb >= fg | c000, c100, c101, c111 |
| fb >= fr > fg | c000, c001, c101, c111 |
| fg >= fr > fb | c000, c010, c110, c111 |
| fg > fb >= fr | c000, c010, c011, c111 |
| fb >= fg >= fr | c000, c001, c011, c111 |

with weights `(1 - f_max, f_max - f_mid, f_mid - f_min, f_min)`. Inputs outside the domain are
clamped to the domain (Resolve behaviour), which is why camera-log to display LUTs SHOULD be fed with
the 1D shaper. `lut3d.wgsl` and `cube_lut.cpp` implement the identical branch order; parity M4-05
compares 1 000 000 random inputs within 1e-5.

### 9.5 Export

"Generate LUT" from a node or grade (M5-08) bakes the grade into a 33^3 or 65^3 `.cube` by evaluating
the CPU reference on the lattice; only spatially invariant operations are allowed (windows, blur,
qualifier with matte finesse, midtone detail, keys disable the command with a message naming the
blocking operation).

---

## 10. Gallery, stills, PowerGrades and grade management

* **Grab Still** (`color.grab_still`, Ctrl+Alt+G) stores: the current viewer frame as EXR (half, in
  timeline space) plus the full grade (all levels, all versions) as RON, in
  `<project>.umbra.gallery/stills/<album>/<id>.{exr,ron}`.
* **Albums**: Stills (per project), **PowerGrades** (shared across projects in
  `<data>/powergrades/`), **Memories** (eight slots; `Ctrl+1..8` memory keybindings await `M5-07` / `PAR-COL-KEY-2` wiring).
* **Apply grade** from a still: replaces the grade of the current level only (Clip or Timeline mode as
  shown by the Node Editor) [RM18 p.3166]; "Append node graph" appends as a Compound node.
* **Wipe** (`color.split_wipe`, Ctrl+W): compares the viewer with the selected still or a reference
  clip; modes horizontal, vertical, mix, alpha, difference, box, venetian blinds; the wipe position is
  dragged in the viewer (12.2).
* **Versions**: each grade has local versions (`Grade::versions`), named, with "Default version"
  selection; switching versions is undoable.
* **Copy grade**: middle-click on a thumbnail copies that clip's grade to the current clip;
  "Apply Grade from One Clip Prior" (`Shift+=`, `PAR-COL-KEY-1`: confirmed in Resolve 21.1.1 `99_menu_color.png`) and two prior (`Shift+-`). Auto Color (`Alt+Shift+C` in Resolve) awaits keymap/command wiring (`PAR-COL-KEY-2`).
* **Groups**: add clips to a group to enable Pre-Clip and Post-Clip grades.
* **Shared nodes**: right-click "Save as Shared Node"; editing any instance updates all; lock to
  prevent edits [RM18 p.3137].
* **ColorTrace** (copy grades between timelines by matching source) is M5-09.
* **CDL** export/import of the Primaries subset (slope = gain, offset = offset, power = gamma, sat) for
  interchange.

---

## 11. Scopes

Shaders `scopes/scope_accumulate.wgsl` (accumulate into atomic `u32` bins) and
`scopes/scope_resolve.wgsl` (render traces). Scopes read the **display-referred** viewer image after
the output transform (what the colourist sees), decimated to at most 1920 pixels wide. Budget: all five
scopes together <= 2.0 ms at 1920x1080 on the reference GPU (ARCHITECTURE section 12) and <= 4.0 ms on
integrated GPUs (ARCHITECTURE section 15.1, ADR-0012), refreshed at
the viewer rate up to 60 Hz.

| Scope | Bins | Options |
|---|---|---|
| Waveform | width x 512 | Y, RGB overlay, colourise; scale 0..1023 (10-bit) or percent or nits for HDR |
| Parade | (width / 3) x 512 per channel | R G B side by side, optional Y |
| Vectorscope | 512 x 512 (Cb, Cr) | 75 % and 100 % targets, **2x Zoom**, **skin tone indicator** line, graticule brightness |
| Histogram | 1024 x 1 per plane | R, G, B, Y overlay or parade |
| CIE 1931 xy | 512 x 512 | spectral locus, Rec.709/P3/Rec.2020 triangles, input must be linear (viewer applies the inverse display transform) |

Settings shared with Resolve [RM18 p.2880]: Colorize, Extents, Combine (overlay shadows/mids/highlights),
Low Range (default **0.30**) and High Range (default **0.70**) separating shadows, mid-tones and
highlights for the extents display, Show 2X Zoom, graph brightness (Vectorscope slider), graticule
brightness, Show reference levels (low and high, default 0 % and 100 %).

Skin tone indicator: the line at **123 degrees** counter-clockwise from the +Cb axis (the "I" axis of
NTSC, the conventional flesh tone line), drawn from the centre to the 100 % circle.

Resolve-like phosphor response:
`intensity = log(1 + count * gain) / log(1 + max_expected * gain)`, `gain` from the brightness slider
(default 0.5 maps to gain 1.0, log scale 1/16 .. 16).

Layouts: 1-up, 2-up, 4-up; each scope tile chooses its type; scopes may be torn off into their own
window (`dual-monitor-grading` preset). External scope output (SDI/HDMI) is out of scope.

---

## 12. Viewer

### 12.1 Modes

Normal, Enhanced (palettes collapse, Alt+F in Resolve, PAR), Cinema (full screen, P key PAR). Viewer
always shows the output of the current grade at the playhead through the display transform (Color
page display LUT, then monitor transform for the OS window colour space).

### 12.2 Split screen and wipe

Split screen (Resolve Split Screen modes): Selected Clips, Versions, Original vs graded (Before/After),
Selected Nodes, Highlight modes (four-up: original, graded, key, highlight). Wipe: horizontal,
vertical, mix, box, alpha, difference, with draggable wipe line and invert.

### 12.3 Highlight display

`highlight.wgsl` (display-only, never in the render path): mode 0 grey background (key area in
colour), mode 1 high-contrast black/white, mode 2 matte only. Triggered by Shift+H / Alt+Shift+H for
qualifiers and windows, and by the HDR zone preview icons (7.3).

### 12.4 On-screen controls

Window outlines and handles, qualifier sample marker, tracker points, curve window points; toggled
with the On-screen Controls menu (Off, Power Window, Qualifier, Tracker). Scroll to zoom the viewer,
middle-drag to pan, Ctrl+0 fit (PAR).

---

## 13. Keyboard

The DaVinci preset (`assets/keymaps/davinci.toml`) uses Windows modifiers (Option = Alt,
Command = Ctrl). Color page bindings verified in [RM18]:

| Action | Keys | Command id | Source |
|---|---|---|---|
| Add Serial node | Alt+S | `color.add_serial` | [RM18 p.3158] |
| Add Serial before current | Shift+S | `color.add_serial_before` | [RM18 p.3158] |
| Append node | Alt+K | `color.append_node` | [RM18 p.3158] |
| Add Parallel | Alt+P | `color.add_parallel` | [RM18 p.3158] |
| Add Layer | Alt+L | `color.add_layer` | [RM18 p.3158] |
| Add Outside | Alt+O | `color.add_outside` | [RM18 p.3179] |
| Add Splitter/Combiner | Alt+Y | `color.add_splitter_combiner` | [RM18 p.3204] |
| Serial node + CPW / LPW / PPW / PCW | Alt+C / Alt+Q / Alt+G / Alt+B | `color.add_serial_cpw` ... | [RM18 p.3038] |
| Enable/Disable selected nodes | Ctrl+D | `color.toggle_node` | [RM18 p.3155] |
| Enable/Disable all nodes | Alt+D | `color.toggle_all_nodes` | [RM18 p.3155] |
| Highlight | Shift+H | `color.highlight` | [RM18 p.3020] |
| Highlight black and white | Alt+Shift+H | `color.highlight_bw` | [RM18 p.3020] |
| Bypass all grades | Shift+D | `color.bypass_all` | PAR |
| Grab still | Ctrl+Alt+G | `color.grab_still` | PAR |
| Toggle wipe | Ctrl+W | `color.split_wipe` | PAR |
| Previous / next node | Alt+; / Alt+' | `color.prev_node` / `color.next_node` | PAR |
| Reset selected node | Shift+Home | `color.reset_node` | PAR |

Rows marked PAR are verified in M4-PAR-01 against the Resolve Keyboard Customization dialog and
corrected in the keymap and this table in the same commit.

---

## 14. Verification and tolerances

| Gate | Check | Tolerance | Task |
|---|---|---|---|
| VG-CLR-001 | transfer functions encode/decode round trip, published check values (DI grey 0.336043) | 1e-9 (f64), 1e-6 (f32) | M1 (done for CPU) |
| VG-CLR-002 | UWG matrix derived = published [DWG-DI p.3] | 1e-6 | M1 (done) |
| VG-CLR-003 | Primaries GPU vs CPU, 4096 random pixels x 256 random states | 1e-5 abs | M4-06 |
| VG-CLR-004 | Fused vs split Corrector compile (6.1.1) | 1e-6 | M4-03 |
| VG-CLR-005 | Tetrahedral LUT GPU vs C++, 1e6 random inputs, 17/33/65 cubes | 1e-5 | M4-05 |
| VG-CLR-006 | Node graph golden frames: 12 reference graphs (serial, parallel, layer, outside, key mixer, splitter/combiner, shared, compound) via `--render-test` | 8-bit exact vs blessed, GPU vs CPU max 1 | M4-03 |
| VG-CLR-007 | Scopes: synthetic SMPTE bars produce expected bin peaks (75 % targets in vectorscope, ramp in waveform) | bin-exact | M4-10 |
| VG-CLR-008 | Scope budget at 1920x1080, all five | <= 2.0 ms GPU timestamp (discrete ref GPU, ARCHITECTURE 12); <= 4.0 ms (integrated GPU, ARCHITECTURE 15.1, ADR-0012) | M4-10 |
| VG-CLR-PAR | Parity reference frames rendered in Resolve 20 (stored outside the repo, hashes in `docs/reference/MANIFEST.toml`) vs Umbra | mean dE2000 < 1.0, p99 < 2.0 | M4-PAR-01..03 |
