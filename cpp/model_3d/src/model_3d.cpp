// DSD Umbra — 3D asset bridge. Compiled out until M7 (UMBRA_WITH_ASSIMP / UMBRA_WITH_OZZ).
#include "umbra/model_3d.hpp"

namespace umbra::model3d {

BackendInfo backend_info() {
    BackendInfo info;
#if defined(UMBRA_WITH_ASSIMP)
    info.assimp_enabled = true;
#endif
#if defined(UMBRA_WITH_OZZ)
    info.ozz_enabled = true;
#endif
    return info;
}

Result<ModelAsset> import_model(std::string_view /*path*/) {
    return Result<ModelAsset>::fail(Status::Unsupported,
                                    "3D import not built (configure with UMBRA_WITH_ASSIMP=ON, TASKS.md M7-10)");
}

}  // namespace umbra::model3d
