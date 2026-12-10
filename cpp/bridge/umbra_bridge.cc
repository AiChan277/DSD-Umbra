// DSD Umbra — cxx bridge shim implementation. Converts between the pure C++20
// library API (umbra::media / umbra::color / umbra::model3d) and cxx shared types.
// No exceptions escape except through functions declared `Result<>` in the
// bridge, which cxx turns into Rust `Err` (HR-04).
#include "umbra_bridge.hpp"

#include <stdexcept>
#include <string>

#include "umbra-ffi/src/lib.rs.h"
#include "umbra/media_io.hpp"
#include "umbra/model_3d.hpp"
#include "umbra/ocio_backend.hpp"

namespace umbra::ffi {

namespace {
rust::Vec<rust::String> to_rust(const std::vector<std::string>& v) {
    rust::Vec<rust::String> out;
    out.reserve(v.size());
    for (const auto& s : v) out.push_back(rust::String(s));
    return out;
}
Rgb to_rgb(const umbra::color::Rgb& c) { return Rgb{c[0], c[1], c[2]}; }
umbra::color::Rgb from_rgb(const Rgb& c) { return {c.r, c.g, c.b}; }
}  // namespace

Rgb CubeLutHandle::apply_tetrahedral(Rgb in) const {
    return to_rgb(lut_.apply(from_rgb(in), umbra::color::Interp3d::Tetrahedral));
}

Rgb CubeLutHandle::apply_trilinear(Rgb in) const {
    return to_rgb(lut_.apply(from_rgb(in), umbra::color::Interp3d::Trilinear));
}

MediaBackendInfo media_backend_info() {
    const auto i = umbra::media::backend_info();
    return MediaBackendInfo{i.ffmpeg_enabled, rust::String(i.ffmpeg_version), to_rust(i.hw_decoders), to_rust(i.hw_encoders)};
}

ProbeResult probe_media(rust::Str path) {
    const auto r = umbra::media::probe(std::string_view(path.data(), path.size()));
    const auto& m = r.value;
    return ProbeResult{static_cast<std::int32_t>(r.status),
                       rust::String(r.message),
                       m.width,
                       m.height,
                       m.fps_num,
                       m.fps_den,
                       m.duration_frames,
                       rust::String(m.codec),
                       rust::String(m.pixel_format),
                       m.bit_depth,
                       m.audio_channels,
                       m.audio_sample_rate,
                       rust::String(m.color_primaries),
                       rust::String(m.color_transfer),
                       rust::String(m.color_matrix)};
}

ColorBackendInfo color_backend_info() {
    const auto r = umbra::color::ocio_load("builtin://umbra-studio-v1");
    return ColorBackendInfo{r.value.enabled, rust::String(r.value.version), rust::String(r.message)};
}

Model3dBackendInfo model3d_backend_info() {
    const auto i = umbra::model3d::backend_info();
    return Model3dBackendInfo{i.assimp_enabled, i.ozz_enabled};
}

std::unique_ptr<CubeLutHandle> parse_cube_lut(rust::Str text) {
    auto r = umbra::color::parse_cube(std::string_view(text.data(), text.size()));
    if (!r.is_ok()) {
        throw std::runtime_error(std::string(umbra::to_string(r.status)) + ": " + r.message);
    }
    return std::make_unique<CubeLutHandle>(std::move(r.value));
}

}  // namespace umbra::ffi
