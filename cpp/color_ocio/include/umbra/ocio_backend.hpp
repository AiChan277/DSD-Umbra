// DSD Umbra — OpenColorIO backend. Spec: docs/SPEC_COLOR_PAGE.md §3 and §10.
//
// M4 contract: Umbra never evaluates OCIO per pixel on the CPU in the render
// path. OCIO is asked for a GPU shader description (OCIO::GpuShaderDesc) for
// each input-transform / output-transform / CST, which umbra-gpu translates to
// WGSL (texture LUTs + generated functions) and caches by processor cache id.
#pragma once

#include <string>
#include <string_view>
#include <vector>

#include "umbra/status.hpp"

namespace umbra::color {

struct OcioInfo {
    bool enabled = false;
    std::string version;
    std::string config_name;
    std::vector<std::string> color_spaces;
    std::vector<std::string> displays;
};

// Load a config: a path to config.ocio, or "builtin://umbra-studio-v1"
// (maps to OCIO's built-in "studio-config-latest" plus Umbra spaces, ADR-0004).
[[nodiscard]] Result<OcioInfo> ocio_load(std::string_view config);

}  // namespace umbra::color
