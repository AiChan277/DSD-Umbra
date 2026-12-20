#!/usr/bin/env python3
"""Generate assets/ocio/umbra-studio-v1/config.ocio and exact .spi1d LUTs.

Pure Python standard library; deterministic output. Matrices are derived from the
published CIE 1931 chromaticities via SMPTE RP 177 normalized primary matrices
and Bradford chromatic adaptation (matching crates/umbra-color/src/gamut.rs).
"""
from __future__ import annotations

import math
import pathlib

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT_DIR = ROOT / "assets" / "ocio" / "umbra-studio-v1"
LUTS_DIR = OUT_DIR / "luts"

D65 = (0.3127, 0.3290)
D60_ACES = (0.32168, 0.33767)
D65_BMD = (0.3127170, 0.3290312)


def mat_mul(a: list[list[float]], b: list[list[float]]) -> list[list[float]]:
    return [[sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3)] for i in range(3)]


def mat_vec(m: list[list[float]], v: list[float]) -> list[float]:
    return [sum(m[i][j] * v[j] for j in range(3)) for i in range(3)]


def mat_inv(m: list[list[float]]) -> list[list[float]]:
    a, b, c = m[0]
    d, e, f = m[1]
    g, h, i = m[2]
    det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)
    k = 1.0 / det
    return [
        [(e * i - f * h) * k, (c * h - b * i) * k, (b * f - c * e) * k],
        [(f * g - d * i) * k, (a * i - c * g) * k, (c * d - a * f) * k],
        [(d * h - e * g) * k, (b * g - a * h) * k, (a * e - b * d) * k],
    ]


def xy_to_xyz(xy: tuple[float, float]) -> list[float]:
    return [xy[0] / xy[1], 1.0, (1.0 - xy[0] - xy[1]) / xy[1]]


def rgb_to_xyz(primaries: list[tuple[float, float]], white: tuple[float, float]) -> list[list[float]]:
    r, g, b = (xy_to_xyz(p) for p in primaries)
    m = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]]
    s = mat_vec(mat_inv(m), xy_to_xyz(white))
    return [[m[row][col] * s[col] for col in range(3)] for row in range(3)]


def bradford(src: tuple[float, float], dst: tuple[float, float]) -> list[list[float]]:
    m = [
        [0.8951, 0.2664, -0.1614],
        [-0.7502, 1.7135, 0.0367],
        [0.0389, -0.0685, 1.0296],
    ]
    s = mat_vec(m, xy_to_xyz(src))
    d = mat_vec(m, xy_to_xyz(dst))
    diag = [[d[i] / s[i] if i == j else 0.0 for j in range(3)] for i in range(3)]
    return mat_mul(mat_mul(mat_inv(m), diag), m)


def conv_matrix(
    src_p: list[tuple[float, float]],
    src_w: tuple[float, float],
    dst_p: list[tuple[float, float]],
    dst_w: tuple[float, float],
) -> list[list[float]]:
    same_w = abs(src_w[0] - dst_w[0]) < 1e-12 and abs(src_w[1] - dst_w[1]) < 1e-12
    cat = [[1.0 if i == j else 0.0 for j in range(3)] for i in range(3)] if same_w else bradford(src_w, dst_w)
    return mat_mul(mat_mul(mat_inv(rgb_to_xyz(dst_p, dst_w)), cat), rgb_to_xyz(src_p, src_w))


def fmt_m4(m: list[list[float]]) -> str:
    vals = [
        m[0][0], m[0][1], m[0][2], 0.0,
        m[1][0], m[1][1], m[1][2], 0.0,
        m[2][0], m[2][1], m[2][2], 0.0,
        0.0, 0.0, 0.0, 1.0,
    ]
    return "[" + ", ".join(f"{v:.12g}" for v in vals) + "]"


