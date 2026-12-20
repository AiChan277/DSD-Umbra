#!/usr/bin/env python3
"""Collect runtime DLL imports and third-party license notices for Windows packaging.

Addresses A-L-01, A-L-02, A-L-03, and A-L-08:
  - Walks the static PE import tree of `umbra-app.exe` to ship only required vcpkg DLLs.
  - Stages FFmpeg configure line, LGPL/port copyright texts, and Rust crate inventory into
    `dist/latest/licenses/`.
"""

from __future__ import annotations

import argparse
import json
import pathlib
import re
import shutil
import struct
import subprocess
import sys

# Build-time only vcpkg ports that are not linked into `umbra-app.exe` or shipped runtime DLLs.
BUILD_TOOL_PORTS = {
    "pkgconf",
    "vcpkg-cmake",
    "vcpkg-cmake-config",
    "vcpkg-cmake-get-vars",
    "vcpkg-msbuild",
    "vcpkg-pkgconfig-get-modules",
    "vcpkg-tool-meson",
    "ffmpeg-bin2c",
    "glslang",
    "shaderc",
    "spirv-headers",
    "spirv-tools",
    "openjph",
    "openexr",
}


def pe_imports(path: pathlib.Path) -> list[str]:
    """Return ASCII imported DLL names from a Windows PE image."""
    data = path.read_bytes()
    if len(data) < 0x40 or data[:2] != b"MZ":
        return []
    e_lfanew = struct.unpack_from("<I", data, 0x3C)[0]
    if e_lfanew + 24 > len(data) or data[e_lfanew : e_lfanew + 4] != b"PE\0\0":
        return []
    coff_off = e_lfanew + 4
    num_sec = struct.unpack_from("<H", data, coff_off + 2)[0]
    opt_size = struct.unpack_from("<H", data, coff_off + 16)[0]
    opt_off = coff_off + 20
    if opt_off + 2 > len(data):
        return []
    magic = struct.unpack_from("<H", data, opt_off)[0]
    dd_off = opt_off + (112 if magic == 0x20B else 96)
    if dd_off + 16 > len(data):
        return []
    imp_rva, _imp_size = struct.unpack_from("<II", data, dd_off + 8)
    if imp_rva == 0:
        return []

    sections: list[tuple[int, int, int]] = []
    sec_off = opt_off + opt_size
    for idx in range(num_sec):
        off = sec_off + idx * 40
        if off + 40 > len(data):
            break
        vsize, vrva, rsize, roff = struct.unpack_from("<IIII", data, off + 8)
        sections.append((vrva, max(vsize, rsize), roff))

    def rva_to_off(rva: int) -> int | None:
        for vrva, span, roff in sections:
            if vrva <= rva < vrva + span:
                return roff + (rva - vrva)
        return None

    out: list[str] = []
    cur = rva_to_off(imp_rva)
    while cur is not None and cur + 20 <= len(data):
        _ilt, _ts, _fwd, name_rva, _iat = struct.unpack_from("<IIIII", data, cur)
        if name_rva == 0:
            break
        noff = rva_to_off(name_rva)
        if noff is not None:
            end = data.find(b"\0", noff)
            if end > noff:
                out.append(data[noff:end].decode("ascii", "replace"))
        cur += 20
    return out


def resolve_runtime_dlls(exe: pathlib.Path, vcpkg_bin: pathlib.Path) -> list[pathlib.Path]:
    """Return sorted vcpkg runtime DLLs transitively imported by `exe`."""
    if not vcpkg_bin.exists():
        return []
    available = {p.name.lower(): p for p in vcpkg_bin.glob("*.dll")}
    queue: list[pathlib.Path] = [exe]
    visited: set[str] = set()
    needed: list[pathlib.Path] = []
    while queue:
        image = queue.pop(0)
        for dll_name in pe_imports(image):
            key = dll_name.lower()
            if key in available and key not in visited:
                visited.add(key)
                target = available[key]
                needed.append(target)
                queue.append(target)
    needed.sort(key=lambda p: p.name.lower())
    return needed


def extract_ffmpeg_configure(exe: pathlib.Path) -> str:
    """Invoke `<exe> --info` and return the FFmpeg configure line."""
    res = subprocess.run([str(exe), "--info"], capture_output=True, text=True, check=False)
    if res.returncode != 0:
        raise RuntimeError(f"{exe} --info failed ({res.returncode}): {res.stderr.strip()}")
    for line in res.stdout.splitlines():
        m = re.match(r"^\s*(?:ffmpeg\s+)?configure:\s*(.+)$", line)
        if m:
            cfg = m.group(1).strip()
            if "--enable-gpl" in cfg or "--enable-nonfree" in cfg:
                raise RuntimeError(f"Forbidden GPL/nonfree FFmpeg configure option: {cfg}")
            return cfg
    return "unavailable (FFmpeg compiled out)"


