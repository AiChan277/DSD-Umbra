"""Clean-room helpers for DaVinci Resolve 21.1.1 API parity scripts (AGENTS.md R-19).

Uses only the documented DaVinciResolveScript API under
`%PROGRAMDATA%\\Blackmagic Design\\DaVinci Resolve\\Support\\Developer\\Scripting\\Modules\\`
and writes all Resolve artifacts strictly into gitignored
`docs/reference/_external/resolve21-parity/`.
"""

from __future__ import annotations

import hashlib
import importlib.util
import math
import os
import struct
import sys
import zlib
from pathlib import Path
from typing import Any


REPO_ROOT = Path(__file__).resolve().parents[2]
EXTERNAL_OUT_ROOT = REPO_ROOT / "docs" / "reference" / "_external" / "resolve21-parity"


def default_scripting_modules_dir() -> Path:
    """Return Blackmagic's documented Scripting/Modules directory on Windows/macOS/Linux."""
    if sys.platform.startswith("win"):
        prog_data = os.environ.get("PROGRAMDATA", r"C:\ProgramData")
        return Path(prog_data) / "Blackmagic Design" / "DaVinci Resolve" / "Support" / "Developer" / "Scripting" / "Modules"
    if sys.platform.startswith("darwin"):
        return Path("/Library/Application Support/Blackmagic Design/DaVinci Resolve/Developer/Scripting/Modules")
    return Path("/opt/resolve/Developer/Scripting/Modules")


def get_resolve() -> Any:
    """Attach to a running DaVinci Resolve instance via the documented scripting module."""
    try:
        import DaVinciResolveScript as bmd  # type: ignore[import-not-found]
    except ImportError:
        mod_path = default_scripting_modules_dir() / "DaVinciResolveScript.py"
        if not mod_path.is_file():
            raise RuntimeError(
                f"DaVinciResolveScript.py not found at {mod_path}; verify DaVinci Resolve Studio install"
            )
        spec = importlib.util.spec_from_file_location("DaVinciResolveScript", mod_path)
        if spec is None or spec.loader is None:
            raise RuntimeError(f"Failed to load spec for {mod_path}")
        bmd = importlib.util.module_from_spec(spec)
        sys.modules["DaVinciResolveScript"] = bmd
        spec.loader.exec_module(bmd)
    resolve = bmd.scriptapp("Resolve")
    if resolve is None:
        raise RuntimeError(
            "Unable to connect to DaVinci Resolve. Start Resolve 21.1.1 and enable "
            "Preferences -> System -> General -> External scripting using = Local."
        )
    return resolve


def sha256_file(path: Path) -> str:
    """Compute lowercase SHA-256 hex digest of a file."""
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def write_png_rgba8(path: Path, width: int, height: int, rgba: bytes) -> None:
    """Write a minimal uncompressed/zlib-compressed 8-bit RGBA PNG (no third-party deps)."""
    if len(rgba) != width * height * 4:
        raise ValueError("RGBA buffer size mismatch")

    def chunk(tag: bytes, payload: bytes) -> bytes:
        body = tag + payload
        return struct.pack(">I", len(payload)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)

    rows = bytearray()
    stride = width * 4
    for y in range(height):
        rows.append(0)
        rows.extend(rgba[y * stride : (y + 1) * stride])
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(rows), level=6)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", idat) + chunk(b"IEND", b""))


def read_png_rgba8(path: Path) -> tuple[int, int, bytes]:
    """Decode a minimal 8-bit RGB/RGBA non-interlaced PNG using standard library zlib."""
    data = path.read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"{path} is not a PNG")
    pos = 8
    width = height = bit_depth = color_type = 0
    idat = bytearray()
    while pos + 8 <= len(data):
        length, tag = struct.unpack(">I4s", data[pos : pos + 8])
        payload = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if tag == b"IHDR":
            width, height, bit_depth, color_type, comp, filt, inter = struct.unpack(">IIBBBBB", payload)
            if bit_depth != 8 or comp != 0 or filt != 0 or inter != 0 or color_type not in (2, 6):
                raise ValueError(
                    f"{path}: unsupported PNG format (bit={bit_depth}, color={color_type}, interlace={inter}); "
                    "export 8-bit non-interlaced RGB/RGBA PNG"
                )
        elif tag == b"IDAT":
            idat.extend(payload)
        elif tag == b"IEND":
            break
    bpp = 4 if color_type == 6 else 3
    raw = zlib.decompress(bytes(idat))
    stride = width * bpp
    recon = bytearray(height * stride)
    for y in range(height):
        ftype = raw[y * (stride + 1)]
        row_src = raw[y * (stride + 1) + 1 : (y + 1) * (stride + 1)]
        row_dst_off = y * stride
        for x in range(stride):
            a = recon[row_dst_off + x - bpp] if x >= bpp else 0
            b = recon[row_dst_off - stride + x] if y > 0 else 0
            c = recon[row_dst_off - stride + x - bpp] if (x >= bpp and y > 0) else 0
            if ftype == 0:
                p = 0
            elif ftype == 1:
                p = a
            elif ftype == 2:
                p = b
            elif ftype == 3:
                p = (a + b) // 2
            elif ftype == 4:
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                p = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
            else:
                raise ValueError(f"Unsupported PNG filter {ftype}")
            recon[row_dst_off + x] = (row_src[x] + p) & 0xFF
    if bpp == 4:
        return width, height, bytes(recon)
    rgba = bytearray(width * height * 4)
    for i in range(width * height):
        rgba[i * 4 : i * 4 + 3] = recon[i * 3 : i * 3 + 3]
        rgba[i * 4 + 3] = 255
    return width, height, bytes(rgba)


