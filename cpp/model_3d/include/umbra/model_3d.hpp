// DSD Umbra — 3D asset bridge (Assimp import + ozz-animation sampling).
// Spec: docs/SPEC_STAGE_PAGE.md §9 (Flattened 3D Layer), ARCHITECTURE §4.5.
//
// Data flow: import once -> ModelAsset (CPU, immutable) -> per frame
// sample_pose(clip, ratio) -> skinning matrices handed to Rust;
// umbra-gpu uploads them and skins on the GPU.
#pragma once

#include <array>
#include <cstdint>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include "umbra/status.hpp"

namespace umbra::model3d {

struct Vertex {
    std::array<float, 3> position{};
    std::array<float, 3> normal{0.f, 0.f, 1.f};
    std::array<float, 2> uv{};
    std::array<std::uint16_t, 4> joints{};
    std::array<float, 4> weights{};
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
    std::array<float, 16> inverse_bind{
        1.f, 0.f, 0.f, 0.f,
        0.f, 1.f, 0.f, 0.f,
        0.f, 0.f, 1.f, 0.f,
        0.f, 0.f, 0.f, 1.f,
    };  // column-major
    std::array<float, 3> rest_t{};
    std::array<float, 4> rest_r{0.f, 0.f, 0.f, 1.f};  // xyzw
    std::array<float, 3> rest_s{1.f, 1.f, 1.f};
};

struct TranslationKey {
    std::int32_t joint = -1;
    float time_sec = 0.f;
    std::array<float, 3> v{};
};

struct RotationKey {
    std::int32_t joint = -1;
    float time_sec = 0.f;
    std::array<float, 4> v{0.f, 0.f, 0.f, 1.f};  // xyzw
};

struct ScaleKey {
    std::int32_t joint = -1;
    float time_sec = 0.f;
    std::array<float, 3> v{1.f, 1.f, 1.f};
};

struct AnimationKey {
    std::int32_t joint = -1;
    float time_sec = 0.f;
    std::array<float, 3> t{};
    std::array<float, 4> r{0.f, 0.f, 0.f, 1.f};  // xyzw
    std::array<float, 3> s{1.f, 1.f, 1.f};
};

struct AnimationClip {
    std::string name;
    float duration_sec = 0.f;
    std::vector<AnimationKey> keys;
    std::vector<TranslationKey> t_keys;
    std::vector<RotationKey> r_keys;
    std::vector<ScaleKey> s_keys;
};

struct ModelAsset {
    std::vector<Mesh> meshes;
    std::vector<Joint> skeleton;
    std::vector<std::string> animations;
    std::vector<AnimationClip> clips;
    std::vector<std::string> materials;
    // VRM 1.0 `VRMC_vrm` humanoid bone map `(humanoid_name, node_name)`.
    std::vector<std::pair<std::string, std::string>> humanoid_bones;
    // VRM 1.0 `VRMC_vrm` preset expression names (`happy`, `blink`, ...).
    std::vector<std::string> expressions;
};

struct PoseSample {
    // Column-major 4x4 model-space skinning matrices (`model * inverse_bind`).
    std::vector<std::array<float, 16>> skin_matrices;
};

struct OzzCheckResult {
    bool ok = false;
    float max_error = 0.f;
    std::uint32_t joint_count = 0;
    std::string message;
};

struct ModelAnimVerifyResult {
    bool ok = false;
    float max_ref_error = 0.f;
    float pose_motion_delta = 0.f;
    std::uint32_t joint_count = 0;
    std::uint32_t anim_count = 0;
    std::uint32_t sample_count = 0;
    std::string message;
};

struct BackendInfo {
    bool assimp_enabled = false;
    bool ozz_enabled = false;
    std::string assimp_version;
};

[[nodiscard]] BackendInfo backend_info();

// Import .glb/.gltf/.fbx/.obj/.dae/.vrm (VRM = glTF 2.0 + VRMC extensions).
[[nodiscard]] Result<ModelAsset> import_model(std::string_view path);

// Sample an animation clip via ozz-animation `SamplingJob` + `LocalToModelJob`.
[[nodiscard]] Result<PoseSample> sample_ozz_pose(const ModelAsset& asset,
                                                 std::int32_t clip_index,
                                                 float ratio);

// Blend two clips via ozz-animation `BlendingJob` + `LocalToModelJob`.
[[nodiscard]] Result<PoseSample> blend_ozz_poses(const ModelAsset& asset,
                                                 std::int32_t clip_a,
                                                 float ratio_a,
                                                 std::int32_t clip_b,
                                                 float ratio_b,
                                                 float weight_b);

// Deterministic ozz runtime verification against analytic transforms (`1e-5` tol, M7-08).
[[nodiscard]] OzzCheckResult verify_ozz_runtime();

// Import a 3D model, build its ozz skeleton & clip, sample across the timeline, and compare
// skinning matrices against analytic TRS channel evaluation (`VG-STG-009`, `A7-18`).
[[nodiscard]] ModelAnimVerifyResult verify_model_ozz_playback(std::string_view path,
                                                              std::int32_t clip_index);

}  // namespace umbra::model3d