def stage_licenses(
    exe: pathlib.Path,
    vcpkg_share: pathlib.Path,
    stage_dir: pathlib.Path,
    repo_root: pathlib.Path,
) -> dict[str, object]:
    """Write FFmpeg configure line, vcpkg copyrights, and Rust crate inventory into `stage_dir/licenses`."""
    lic_dir = stage_dir / "licenses"
    vcpkg_out = lic_dir / "vcpkg"
    if lic_dir.exists():
        shutil.rmtree(lic_dir)
    vcpkg_out.mkdir(parents=True, exist_ok=True)

    ffmpeg_cfg = extract_ffmpeg_configure(exe)
    (lic_dir / "ffmpeg-configure.txt").write_text(
        "FFmpeg configure options (ADR-0005, dynamic LGPL linking):\n" + ffmpeg_cfg + "\n",
        encoding="utf-8",
    )

    copied_ports: list[str] = []
    if vcpkg_share.exists():
        for port_dir in sorted(vcpkg_share.iterdir(), key=lambda p: p.name.lower()):
            if not port_dir.is_dir() or port_dir.name in BUILD_TOOL_PORTS:
                continue
            cp = port_dir / "copyright"
            if not cp.is_file():
                continue
            shutil.copy2(cp, vcpkg_out / f"{port_dir.name}.txt")
            copied_ports.append(port_dir.name)
            if port_dir.name == "ffmpeg":
                shutil.copy2(cp, lic_dir / "COPYING.LGPLv2.1.txt")

    meta_raw = subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked"],
        cwd=repo_root,
        text=True,
    )
    meta = json.loads(meta_raw)
    crates = sorted(
        (p for p in meta.get("packages", []) if p.get("source") is not None),
        key=lambda p: (p["name"], p["version"]),
    )
    crate_lines = [
        "# Third-party Rust crates resolved from Cargo.lock (--locked)",
        f"# Total external crates: {len(crates)}",
        "",
    ]
    for pkg in crates:
        lic = pkg.get("license") or pkg.get("license_file") or "unknown"
        repo = pkg.get("repository") or pkg.get("homepage") or ""
        crate_lines.append(f"{pkg['name']} {pkg['version']} | {lic} | {repo}".rstrip(" |"))
    (lic_dir / "rust-crates-notices.txt").write_text(
        "\n".join(crate_lines) + "\n", encoding="utf-8"
    )

    readme_text = (
        "DSD Umbra Third-Party License Package (ADR-0005, M7-18)\n"
        "========================================================\n\n"
        "- COPYING.LGPLv2.1.txt: FFmpeg LGPL-2.1-or-later license text\n"
        "- ffmpeg-configure.txt: exact FFmpeg configure line verified GPL/nonfree-free\n"
        "- vcpkg/*.txt: upstream copyright/license texts for native runtime dependencies\n"
        "- rust-crates-notices.txt: pinned Rust crates from Cargo.lock (includes dear-imgui-sys / Dear ImGui and vendored lua-src / Lua 5.4)\n"
    )
    (lic_dir / "README-LICENSES.txt").write_text(readme_text, encoding="utf-8")

    return {
        "ffmpeg_configure": ffmpeg_cfg,
        "vcpkg_ports": copied_ports,
        "rust_crates": len(crates),
    }


def main() -> int:
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_dlls = sub.add_parser("runtime-dlls")
    p_dlls.add_argument("--exe", required=True, type=pathlib.Path)
    p_dlls.add_argument("--vcpkg-bin", required=True, type=pathlib.Path)

    p_stage = sub.add_parser("stage-licenses")
    p_stage.add_argument("--exe", required=True, type=pathlib.Path)
    p_stage.add_argument("--vcpkg-share", required=True, type=pathlib.Path)
    p_stage.add_argument("--stage-dir", required=True, type=pathlib.Path)
    p_stage.add_argument("--repo-root", required=True, type=pathlib.Path)

    args = parser.parse_args()
    if args.cmd == "runtime-dlls":
        for dll in resolve_runtime_dlls(args.exe, args.vcpkg_bin):
            print(dll)
        return 0
    if args.cmd == "stage-licenses":
        info = stage_licenses(args.exe, args.vcpkg_share, args.stage_dir, args.repo_root)
        print(json.dumps(info))
        return 0
    return 1


if __name__ == "__main__":
    sys.exit(main())
