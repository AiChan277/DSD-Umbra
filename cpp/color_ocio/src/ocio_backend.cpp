// DSD Umbra — OpenColorIO backend. Compiled out until M4 (UMBRA_WITH_OCIO).
#include "umbra/ocio_backend.hpp"

#if defined(UMBRA_WITH_OCIO)
#include <OpenColorIO/OpenColorIO.h>
namespace OCIO = OCIO_NAMESPACE;
#endif

namespace umbra::color {

#if defined(UMBRA_WITH_OCIO)

Result<OcioInfo> ocio_load(std::string_view config) {
    try {
        OCIO::ConstConfigRcPtr cfg;
        const std::string c(config);
        if (c == "builtin://umbra-studio-v1") {
            cfg = OCIO::Config::CreateFromBuiltinConfig("studio-config-latest");
        } else {
            cfg = OCIO::Config::CreateFromFile(c.c_str());
        }
        OcioInfo info;
        info.enabled = true;
        info.version = OCIO::GetVersion();
        info.config_name = cfg->getName();
        for (int i = 0; i < cfg->getNumColorSpaces(); ++i) info.color_spaces.emplace_back(cfg->getColorSpaceNameByIndex(i));
        for (int i = 0; i < cfg->getNumDisplays(); ++i) info.displays.emplace_back(cfg->getDisplay(i));
        return Result<OcioInfo>::ok(std::move(info));
    } catch (const std::exception& e) {
        return Result<OcioInfo>::fail(Status::InvalidArgument, e.what());
    }
}

#else

Result<OcioInfo> ocio_load(std::string_view /*config*/) {
    return Result<OcioInfo>::fail(Status::Unsupported,
                                  "OCIO backend not built (configure with UMBRA_WITH_OCIO=ON, TASKS.md M4-01)");
}

#endif

}  // namespace umbra::color
