# Golden images

Golden images are the pixel-exact expected output of the headless renderer for
the deterministic scenes in `tests/scenes/`. They are the acceptance oracle of
gate **VG-CLI-001** (`crates/umbra-app/tests/render_test.rs`) and of every
later milestone gate that adds a scene.

| File | Scene | Frame | Renderer | Pass criterion |
|---|---|---|---|---|
| `expected/solid_grey_f0.png` | `tests/scenes/solid_grey.umbra` | 0 | cpu-reference | every pixel `(125,125,125,255)`, max abs diff 0 |
| `expected/gradient_over_solid_f0.png` | `tests/scenes/gradient_over_solid.umbra` | 0 | cpu-reference | middle row monotonic, max abs diff 0 |
| `expected/three_track_transform_f0.png` | `tests/scenes/three_track_transform.umbra` | 0 | cpu-reference / gpu | three transformed layers (scale, rotation, position, anchor, flip, crop with softness, opacity, Catmull-Rom), CPU max abs diff 0, GPU max diff <= 1, mean <= 0.05 (M3-07) |
| `expected/compound_nested_f0.png` | `tests/scenes/compound_nested.umbra` | 0 | cpu-reference / gpu | compound clip inside a compound clip plus an adjustment clip (transform and opacity on the layers below), CPU max abs diff 0, GPU max diff <= 1, mean <= 0.05 (M3-07) |
| `expected/text_title_f0.png` | `tests/scenes/text_title.umbra` | 0 | cpu-reference / gpu | two text clips over a gradient: centred two-line title (kerning, stroke, shadow, background box) and a left-aligned tracked caption with kerning off, CPU max abs diff 0, GPU max diff <= 1, mean <= 0.05 (M3-12) |
| `expected/transitions_f<N>.png` (N = 18, 24, 30, 42, 48, 54, 66, 72, 78, 90, 96, 102, 114, 120, 126, 138, 144, 150) | `tests/scenes/transitions.umbra` | N | cpu-reference / gpu | the six transitions at progress 0, 0.5 and 1, CPU max abs diff 0, GPU max diff <= 1, mean <= 0.05 (M3-08) |
| `expected/photo/<adjustment>_<i>.png` (13 adjustments: temp, tint, lift, gamma, gain, contrast, pivot, midtone_detail, shadows, highlights, saturation, hue, transform; i = 0, 1, 2) | `render_ref::photo_fixture` (128x96 PNG16 still) | 0 | cpu-reference / gpu | Photo page adjustments at three values each, CPU max abs diff 0, GPU max diff <= 1; regenerate with `UMBRA_BLESS=1 cargo test -p umbra-app --bin umbra-app photo_adjustments` (M3-17) |
| `expected/media_testsrc2_f0.png` | `tests/scenes/media_testsrc2.umbra` | 0 | cpu-reference / gpu | `prores_hq_10bit.mov` frame 0, CPU max abs diff 0, GPU max diff <= 1, mean <= 0.05 |
| `expected/media_testsrc2_f47.png` | `tests/scenes/media_testsrc2.umbra` | 47 | cpu-reference / gpu | `prores_hq_10bit.mov` frame 47, CPU max abs diff 0, GPU max diff <= 1, mean <= 0.05 |
| `expected/vg_med_003_8bit_420_bt709.png` | `VG-MED-003` (`yuv420p` 8-bit BT.709 video left) | - | `umbra-color::ycbcr` / GPU `yuv_to_rgb.wgsl` | float rel `<= 1e-4`, 8-bit max abs diff `<= 1`, mean `<= 0.05` |
| `expected/vg_med_003_10bit_422_bt709.png` | `VG-MED-003` (`yuv422p10le` 10-bit 4:2:2 BT.709 video left) | - | `umbra-color::ycbcr` / GPU `yuv_to_rgb.wgsl` | float rel `<= 1e-4`, 8-bit max abs diff `<= 1`, mean `<= 0.05` |
| `expected/vg_med_003_10bit_444_bt709.png` | `VG-MED-003` (`yuv444p10le` 10-bit 4:4:4 BT.709 full left) | - | `umbra-color::ycbcr` / GPU `yuv_to_rgb.wgsl` | float rel `<= 1e-4`, 8-bit max abs diff `<= 1`, mean `<= 0.05` |
| `expected/vg_med_003_10bit_422_bt2020_pq.png` | `VG-MED-003` (`yuv422p10le` 10-bit BT.2020 NCL PQ topleft) | - | `umbra-color::ycbcr` / GPU `yuv_to_rgb.wgsl` | float rel `<= 1e-4`, 8-bit max abs diff `<= 1`, mean `<= 0.05` |

## Rules

1. The CPU reference renderer (`crates/umbra-app/src/render_ref.rs`) is the
   oracle. The GPU renderer (M1-07) must match it within the tolerance stated
   in `docs/ARCHITECTURE.md` section 9 (8-bit output: max abs diff 1, mean abs
   diff below 0.05; EXR output: relative error below 1e-4).
2. Golden files change only in a commit whose message starts with
   `golden:` and explains *why* the expected image changed. Regenerate with
   `powershell -File tools/ci.ps1 -UpdateGolden` and review the diff image.
3. Never regenerate a golden image to make a failing test pass without finding
   the root cause first (AGENTS.md, rule R-07).
4. Scenes are produced by `umbra-app --make-test-scene NAME --out FILE` so they
   always match the current `.umbra` format version.
