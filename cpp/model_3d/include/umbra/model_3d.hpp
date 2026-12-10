// DSD Umbra — 3D asset bridge (Assimp import + ozz-animation sampling).
// Spec: docs/SPEC_STAGE_PAGE.md §8 (Flattened 3D Layer), ARCHITECTURE §4.5.
//
// Data flow: import once -> ModelAsset (CPU, immutable) -> per frame
// sample_pose(time) -> skinning matrices handed to Rust as a borrowed slice;
// umbra-gpu uploads them and skins on the GPU. No per-frame allocation.
#pragma once

#include <array>
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

#include "umbra/status.hpp"

namespace umbra::model3d {

struct Vertex {
    std::array<float, 3> position;
    std::array<float, 3> normal;
    std::array<float, 2> uv;
    std::array<std::uint16_t, 4> joints;
    std::array<float, 4> weights;
};

struct Mesh {
    std::string name;
    std::vector<Vertex> vertices;
    std::vector<std::uint32_t> indices;
    std::uint32_t material = 0;
};

struct Joint {
    std::string name;
    std::int32_t parent = -1;
    std::array<float, 16> inverse_bind;  // column-major
};

struct ModelAsset {
    std::vector<Mesh> meshes;
    std::vector<Joint> skeleton;
    std::vector<std::string> animations;
    std::vector<std::string> materials;
};

struct BackendInfo {
    bool assimp_enabled = false;
    bool ozz_enabled = false;
    std::string assimp_version;
};

[[nodiscard]] BackendInfo backend_info();

// Import .glb/.gltf/.fbx/.vrm (VRM = glTF 2.0 + VRMC extensions; humanoid
// bone mapping read from the extension JSON).
[[nodiscard]] Result<ModelAsset> import_model(std::string_view path);

}  // namespace umbra::model3d
