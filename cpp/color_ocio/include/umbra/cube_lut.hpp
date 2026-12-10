// DSD Umbra — .cube LUT reader and CPU reference evaluator.
//
// Format: Adobe "Cube LUT Specification 1.0" plus the Resolve extension that
// allows a 1D shaper and a 3D cube in one file (LUT_1D_SIZE + LUT_3D_SIZE,
// LUT_1D_INPUT_RANGE / LUT_3D_INPUT_RANGE). Data order: red varies fastest.
// 3D interpolation is tetrahedral (the Resolve default and the reference for
// shaders/color/lut3d.wgsl); trilinear is available for comparison tests.
// Spec: docs/SPEC_COLOR_PAGE.md §9.
#pragma once

#include <array>
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

#include "umbra/status.hpp"

namespace umbra::color {

using Rgb = std::array<float, 3>;

enum class Interp3d : std::uint8_t { Tetrahedral, Trilinear };

struct CubeLut {
    std::string title;
    // Optional 1D shaper (applied first).
    std::uint32_t size_1d = 0;
    Rgb domain_min_1d{0.f, 0.f, 0.f};
    Rgb domain_max_1d{1.f, 1.f, 1.f};
    std::vector<Rgb> table_1d;
    // Optional 3D cube.
    std::uint32_t size_3d = 0;
    Rgb domain_min_3d{0.f, 0.f, 0.f};
    Rgb domain_max_3d{1.f, 1.f, 1.f};
    std::vector<Rgb> table_3d;  // index = r + g*N + b*N*N

    [[nodiscard]] bool has_1d() const noexcept { return size_1d >= 2; }
    [[nodiscard]] bool has_3d() const noexcept { return size_3d >= 2; }

    [[nodiscard]] Rgb apply(Rgb in, Interp3d mode = Interp3d::Tetrahedral) const noexcept;
};

// Parse .cube text. Limits: 2 <= LUT_1D_SIZE <= 65536, 2 <= LUT_3D_SIZE <= 256.
[[nodiscard]] Result<CubeLut> parse_cube(std::string_view text);

// Serialize (used by "Export LUT" on the Color page and by tests).
[[nodiscard]] std::string write_cube(const CubeLut& lut);

}  // namespace umbra::color
