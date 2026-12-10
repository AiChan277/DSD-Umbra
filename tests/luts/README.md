# Test LUTs

Generated, licence-free `.cube` files used by native and Rust LUT tests and by
the Color page LUT browser fixture. Never add third-party LUTs here.

| File | Content | Purpose |
|---|---|---|
| `warm_scurve_9.cube` | 9^3 cube: `s(x) = 0.35 * smoothstep(x) + 0.65 * x`, R x1.04 +0.01, B x0.94 -0.01 | tetrahedral vs trilinear comparison, GPU (`shaders/color/lut3d.wgsl`) vs CPU (`cpp/color_ocio`) parity |
| `shaper_identity_2.cube` | Resolve 1D+3D form: 16-entry sqrt shaper then 2^3 identity cube | shaper + `LUT_*_INPUT_RANGE` parsing |

Parity gate (M4-05): for 4096 random inputs in [0,1]^3 the GPU and CPU outputs
differ by at most 1e-5 per channel.