def write_spi1d(path: pathlib.Path, lo: float, hi: float, fn, length: int = 8192) -> None:
    lines = [
        "Version 1",
        f"From {lo:.12g} {hi:.12g}",
        f"Length {length}",
        "Components 1",
        "{",
    ]
    span = hi - lo
    for i in range(length):
        x = lo + span * (i / (length - 1))
        y = fn(x)
        lines.append(f"  {y:.12g}")
    lines.append("}")
    path.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")


# Published CIE 1931 primaries.
AP0 = [(0.7347, 0.2653), (0.0000, 1.0000), (0.0001, -0.0770)]
AP1 = [(0.713, 0.293), (0.165, 0.830), (0.128, 0.044)]
UWG = [(0.8000, 0.3130), (0.1682, 0.9877), (0.0790, -0.1155)]
REC709 = [(0.640, 0.330), (0.300, 0.600), (0.150, 0.060)]
P3_D65 = [(0.680, 0.320), (0.265, 0.690), (0.150, 0.060)]
REC2020 = [(0.708, 0.292), (0.170, 0.797), (0.131, 0.046)]
AWG3 = [(0.6840, 0.3130), (0.2210, 0.8480), (0.0861, -0.1020)]
AWG4 = [(0.7347, 0.2653), (0.1424, 0.8576), (0.0991, -0.0308)]
SGAMUT3_CINE = [(0.766, 0.275), (0.225, 0.800), (0.089, -0.087)]
SGAMUT3 = [(0.730, 0.280), (0.140, 0.855), (0.100, -0.050)]
CINEMA_GAMUT = [(0.740, 0.270), (0.170, 1.140), (0.080, -0.100)]
VGAMUT = [(0.730, 0.280), (0.165, 0.840), (0.100, -0.030)]
RWG = [(0.780308, 0.304253), (0.121595, 1.493994), (0.095612, -0.084589)]
BMD_WG = [(0.7177215, 0.3171181), (0.2280410, 0.8615690), (0.1005841, -0.0820452)]
DGAMUT = [(0.71, 0.31), (0.21, 0.88), (0.09, -0.08)]


# Exact inverse transfer functions (signal -> scene-linear) for non-LogCameraTransform curves.
def clog2_to_lin(y: float) -> float:
    if y < 0.092864125:
        x = -(10.0 ** ((0.092864125 - y) / 0.24136077) - 1.0) / 87.09937546
    else:
        x = (10.0 ** ((y - 0.092864125) / 0.24136077) - 1.0) / 87.09937546
    return x * 0.9


def clog3_to_lin(y: float) -> float:
    if y < 0.097465473:
        x = -(10.0 ** ((0.12783901 - y) / 0.36726845) - 1.0) / 14.98325
    elif y <= 0.15277891:
        x = (y - 0.12512219) / 1.9754798
    else:
        x = (10.0 ** ((y - 0.12240537) / 0.36726845) - 1.0) / 14.98325
    return x * 0.9


def nlog_to_lin(y: float) -> float:
    # Nikon N-Log white paper: x is 10-bit code value 0..1023 -> y = x / 1023.
    # Exact C0 join between (cv/650)^3 - 0.0075 and exp((cv-619)/150) is cv = 446.544168
    # (the rounded integer 452 in the datasheet creates a -0.0003 non-monotonic jump).
    cv = y * 1023.0
    if cv < 446.544168:
        return (cv / 650.0) ** 3 - 0.0075
    return math.exp((cv - 619.0) / 150.0)


def pq_to_lin_100nit(e: float) -> float:
    m1 = 2610.0 / 16384.0
    m2 = (2523.0 / 4096.0) * 128.0
    c1 = 3424.0 / 4096.0
    c2 = (2413.0 / 4096.0) * 32.0
    c3 = (2392.0 / 4096.0) * 32.0
    ep = max(0.0, min(1.0, e)) ** (1.0 / m2)
    y = (max(ep - c1, 0.0) / max(c2 - c3 * ep, 1e-12)) ** (1.0 / m1)
    return y * 100.0  # scene-linear 1.0 = 100 nits, PQ 1.0 = 10000 nits


