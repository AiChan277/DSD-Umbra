"""Clean-room DaVinci Resolve 21.1.1 API parity driver (`M3-PAR`, `M4-PAR`, `M5`, `VG-STU-PAR`).

Automates synthetic test chart creation, project setup, Resolve Scripting API operations
(`SetCDL`, `SetLUT`, `Export`, `GrabStill`, `ExportCurrentFrameAsStill`), and prompts the
Licensor only for UI controls not exposed via Blackmagic's scripting API.
"""

from __future__ import annotations

import argparse
from pathlib import Path
import time

from resolve_common import (
    EXTERNAL_OUT_ROOT,
    REPO_ROOT,
    compare_png_de2000,
    get_resolve,
    sha256_file,
    write_png_rgba8,
)


def make_21_step_grey_ramp_png(path: Path, width: int = 1260, height: int = 256) -> Path:
    """Create a 21-step SDR grey chart (0..255 in 5% increments) plus neutral patch."""
    rgba = bytearray(width * height * 4)
    step_w = width // 21
    for y in range(height):
        for x in range(width):
            step = min(20, x // step_w)
            val = round(step * 255 / 20)
            off = (y * width + x) * 4
            rgba[off] = val
            rgba[off + 1] = val
            rgba[off + 2] = val
            rgba[off + 3] = 255
    write_png_rgba8(path, width, height, bytes(rgba))
    return path


def make_color_wheel_patch_png(path: Path, width: int = 640, height: int = 360) -> Path:
    """Create 75% SMPTE bars + neutral 18%/50% patches for parity captures."""
    bars = [
        (191, 191, 191),
        (191, 191, 0),
        (0, 191, 191),
        (0, 191, 0),
        (191, 0, 191),
        (191, 0, 0),
        (0, 0, 191),
        (114, 114, 114),
    ]
    rgba = bytearray(width * height * 4)
    bw = width // len(bars)
    for y in range(height):
        for x in range(width):
            r, g, b = bars[min(len(bars) - 1, x // bw)]
            off = (y * width + x) * 4
            rgba[off : off + 4] = bytes((r, g, b, 255))
    write_png_rgba8(path, width, height, bytes(rgba))
    return path


def open_or_create_parity_project(resolve: Any, project_name: str, out_dir: Path) -> tuple[Any, Any, Any]:
    """Create or reopen a clean-room Resolve project loaded with synthetic charts."""
    pm = resolve.GetProjectManager()
    pm.DeleteProject(project_name)
    project = pm.CreateProject(project_name)
    if project is None:
        project = pm.LoadProject(project_name)
    if project is None:
        raise RuntimeError(f"Could not create or load project '{project_name}'")
    project.SetSetting("timelineFrameRate", "24")
    project.SetSetting("timelineResolutionWidth", "1920")
    project.SetSetting("timelineResolutionHeight", "1080")

    assets_dir = out_dir / "inputs"
    ramp = make_21_step_grey_ramp_png(assets_dir / "ramp_21_steps.png")
    smpte = make_color_wheel_patch_png(assets_dir / "smpte_bars_75.png")

    mp = project.GetMediaPool()
    clips = mp.ImportMedia([str(ramp), str(smpte)])
    if not clips:
        raise RuntimeError("Failed to import generated synthetic test charts into Resolve Media Pool")
    return project, mp, clips


def run_m3_suite(resolve: Any, out_dir: Path) -> None:
    """Automate M3-PAR interchange exports (FCPXML, OTIO, EDL) and print interactive prompts."""
    project, mp, clips = open_or_create_parity_project(resolve, "Umbra_M3_PAR", out_dir)
    tl = mp.CreateTimelineFromClips("M3_PAR_Timeline", clips)
    if tl is None:
        raise RuntimeError("CreateTimelineFromClips failed")
    resolve.OpenPage("Edit")
    exp_dir = out_dir / "interchange"
    exp_dir.mkdir(parents=True, exist_ok=True)
    for label, ext_flag, fname in [
        ("fcpxml_1_10", resolve.EXPORT_FCPXML_1_10, "m3_par.fcpxml"),
        ("otio", resolve.EXPORT_OTIO, "m3_par.otio"),
        ("edl", resolve.EXPORT_EDL, "m3_par.edl"),
    ]:
        target = exp_dir / fname
        ok = tl.Export(str(target), ext_flag, resolve.EXPORT_NONE)
        sha = sha256_file(target) if ok and target.is_file() else "export-failed"
        print(f"  [M3-09] {label}: ok={ok} path={target} sha256={sha}")

    print("\nInteractive Licensor checks required (not scriptable in DaVinciResolveScript):")
    print("  1. [PAR-EDT-2] Lock V2 above a gap on V1+A1, press Backspace/Delete, record track lock vs ripple behavior.")
    print("  2. [PAR-PHO-3] Inspect menu entries / Photo page equivalents and record in M3-report.md.")


def run_m4_primaries_suite(resolve: Any, out_dir: Path) -> None:
    """Run automated SetCDL / SetLUT captures and prompt for non-scriptable Primaries/Log controls."""
    project, mp, clips = open_or_create_parity_project(resolve, "Umbra_M4_Primaries_PAR", out_dir)
    tl = mp.CreateTimelineFromClips("M4_Primaries", [clips[0]])
    resolve.OpenPage("Color")
    item = tl.GetItemListInTrack("video", 1)[0]

    # 1. Automated CDL Slope/Offset/Power/Sat test (`SetCDL`)
    cdl_ok = item.SetCDL(
        {
            "NodeIndex": "1",
            "Slope": "1.2 1.1 0.9",
            "Offset": "0.02 -0.01 0.03",
            "Power": "0.95 1.0 1.05",
            "Saturation": "1.1",
        }
    )
    time.sleep(0.3)
    still_cdl = out_dir / "resolve_m4_cdl_node1.png"
    project.ExportCurrentFrameAsStill(str(still_cdl))
    print(f"  [M4-PAR-01] SetCDL ok={cdl_ok} -> {still_cdl} sha256={sha256_file(still_cdl) if still_cdl.is_file() else 'missing'}")

    # 2. Automated Node 1 LUT + Lift check (`SetLUT`, Node 1)
    lut_path = REPO_ROOT / "tests" / "luts" / "warm_scurve_9.cube"
    graph = item.GetNodeGraph()
    lut_ok = graph.SetLUT(1, str(lut_path)) if lut_path.is_file() else False
    tools = graph.GetToolsInNode(1)
    still_lut = out_dir / "resolve_m4_node_lut.png"
    project.ExportCurrentFrameAsStill(str(still_lut))
    print(f"  [A4-07/A5-12] SetLUT ok={lut_ok} tools={tools} -> {still_lut}")

    input(
        "\n[Licensor Action] In Resolve Color page:\n"
        "  a) Reset node, set Primaries Offset from 25.00 to 30.00 -> press Enter to capture...\n"
    )
    p_off = out_dir / "resolve_m4_offset_30.png"
    project.ExportCurrentFrameAsStill(str(p_off))
    input("  b) Reset node, set Contrast = 1.40 (Pivot 0.435, S-curve ON) -> press Enter to capture...\n")
    p_con = out_dir / "resolve_m4_contrast_scurve.png"
    project.ExportCurrentFrameAsStill(str(p_con))
    input("  c) Reset node, set Log Shadow = -0.10, Highlight = +0.10 (default Low/High 0.333/0.550) -> press Enter...\n")
    p_log = out_dir / "resolve_m4_log_wheels.png"
    project.ExportCurrentFrameAsStill(str(p_log))
    print(f"  Saved manual captures: {p_off.name}, {p_con.name}, {p_log.name}")


def run_m4_hdr_suite(resolve: Any, out_dir: Path) -> None:
    """Capture manual HDR Wheels + DaVinci Tone Mapping parity ramps."""
    project, mp, clips = open_or_create_parity_project(resolve, "Umbra_M4_HDR_PAR", out_dir)
    mp.CreateTimelineFromClips("M4_HDR", [clips[0]])
    resolve.OpenPage("Color")
    input(
        "\n[Licensor Action] [PAR-COL-HDR-1 / PAR-COL-DRT-1]:\n"
        "  a) Record HDR Palette zone Range/Falloff defaults visually on the 21-step ramp.\n"
        "  b) Set HDR Shadow +1.0 EV and Specular -1.0 EV -> press Enter to capture...\n"
    )
    p_hdr = out_dir / "resolve_m4_hdr_zones.png"
    project.ExportCurrentFrameAsStill(str(p_hdr))
    input(
        "  c) Reset grade; enable DaVinci YRGB Color Managed with DaVinci Tone Mapping "
        "(Rec.709 Gamma 2.4 output) -> press Enter to capture...\n"
    )
    p_drt = out_dir / "resolve_m4_drt_ramp.png"
    project.ExportCurrentFrameAsStill(str(p_drt))
    print(f"  Saved HDR captures: {p_hdr.name}, {p_drt.name}")


def run_m4_rcm_suite(resolve: Any, out_dir: Path) -> None:
    """Capture Resolve RCM camera-log IDT -> Rec.709 Gamma 2.4 parity frames."""
    project, mp, clips = open_or_create_parity_project(resolve, "Umbra_M4_RCM_PAR", out_dir)
    mp.CreateTimelineFromClips("M4_RCM", [clips[1]])
    resolve.OpenPage("Color")
    input(
        "\n[Licensor Action] [M4-PAR-03]: Tag clip Input Color Space = ARRI LogC4 / S-Log3 / REDLog3G10 "
        "in RCM Rec.709 Gamma 2.4 -> press Enter after tagging to capture...\n"
    )
    p_rcm = out_dir / "resolve_m4_rcm_output.png"
    project.ExportCurrentFrameAsStill(str(p_rcm))
    print(f"  Saved RCM capture: {p_rcm.name}")


def run_m5_finesse_suite(resolve: Any, out_dir: Path) -> None:
    """Capture Resolve HSL Qualifier Matte Finesse & overlapping Power Windows."""
    project, mp, clips = open_or_create_parity_project(resolve, "Umbra_M5_Finesse_PAR", out_dir)
    mp.CreateTimelineFromClips("M5_Finesse", [clips[1]])
    resolve.OpenPage("Color")
    input(
        "\n[Licensor Action] [M5 Matte Finesse / PAR-COL-WIN]:\n"
        "  a) Pick green bar with HSL Qualifier, set Clean Black=15, Clean White=15, Blur=4.0, "
        "enable Highlight B/W mode -> press Enter to capture matte...\n"
    )
    p_mat = out_dir / "resolve_m5_matte_finesse.png"
    project.ExportCurrentFrameAsStill(str(p_mat))
    input(
        "  b) Clear qualifier; add two overlapping 50%-soft circular windows with Gain=1.5 -> "
        "press Enter to capture overlap...\n"
    )
    p_win = out_dir / "resolve_m5_windows_overlap.png"
    project.ExportCurrentFrameAsStill(str(p_win))
    print(f"  Saved M5 captures: {p_mat.name}, {p_win.name}")


def run_studio_suite(resolve: Any, out_dir: Path) -> None:
    """Guide VG-STU-PAR session for Studio features (Scene Cut, NR, Fairlight, NE)."""
    open_or_create_parity_project(resolve, "Umbra_Studio_PAR", out_dir)
    print("\n[Licensor Action] [VG-STU-PAR]:")
    print("  1. Media Storage -> Scene Cut Detection on multi-cut reference media; record cut frames.")
    print("  2. Color -> Motion Effects Temporal/Spatial NR + Motion Blur; export still into " + str(out_dir))
    print("  3. Neural Engine features (Magic Mask / Depth Map / Voice Isolation) -> save reference outputs in " + str(out_dir))


def main() -> int:
    parser = argparse.ArgumentParser(description="Clean-room DaVinci Resolve 21.1.1 parity scripts")
    parser.add_argument(
        "--suite",
        choices=["m3", "m4-primaries", "m4-hdr", "m4-rcm", "m5-finesse", "studio"],
        help="Parity suite to run against a live DaVinci Resolve 21.1.1 instance",
    )
    parser.add_argument(
        "--compare-de2000",
        nargs=2,
        metavar=("RESOLVE_PNG", "UMBRA_PNG"),
        help="Compare two 8-bit PNG stills and check VG-CLR-PAR (mean < 1.0, p99 < 2.0)",
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=EXTERNAL_OUT_ROOT,
        help="Output folder (default: gitignored docs/reference/_external/resolve21-parity)",
    )
    args = parser.parse_args()

    if args.compare_de2000:
        res = compare_png_de2000(Path(args.compare_de2000[0]), Path(args.compare_de2000[1]))
        ok = res["mean_de2000"] < 1.0 and res["p99_de2000"] < 2.0
        print(
            f"VG-CLR-PAR samples={int(res['samples'])} mean_dE2000={res['mean_de2000']:.4f} "
            f"p99_dE2000={res['p99_de2000']:.4f} max_dE2000={res['max_de2000']:.4f} "
            f"pass={ok}"
        )
        return 0 if ok else 1

    if not args.suite:
        parser.print_help()
        return 0

    resolve = get_resolve()
    args.out_dir.mkdir(parents=True, exist_ok=True)
    dispatch = {
        "m3": run_m3_suite,
        "m4-primaries": run_m4_primaries_suite,
        "m4-hdr": run_m4_hdr_suite,
        "m4-rcm": run_m4_rcm_suite,
        "m5-finesse": run_m5_finesse_suite,
        "studio": run_studio_suite,
    }
    dispatch[args.suite](resolve, args.out_dir)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
