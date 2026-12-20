// DSD Umbra — OpenColorIO backend. Spec: docs/SPEC_COLOR_PAGE.md §3.3 and §4.
//
// M4 contract: Umbra never evaluates OCIO per pixel on the CPU in the render
// path. Each input transform / output transform / CST is baked into a 1D shaper
// plus a 65^3 3D LUT (tetrahedral interpolation in shaders/color/lut3d.wgsl),
// cached by OCIO processor cache id.
#pragma once

#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

#include "umbra/status.hpp"

namespace umbra::color {

struct OcioInfo {
    bool enabled = false;
    std::string version;
    std::string config_name;
    std::string config_path;
    std::vector<std::string> color_spaces;
    std::vector<std::string> displays;
};

struct OcioBakedLut {
    std::string cache_id;
    std::uint32_t size_1d = 0;
    std::uint32_t size_3d = 65;
    float shaper_min = 0.0f;
    float shaper_max = 1.0f;
    // 0 = linear 1D shaper table (`table_1d`), 1 = analytic Umbra Intermediate log pre-warp.
    std::uint32_t shaper_mode = 0;
    float domain_min = 0.0f;
    float domain_max = 1.0f;
    // Interleaved RGB floats (`size_1d * 3`).
    std::vector<float> table_1d;
    // Interleaved RGB floats (`size_3d^3 * 3`), red varies fastest.
    std::vector<float> table_3d;
};

// Resolve "builtin://umbra-studio-v1" to assets/ocio/umbra-studio-v1/config.ocio
// relative to the current directory or executable directory.
[[nodiscard]] std::string resolve_builtin_ocio_path();

// Load a config: a path to config.ocio, or "builtin://umbra-studio-v1".
[[nodiscard]] Result<OcioInfo> ocio_load(std::string_view config);

// Bake `src` -> `dst` from `config` into a 1D shaper + `cube_size`^3 3D LUT.
// When `input_is_linear` is true, `shaper_mode = 1` warps scene-linear inputs
// through Umbra Intermediate before sampling the 3D lattice so 20+ stops stay
// accurate in log space (`M4-01`: <= 1e-4).
[[nodiscard]] Result<OcioBakedLut> ocio_bake_transform(std::string_view config,
                                                       std::string_view src,
                                                       std::string_view dst,
                                                       std::uint32_t cube_size = 65,
                                                       bool input_is_linear = false);

// Evaluate `src` -> `dst` on the OCIO CPU processor (reference / parity tests).
[[nodiscard]] Result<std::vector<float>> ocio_eval_cpu(std::string_view config,
                                                       std::string_view src,
                                                       std::string_view dst,
                                                       const float* rgb_in,
                                                       std::size_t pixel_count);

}  // namespace umbra::color
