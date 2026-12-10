<#
.SYNOPSIS
  Download Open Sans (Regular + SemiBold, verifying tabular figures) and Noto Sans JP,
  verify pinned upstream SHA-256 digests, produce `assets/fonts/OpenSans-*-tnum.ttf`
  and `assets/fonts/NotoSansJP-Subset.ttf`, and install the SIL OFL 1.1 license texts
  next to them (docs/UI_TOKENS.md section 5, TASKS.md M1-08).
.PARAMETER Force
  Re-download upstream files even if cached in `assets/fonts/_upstream/`.
#>
param([switch]$Force)

$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $PSScriptRoot
$FontsDir = Join-Path $RepoRoot 'assets\fonts'
$CacheDir = Join-Path $FontsDir '_upstream'
New-Item -ItemType Directory -Force $FontsDir | Out-Null
New-Item -ItemType Directory -Force $CacheDir | Out-Null

$Upstream = @(
    @{
        Name   = 'OpenSans-Regular.ttf'
        Url    = 'https://raw.githubusercontent.com/googlefonts/opensans/bd7e37632246368c60fdcbd374dbf9bad11969b6/fonts/ttf/OpenSans-Regular.ttf'
        Sha256 = 'c53aceea2dcf5b4098099c0c4d0a061d17e178a049317b42a422b1a9f7f8eb59'
    },
    @{
        Name   = 'OpenSans-SemiBold.ttf'
        Url    = 'https://raw.githubusercontent.com/googlefonts/opensans/bd7e37632246368c60fdcbd374dbf9bad11969b6/fonts/ttf/OpenSans-SemiBold.ttf'
        Sha256 = '4a413711684a9dd564ef0f1c10cb62b5d9f7eb6df2cff962f5341a6ecd5f64ae'
    },
    @{
        Name   = 'OFL-OpenSans.txt'
        Url    = 'https://raw.githubusercontent.com/googlefonts/opensans/bd7e37632246368c60fdcbd374dbf9bad11969b6/OFL.txt'
        Sha256 = '01cd5ffb3a528c219a86e49a814c6c53bd8a69b9a3c305dd237074ba1c811af7'
    },
    @{
        Name   = 'NotoSansJP-VF.ttf'
        Url    = 'https://raw.githubusercontent.com/notofonts/noto-cjk/523d033d6cb47f4a80c58a35753646f5c3608a78/Sans/Variable/TTF/Subset/NotoSansJP-VF.ttf'
        Sha256 = 'f4b373b226668ee33a6e54b02823dcd2d1209f17159f777421ae8c2275160369'
    },
    @{
        Name   = 'OFL-NotoSansJP.txt'
        Url    = 'https://raw.githubusercontent.com/google/fonts/295d98a7a0c17c68f1341eaeea354e7960ea70d3/ofl/notosansjp/OFL.txt'
        Sha256 = '1c05c68c34f9708415aada51f17e1b0092d2cea709bf4a94cd38114f9e73d7d9'
    }
)

foreach ($item in $Upstream) {
    $dest = Join-Path $CacheDir $item.Name
    if ($Force -or -not (Test-Path $dest)) {
        Write-Host "download $($item.Name)"
        Invoke-WebRequest -Uri $item.Url -OutFile $dest -UseBasicParsing -UserAgent 'DSD-Umbra-font-fetch'
    }
    $hash = (Get-FileHash -Algorithm SHA256 $dest).Hash.ToLowerInvariant()
    if ($hash -ne $item.Sha256) {
        throw "$($item.Name): SHA-256 mismatch (expected $($item.Sha256), got $hash)"
    }
    Write-Host ("{0,-24} ok ({1})" -f $item.Name, $hash.Substring(0, 12)) -ForegroundColor Green
}

Copy-Item -LiteralPath (Join-Path $CacheDir 'OFL-OpenSans.txt') -Destination (Join-Path $FontsDir 'OFL-OpenSans.txt') -Force
Copy-Item -LiteralPath (Join-Path $CacheDir 'OFL-NotoSansJP.txt') -Destination (Join-Path $FontsDir 'OFL-NotoSansJP.txt') -Force

# Bake tnum default digits (if any GSUB tnum exists) and verify equal-width 0..9 + instantiate NotoSansJP subset.
$pyScript = @'
import hashlib, pathlib, sys
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer
from fontTools import subset

cache = pathlib.Path(sys.argv[1])
out_dir = pathlib.Path(sys.argv[2])

def prepare_tnum_opensans(src_name: str, dst_name: str) -> None:
    font = TTFont(cache / src_name)
    cmap = font.getBestCmap()
    hmtx = font["hmtx"]
    tnum_map = {}
    if "GSUB" in font:
        gsub = font["GSUB"].table
        for feat in gsub.FeatureList.FeatureRecord:
            if feat.FeatureTag == "tnum":
                for li in feat.Feature.LookupListIndex:
                    for st in gsub.LookupList.Lookup[li].SubTable:
                        if hasattr(st, "mapping"):
                            tnum_map.update(st.mapping)
    for cp in range(ord("0"), ord("9") + 1):
        g = cmap[cp]
        if g in tnum_map:
            new_g = tnum_map[g]
            for table in font["cmap"].tables:
                if cp in table.cmap:
                    table.cmap[cp] = new_g
    widths = {hmtx[font.getBestCmap()[cp]][0] for cp in range(ord("0"), ord("9") + 1)}
    assert len(widths) == 1, f"{src_name} digits are not tabular: {widths}"
    font.save(out_dir / dst_name)
    h = hashlib.sha256((out_dir / dst_name).read_bytes()).hexdigest()
    print(f"{dst_name:28s} width={next(iter(widths))} sha256={h}")

prepare_tnum_opensans("OpenSans-Regular.ttf", "OpenSans-Regular-tnum.ttf")
prepare_tnum_opensans("OpenSans-SemiBold.ttf", "OpenSans-SemiBold-tnum.ttf")

noto = TTFont(cache / "NotoSansJP-VF.ttf")
static_noto = instancer.instantiateVariableFont(noto, {"wght": 400})
unicodes = set(range(0x3000, 0x3100)) | set(range(0xFF00, 0xFFF0))
for b1 in range(0x88, 0x99):
    for b2 in range(0x40, 0xFD):
        if b2 == 0x7F:
            continue
        try:
            unicodes.add(ord(bytes([b1, b2]).decode("cp932")))
        except UnicodeDecodeError:
            pass
sub = subset.Subsetter()
sub.populate(unicodes=sorted(unicodes))
sub.subset(static_noto)
noto_out = out_dir / "NotoSansJP-Subset.ttf"
static_noto.save(noto_out)
h = hashlib.sha256(noto_out.read_bytes()).hexdigest()
print(f"{'NotoSansJP-Subset.ttf':28s} glyphs={len(static_noto.getBestCmap())} size={noto_out.stat().st_size} sha256={h}")
'@

$pyScript | python -I - $CacheDir $FontsDir
if ($LASTEXITCODE -ne 0) {
    throw "font generation failed (install Python fonttools: pip install fonttools)"
}