def srgb_to_lab(r8: int, g8: int, b8: int) -> tuple[float, float, float]:
    """Convert 8-bit sRGB to CIE Lab (D65/2 deg observer) for CIEDE2000 comparisons."""
    def inv_srgb(u: float) -> float:
        return u / 12.92 if u <= 0.04045 else ((u + 0.055) / 1.055) ** 2.4

    r = inv_srgb(r8 / 255.0)
    g = inv_srgb(g8 / 255.0)
    b = inv_srgb(b8 / 255.0)
    x = (0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / 0.95047
    y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b
    z = (0.0193339 * r + 0.1191920 * g + 0.9503041 * b) / 1.08883

    def f_xyz(t: float) -> float:
        return t ** (1.0 / 3.0) if t > 0.008856451679 else (7.787037037 * t + 16.0 / 116.0)

    fx, fy, fz = f_xyz(x), f_xyz(y), f_xyz(z)
    return 116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)


def ciede2000(lab1: tuple[float, float, float], lab2: tuple[float, float, float]) -> float:
    """Compute CIEDE2000 (Sharma et al. 2005) color difference between two Lab colors."""
    l1, a1, b1 = lab1
    l2, a2, b2 = lab2
    c1 = math.hypot(a1, b1)
    c2 = math.hypot(a2, b2)
    c_bar = 0.5 * (c1 + c2)
    c_bar7 = c_bar ** 7
    g = 0.5 * (1.0 - math.sqrt(c_bar7 / (c_bar7 + 25.0 ** 7)))
    ap1 = (1.0 + g) * a1
    ap2 = (1.0 + g) * a2
    cp1 = math.hypot(ap1, b1)
    cp2 = math.hypot(ap2, b2)

    def hp(a_p: float, b: float) -> float:
        if a_p == 0.0 and b == 0.0:
            return 0.0
        deg = math.degrees(math.atan2(b, a_p))
        return deg + 360.0 if deg < 0.0 else deg

    hp1 = hp(ap1, b1)
    hp2 = hp(ap2, b2)
    dl = l2 - l1
    dc = cp2 - cp1
    if cp1 * cp2 == 0.0:
        dhp = 0.0
        hp_bar = hp1 + hp2
    else:
        diff = hp2 - hp1
        if abs(diff) <= 180.0:
            dhp = diff
        elif diff > 180.0:
            dhp = diff - 360.0
        else:
            dhp = diff + 360.0
        if abs(hp1 - hp2) <= 180.0:
            hp_bar = 0.5 * (hp1 + hp2)
        elif hp1 + hp2 < 360.0:
            hp_bar = 0.5 * (hp1 + hp2 + 360.0)
        else:
            hp_bar = 0.5 * (hp1 + hp2 - 360.0)
    dh = 2.0 * math.sqrt(cp1 * cp2) * math.sin(math.radians(0.5 * dhp))
    l_bar = 0.5 * (l1 + l2)
    cp_bar = 0.5 * (cp1 + cp2)
    t = (
        1.0
        - 0.17 * math.cos(math.radians(hp_bar - 30.0))
        + 0.24 * math.cos(math.radians(2.0 * hp_bar))
        + 0.32 * math.cos(math.radians(3.0 * hp_bar + 6.0))
        - 0.20 * math.cos(math.radians(4.0 * hp_bar - 63.0))
    )
    dtheta = 30.0 * math.exp(-(((hp_bar - 275.0) / 25.0) ** 2))
    cp_bar7 = cp_bar ** 7
    rc = 2.0 * math.sqrt(cp_bar7 / (cp_bar7 + 25.0 ** 7))
    l_bar_50_sq = (l_bar - 50.0) ** 2
    sl = 1.0 + (0.015 * l_bar_50_sq) / math.sqrt(20.0 + l_bar_50_sq)
    sc = 1.0 + 0.045 * cp_bar
    sh = 1.0 + 0.015 * cp_bar * t
    rt = -math.sin(math.radians(2.0 * dtheta)) * rc
    return math.sqrt((dl / sl) ** 2 + (dc / sc) ** 2 + (dh / sh) ** 2 + rt * (dc / sc) * (dh / sh))


def compare_png_de2000(path_a: Path, path_b: Path, stride_px: int = 1) -> dict[str, float]:
    """Compare two equal-sized 8-bit PNGs and report mean, p99, and max CIEDE2000."""
    wa, ha, pa = read_png_rgba8(path_a)
    wb, hb, pb = read_png_rgba8(path_b)
    if (wa, ha) != (wb, hb):
        raise ValueError(f"Dimension mismatch: {path_a} {(wa, ha)} vs {path_b} {(wb, hb)}")
    diffs: list[float] = []
    step = max(1, stride_px)
    for y in range(0, ha, step):
        for x in range(0, wa, step):
            idx = (y * wa + x) * 4
            de = ciede2000(
                srgb_to_lab(pa[idx], pa[idx + 1], pa[idx + 2]),
                srgb_to_lab(pb[idx], pb[idx + 1], pb[idx + 2]),
            )
            diffs.append(de)
    diffs.sort()
    n = max(1, len(diffs))
    p99_idx = min(n - 1, math.ceil(0.99 * n) - 1)
    return {
        "samples": float(n),
        "mean_de2000": sum(diffs) / n,
        "p99_de2000": diffs[p99_idx],
        "max_de2000": diffs[-1],
    }