def hlg_to_lin(v: float) -> float:
    a = 0.17883277
    b = 0.28466892
    c = 0.55991073
    if v <= 0.5:
        v = max(v, 0.0)
        return (v * v) / 3.0
    return (math.exp((v - c) / a) + b) / 12.0


def main() -> None:
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    LUTS_DIR.mkdir(parents=True, exist_ok=True)

    # Exact monotonic 1D curves for OCIO FileTransform (direction: inverse supported natively).
    write_spi1d(LUTS_DIR / "clog2_to_lin.spi1d", -0.2, 1.2, clog2_to_lin, 8192)
    write_spi1d(LUTS_DIR / "clog3_to_lin.spi1d", -0.2, 1.2, clog3_to_lin, 8192)
    write_spi1d(LUTS_DIR / "nlog_to_lin.spi1d", 0.0, 1.0, nlog_to_lin, 8192)
    write_spi1d(LUTS_DIR / "pq_to_lin.spi1d", 0.0, 1.0, pq_to_lin_100nit, 8192)
    write_spi1d(LUTS_DIR / "hlg_to_lin.spi1d", 0.0, 1.0, hlg_to_lin, 8192)

    def m_to_ap0(p, w=D65):
        return fmt_m4(conv_matrix(p, w, AP0, D60_ACES))

    # ARRI LogC4 derived constants (ARRI LogC4 Specification 2022).
    lc4_a = (2.0 ** 18 - 16.0) / 117.45
    lc4_b = (1023.0 - 95.0) / 1023.0
    lc4_c = 95.0 / 1023.0
    lc4_s = (7.0 * math.log(2.0) * (2.0 ** (7.0 - 14.0 * lc4_c / lc4_b))) / (lc4_a * lc4_b)
    lc4_t = (2.0 ** (14.0 * (-lc4_c / lc4_b) + 6.0) - 64.0) / lc4_a

    # Kodak Cineon 4.5 film log (ref_white=685, ref_black=95, gamma=0.6).
    cineon_lin_slope = 1.0 / (1.0 - (10.0 ** ((95.0 - 685.0) * 0.002 / 0.6)))
    cineon_lin_offset = 1.0 - cineon_lin_slope
    cineon_log_slope = (0.6 / 0.002) / 1023.0
    cineon_log_offset = 685.0 / 1023.0

    config = f"""ocio_profile_version: 2.3

environment: {{}}
search_path: luts
strictparsing: true
luma: [0.2126, 0.7152, 0.0722]
name: umbra-studio-v1
description: DSD Umbra built-in studio color management config (ADR-0004, SPEC_COLOR 3-4).

roles:
  color_picking: sRGB
  color_timing: Umbra Wide Gamut Intermediate
  compositing_log: Umbra Wide Gamut Intermediate
  data: Raw
  default: Rec.709 Gamma 2.4
  default_byte: sRGB
  default_float: Umbra Wide Gamut Linear
  default_sequencer: Rec.709 Gamma 2.4
  matte_paint: sRGB
  aces_interchange: ACES2065-1
  reference: ACES2065-1
  scene_linear: Umbra Wide Gamut Linear
  texture_paint: sRGB

displays:
  Rec.709:
    - !<View> {{name: Raw, colorspace: Raw}}
    - !<View> {{name: Rec.709 Gamma 2.4, colorspace: Rec.709 Gamma 2.4}}
  sRGB:
    - !<View> {{name: Raw, colorspace: Raw}}
    - !<View> {{name: sRGB, colorspace: sRGB}}
  P3-D65:
    - !<View> {{name: Raw, colorspace: Raw}}
    - !<View> {{name: P3-D65 Gamma 2.4, colorspace: P3-D65 Gamma 2.4}}
  Rec.2100 PQ:
    - !<View> {{name: Raw, colorspace: Raw}}
    - !<View> {{name: Rec.2100 PQ, colorspace: Rec.2100 PQ}}
  Rec.2100 HLG:
    - !<View> {{name: Raw, colorspace: Raw}}
    - !<View> {{name: Rec.2100 HLG, colorspace: Rec.2100 HLG}}

active_displays: [Rec.709, sRGB, P3-D65, Rec.2100 PQ, Rec.2100 HLG]
active_views: [Rec.709 Gamma 2.4, sRGB, P3-D65 Gamma 2.4, Rec.2100 PQ, Rec.2100 HLG, Raw]

colorspaces:
  - !<ColorSpace>
    name: ACES2065-1
    aliases: [ap0, aces2065-1]
    family: ACES
    bitdepth: 32f
    isdata: false
    encoding: scene-linear
    allocation: lg2
    allocationvars: [-8, 5, 0.00390625]

  - !<ColorSpace>
    name: ACEScg
    aliases: [ap1, acescg]
    family: ACES
    bitdepth: 32f
    isdata: false
    encoding: scene-linear
    allocation: lg2
    allocationvars: [-8, 5, 0.00390625]
    to_scene_reference: !<MatrixTransform>
      matrix: {m_to_ap0(AP1, D60_ACES)}

  - !<ColorSpace>
    name: ACEScct
    aliases: [acescct]
    family: ACES
    bitdepth: 32f
    isdata: false
    encoding: log
    allocation: uniform
    allocationvars: [0, 1]
    to_scene_reference: !<GroupTransform>
      children:
        - !<LogCameraTransform>
          base: 2
          log_side_slope: 0.057077625570776255
          log_side_offset: 0.5547945205479452
          lin_side_slope: 1.0
          lin_side_offset: 0.0
          lin_side_break: 0.0078125
          linear_slope: 10.5402377416545
          direction: inverse
        - !<MatrixTransform>
          matrix: {m_to_ap0(AP1, D60_ACES)}

  - !<ColorSpace>
    name: Umbra Wide Gamut Linear
    aliases: [UWG Linear, DaVinci Wide Gamut Linear, uwg_lin]
    family: Umbra
    bitdepth: 32f
    isdata: false
    encoding: scene-linear
    allocation: lg2
    allocationvars: [-10, 6, 0.00390625]
    to_scene_reference: !<MatrixTransform>
      matrix: {m_to_ap0(UWG, D65)}

  - !<ColorSpace>
    name: Umbra Wide Gamut Intermediate
    aliases: [UWG/UI, DaVinci Wide Gamut / Intermediate, DaVinci Intermediate, uwg_ui]
    family: Umbra
    bitdepth: 32f
    isdata: false
    encoding: log
    allocation: uniform
    allocationvars: [0, 1]
    to_scene_reference: !<GroupTransform>
      children:
        - !<LogCameraTransform>
          base: 2
          log_side_slope: 0.07329248
          log_side_offset: 0.51304736
          lin_side_slope: 1.0
          lin_side_offset: 0.0075
          lin_side_break: 0.00262409
          linear_slope: 10.44426855
          direction: inverse
        - !<MatrixTransform>
          matrix: {m_to_ap0(UWG, D65)}

  - !<ColorSpace>
    name: Rec.709 Linear
    aliases: [sRGB Linear, rec709_lin]
    family: Display
    bitdepth: 32f
    isdata: false
    encoding: scene-linear
    to_scene_reference: !<MatrixTransform>
      matrix: {m_to_ap0(REC709, D65)}

  - !<ColorSpace>
    name: Rec.709 Gamma 2.4
    aliases: [Rec.709, BT.1886, rec709]
    family: Display
    bitdepth: 32f
    isdata: false
    encoding: sdr-video
    to_scene_reference: !<GroupTransform>
      children:
        - !<ExponentTransform>
          value: [2.4, 2.4, 2.4, 1.0]
          style: pass_thru
        - !<MatrixTransform>
          matrix: {m_to_ap0(REC709, D65)}

  - !<ColorSpace>
    name: sRGB
    aliases: [srgb]
    family: Display
    bitdepth: 32f
    isdata: false
    encoding: sdr-video
    to_scene_reference: !<GroupTransform>
      children:
        - !<ExponentWithLinearTransform>
          gamma: 2.4
          offset: 0.055
          style: linear
          direction: inverse
        - !<MatrixTransform>
          matrix: {m_to_ap0(REC709, D65)}

  - !<ColorSpace>
    name: P3-D65 Gamma 2.4
    aliases: [Display P3, p3_d65]
    family: Display
    bitdepth: 32f
    isdata: false
    encoding: sdr-video
    to_scene_reference: !<GroupTransform>
      children:
        - !<ExponentTransform>
          value: [2.4, 2.4, 2.4, 1.0]
          style: pass_thru
        - !<MatrixTransform>
          matrix: {m_to_ap0(P3_D65, D65)}

  - !<ColorSpace>
    name: Rec.2020 Linear
    aliases: [rec2020_lin]
    family: Display
    bitdepth: 32f
    isdata: false
    encoding: scene-linear
    to_scene_reference: !<MatrixTransform>
      matrix: {m_to_ap0(REC2020, D65)}

  - !<ColorSpace>
    name: Rec.2100 PQ
    aliases: [ST2084, rec2100_pq]
    family: Display
    bitdepth: 32f
    isdata: false
    encoding: hdr-video
    to_scene_reference: !<GroupTransform>
      children:
        - !<FileTransform> {{src: pq_to_lin.spi1d, interpolation: linear}}
        - !<MatrixTransform>
          matrix: {m_to_ap0(REC2020, D65)}

  - !<ColorSpace>
    name: Rec.2100 HLG
    aliases: [HLG, rec2100_hlg]
    family: Display
    bitdepth: 32f
    isdata: false
    encoding: hdr-video
    to_scene_reference: !<GroupTransform>
      children:
        - !<FileTransform> {{src: hlg_to_lin.spi1d, interpolation: linear}}
        - !<MatrixTransform>
          matrix: {m_to_ap0(REC2020, D65)}

  - !<ColorSpace>
    name: ARRI LogC3
    aliases: [arri_logc3, LogC3]
    family: Camera/ARRI
    bitdepth: 32f
    isdata: false
    encoding: log
    to_scene_reference: !<GroupTransform>
      children:
        - !<LogCameraTransform>
          base: 10
          log_side_slope: 0.247190
          log_side_offset: 0.385537
          lin_side_slope: 5.555556
          lin_side_offset: 0.052272
          lin_side_break: 0.010591
          linear_slope: 5.367655
          direction: inverse
        - !<MatrixTransform>
          matrix: {m_to_ap0(AWG3, D65)}

  - !<ColorSpace>
    name: ARRI LogC4
    aliases: [arri_logc4, LogC4]
    family: Camera/ARRI
    bitdepth: 32f
    isdata: false
    encoding: log
    to_scene_reference: !<GroupTransform>
      children:
        - !<LogCameraTransform>
          base: 2
          log_side_slope: {lc4_b / 14.0:.12g}
          log_side_offset: {lc4_c - 6.0 * lc4_b / 14.0:.12g}
          lin_side_slope: {lc4_a:.12g}
          lin_side_offset: 64.0
          lin_side_break: {lc4_t:.12g}
          linear_slope: {1.0 / lc4_s:.12g}
          direction: inverse
        - !<MatrixTransform>
          matrix: {m_to_ap0(AWG4, D65)}

  - !<ColorSpace>
    name: Sony S-Log3 S-Gamut3.Cine
    aliases: [sony_slog3_sgamut3cine, S-Log3]
    family: Camera/Sony
    bitdepth: 32f
    isdata: false
    encoding: log
    to_scene_reference: !<GroupTransform>
      children:
        - !<LogCameraTransform>
          base: 10
          log_side_slope: {261.5 / 1023.0:.12g}
          log_side_offset: {420.0 / 1023.0:.12g}
          lin_side_slope: {1.0 / 0.19:.12g}
          lin_side_offset: {0.01 / 0.19:.12g}
          lin_side_break: 0.01125
          linear_slope: {(171.2102946929 - 95.0) / (0.01125 * 1023.0):.12g}
          direction: inverse
        - !<MatrixTransform>
          matrix: {m_to_ap0(SGAMUT3_CINE, D65)}

  - !<ColorSpace>
    name: Sony S-Log3 S-Gamut3
    aliases: [sony_slog3_sgamut3]
    family: Camera/Sony
    bitdepth: 32f
    isdata: false
    encoding: log
    to_scene_reference: !<GroupTransform>
      children:
        - !<LogCameraTransform>
          base: 10
          log_side_slope: {261.5 / 1023.0:.12g}
          log_side_offset: {420.0 / 1023.0:.12g}
          lin_side_slope: {1.0 / 0.19:.12g}
          lin_side_offset: {0.01 / 0.19:.12g}
          lin_side_break: 0.01125
          linear_slope: {(171.2102946929 - 95.0) / (0.01125 * 1023.0):.12g}
          direction: inverse
        - !<MatrixTransform>
          matrix: {m_to_ap0(SGAMUT3, D65)}

  - !<ColorSpace>
    name: Canon Log 2 Cinema Gamut
    aliases: [canon_log2, CLog2]
    family: Camera/Canon
    bitdepth: 32f
    isdata: false
    encoding: log
    to_scene_reference: !<GroupTransform>
      children:
        - !<FileTransform> {{src: clog2_to_lin.spi1d, interpolation: linear}}
        - !<MatrixTransform>
          matrix: {m_to_ap0(CINEMA_GAMUT, D65)}

  - !<ColorSpace>
    name: Canon Log 3 Cinema Gamut
    aliases: [canon_log3, CLog3]
    family: Camera/Canon
    bitdepth: 32f
    isdata: false
    encoding: log
    to_scene_reference: !<GroupTransform>
      children:
        - !<FileTransform> {{src: clog3_to_lin.spi1d, interpolation: linear}}
        - !<MatrixTransform>
          matrix: {m_to_ap0(CINEMA_GAMUT, D65)}

  - !<ColorSpace>
    name: Panasonic V-Log V-Gamut
    aliases: [panasonic_vlog, V-Log]
    family: Camera/Panasonic
    bitdepth: 32f
    isdata: false
    encoding: log
    to_scene_reference: !<GroupTransform>
      children:
        - !<LogCameraTransform>
          base: 10
          log_side_slope: 0.241514
          log_side_offset: 0.598206
          lin_side_slope: 1.0
          lin_side_offset: 0.00873
          lin_side_break: 0.01
          linear_slope: 5.6
          direction: inverse
        - !<MatrixTransform>
          matrix: {m_to_ap0(VGAMUT, D65)}

  - !<ColorSpace>
    name: RED Log3G10 REDWideGamutRGB
    aliases: [red_log3g10, Log3G10]
    family: Camera/RED
    bitdepth: 32f
    isdata: false
    encoding: log
    to_scene_reference: !<GroupTransform>
      children:
        - !<LogCameraTransform>
          base: 10
          log_side_slope: 0.224282
          log_side_offset: 0.0
          lin_side_slope: 155.975327
          lin_side_offset: {1.0 + 155.975327 * 0.01:.12g}
          lin_side_break: -0.01
          linear_slope: 15.1927
          direction: inverse
        - !<MatrixTransform>
          matrix: {m_to_ap0(RWG, D65)}

  - !<ColorSpace>
    name: Blackmagic Film Gen 5
    aliases: [bmd_film_gen5, BMDFilmGen5]
    family: Camera/BMD
    bitdepth: 32f
    isdata: false
    encoding: log
    to_scene_reference: !<GroupTransform>
      children:
        - !<LogCameraTransform>
          base: {math.e:.15g}
          log_side_slope: 0.08692876065491224
          log_side_offset: 0.5300133392291939
          lin_side_slope: 1.0
          lin_side_offset: 0.005494072432257808
          lin_side_break: 0.005
          linear_slope: 8.283605932402494
          direction: inverse
        - !<MatrixTransform>
          matrix: {m_to_ap0(BMD_WG, D65_BMD)}

  - !<ColorSpace>
    name: Fujifilm F-Log F-Gamut
    aliases: [fujifilm_flog, F-Log]
    family: Camera/Fujifilm
    bitdepth: 32f
    isdata: false
    encoding: log
    to_scene_reference: !<GroupTransform>
      children:
        - !<LogCameraTransform>
          base: 10
          log_side_slope: 0.344676
          log_side_offset: 0.790453
          lin_side_slope: 0.555556
          lin_side_offset: 0.009468
          lin_side_break: 0.00089
          linear_slope: 8.735631
          direction: inverse
        - !<MatrixTransform>
          matrix: {m_to_ap0(REC2020, D65)}

  - !<ColorSpace>
    name: Fujifilm F-Log2 F-Gamut
    aliases: [fujifilm_flog2, F-Log2]
    family: Camera/Fujifilm
    bitdepth: 32f
    isdata: false
    encoding: log
    to_scene_reference: !<GroupTransform>
      children:
        - !<LogCameraTransform>
          base: 10
          log_side_slope: 0.245281
          log_side_offset: 0.384316
          lin_side_slope: 5.555556
          lin_side_offset: 0.064829
          lin_side_break: 0.000889
          linear_slope: 8.799461
          direction: inverse
        - !<MatrixTransform>
          matrix: {m_to_ap0(REC2020, D65)}

  - !<ColorSpace>
    name: Nikon N-Log BT.2020
    aliases: [nikon_nlog, N-Log]
    family: Camera/Nikon
    bitdepth: 32f
    isdata: false
    encoding: log
    to_scene_reference: !<GroupTransform>
      children:
        - !<FileTransform> {{src: nlog_to_lin.spi1d, interpolation: linear}}
        - !<MatrixTransform>
          matrix: {m_to_ap0(REC2020, D65)}

  - !<ColorSpace>
    name: DJI D-Log D-Gamut
    aliases: [dji_dlog, D-Log]
    family: Camera/DJI
    bitdepth: 32f
    isdata: false
    encoding: log
    to_scene_reference: !<GroupTransform>
      children:
        - !<LogCameraTransform>
          base: 10
          log_side_slope: 0.256663
          log_side_offset: 0.584555
          lin_side_slope: 0.9892
          lin_side_offset: 0.0108
          lin_side_break: 0.0078
          linear_slope: 6.025
          direction: inverse
        - !<MatrixTransform>
          matrix: {m_to_ap0(DGAMUT, D65)}

  - !<ColorSpace>
    name: Cineon Film Log
    aliases: [cineon, Cineon]
    family: Film
    bitdepth: 32f
    isdata: false
    encoding: log
    to_scene_reference: !<GroupTransform>
      children:
        - !<LogAffineTransform>
          base: 10
          log_side_slope: {cineon_log_slope:.12g}
          log_side_offset: {cineon_log_offset:.12g}
          lin_side_slope: {cineon_lin_slope:.12g}
          lin_side_offset: {cineon_lin_offset:.12g}
          direction: inverse
        - !<MatrixTransform>
          matrix: {m_to_ap0(REC709, D65)}

  - !<ColorSpace>
    name: Raw
    aliases: [raw, Non-Color]
    family: Utility
    bitdepth: 32f
    isdata: true
    encoding: data
"""
    (OUT_DIR / "config.ocio").write_text(config, encoding="utf-8", newline="\n")
    print(f"Wrote {OUT_DIR / 'config.ocio'} and 5 .spi1d LUTs")


if __name__ == "__main__":
    main()
