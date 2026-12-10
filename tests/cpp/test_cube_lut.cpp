// Native tests for cpp/color_ocio cube LUT (mirrors crates/umbra-ffi/tests/bridge.rs).
#include <string>

#include "umbra/cube_lut.hpp"
#include "umbra_test.hpp"

using umbra::color::Interp3d;
using umbra::color::parse_cube;
using umbra::color::Rgb;

namespace {

std::string identity_cube(int n) {
    std::string s = "TITLE \"identity\"\nLUT_3D_SIZE " + std::to_string(n) + "\n";
    for (int b = 0; b < n; ++b)
        for (int g = 0; g < n; ++g)
            for (int r = 0; r < n; ++r) {
                const float d = static_cast<float>(n - 1);
                s += std::to_string(static_cast<float>(r) / d) + " " + std::to_string(static_cast<float>(g) / d) +
                     " " + std::to_string(static_cast<float>(b) / d) + "\n";
            }
    return s;
}

}  // namespace

UMBRA_TEST(identity_cube_is_identity) {
    auto res = parse_cube(identity_cube(17));
    CHECK(res.is_ok());
    CHECK(res.value.size_3d == 17u);
    CHECK(res.value.title == "identity");
    for (const Rgb in : {Rgb{0.f, 0.f, 0.f}, Rgb{0.25f, 0.5f, 0.75f}, Rgb{1.f, 1.f, 1.f}, Rgb{0.9f, 0.1f, 0.33f}}) {
        const Rgb t = res.value.apply(in, Interp3d::Tetrahedral);
        const Rgb l = res.value.apply(in, Interp3d::Trilinear);
        for (int c = 0; c < 3; ++c) {
            CHECK_NEAR(t[static_cast<size_t>(c)], in[static_cast<size_t>(c)], 1e-5);
            CHECK_NEAR(l[static_cast<size_t>(c)], in[static_cast<size_t>(c)], 1e-5);
        }
    }
}

UMBRA_TEST(roundtrip_write_parse) {
    auto a = parse_cube(identity_cube(5));
    CHECK(a.is_ok());
    auto b = parse_cube(umbra::color::write_cube(a.value));
    CHECK(b.is_ok());
    CHECK(b.value.size_3d == 5u);
    CHECK(b.value.table_3d.size() == a.value.table_3d.size());
}

UMBRA_TEST(rejects_malformed) {
    CHECK(!parse_cube("LUT_3D_SIZE 2\n0 0 0\n").is_ok());          // too few rows
    CHECK(!parse_cube("LUT_3D_SIZE 1\n0 0 0\n").is_ok());          // size below 2
    CHECK(!parse_cube("LUT_3D_SIZE 2\n0 0 zero\n").is_ok());       // bad number
    CHECK(!parse_cube("").is_ok());                                 // no table
}
