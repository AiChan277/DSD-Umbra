"""Build docs/showcase/DSD-Umbra-Feature-Showcase.pdf.

Informative document. Counts, the Studio feature list and the standards table are read from their
owner documents (docs/README.md, AGENTS R-20) at build time, so the showcase cannot drift from them.
The prose summarises the specs; the specs stay normative.

Usage (Windows PowerShell, repository root):
    python -I tools/showcase/build_showcase.py
Requires Microsoft Edge (headless print to PDF). No third-party Python packages.
"""

from __future__ import annotations

import html
import re
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT_DIR = ROOT / "docs" / "showcase"
HTML_OUT = OUT_DIR / "showcase.html"
PDF_OUT = OUT_DIR / "DSD-Umbra-Feature-Showcase.pdf"
EDGE = Path(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe")
SPEC_DATE = "2026-12-11"


def read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


def esc(s: str) -> str:
    return html.escape(s, quote=False)


def md_inline(s: str) -> str:
    s = esc(s)
    s = re.sub(r"\*\*(.+?)\*\*", r"<b>\1</b>", s)
    s = re.sub(r"`(.+?)`", r"<code>\1</code>", s)
    return s


# ---------------------------------------------------------------- data from owner documents

def milestone_counts() -> list[tuple[str, int, int]]:
    t = read("TASKS.md")
    out: dict[str, list[int]] = {}
    for m in re.finditer(r"^- \[( |x)\] \*\*(M\d)-", t, re.M):
        d = out.setdefault(m.group(2), [0, 0])
        d[1] += 1
        d[0] += m.group(1) == "x"
    return [(k, v[0], v[1]) for k, v in sorted(out.items(), key=lambda kv: int(kv[0][1:]))]


def studio_features() -> list[tuple[str, list[tuple[str, str]]]]:
    t = read("docs/SPEC_STUDIO_FEATURES.md")
    groups: list[tuple[str, list[tuple[str, str]]]] = []
    cur = None
    for line in t.splitlines():
        if line.startswith("### 1."):
            cur = (line[4:].split(" ", 1)[1].strip(), [])
            groups.append(cur)
        elif line.startswith("## 2"):
            cur = None
        elif cur and line.startswith("| ") and not line.startswith(("| Feature", "|---")):
            cells = [c.strip() for c in line.strip().strip("|").split("|")]
            cur[1].append((cells[0], cells[-1]))
    return groups


def standards() -> list[list[str]]:
    t = read("docs/REFERENCES.md")
    sec = t[t.index("## 5. Standards"):t.index("## 6.")]
    rows = []
    for line in sec.splitlines():
        if line.startswith("| ") and not line.startswith(("| Area", "|---")):
            rows.append([c.strip() for c in line.strip().strip("|").split("|")])
    return rows


def corrector_order() -> list[tuple[str, str, bool]]:
    t = read("docs/SPEC_COLOR_PAGE.md")
    sec = t[t.index("### 6.1 Corrector order"):t.index("#### 6.1.1")]
    out = []
    for line in sec.splitlines():
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(cells) == 4 and cells[0].isdigit():
            out.append((cells[0], cells[1], cells[2].startswith("n/a")))
    return out


def icon(name: str, kind: str = "pages", color: str = "#E39A3B", size: int = 22) -> str:
    svg = read(f"docs/design/icons/{kind}/{name}.svg")
    svg = re.sub(r"<title>.*?</title>", "", svg, flags=re.S)
    svg = svg.replace('width="24" height="24"', f'width="{size}" height="{size}"')
    return svg.replace("currentColor", color)


# ---------------------------------------------------------------- layout helpers

PAGES: list[str] = []


def page(section: str, title: str, kicker: str, body: str) -> None:
    n = len(PAGES) + 1
    PAGES.append(f"""
<section class="page">
  <header class="run"><span>DSD UMBRA <i>/</i> FEATURE SHOWCASE</span><span>{esc(section)}</span></header>
  <div class="kicker">{esc(kicker)}</div>
  <h1>{title}</h1>
  {body}
  <footer class="run"><span>Specification state {SPEC_DATE}. Informative; the specs in the repository are normative.</span><span>{n:02d}</span></footer>
</section>""")


def ul(items: list[str], cls: str = "") -> str:
    return f'<ul class="{cls}">' + "".join(f"<li>{md_inline(i)}</li>" for i in items) + "</ul>"


def table(head: list[str], rows: list[list[str]], cls: str = "", raw: bool = False) -> str:
    h = "".join(f"<th>{esc(c)}</th>" for c in head)
    body = "".join(
        "<tr>" + "".join(f"<td>{c if raw else md_inline(c)}</td>" for c in r) + "</tr>" for r in rows
    )
    return f'<table class="{cls}"><thead><tr>{h}</tr></thead><tbody>{body}</tbody></table>'


def tag(kind: str) -> str:
    return f'<span class="tag {kind.lower()}">{kind}</span>'


def card(title: str, inner: str, ico: str = "") -> str:
    return f'<div class="card"><h3>{ico}<span>{esc(title)}</span></h3>{inner}</div>'


# ---------------------------------------------------------------- pages

def build() -> str:
    ms = milestone_counts()
    total = sum(t for _, _, t in ms)
    done = sum(d for _, d, _ in ms)
    groups = studio_features()
    n_studio = sum(len(g[1]) for g in groups)
    n_gated = sum(1 for g in groups for _, s in g[1] if "gated" in s.lower())
    stds = standards()

    # 1. Cover
    PAGES.append(f"""
<section class="page cover">
  <div class="cover-mark">{read('docs/design/umbra-icon.svg') if (ROOT / 'docs/design/umbra-icon.svg').exists() else ''}</div>
  <div class="cover-kicker">DSD LINE <i>/</i> POST-PRODUCTION</div>
  <div class="cover-title">DSD Umbra</div>
  <div class="cover-sub">Feature showcase: what the application will do, the standards it implements,
  and how accurate we claim, measure and expect it to be.</div>
  <div class="cover-grid">
    <div><b>6</b><span>pages: Media, Edit, Stage, Color, Audio, Deliver</span></div>
    <div><b>{total}</b><span>planned tasks in 9 milestones, each with a verification gate</span></div>
    <div><b>{n_studio}</b><span>Studio-level features mapped to tasks ({n_gated} licence-gated)</span></div>
    <div><b>{len(stds)}</b><span>standard families implemented or read</span></div>
  </div>
  <div class="cover-foot">
    <div>Specification state {SPEC_DATE}. Implementation progress: {done} of {total} tasks.</div>
    <div>DaVinci Resolve is a trademark of Blackmagic Design Pty. Ltd. DSD Umbra is an independent
    product, not affiliated with or endorsed by Blackmagic Design. Resolve is named only to describe
    compatibility and parity targets.</div>
  </div>
</section>""")

    # 2. At a glance
    pages = [
        ("page-media", "Media", "Browse storage, build bins, inspect metadata, preview in the source viewer."),
        ("page-edit", "Edit", "Timeline editing and trimming with Resolve's model, keys and composite modes."),
        ("page-stage", "Stage", "2.5D multiplane compositing with a physical shadow-puppet simulator and rigging."),
        ("page-color", "Color", "Node-based grading with Resolve's order of operations, scopes and colour management."),
        ("page-audio", "Audio", "Mixer, EQ, dynamics, buses, automation and broadcast loudness metering."),
        ("page-deliver", "Deliver", "Render presets and queue with hardware encoders and mastering formats."),
    ]
    tiles = "".join(
        f'<div class="pg">{icon(i)}<div><b>{n}</b><span>{esc(d)}</span></div></div>' for i, n, d in pages
    )
    bars = "".join(
        f'<div class="ms"><span class="ml">{m}</span><span class="bar"><i style="width:{100*d/t:.1f}%"></i></span>'
        f'<span class="mv">{d}/{t}</span></div>'
        for m, d, t in ms
    )
    page("01 Overview", "A Resolve-class finishing suite with a stage for light and shadow",
         "At a glance", f"""
<p class="lead">DSD Umbra is a desktop post-production application. Its Edit, Color, Audio and Deliver
pages follow DaVinci Resolve's layout, shortcuts, node semantics and order of operations, so a Resolve
user is productive on day one. Its own Stage page adds what Resolve does not have: a 2.5D multiplane
camera, physically based shadow-puppet optics (wayang kulit and its relatives), atmosphere, 2D rigging
and flattened, toon-shaded 3D characters. Every pixel is processed on the GPU in scene-linear 32-bit
float from decode to encode, on NVIDIA, AMD and Intel.</p>
<div class="pages">{tiles}</div>
<div class="two">
  <div>{card("Design principles", ul([
        "**Parity first**: behaviour is specified from the Resolve manual (page-cited) and measured against the running Resolve 21.1.1, clean-room only.",
        "**One pipeline**: `Rgba32Float`, premultiplied, scene-linear in Umbra Wide Gamut; display transforms only at the viewer and at Deliver.",
        "**Hardware first**: decode and encode on the GPU video engine, each with a tested software twin.",
        "**No fake features**: anything not yet built returns `Unsupported` with its task id.",
        "**Vendor neutral**: one code path for all GPUs, verified on each vendor and on WARP.",
    ]))}</div>
  <div>{card("Implementation progress (from TASKS.md)", f'<div class="msbars">{bars}</div><p class="note">M1 builds the foundation: GPU render graph, GUI shell with six pages, tear-off panels, workspace presets, keymaps and command palette. Media and playback start in M2.</p>')}</div>
</div>""")

    # 3. Architecture
    flow = "".join(
        f'<div class="fbox"><b>{a}</b><span>{b}</span></div>' + ('<div class="farrow"></div>' if k < 5 else "")
        for k, (a, b) in enumerate([
            ("Decode", "hardware video engine, zero-copy into the GPU; software twin"),
            ("Ingest", "to Umbra Wide Gamut, scene-linear Rgba32Float"),
            ("Edit graph", "timeline compositing, 29 composite modes, effects"),
            ("Stage and Color", "multiplane optics, node grading, LUTs, scopes"),
            ("Display", "viewer transform (Rec.709, PQ, HLG)"),
            ("Deliver", "output transform, hardware or GPU-compute encode"),
        ])
    )
    page("02 Architecture", "One GPU pipeline from decode to encode", "Architecture", f"""
<div class="flow">{flow}</div>
{table(["Layer", "Technology", "Why"], [
        ["Core language", "Rust 1.100, edition 2024; 8 crates", "memory safety, strict lints (no panics in product code)"],
        ["GPU", "wgpu 30 on DX12, Vulkan and Metal; WGSL shaders validated by naga", "one shader language for every vendor and OS"],
        ["UI", "Dear ImGui with docking and multi-viewport", "Resolve-like density, tear-off windows on any monitor"],
        ["Native media", "C++20 through cxx and CMake: FFmpeg (LGPL build), OpenColorIO, Assimp, ozz-animation", "industry libraries behind a narrow, tested bridge"],
        ["Hardware video", "D3D12 video and Vulkan Video on the renderer's own device; NVENC, AMF, QSV, Media Foundation", "zero-copy decode, GPU encode"],
        ["Neural engine", "ONNX models on any GPU (ONNX Runtime with DirectML or Windows ML), CPU provider as oracle", "Studio AI features without vendor lock-in"],
        ["Scripting", "Lua and Rhai, macros, documented command registry", "automation and pipeline integration"],
        ["Verification", "CPU reference renderer, golden images, parity tests, CI gates G0 to G12", "every GPU result has a CPU twin"],
    ])}
<figure><img src="img/umbra-color-shell.png" alt="Umbra GUI shell"><figcaption>Current build (M1-11): the GUI
shell with the Color page's default layout, amber page switcher, tear-off button in every panel header.
Panels are empty until their milestones land.</figcaption></figure>""")

    # 4. Media and Edit
    page("03 Media and Edit", "Media and Edit pages", "Pages", f"""
<div class="two">
<div>{card("Media page", ul([
        "Media Storage browser, Media Pool with bins, smart sorting and metadata panel.",
        "Source viewer with In and Out, markers and audio waveform.",
        "Probe of every stream: codec, profile, bit depth, chroma, colour tags, timecode.",
        "Frame-accurate seek on long-GOP media; proxies and render cache with budgets.",
        "Studio: scene cut detection, face detection for people keywords, audio classification, DCP and IMF CPL import.",
    ]), icon('page-media'))}</div>
<div>{card("Edit page", ul([
        "Timeline with video, audio and Stage tracks; integer-time model, exact undo.",
        "Insert, overwrite, replace, place on top, append, ripple delete, lift and extract.",
        "Trim modes: ripple, roll, slip, slide, dynamic trim with JKL.",
        "Transform, crop, sizing, 29 composite modes, effects, transitions, text and generators.",
        "Playback with audio-to-video sync; interchange with OpenTimelineIO, CMX 3600 EDL and FCPXML.",
        "Studio: transcription and text-based editing, subtitles from audio, script assembly, silence cut, speaker switch, auto reframe, beat detection.",
    ]), icon('page-edit'))}</div>
</div>
{card("Customisation shared by every page", ul([
        "Docking with tear-off of every panel to any monitor; workspace presets saved as TOML, with fallback when a monitor is missing.",
        "Keymap presets (DaVinci Resolve, Premiere Pro, Blender) with a visual keyboard editor and conflict detection.",
        "Command palette (Ctrl+Shift+P) over the full command registry; UI density and theme engine.",
        "Hot-reloaded WGSL effects with annotated parameters, for example `// @param float blur_radius 0.0..50.0 default=8.0`.",
    ]))}""")

    # 5. Color
    page("04 Color", "Color page: Resolve's grading model, scene-linear float", "Pages", f"""
<div class="two">
<div>{card("Node graph", ul([
        "Corrector, Parallel, Layer, Key Mixer, Splitter and Combiner, Outside, Shared and Compound nodes.",
        "RGB and key ports, key output gain; grade levels Pre-Clip, Clip, Post-Clip and Timeline.",
        "Resolve's node shortcuts (Alt+S, Shift+S, Alt+K, Alt+P, Alt+L, Alt+O, Alt+Y).",
        "Corrector order of operations as documented, fused into few GPU passes and checked against the split version.",
    ]), icon('page-color'))}</div>
<div>{card("Primary and secondary tools", ul([
        "Primaries wheels and bars (Lift, Gamma, Gain, Offset), Log wheels, HDR palette with zones, Curves, RGB Mixer.",
        "Colour Warper, Qualifier (HSL, RGB, Luma, 3D), Shape Windows with tracking (point and planar).",
        "Blur, Sharpen, Mist; Gallery with stills and grade management; split screen, wipe and highlight views.",
        "Scopes on the GPU at 60 Hz: Parade, Waveform, Vectorscope, Histogram, CIE 1931.",
    ]))}</div>
</div>
{card("Colour management", ul([
        "Umbra Wide Gamut and Umbra Intermediate working space, with published, numerically documented constants (ADR-0004).",
        "Rec.709, sRGB, Rec.2020, P3-D65, Rec.2100 PQ and HLG, ACES (AP0, AP1, ACEScct) and camera log spaces through OpenColorIO v2.",
        "Tone mapping and gamut compression on output; 1D and 3D `.cube` LUTs with tetrahedral interpolation; LUT export from grades; CDL.",
        "Studio: HDR mastering and light-level reports, DCTL compiled to WGSL, noise reduction (temporal and spatial), motion blur, about 40 Umbra FX equivalents, subject mask, depth map and relight.",
    ]))}
{card("Corrector node: order of operations (SPEC_COLOR 6.1)", '<div class="ooo">' + "".join(
        f'<div class="{"res" if r else ""}"><i>{n}</i>{esc(name)}</div>' for n, name, r in corrector_order()
    ) + '</div><p class="note">The published Resolve order, implemented step for step. The node key (qualifier, windows) is computed from the node input before step 1. Dimmed steps are reserved positions not planned for v1; compatible steps are fused into one GPU pass only when the result is identical.</p>')}""")

    # 6. Stage
    page("05 Stage", "Stage page: a physical shadow theatre in 2.5D", "Umbra exclusive", f"""
<p class="lead">The Stage page treats a scene as a real stage measured in centimetres: lamps with a real
size, puppets at real distances from a diffusing screen, and a camera with a real sensor and lens.
Shadow size and softness come from geometric optics instead of hand-tuned blur.</p>
<div class="formula">
  <div><span>Magnification</span><b>M = (a + b) / a</b><em>a: lamp to puppet, b: puppet to screen</em></div>
  <div><span>Penumbra radius</span><b>r = (D / 2) &middot; b / a</b><em>D: lamp diameter; combined with the diffuser blur in quadrature</em></div>
  <div><span>Parallax</span><b>&Delta;x = f<sub>px</sub> &middot; d / z</b><em>camera move d, layer depth z</em></div>
</div>
{card("Geometry of a shadow on the screen", STAGE_SVG)}
<div class="two">
<div>{card("Optics and image formation", ul([
        "Penumbra, magnification and illumination falloff from lamp size and distances; exact-disk and Gaussian quality modes.",
        "Lamp flicker and shake; coloured, translucent and perforated puppets.",
        "Screen and diffuser model; camera depth of field, shake and motion blur.",
        "Height fog, aerial perspective, god rays; bloom, halation, glow; anime atmosphere presets.",
    ]), icon('lamp', 'tools'))}</div>
<div>{card("Characters and compositing", ul([
        "Multiplane scene graph with layer planes; Camera, Top and Side views; multiplane helpers.",
        "2D rigging: Delaunay meshes, skin weights, FK, two-bone IK and FABRIK, wayang puppet joints.",
        "Flattened 3D from glTF 2.0 and VRM (FBX through Assimp) with toon styles, outlines and bone overrides.",
        "Chroma, luma and difference keys, spill suppression, Bezier masks, light wrap; graph editor for animation.",
    ]), icon('puppet', 'tools'))}</div>
</div>""")

    # 7. Audio and Deliver
    page("06 Audio and Deliver", "Audio and Deliver pages", "Pages", f"""
<div class="two">
<div>{card("Audio page", ul([
        "Mixer with channel strips per track and bus; mono, stereo and 5.1 layouts.",
        "Parametric EQ (biquads), dynamics: compressor, limiter, expander and gate.",
        "Buses, sends, routing and automation; clip-level gain and fades.",
        "Loudness and true-peak metering to ITU-R BS.1770 and EBU R 128.",
        "Real-time safe audio thread: no allocation, locks or I/O in the callback.",
        "Studio: voice isolation, dialogue leveler, immersive buses up to 22.2 and 9.1.6, B-chain monitoring, ADM export (Dolby and Auro renderers are licence-gated).",
    ]), icon('page-audio'))}</div>
<div>{card("Deliver page", ul([
        "Render settings, presets, render queue and a headless command-line render.",
        "H.264, HEVC and AV1 through the GPU video engine (NVENC, AMF, QSV, Media Foundation), 10-bit and 4:2:2 where the GPU supports it.",
        "ProRes and DNxHR with transform and quantisation on GPU compute.",
        "HDR10 metadata (SMPTE ST 2086, MaxCLL and MaxFALL) on PQ outputs.",
        "Containers: MP4, MOV, MKV, MXF OP1a; PNG and OpenEXR sequences.",
        "Studio: IMF (App 2E) and unencrypted DCP mastering; encrypted DCP is licence-gated.",
    ]), icon('page-deliver'))}</div>
</div>
{card("Audio signal flow (EMAD 5.1), 32-bit float, 48 kHz default, 10 ms blocks", '<div class="chain">' + "".join(
        f'<div>{esc(s)}</div>' for s in ["Clip gain and fades", "Input trim", "EQ, 6 bands", "Dynamics: gate, compressor, limiter", "Pan", "Fader, mute, solo", "Sends pre or post", "Buses: Main, Submix, Aux", "Loudness meter", "Monitor and Deliver"]
    ) + '</div>')}
{card("Delivery formats (EMAD 6.3)", table(["Container", "Video", "Audio"], [
        ["MP4", "H.264, HEVC 8/10-bit, AV1 (hardware encoders; OpenH264 and SVT-AV1 as software fallback)", "AAC, PCM"],
        ["MOV", "ProRes 422 Proxy to 4444 XQ, DNxHR (GPU-accelerated)", "PCM"],
        ["MKV", "H.264, HEVC, AV1, FFV1 lossless archive", "PCM, FLAC, Opus, AAC"],
        ["MXF OP1a", "DNxHR", "PCM 24-bit"],
        ["Image sequence", "PNG 8/16-bit, OpenEXR half and float (PIZ, ZIP, DWAA)", "sidecar WAV or BWF"],
    ], "tight") + '<p class="note">No GPL encoders: libx264 and libx265 are excluded by licence policy (ADR-0005). Every file carries colour tags for its output space.</p>')}""")

    # 8. Studio features (parsed)
    def state(s: str) -> str:
        s = s.strip()
        if "gated" in s.lower():
            return '<span class="tag gated">licence gate</span>'
        if "post" in s.lower():
            return '<span class="tag hypothesis">after v1</span>'
        return f'<span class="chip">{esc(s)}</span>'

    def short(f: str) -> str:
        return re.sub(r"\s*\(.*?\)", "", f) if len(f) > 70 else f

    blocks = "".join(
        f'<div class="sgroup"><h4>{esc(name)}</h4><ul class="slist">'
        + "".join(f"<li><span>{md_inline(short(f))}</span>{state(s)}</li>" for f, s in rows)
        + "</ul></div>"
        for name, rows in groups
    )
    page("07 Studio parity", f"All {n_studio} Studio-level features, mapped to tasks", "Scope", f"""
<p class="lead">Every feature Resolve marks as Studio-only is in scope. Each row below is a task with a
measurable acceptance check (M8 classical, M9 neural). Licence-gated items need a commercial licence
from a third party and stay disabled until the Licensor obtains it. Names follow Resolve's manual
for mapping; the Umbra UI uses its own names (for example Subject Mask, Detail Upscale, Neural Retime).</p>
<div class="scols">{blocks}</div>""")

    # 9. GPU, hardware video, memory
    page("08 Hardware", "Three GPU vendors, hardware video, a strict memory budget", "Engine", f"""
<div class="two">
<div>{card("GPU vendor matrix", table(["Vendor", "Minimum class", "Tested on"], [
        ["NVIDIA", "GeForce GTX 10 (Pascal) and newer", "RTX 5060 Laptop, DX12 and Vulkan"],
        ["AMD", "Radeon RX 5000 (RDNA 1), 680M/780M", "pending hardware"],
        ["Intel", "Iris Xe, Arc, Core Ultra", "integrated GPU, DX12 and Vulkan"],
        ["WARP", "software DX12", "CI runners"],
    ], "tight") + '<p class="note">Rules GV-1 to GV-10: no vendor branches, sanitised loads, integer atomics only, device-loss recovery, hybrid-laptop GPU selection.</p>')}</div>
<div>{card("Hardware codecs (probed at runtime)", table(["Codec", "Decode", "Encode"], [
        ["H.264 8-bit", "all vendors", "all vendors"],
        ["HEVC Main / Main 10", "all vendors", "all vendors"],
        ["HEVC 4:2:2 / 4:4:4", "by generation", "by generation"],
        ["AV1 8/10-bit", "RTX 30+, RX 6000+, Gen12+", "RTX 40+, RX 7000+, Arc"],
        ["ProRes, DNxHR", "GPU compute", "GPU compute"],
        ["JPEG 2000 (DCP/IMF)", "CPU + GPU colour", "CPU + GPU DWT"],
    ], "tight"))}</div>
</div>
{card("Memory efficiency", table(["Scenario", "Target"], [
        ["Idle app, empty project", "at most 350 MB RAM and 300 MB VRAM"],
        ["4K UHD, one H.265 10-bit track, 6 serial nodes, playing", "at most 1.6 GB VRAM and 2.0 GB RAM"],
        ["8 GB laptop with integrated GPU", "4K plays at Half resolution without swapping"],
    ], "tight") + ul([
        "All GPU memory through labelled pools with budgets read from the OS (DXGI, Vulkan memory budget).",
        "Transient textures aliased by lifetime; long-lived caches in half float; decoded frames stay YUV until used.",
        "Tiling for very large frames and for neural inference; graceful eviction, never an out-of-memory crash.",
    ]))}""")

    # 10. UI identity
    names = [
        ("Power Window", "Shape Window"), ("Magic Mask", "Subject Mask"), ("Super Scale", "Detail Upscale"),
        ("Speed Warp", "Neural Retime"), ("Smart Reframe", "Auto Reframe"), ("Resolve FX", "Umbra FX"),
        ("Fusion page", "Stage page"), ("Fairlight page", "Audio page"),
    ]
    page("09 Interface", "Same muscle memory, its own identity", "UI", f"""
<div class="two">
<div>{card("1:1 with Resolve", ul([
        "Page set and order, bottom page switcher, page shortcuts.",
        "Default dock layout of every page: panels, positions, sizes within 5 % at 1920x1080.",
        "Panel contents: controls, order, ranges, defaults, units and reset behaviour.",
        "Interaction: timeline, trim, node editor, wheels, scopes, JKL, In and Out.",
        "Industry terms (Timeline, Media Pool, Inspector, Lift, Gamma, Gain, Node).",
    ]))}</div>
<div>{card("Deliberately different", ul([
        "Lantern amber accent `#E39A3B` instead of Resolve's accent colours.",
        "Original icon set and fonts; Umbra wordmark, lamp icon, splash and About.",
        "Panel headers with an amber focus bar and a tear-off button.",
        "Visible extensions: command palette, workspace presets, reorderable page switcher, density setting.",
        "No Blackmagic trademarks in the UI; a gate rejects them in UI strings.",
    ]))}</div>
</div>
{card("UI names (Resolve name, then Umbra name)", '<div class="names">' + "".join(f'<div><span>{esc(a)}</span><b>{esc(b)}</b></div>' for a, b in names) + "</div>")}
<p class="note">Parity is checked by layout measurement: Resolve 21.1.1 and Umbra are captured at 1920x1080 with
default workspaces, and each region is compared. Resolve is used clean-room only: observed, measured and driven
through its documented scripting API; never disassembled, and none of its files enter the repository.</p>""")

    # 11. Standards (parsed)
    page("10 Standards", "Standards implemented", "Compliance", f"""
<p class="lead">Every standard below is turned into behaviour by a specific section of the specs. Where a
standard publishes test vectors (timecode, loudness, transfer functions), the tests use them.</p>
{table(["Area", "Standard", "Used for", "Specified in"], stds, "std")}""")

    # 12. Accuracy: verified and gated
    verified = [
        ["GPU renderer equals CPU reference", "8-bit max diff 0 on the golden scenes", "NVIDIA DX12 and Vulkan, Intel DX12 and Vulkan, WARP", "M1-07"],
        ["Transfer functions round trip", "abs error 1e-9 (f64), 1e-6 (f32), published check values", "CPU reference", "VG-CLR-001"],
        ["Umbra Wide Gamut matrix", "derived matrix equals published one within 1e-6", "CPU reference", "VG-CLR-002"],
        ["Stage optics closed forms", "analytic 1e-6; limits, monotonicity, determinism", "CPU reference", "VG-STG-001"],
        ["Audio filters and K-weighting", "biquads vs analytic; K-weighting vs BS.1770 Annex 1 at 48 kHz", "CPU reference", "VG-AUD-001"],
        ["Timecode and keyframes", "drop-frame test vectors, Bezier solve, undo round trip", "core", "VG-CORE-001"],
        ["GUI shell and presets", "six pages, tear-off and redock, preset save and reload", "NVIDIA, Intel, WARP", "VG-UI-001 to 003"],
    ]
    gated = [
        ["Colour parity vs Resolve", "mean dE2000 < 1.0, p99 < 2.0 on reference frames", "M4-PAR"],
        ["Primaries GPU vs CPU", "1e-5 abs over 4096 pixels x 256 states", "VG-CLR-003"],
        ["3D LUT GPU vs C++", "1e-5 over 1e6 inputs, 17/33/65 cubes", "VG-CLR-005"],
        ["All five scopes at 1080p", "at most 2.0 ms GPU time", "VG-CLR-008"],
        ["Penumbra edge width", "within 2 % of the closed form", "VG-STG-003"],
        ["Shadow magnification / parallax", "0.5 px / 0.25 px", "VG-STG-004, 006"],
        ["Hardware vs software decode", "1 code value; zero-copy equals upload within 1e-6", "VG-HW-002"],
        ["Hardware encode quality", "PSNR at least 45 dB; 4x real time discrete, 2x integrated", "VG-HW-004"],
        ["GPU ProRes / DNxHR", "decode within 1 code value; PSNR within 0.2 dB of prores_ks", "VG-HW-006"],
        ["Loudness meters", "EBU Tech 3341 and 3342 conformance", "VG-AUD-002"],
        ["Deliver presets", "probe-back exact; loudness within 0.1 LU", "VG-DLV-001"],
        ["4K H.265 10-bit, 6 nodes", "real time, 0 dropped frames in 60 s", "ARCH 12"],
    ]
    page("11 Accuracy", "Accuracy: what is measured today, and what each gate will prove", "Claims", f"""
<div class="legend">{tag("Verified")} measured in the repository today &nbsp; {tag("Target")} specified with a gate, not measured yet &nbsp; {tag("Hypothesis")} our expectation, see next page</div>
<h2>{tag("Verified")} Measured now</h2>
{table(["Claim", "Measure", "Where", "Gate"], verified, "acc")}
<h2>{tag("Target")} Gated targets</h2>
{table(["Claim", "Pass criterion", "Gate"], gated, "acc")}
<p class="note">Global tolerances: 8-bit golden images byte-exact; GPU vs CPU 8-bit max 1, mean 0.05; float GPU vs
CPU relative error 1e-4; audio DSP 1e-6 (f64). Golden images are never re-blessed to make a test pass.</p>""")

    # 13. Hypotheses
    hyp = [
        ["H1", "Colour parity for Primaries, Log, Curves and LUTs reaches mean dE2000 below 1.0.", "Medium to high",
         "These tools are documented with formulas or exact ranges, and the working space constants are published. Risk: undocumented internal clamps or soft clip; measured with Resolve reference frames in M4-PAR."],
        ["H2", "Warper, HDR palette zones and tone mapping reach the same parity.", "Low to medium",
         "Their internals are not published; parity has to be fitted by black-box measurement. We expect visible-match quality first and numeric parity later."],
        ["H3", "4K H.265 10-bit with 6 nodes plays in real time on an RTX 3060-class GPU.", "High",
         "A 4K Rgba32Float frame is 132.7 MB; 6 nodes read and write about 1.6 GB per frame, 38 GB/s at 24 fps, near 11 % of that GPU's 360 GB/s."],
        ["H4", "Integrated GPUs play 1080p with 3 nodes in real time.", "Medium to high",
         "About 6.4 GB/s of texture traffic at 24 fps against 60 to 100 GB/s of shared memory; risk is driver quality, covered by the vendor rules."],
        ["H5", "Idle memory stays within 350 MB RAM and 300 MB VRAM.", "Medium",
         "The UI and GPU stack are light; FFmpeg, OpenColorIO and font atlases add fixed costs not yet measured (M2-14)."],
        ["H6", "GPU ProRes 422 HQ at 4K decodes at 48 fps on the developer laptop.", "Medium",
         "Transforms on the GPU are cheap; entropy decoding stays on CPU threads and is the likely bottleneck."],
        ["H7", "AMD GPUs behave like NVIDIA and Intel.", "Medium",
         "Same backends and rules, but no AMD hardware has run the tests yet. No milestone closes until it has."],
        ["H8", "Shadow optics look physically right to a puppeteer.", "Medium to high",
         "Geometry is exact; the diffuser is approximated (Gaussian in quadrature). Comparing with photographs of a real screen is a planned extra check, not yet a gate."],
        ["H9", "Neural features match Resolve's quality.", "Low to medium",
         "Only models whose code and weights allow commercial use are allowed (for example Whisper, Segment Anything 2, Depth Anything V2 Small, RIFE, Real-ESRGAN). Quality varies per feature; each M9 task records its own measured result."],
    ]
    rows = "".join(
        f'<tr><td class="hid">{h}</td><td><b>{esc(c)}</b><p>{esc(r)}</p></td><td class="conf">{esc(cf)}</td></tr>'
        for h, c, cf, r in hyp
    )
    page("12 Hypotheses", "Hypotheses and confidence", "Claims", f"""
<p class="lead">Targets on the previous page are pass or fail. These are our expectations before measuring,
with the reasoning, so the reader can judge them. Each one is resolved by the gate or task named in the specs.</p>
<table class="hyp"><thead><tr><th></th><th>Hypothesis and reasoning</th><th>Confidence</th></tr></thead><tbody>{rows}</tbody></table>""")

    # 14. Roadmap
    scope = {
        "M1": "Foundation: workspace, GPU render graph, GUI shell, keymaps, presets, vendor matrix",
        "M2": "Media I/O: hardware decode and encode, zero-copy, GPU ProRes and DNxHR, memory budgets",
        "M3": "Media and Edit pages, playback with A/V sync, trimming, composite modes, interchange",
        "M4": "Color page: colour management, node graph, primaries, LUTs, scopes",
        "M5": "Color page: secondaries, tracking, gallery, grade management",
        "M6": "Stage page: multiplane, shadow optics, atmosphere, keying",
        "M7": "Rigging, flattened 3D, Audio page, Deliver, hot reload, scripting, installer",
        "M8": "Studio features, classical",
        "M9": "Studio features, Neural Engine",
    }
    rm = [[m, scope.get(m, ""), f"{d} / {t}"] for m, d, t in ms]
    page("13 Roadmap", "Roadmap and how to check the claims", "Plan", f"""
{table(["Milestone", "Scope", "Tasks done"], rm, "acc")}
{card("Check it yourself", '<pre>.\\tools\\ci.ps1                      # all gates G0 to G8\ncargo run -p umbra-app -- --info\ncargo run -p umbra-app -- --render-test tests/scenes/solid_grey.umbra --frame 0 --out out.png --backend gpu\ncargo run -p umbra-app -- --gui-smoke</pre>')}
<p class="note">Sources of this document: README, TASKS.md, docs/STATUS.md, ARCHITECTURE sections 9, 11, 12 and 15,
the page specs, SPEC_STUDIO_FEATURES, UI_TOKENS section 8 and REFERENCES section 5. Counts and the feature and standards
tables are read from those files when the PDF is built (tools/showcase/build_showcase.py).</p>""")

    return HTML_TEMPLATE.replace("%%FONT%%", "../../assets/fonts").replace("%%PAGES%%", "".join(PAGES))


STAGE_SVG = """
<svg viewBox="0 0 520 150" width="100%" xmlns="http://www.w3.org/2000/svg" font-family="Open Sans, Segoe UI, sans-serif" font-size="9">
  <defs>
    <radialGradient id="lg" cx=".5" cy=".5" r=".5"><stop offset="0" stop-color="#FFD9A0"/><stop offset=".55" stop-color="#E39A3B"/><stop offset="1" stop-color="#E39A3B" stop-opacity="0"/></radialGradient>
    <linearGradient id="pt" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#6A6A72"/><stop offset="1" stop-color="#2A2A30"/></linearGradient>
    <linearGradient id="pbm" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#2A2A30"/><stop offset="1" stop-color="#6A6A72"/></linearGradient>
  </defs>
  <polygon points="201,58 201,92 420,107.0 420,43.0" fill="#000" fill-opacity=".35"/>
  <circle cx="40" cy="75" r="20" fill="url(#lg)"/>
  <line x1="40" y1="69" x2="40" y2="81" stroke="#F1F1F3" stroke-width="2.5"/>
  <line x1="40" y1="81" x2="420" y2="26.7" stroke="#E39A3B" stroke-opacity=".7" stroke-dasharray="3 3"/>
  <line x1="40" y1="69" x2="420" y2="123.3" stroke="#E39A3B" stroke-opacity=".7" stroke-dasharray="3 3"/>
  <line x1="40" y1="69" x2="420" y2="43.0" stroke="#7FA7D9" stroke-opacity=".8"/>
  <line x1="40" y1="81" x2="420" y2="107.0" stroke="#7FA7D9" stroke-opacity=".8"/>
  <rect x="198" y="58" width="6" height="34" rx="1" fill="#F1F1F3"/>
  <text x="185" y="52" fill="#F1F1F3">puppet</text>
  <text x="18" y="112" fill="#9A9AA1">lamp, size D</text>
  <rect x="420" y="10" width="5" height="130" fill="#C9C9CD"/>
  <text x="406" y="148" fill="#9A9AA1">screen</text>
  <rect x="425" y="26.7" width="12" height="16.3" fill="url(#pt)"/>
  <rect x="425" y="43.0" width="12" height="63.9" fill="#111114" stroke="#36363C"/>
  <rect x="425" y="107.0" width="12" height="16.3" fill="url(#pbm)"/>
  <text x="442" y="78" fill="#F1F1F3">umbra</text>
  <text x="442" y="37.9" fill="#9A9AA1">penumbra</text>
  <text x="442" y="118.1" fill="#9A9AA1">penumbra</text>
  <line x1="40" y1="138" x2="197" y2="138" stroke="#E39A3B"/><text x="120" y="134" fill="#E39A3B">a</text>
  <line x1="205" y1="138" x2="418" y2="138" stroke="#E39A3B"/><text x="310" y="134" fill="#E39A3B">b</text>
  <text x="250" y="20" fill="#7FA7D9">umbra edges</text><text x="250" y="31" fill="#E39A3B">penumbra edges</text>
</svg>"""


HTML_TEMPLATE = """<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><title>DSD Umbra - Feature Showcase</title>
<style>
@font-face { font-family: "Open Sans"; src: url("%%FONT%%/OpenSans-Regular-tnum.ttf"); font-weight: 400; }
@font-face { font-family: "Open Sans"; src: url("%%FONT%%/OpenSans-SemiBold-tnum.ttf"); font-weight: 600 700; }
@page { size: A4; margin: 0; }
* { box-sizing: border-box; -webkit-print-color-adjust: exact; print-color-adjust: exact; }
html, body { margin: 0; background: #18181B; }
body { font-family: "Open Sans", "Segoe UI", sans-serif; font-size: 8.6pt; line-height: 1.42; color: #C9C9CD; }
.page { width: 210mm; height: 297mm; padding: 15mm 14mm 13mm; background: #1F1F23; position: relative;
        overflow: hidden; page-break-after: always; break-after: page; }
header.run, footer.run { position: absolute; left: 14mm; right: 14mm; display: flex; justify-content: space-between;
        font-size: 6.6pt; letter-spacing: .08em; color: #9A9AA1; }
header.run { top: 7mm; border-bottom: 1px solid #2F2F35; padding-bottom: 2mm; }
header.run i { color: #E39A3B; font-style: normal; }
footer.run { bottom: 6mm; letter-spacing: .02em; }
footer.run span:last-child { color: #E39A3B; font-weight: 600; }
.kicker { color: #E39A3B; font-size: 7pt; letter-spacing: .14em; text-transform: uppercase; font-weight: 600; margin-top: 2mm; }
h1 { color: #F1F1F3; font-size: 19pt; line-height: 1.15; margin: 1.5mm 0 4mm; font-weight: 600; max-width: 165mm; }
h2 { color: #F1F1F3; font-size: 10pt; margin: 4mm 0 2mm; font-weight: 600; }
h3 { color: #F1F1F3; font-size: 9.6pt; margin: 0 0 2mm; font-weight: 600; display: flex; align-items: center; gap: 2mm; }
h4 { color: #E39A3B; font-size: 7.6pt; letter-spacing: .06em; text-transform: uppercase; margin: 0 0 1.2mm; }
p { margin: 0 0 3mm; }
.lead { font-size: 9.4pt; color: #C9C9CD; max-width: 175mm; }
.note { font-size: 7.4pt; color: #9A9AA1; margin-top: 2.5mm; }
b { color: #F1F1F3; font-weight: 600; }
code { font-family: Consolas, monospace; font-size: 7.8pt; color: #E3B23B; }
ul { margin: 0; padding-left: 4mm; }
li { margin: 0 0 1.3mm; }
li::marker { color: #E39A3B; }
.card { background: #28282E; border: 1px solid #18181B; border-radius: 2mm; padding: 4mm 4.5mm; margin-bottom: 4mm; }
.two { display: grid; grid-template-columns: 1fr 1fr; gap: 4mm; }
.two .card { height: calc(100% - 4mm); }
table { width: 100%; border-collapse: collapse; font-size: 7.8pt; margin-bottom: 3mm; }
th { text-align: left; color: #9A9AA1; font-weight: 600; font-size: 6.8pt; letter-spacing: .06em; text-transform: uppercase;
     border-bottom: 1px solid #E39A3B; padding: 1.4mm 2mm; }
td { padding: 1.5mm 2mm; border-bottom: 1px solid #2F2F35; vertical-align: top; }
table.tight td { padding: 1.1mm 1.5mm; }
table.std td:first-child { color: #E39A3B; font-weight: 600; width: 20mm; }
table.std td:nth-child(2) { color: #F1F1F3; }
table.std td { padding: 1.15mm 2mm; font-size: 7.4pt; }
table.acc td:last-child { color: #9A9AA1; white-space: nowrap; }
.tag { display: inline-block; font-size: 6.4pt; font-weight: 600; letter-spacing: .05em; text-transform: uppercase;
       padding: .4mm 1.6mm; border-radius: 1mm; vertical-align: middle; }
.tag.verified { background: #8FD1A0; color: #18181B; }
.tag.target { background: #E39A3B; color: #18181B; }
.tag.hypothesis { background: #7FA7D9; color: #18181B; }
.tag.gated { background: #E2563F; color: #F1F1F3; }
.chip { font-size: 6.4pt; color: #9A9AA1; border: 1px solid #36363C; border-radius: 1mm; padding: .2mm 1.2mm; white-space: nowrap; }
.legend { font-size: 7.4pt; color: #9A9AA1; margin-bottom: 1mm; }
/* cover */
.cover { background: radial-gradient(ellipse at 72% 30%, #3a2a14 0%, #1F1F23 45%, #18181B 100%); padding: 0 18mm; }
.cover-mark { position: absolute; right: 18mm; top: 22mm; width: 46mm; height: 46mm; color: #E39A3B; }
.cover-mark svg { width: 100%; height: 100%; stroke: #E39A3B; }
.cover-kicker { position: absolute; top: 34mm; left: 18mm; color: #E39A3B; letter-spacing: .2em; font-size: 8pt; font-weight: 600; }
.cover-kicker i { font-style: normal; color: #6A6A72; }
.cover-title { position: absolute; top: 92mm; left: 18mm; font-size: 46pt; font-weight: 600; color: #F1F1F3; letter-spacing: -.01em; }
.cover-sub { position: absolute; top: 118mm; left: 18mm; width: 140mm; font-size: 12pt; color: #C9C9CD; line-height: 1.45; }
.cover-grid { position: absolute; top: 160mm; left: 18mm; right: 18mm; display: grid; grid-template-columns: repeat(4, 1fr); gap: 4mm; }
.cover-grid div { border-top: 2px solid #E39A3B; padding-top: 3mm; }
.cover-grid b { display: block; font-size: 24pt; color: #F1F1F3; line-height: 1.1; }
.cover-grid span { font-size: 8pt; color: #9A9AA1; }
.cover-foot { position: absolute; bottom: 16mm; left: 18mm; right: 18mm; font-size: 7pt; color: #6A6A72; border-top: 1px solid #2F2F35; padding-top: 3mm; }
.cover-foot div:first-child { color: #9A9AA1; margin-bottom: 1.5mm; }
/* overview */
.pages { display: grid; grid-template-columns: repeat(3, 1fr); gap: 3mm; margin: 1mm 0 4mm; }
.pg { display: flex; gap: 2.5mm; background: #28282E; border-radius: 2mm; padding: 3mm; border-left: 2px solid #E39A3B; }
.pg b { display: block; font-size: 9.4pt; }
.pg span { font-size: 7.4pt; color: #9A9AA1; }
.msbars { display: grid; gap: 1.6mm; }
.ms { display: grid; grid-template-columns: 8mm 1fr 12mm; align-items: center; gap: 2mm; font-size: 7.4pt; }
.ml { color: #F1F1F3; font-weight: 600; }
.mv { color: #9A9AA1; text-align: right; }
.bar { height: 2.2mm; background: #1A1A1E; border-radius: 1mm; overflow: hidden; }
.bar i { display: block; height: 100%; background: #E39A3B; }
/* architecture */
.flow { display: flex; align-items: stretch; margin: 1mm 0 5mm; }
.fbox { flex: 1; background: #28282E; border-top: 2px solid #E39A3B; border-radius: 1.5mm; padding: 2.5mm; }
.fbox b { display: block; font-size: 8.2pt; }
.fbox span { font-size: 6.8pt; color: #9A9AA1; line-height: 1.3; display: block; margin-top: 1mm; }
.farrow { width: 4mm; position: relative; }
.farrow::after { content: ""; position: absolute; top: 45%; left: .8mm; border: 1.4mm solid transparent; border-left: 2mm solid #E39A3B; }
figure { margin: 2mm 0 0; }
figure img { width: 100%; border: 1px solid #36363C; border-radius: 1.5mm; display: block; }
figcaption { font-size: 7.2pt; color: #9A9AA1; margin-top: 1.5mm; }
/* stage */
.formula { display: grid; grid-template-columns: repeat(3, 1fr); gap: 3mm; margin-bottom: 4mm; }
.formula div { background: #1A1A1E; border: 1px solid #36363C; border-radius: 2mm; padding: 3mm; }
.formula span { display: block; font-size: 6.8pt; text-transform: uppercase; letter-spacing: .08em; color: #9A9AA1; }
.formula b { display: block; font-size: 12pt; color: #E39A3B; margin: 1mm 0; font-family: Cambria, Georgia, serif; font-weight: 400; }
.formula em { font-size: 6.8pt; color: #9A9AA1; font-style: normal; }
/* studio list */
.scols { column-count: 2; column-gap: 6mm; }
.sgroup { break-inside: avoid-column; margin-bottom: 3mm; }
.slist { list-style: none; padding: 0; }
.slist li { display: flex; justify-content: space-between; gap: 2mm; font-size: 7.1pt; border-bottom: 1px solid #28282E; padding: .55mm 0; margin: 0; }
/* names */
.names { display: grid; grid-template-columns: repeat(4, 1fr); gap: 2mm; }
.names div { background: #1A1A1E; border-radius: 1.5mm; padding: 2mm; }
.names span { display: block; font-size: 6.8pt; color: #9A9AA1; text-decoration: line-through; text-decoration-color: #6A6A72; }
.names b { font-size: 8.4pt; color: #E39A3B; }
/* hypotheses */
table.hyp td { padding: 2mm; }
table.hyp td p { margin: .8mm 0 0; color: #9A9AA1; font-size: 7.4pt; }
td.hid { color: #7FA7D9; font-weight: 600; width: 8mm; }
td.conf { width: 26mm; color: #F1F1F3; font-weight: 600; }
.ooo { display: grid; grid-template-columns: repeat(4, 1fr); gap: 1.4mm; }
.ooo div { background: #1A1A1E; border-radius: 1mm; padding: 1.2mm 1.8mm; font-size: 7pt; color: #F1F1F3; }
.ooo div.res { color: #6A6A72; }
.ooo i { font-style: normal; color: #E39A3B; font-weight: 600; margin-right: 1.5mm; }
.ooo div.res i { color: #6A6A72; }
.chain { display: flex; flex-wrap: wrap; gap: 1.2mm; }
.chain div { background: #1A1A1E; border-left: 2px solid #3D6B4F; border-radius: 1mm; padding: 1.3mm 2mm; font-size: 7.2pt; color: #F1F1F3; }
.chain div + div::before { content: ""; }
pre { background: #1A1A1E; border-radius: 1.5mm; padding: 3mm; font-family: Consolas, monospace; font-size: 7.6pt; color: #E3B23B; margin: 0; white-space: pre-wrap; }
</style></head><body>%%PAGES%%</body></html>
"""


def main() -> int:
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    HTML_OUT.write_text(build(), encoding="utf-8", newline="\n")
    if not EDGE.exists():
        print(f"Microsoft Edge not found at {EDGE}; HTML written to {HTML_OUT}")
        return 1
    profile = OUT_DIR.parent.parent / "target" / "showcase-edge-profile"
    cmd = [str(EDGE), "--headless", "--disable-gpu", "--no-pdf-header-footer",
           f"--user-data-dir={profile}", f"--print-to-pdf={PDF_OUT}", HTML_OUT.as_uri()]
    if PDF_OUT.exists():
        PDF_OUT.unlink()
    subprocess.run(cmd, check=True, timeout=180, capture_output=True)
    # msedge.exe may hand the job to a child process and return early: wait for the file.
    for _ in range(120):
        if PDF_OUT.exists() and PDF_OUT.stat().st_size > 0:
            break
        time.sleep(0.5)
    else:
        print("Edge did not write the PDF")
        return 1
    time.sleep(1.0)
    print(f"wrote {PDF_OUT} ({PDF_OUT.stat().st_size:,} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
