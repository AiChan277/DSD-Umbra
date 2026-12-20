// DSD Umbra — OpenColorIO backend round-trip & config tests (M4-01, SPEC_COLOR 3.3).
#include "umbra/ocio_backend.hpp"
#include "umbra_test.hpp"

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <vector>

UMBRA_TEST(ocio_builtin_config_and_camera_log_roundtrips) {
    const auto info = umbra::color::ocio_load("builtin://umbra-studio-v1");
    if (!info.is_ok()) {
        // Compiled without UMBRA_WITH_OCIO (windows-debug preset).
        CHECK(info.status == umbra::Status::Unsupported);
        return;
    }
    CHECK(info.value.enabled);
    CHECK(!info.value.color_spaces.empty());
    CHECK(!info.value.displays.empty());
    CHECK(info.value.config_name == "umbra-studio-v1");

    struct LogRange {
        const char* name;
        float lo;
        float hi;
    };
    const LogRange logs[] = {
        {"Umbra Wide Gamut Intermediate", 0.05f, 0.90f},
        {"ACEScct", 0.16f, 0.90f},
        {"ARRI LogC3", 0.10f, 0.90f},
        {"ARRI LogC4", 0.10f, 0.90f},
        {"Sony S-Log3 S-Gamut3.Cine", 0.10f, 0.90f},
        {"Canon Log 2 Cinema Gamut", 0.05f, 0.95f},
        {"Canon Log 3 Cinema Gamut", 0.05f, 0.95f},
        {"Panasonic V-Log V-Gamut", 0.13f, 0.90f},
        {"RED Log3G10 REDWideGamutRGB", 0.05f, 0.95f},
        {"Blackmagic Film Gen 5", 0.10f, 0.90f},
        {"Fujifilm F-Log F-Gamut", 0.10f, 0.90f},
        {"Fujifilm F-Log2 F-Gamut", 0.10f, 0.90f},
        {"Nikon N-Log BT.2020", 0.10f, 0.90f},
        {"DJI D-Log D-Gamut", 0.10f, 0.90f},
        {"Cineon Film Log", 0.10f, 0.90f},
        {"Rec.2100 PQ", 0.05f, 0.95f},
        {"Rec.2100 HLG", 0.05f, 0.95f},
    };

    for (const auto& entry : logs) {
        std::vector<float> samples;
        constexpr int kSteps = 256;
        samples.reserve(kSteps * 3);
        for (int i = 0; i < kSteps; ++i) {
            const float t = static_cast<float>(i) / static_cast<float>(kSteps - 1);
            const float v = entry.lo + (entry.hi - entry.lo) * t;
            samples.push_back(v);
            samples.push_back(std::clamp(v * 0.95f + 0.02f, entry.lo, entry.hi));
            samples.push_back(std::clamp(v * 1.03f - 0.01f, entry.lo, entry.hi));
        }
        const auto to_ref = umbra::color::ocio_eval_cpu(
            "builtin://umbra-studio-v1", entry.name, "ACES2065-1", samples.data(), kSteps);
        CHECK(to_ref.is_ok());
        const auto back = umbra::color::ocio_eval_cpu(
            "builtin://umbra-studio-v1", "ACES2065-1", entry.name, to_ref.value.data(), kSteps);
        CHECK(back.is_ok());
        float max_err = 0.0f;
        for (std::size_t i = 0; i < samples.size(); ++i) {
            const float err = std::fabs(back.value[i] - samples[i]);
            if (err > max_err) {
                max_err = err;
            }
        }
        if (max_err > 1e-5f) {
            std::fprintf(stderr, "OCIO roundtrip FAIL %s: max_err=%.9g\n", entry.name, max_err);
        }
        CHECK(max_err <= 1e-5f);
    }

    const auto baked = umbra::color::ocio_bake_transform(
        "builtin://umbra-studio-v1", "ARRI LogC4", "Umbra Wide Gamut Intermediate", 65, false);
    CHECK(baked.is_ok());
    CHECK(baked.value.size_3d == 65);
    CHECK(baked.value.table_3d.size() == static_cast<std::size_t>(65 * 65 * 65 * 3));
}
