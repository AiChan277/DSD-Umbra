// DSD Umbra — OpenColorIO backend (M4-01).
#include "umbra/ocio_backend.hpp"

#include <algorithm>
#include <cmath>
#include <cstring>
#include <filesystem>
#include <iterator>
#include <mutex>
#include <unordered_map>

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#endif

#if defined(UMBRA_WITH_OCIO)
#if defined(_MSC_VER)
#pragma warning(push, 0)
#endif
#include <OpenColorIO/OpenColorIO.h>
#if defined(_MSC_VER)
#pragma warning(pop)
#endif
namespace OCIO = OCIO_NAMESPACE;
#endif

namespace umbra::color {

namespace {

std::filesystem::path executable_dir() {
#ifdef _WIN32
    wchar_t buf[32768];
    const DWORD len = ::GetModuleFileNameW(nullptr, buf, static_cast<DWORD>(std::size(buf)));
    if (len > 0 && len < std::size(buf)) {
        return std::filesystem::path(buf, buf + len).parent_path();
    }
#endif
    return {};
}

// Umbra Intermediate (= DaVinci Intermediate, SPEC_COLOR 3.3, ADR-0004).
constexpr double kUiA = 0.0075;
constexpr double kUiB = 7.0;
constexpr double kUiC = 0.07329248;
constexpr double kUiM = 10.44426855;
constexpr double kUiLinCut = 0.00262409;
constexpr double kUiLogCut = 0.02740668;
constexpr float kLinearMaxForShaper = 100.0f;

#if defined(UMBRA_WITH_OCIO)
double ui_encode(double l) {
    if (l <= kUiLinCut) {
        return l * kUiM;
    }
    return kUiC * (std::log2(l + kUiA) + kUiB);
}

double ui_decode(double v) {
    if (v <= kUiLogCut) {
        return v / kUiM;
    }
    return std::pow(2.0, v / kUiC - kUiB) - kUiA;
}

std::mutex g_config_mu;
std::unordered_map<std::string, OCIO::ConstConfigRcPtr> g_configs;

OCIO::ConstConfigRcPtr load_config_cached(std::string_view config, std::string& resolved_out) {
    const std::string key(config);
    if (key == "builtin://umbra-studio-v1") {
        resolved_out = resolve_builtin_ocio_path();
    } else {
        resolved_out = key;
    }

    std::lock_guard<std::mutex> lock(g_config_mu);
    const std::string cache_key = resolved_out.empty() ? key : resolved_out;
    if (auto it = g_configs.find(cache_key); it != g_configs.end()) {
        return it->second;
    }

    OCIO::ConstConfigRcPtr cfg;
    if (!resolved_out.empty() && std::filesystem::is_regular_file(resolved_out)) {
        cfg = OCIO::Config::CreateFromFile(resolved_out.c_str());
    } else if (key == "builtin://umbra-studio-v1") {
        cfg = OCIO::Config::CreateFromBuiltinConfig("studio-config-latest");
        resolved_out = "builtin://studio-config-latest";
    } else {
        cfg = OCIO::Config::CreateFromFile(key.c_str());
    }
    cfg->validate();
    g_configs.emplace(cache_key, cfg);
    return cfg;
}
#endif

}  // namespace

std::string resolve_builtin_ocio_path() {
    const std::filesystem::path rel = std::filesystem::path("assets") / "ocio" / "umbra-studio-v1" / "config.ocio";
    std::error_code ec;
    const std::filesystem::path roots[] = {
        std::filesystem::current_path(ec),
        executable_dir(),
    };
    for (const auto& start : roots) {
        if (start.empty()) {
            continue;
        }
        std::filesystem::path cur = start;
        for (int depth = 0; depth < 7; ++depth) {
            const std::filesystem::path cand = cur / rel;
            if (std::filesystem::is_regular_file(cand, ec)) {
                return cand.lexically_normal().string();
            }
            const auto parent = cur.parent_path();
            if (parent == cur) {
                break;
            }
            cur = parent;
        }
    }
    return {};
}

#if defined(UMBRA_WITH_OCIO)

Result<OcioInfo> ocio_load(std::string_view config) {
    try {
        std::string resolved;
        OCIO::ConstConfigRcPtr cfg = load_config_cached(config, resolved);
        OcioInfo info;
        info.enabled = true;
        info.version = OCIO::GetVersion();
        info.config_name = cfg->getName();
        info.config_path = std::move(resolved);
        for (int i = 0; i < cfg->getNumColorSpaces(); ++i) {
            info.color_spaces.emplace_back(cfg->getColorSpaceNameByIndex(i));
        }
        for (int i = 0; i < cfg->getNumDisplays(); ++i) {
            info.displays.emplace_back(cfg->getDisplay(i));
        }
        return Result<OcioInfo>::ok(std::move(info));
    } catch (const std::exception& e) {
        return Result<OcioInfo>::fail(Status::InvalidArgument, e.what());
    }
}

Result<OcioBakedLut> ocio_bake_transform(std::string_view config,
                                         std::string_view src,
                                         std::string_view dst,
                                         std::uint32_t cube_size,
                                         bool input_is_linear) {
    if (cube_size < 2 || cube_size > 129) {
        return Result<OcioBakedLut>::fail(Status::InvalidArgument,
                                          "cube_size must be in 2..=129");
    }
    try {
        std::string resolved;
        OCIO::ConstConfigRcPtr cfg = load_config_cached(config, resolved);
        const std::string src_s(src);
        const std::string dst_s(dst);
        OCIO::ConstProcessorRcPtr proc = cfg->getProcessor(src_s.c_str(), dst_s.c_str());
        OCIO::ConstCPUProcessorRcPtr cpu = proc->getDefaultCPUProcessor();

        OcioBakedLut out;
        out.cache_id = proc->getCacheID();
        out.size_3d = cube_size;
        out.shaper_mode = input_is_linear ? 1U : 0U;
        out.size_1d = 1024U;
        out.table_1d.resize(static_cast<std::size_t>(out.size_1d) * 3U);

        const double ui_max = ui_encode(static_cast<double>(kLinearMaxForShaper));
        if (input_is_linear) {
            out.shaper_min = 0.0f;
            out.shaper_max = kLinearMaxForShaper;
            out.domain_min = 0.0f;
            out.domain_max = static_cast<float>(ui_max);
            for (std::uint32_t i = 0; i < out.size_1d; ++i) {
                const double t = static_cast<double>(i) / static_cast<double>(out.size_1d - 1U);
                const float v = static_cast<float>(ui_encode(t * kLinearMaxForShaper));
                out.table_1d[static_cast<std::size_t>(i) * 3U + 0U] = v;
                out.table_1d[static_cast<std::size_t>(i) * 3U + 1U] = v;
                out.table_1d[static_cast<std::size_t>(i) * 3U + 2U] = v;
            }
        } else {
            out.shaper_min = 0.0f;
            out.shaper_max = 1.0f;
            out.domain_min = 0.0f;
            out.domain_max = 1.0f;
            for (std::uint32_t i = 0; i < out.size_1d; ++i) {
                const float v = static_cast<float>(i) / static_cast<float>(out.size_1d - 1U);
                out.table_1d[static_cast<std::size_t>(i) * 3U + 0U] = v;
                out.table_1d[static_cast<std::size_t>(i) * 3U + 1U] = v;
                out.table_1d[static_cast<std::size_t>(i) * 3U + 2U] = v;
            }
        }

        const std::size_t n = cube_size;
        const std::size_t total_px = n * n * n;
        out.table_3d.resize(total_px * 3U);
        const double inv_last = 1.0 / static_cast<double>(n - 1U);

        // Red varies fastest to match cube_lut.cpp and shaders/color/lut3d.wgsl.
        for (std::size_t bi = 0; bi < n; ++bi) {
            const double bv = static_cast<double>(bi) * inv_last;
            const float b_in =
                input_is_linear ? static_cast<float>(std::max(0.0, ui_decode(bv * ui_max)))
                                : static_cast<float>(bv);
            for (std::size_t gi = 0; gi < n; ++gi) {
                const double gv = static_cast<double>(gi) * inv_last;
                const float g_in =
                    input_is_linear ? static_cast<float>(std::max(0.0, ui_decode(gv * ui_max)))
                                    : static_cast<float>(gv);
                for (std::size_t ri = 0; ri < n; ++ri) {
                    const double rv = static_cast<double>(ri) * inv_last;
                    const float r_in =
                        input_is_linear ? static_cast<float>(std::max(0.0, ui_decode(rv * ui_max)))
                                        : static_cast<float>(rv);
                    const std::size_t base = (ri + gi * n + bi * n * n) * 3U;
                    out.table_3d[base + 0U] = r_in;
                    out.table_3d[base + 1U] = g_in;
                    out.table_3d[base + 2U] = b_in;
                }
            }
        }

        OCIO::PackedImageDesc img(out.table_3d.data(),
                                  static_cast<long>(total_px),
                                  1,
                                  3);
        cpu->apply(img);
        return Result<OcioBakedLut>::ok(std::move(out));
    } catch (const std::exception& e) {
        return Result<OcioBakedLut>::fail(Status::InvalidArgument, e.what());
    }
}

Result<std::vector<float>> ocio_eval_cpu(std::string_view config,
                                         std::string_view src,
                                         std::string_view dst,
                                         const float* rgb_in,
                                         std::size_t pixel_count) {
    if (pixel_count > 0 && rgb_in == nullptr) {
        return Result<std::vector<float>>::fail(Status::InvalidArgument, "null rgb_in pointer");
    }
    try {
        std::string resolved;
        OCIO::ConstConfigRcPtr cfg = load_config_cached(config, resolved);
        const std::string src_s(src);
        const std::string dst_s(dst);
        OCIO::ConstProcessorRcPtr proc = cfg->getProcessor(src_s.c_str(), dst_s.c_str());
        OCIO::ConstCPUProcessorRcPtr cpu = proc->getDefaultCPUProcessor();

        std::vector<float> buf(pixel_count * 3U);
        if (pixel_count > 0) {
            std::memcpy(buf.data(), rgb_in, buf.size() * sizeof(float));
            OCIO::PackedImageDesc img(buf.data(),
                                      static_cast<long>(pixel_count),
                                      1,
                                      3);
            cpu->apply(img);
        }
        return Result<std::vector<float>>::ok(std::move(buf));
    } catch (const std::exception& e) {
        return Result<std::vector<float>>::fail(Status::InvalidArgument, e.what());
    }
}

#else

Result<OcioInfo> ocio_load(std::string_view /*config*/) {
    return Result<OcioInfo>::fail(
        Status::Unsupported,
        "OCIO backend not built (configure with UMBRA_WITH_OCIO=ON, TASKS.md M4-01)");
}

Result<OcioBakedLut> ocio_bake_transform(std::string_view /*config*/,
                                         std::string_view /*src*/,
                                         std::string_view /*dst*/,
                                         std::uint32_t /*cube_size*/,
                                         bool /*input_is_linear*/) {
    return Result<OcioBakedLut>::fail(
        Status::Unsupported,
        "OCIO backend not built (configure with UMBRA_WITH_OCIO=ON, TASKS.md M4-01)");
}

Result<std::vector<float>> ocio_eval_cpu(std::string_view /*config*/,
                                         std::string_view /*src*/,
                                         std::string_view /*dst*/,
                                         const float* /*rgb_in*/,
                                         std::size_t /*pixel_count*/) {
    return Result<std::vector<float>>::fail(
        Status::Unsupported,
        "OCIO backend not built (configure with UMBRA_WITH_OCIO=ON, TASKS.md M4-01)");
}

#endif

}  // namespace umbra::color
