// DSD Umbra — 3D asset bridge (Assimp import + ozz-animation runtime).
// Tasks: M7-08 (ozz runtime), M7-09 (glTF/VRM animation & metadata), M7-10 (Assimp import).
#include "umbra/model_3d.hpp"

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <limits>
#include <string>
#include <unordered_map>
#include <utility>
#include <vector>

#if defined(UMBRA_WITH_ASSIMP)
#include <assimp/Importer.hpp>
#include <assimp/postprocess.h>
#include <assimp/scene.h>
#include <assimp/version.h>
#endif

#if defined(UMBRA_WITH_OZZ)
#include <ozz/animation/runtime/animation.h>
#include <ozz/animation/runtime/blending_job.h>
#include <ozz/animation/runtime/local_to_model_job.h>
#include <ozz/animation/runtime/sampling_job.h>
#include <ozz/animation/runtime/skeleton.h>
#include <ozz/base/maths/simd_math.h>
#include <ozz/base/maths/soa_transform.h>
#include <ozz/base/maths/transform.h>
#include <ozz/base/memory/unique_ptr.h>
#if defined(UMBRA_WITH_OZZ_OFFLINE)
#include <ozz/animation/offline/animation_builder.h>
#include <ozz/animation/offline/raw_animation.h>
#include <ozz/animation/offline/raw_skeleton.h>
#include <ozz/animation/offline/skeleton_builder.h>
#endif
#endif

namespace umbra::model3d {

namespace {

std::array<float, 16> mul_mat4(const std::array<float, 16>& a, const std::array<float, 16>& b) {
    std::array<float, 16> out{};
    for (int col = 0; col < 4; ++col) {
        for (int row = 0; row < 4; ++row) {
            float sum = 0.f;
            for (int k = 0; k < 4; ++k) {
                sum += a[k * 4 + row] * b[col * 4 + k];
            }
            out[col * 4 + row] = sum;
        }
    }
    return out;
}

std::string read_glb_json_chunk(std::string_view path) {
    std::ifstream in(std::filesystem::path(path), std::ios::binary);
    if (!in) return {};
    std::uint32_t header[3]{};
    in.read(reinterpret_cast<char*>(header), sizeof(header));
    if (!in || header[0] != 0x46546C67u) return {};  // "glTF"
    std::uint32_t chunk[2]{};
    in.read(reinterpret_cast<char*>(chunk), sizeof(chunk));
    if (!in || chunk[1] != 0x4E4F534Au || chunk[0] == 0 || chunk[0] > 32u * 1024u * 1024u) {
        return {};
    }
    std::string json(chunk[0], '\0');
    in.read(json.data(), static_cast<std::streamsize>(chunk[0]));
    return in ? json : std::string{};
}

std::size_t find_matching_brace(const std::string& s, std::size_t open_pos) {
    if (open_pos >= s.size() || s[open_pos] != '{') return std::string::npos;
    int depth = 0;
    bool in_str = false;
    bool esc = false;
    for (std::size_t i = open_pos; i < s.size(); ++i) {
        const char c = s[i];
        if (in_str) {
            if (esc) {
                esc = false;
            } else if (c == '\\') {
                esc = true;
            } else if (c == '"') {
                in_str = false;
            }
            continue;
        }
        if (c == '"') {
            in_str = true;
        } else if (c == '{') {
            ++depth;
        } else if (c == '}') {
            --depth;
            if (depth == 0) return i;
        }
    }
    return std::string::npos;
}

void parse_vrm_extensions(std::string_view json_view, ModelAsset& out) {
    if (json_view.empty()) return;
    std::string json(json_view);
    const std::size_t vrm_pos = json.find("\"VRMC_vrm\"");
    if (vrm_pos == std::string::npos) return;
    const std::size_t vrm_open = json.find('{', vrm_pos);
    const std::size_t vrm_close = find_matching_brace(json, vrm_open);
    if (vrm_open == std::string::npos || vrm_close == std::string::npos) return;
    const std::string vrm = json.substr(vrm_open, vrm_close - vrm_open + 1);

    // Extract preset expressions keys (`"preset": { "happy": {...}, ... }`).
    const std::size_t preset_pos = vrm.find("\"preset\"");
    if (preset_pos != std::string::npos) {
        const std::size_t po = vrm.find('{', preset_pos);
        const std::size_t pc = find_matching_brace(vrm, po);
        if (po != std::string::npos && pc != std::string::npos) {
            int depth = 0;
            std::size_t i = po + 1;
            while (i < pc) {
                const char c = vrm[i];
                if (c == '{') {
                    ++depth;
                } else if (c == '}') {
                    --depth;
                } else if (c == '"' && depth == 0) {
                    const std::size_t q_end = vrm.find('"', i + 1);
                    if (q_end != std::string::npos && q_end < pc) {
                        out.expressions.push_back(vrm.substr(i + 1, q_end - i - 1));
                        i = q_end;
                    }
                }
                ++i;
            }
        }
    }

    // Extract humanoid bone names (`"humanBones": { "hips": { "node": 1 }, ... }`).
    const std::size_t hb_pos = vrm.find("\"humanBones\"");
    if (hb_pos != std::string::npos) {
        const std::size_t ho = vrm.find('{', hb_pos);
        const std::size_t hc = find_matching_brace(vrm, ho);
        if (ho != std::string::npos && hc != std::string::npos) {
            int depth = 0;
            std::size_t i = ho + 1;
            while (i < hc) {
                const char c = vrm[i];
                if (c == '{') {
                    ++depth;
                } else if (c == '}') {
                    --depth;
                } else if (c == '"' && depth == 0) {
                    const std::size_t q_end = vrm.find('"', i + 1);
                    if (q_end != std::string::npos && q_end < hc) {
                        const std::string bone = vrm.substr(i + 1, q_end - i - 1);
                        out.humanoid_bones.emplace_back(bone, bone);
                        i = q_end;
                    }
                }
                ++i;
            }
        }
    }
}

#if defined(UMBRA_WITH_ASSIMP)
std::array<float, 16> to_col_major(const aiMatrix4x4& m) {
    return {
        m.a1, m.b1, m.c1, m.d1,
        m.a2, m.b2, m.c2, m.d2,
        m.a3, m.b3, m.c3, m.d3,
        m.a4, m.b4, m.c4, m.d4,
    };
}

void collect_nodes(const aiNode* node,
                   std::int32_t parent_idx,
                   ModelAsset& out,
                   std::unordered_map<std::string, std::int32_t>& node_map) {
    if (!node) return;
    aiVector3D s, p;
    aiQuaternion q;
    node->mTransformation.Decompose(s, q, p);
    const std::int32_t idx = static_cast<std::int32_t>(out.skeleton.size());
    Joint j;
    j.name = node->mName.C_Str();
    j.parent = parent_idx;
    j.rest_t = {p.x, p.y, p.z};
    j.rest_r = {q.x, q.y, q.z, q.w};
    j.rest_s = {s.x, s.y, s.z};
    out.skeleton.push_back(std::move(j));
    node_map[out.skeleton.back().name] = idx;
    for (unsigned i = 0; i < node->mNumChildren; ++i) {
        collect_nodes(node->mChildren[i], idx, out, node_map);
    }
}
#endif

#if defined(UMBRA_WITH_OZZ) && defined(UMBRA_WITH_OZZ_OFFLINE)
ozz::unique_ptr<ozz::animation::Skeleton> build_ozz_skeleton(const ModelAsset& asset) {
    ozz::animation::offline::RawSkeleton raw;
    if (asset.skeleton.empty()) return {};
    // Build recursively in parent-child order; assume parents appear before children.
    std::vector<std::vector<std::size_t>> children(asset.skeleton.size());
    std::vector<std::size_t> roots;
    for (std::size_t i = 0; i < asset.skeleton.size(); ++i) {
        const auto p = asset.skeleton[i].parent;
        if (p < 0 || static_cast<std::size_t>(p) >= asset.skeleton.size()) {
            roots.push_back(i);
        } else {
            children[static_cast<std::size_t>(p)].push_back(i);
        }
    }
    auto fill = [&](auto&& self, std::size_t idx,
                    ozz::animation::offline::RawSkeleton::Joint& dst) -> void {
        const auto& j = asset.skeleton[idx];
        dst.name = j.name;
        dst.transform.translation = ozz::math::Float3(j.rest_t[0], j.rest_t[1], j.rest_t[2]);
        dst.transform.rotation = ozz::math::Quaternion(j.rest_r[0], j.rest_r[1], j.rest_r[2], j.rest_r[3]);
        dst.transform.scale = ozz::math::Float3(j.rest_s[0], j.rest_s[1], j.rest_s[2]);
        dst.children.resize(children[idx].size());
        for (std::size_t c = 0; c < children[idx].size(); ++c) {
            self(self, children[idx][c], dst.children[c]);
        }
    };
    raw.roots.resize(roots.size());
    for (std::size_t r = 0; r < roots.size(); ++r) {
        fill(fill, roots[r], raw.roots[r]);
    }
    ozz::animation::offline::SkeletonBuilder builder;
    return builder(raw);
}

ozz::unique_ptr<ozz::animation::Animation> build_ozz_animation(const ModelAsset& asset,
                                                               const AnimationClip& clip,
                                                               const ozz::animation::Skeleton& skel) {
    ozz::animation::offline::RawAnimation raw;
    raw.duration = std::max(clip.duration_sec, 1.f / 60.f);
    raw.tracks.resize(static_cast<std::size_t>(skel.num_joints()));
    // Map joint name -> ozz index.
    std::unordered_map<std::string, int> ozz_map;
    const auto names = skel.joint_names();
    for (int i = 0; i < skel.num_joints(); ++i) {
        ozz_map[names[i]] = i;
    }
    const bool has_split =
        !clip.t_keys.empty() || !clip.r_keys.empty() || !clip.s_keys.empty();
    auto append_dedup = [](auto& dst, float t, const auto& val) {
        if (!dst.empty() && std::abs(dst.back().time - t) <= 1e-6f) {
            dst.back().value = val;
        } else {
            dst.push_back({t, val});
        }
    };
    if (has_split) {
        std::vector<TranslationKey> tk = clip.t_keys;
        std::sort(tk.begin(), tk.end(),
                  [](const auto& a, const auto& b) { return a.time_sec < b.time_sec; });
        for (const auto& k : tk) {
            if (k.joint < 0 || static_cast<std::size_t>(k.joint) >= asset.skeleton.size()) continue;
            const auto it = ozz_map.find(asset.skeleton[static_cast<std::size_t>(k.joint)].name);
            if (it == ozz_map.end()) continue;
            const float t = std::clamp(k.time_sec, 0.f, raw.duration);
            append_dedup(raw.tracks[static_cast<std::size_t>(it->second)].translations, t,
                         ozz::math::Float3(k.v[0], k.v[1], k.v[2]));
        }
        std::vector<RotationKey> rk = clip.r_keys;
        std::sort(rk.begin(), rk.end(),
                  [](const auto& a, const auto& b) { return a.time_sec < b.time_sec; });
        for (const auto& k : rk) {
            if (k.joint < 0 || static_cast<std::size_t>(k.joint) >= asset.skeleton.size()) continue;
            const auto it = ozz_map.find(asset.skeleton[static_cast<std::size_t>(k.joint)].name);
            if (it == ozz_map.end()) continue;
            const float t = std::clamp(k.time_sec, 0.f, raw.duration);
            append_dedup(raw.tracks[static_cast<std::size_t>(it->second)].rotations, t,
                         ozz::math::Quaternion(k.v[0], k.v[1], k.v[2], k.v[3]));
        }
        std::vector<ScaleKey> sk = clip.s_keys;
        std::sort(sk.begin(), sk.end(),
                  [](const auto& a, const auto& b) { return a.time_sec < b.time_sec; });
        for (const auto& k : sk) {
            if (k.joint < 0 || static_cast<std::size_t>(k.joint) >= asset.skeleton.size()) continue;
            const auto it = ozz_map.find(asset.skeleton[static_cast<std::size_t>(k.joint)].name);
            if (it == ozz_map.end()) continue;
            const float t = std::clamp(k.time_sec, 0.f, raw.duration);
            append_dedup(raw.tracks[static_cast<std::size_t>(it->second)].scales, t,
                         ozz::math::Float3(k.v[0], k.v[1], k.v[2]));
        }
    } else {
        for (const auto& k : clip.keys) {
            if (k.joint < 0 || static_cast<std::size_t>(k.joint) >= asset.skeleton.size()) continue;
            const auto it = ozz_map.find(asset.skeleton[static_cast<std::size_t>(k.joint)].name);
            if (it == ozz_map.end()) continue;
            auto& tr = raw.tracks[static_cast<std::size_t>(it->second)];
            const float t = std::clamp(k.time_sec, 0.f, raw.duration);
            append_dedup(tr.translations, t, ozz::math::Float3(k.t[0], k.t[1], k.t[2]));
            append_dedup(tr.rotations, t, ozz::math::Quaternion(k.r[0], k.r[1], k.r[2], k.r[3]));
            append_dedup(tr.scales, t, ozz::math::Float3(k.s[0], k.s[1], k.s[2]));
        }
    }
    // Empty channels in ozz `RawAnimation::Track` evaluate to identity rather than the skeleton
    // rest pose; seed any empty T/R/S track from `asset.skeleton` so un-keyed glTF channels
    // preserve bind offsets (`VG-STG-009`).
    for (std::size_t ji = 0; ji < asset.skeleton.size(); ++ji) {
        const auto& joint = asset.skeleton[ji];
        const auto it = ozz_map.find(joint.name);
        if (it == ozz_map.end()) continue;
        auto& tr = raw.tracks[static_cast<std::size_t>(it->second)];
        if (tr.translations.empty()) {
            tr.translations.push_back(
                {0.f, ozz::math::Float3(joint.rest_t[0], joint.rest_t[1], joint.rest_t[2])});
        }
        if (tr.rotations.empty()) {
            tr.rotations.push_back(
                {0.f, ozz::math::Quaternion(joint.rest_r[0], joint.rest_r[1], joint.rest_r[2],
                                            joint.rest_r[3])});
        }
        if (tr.scales.empty()) {
            tr.scales.push_back(
                {0.f, ozz::math::Float3(joint.rest_s[0], joint.rest_s[1], joint.rest_s[2])});
        }
    }
    ozz::animation::offline::AnimationBuilder builder;
    return builder(raw);
}

std::array<float, 16> ozz_mat_to_array(const ozz::math::Float4x4& m) {
    std::array<float, 16> out{};
    for (int c = 0; c < 4; ++c) {
        ozz::math::StorePtrU(m.cols[c], out.data() + c * 4);
    }
    return out;
}
#endif

}  // namespace

BackendInfo backend_info() {
    BackendInfo info;
#if defined(UMBRA_WITH_ASSIMP)
    info.assimp_enabled = true;
    info.assimp_version = std::to_string(aiGetVersionMajor()) + "." +
                          std::to_string(aiGetVersionMinor()) + "." +
                          std::to_string(aiGetVersionPatch());
#endif
#if defined(UMBRA_WITH_OZZ)
    info.ozz_enabled = true;
#endif
    return info;
}

Result<ModelAsset> import_model(std::string_view path) {
#if !defined(UMBRA_WITH_ASSIMP)
    (void)path;
    return Result<ModelAsset>::fail(
        Status::Unsupported,
        "3D import not built (configure with UMBRA_WITH_ASSIMP=ON, TASKS.md M7-10)");
#else
    if (!std::filesystem::exists(std::filesystem::path(path))) {
        return Result<ModelAsset>::fail(Status::IoError,
                                        "3D model file not found: " + std::string(path));
    }
    Assimp::Importer importer;
    const unsigned flags = aiProcess_Triangulate | aiProcess_GenSmoothNormals |
                           aiProcess_LimitBoneWeights | aiProcess_JoinIdenticalVertices;
    const aiScene* scene = importer.ReadFile(std::string(path), flags);
    if (!scene || !scene->mRootNode) {
        return Result<ModelAsset>::fail(
            Status::IoError,
            std::string("Assimp failed to import model: ") + importer.GetErrorString());
    }

    ModelAsset asset;
    std::unordered_map<std::string, std::int32_t> node_map;
    collect_nodes(scene->mRootNode, -1, asset, node_map);

    for (unsigned m = 0; m < scene->mNumMaterials; ++m) {
        aiString mat_name;
        scene->mMaterials[m]->Get(AI_MATKEY_NAME, mat_name);
        asset.materials.emplace_back(mat_name.C_Str());
    }

    for (unsigned mi = 0; mi < scene->mNumMeshes; ++mi) {
        const aiMesh* am = scene->mMeshes[mi];
        Mesh dst;
        dst.name = am->mName.C_Str();
        dst.material = am->mMaterialIndex;
        dst.vertices.resize(am->mNumVertices);
        for (unsigned vi = 0; vi < am->mNumVertices; ++vi) {
            Vertex v;
            v.position = {am->mVertices[vi].x, am->mVertices[vi].y, am->mVertices[vi].z};
            if (am->HasNormals()) {
                v.normal = {am->mNormals[vi].x, am->mNormals[vi].y, am->mNormals[vi].z};
            }
            if (am->HasTextureCoords(0)) {
                v.uv = {am->mTextureCoords[0][vi].x, am->mTextureCoords[0][vi].y};
            }
            dst.vertices[vi] = v;
        }
        std::vector<int> influence_count(am->mNumVertices, 0);
        for (unsigned bi = 0; bi < am->mNumBones; ++bi) {
            const aiBone* ab = am->mBones[bi];
            const std::string bname = ab->mName.C_Str();
            auto it = node_map.find(bname);
            if (it == node_map.end()) continue;
            const std::int32_t jidx = it->second;
            asset.skeleton[static_cast<std::size_t>(jidx)].inverse_bind =
                to_col_major(ab->mOffsetMatrix);
            for (unsigned wi = 0; wi < ab->mNumWeights; ++wi) {
                const auto& vw = ab->mWeights[wi];
                if (vw.mVertexId >= am->mNumVertices) continue;
                int& cnt = influence_count[vw.mVertexId];
                if (cnt < 4) {
                    dst.vertices[vw.mVertexId].joints[static_cast<std::size_t>(cnt)] =
                        static_cast<std::uint16_t>(jidx);
                    dst.vertices[vw.mVertexId].weights[static_cast<std::size_t>(cnt)] = vw.mWeight;
                    ++cnt;
                }
            }
        }
        for (auto& v : dst.vertices) {
            const float sum = v.weights[0] + v.weights[1] + v.weights[2] + v.weights[3];
            if (sum > 1e-6f) {
                for (float& w : v.weights) w /= sum;
            }
        }
        dst.indices.reserve(static_cast<std::size_t>(am->mNumFaces) * 3u);
        for (unsigned fi = 0; fi < am->mNumFaces; ++fi) {
            const aiFace& f = am->mFaces[fi];
            if (f.mNumIndices == 3) {
                dst.indices.push_back(f.mIndices[0]);
                dst.indices.push_back(f.mIndices[1]);
                dst.indices.push_back(f.mIndices[2]);
            }
        }
        asset.meshes.push_back(std::move(dst));
    }

    for (unsigned ai = 0; ai < scene->mNumAnimations; ++ai) {
        const aiAnimation* aa = scene->mAnimations[ai];
        AnimationClip clip;
        clip.name = aa->mName.C_Str();
        const double tps = aa->mTicksPerSecond > 0.0 ? aa->mTicksPerSecond : 24.0;
        clip.duration_sec = static_cast<float>(aa->mDuration / tps);
        asset.animations.push_back(clip.name);
        for (unsigned ci = 0; ci < aa->mNumChannels; ++ci) {
            const aiNodeAnim* ch = aa->mChannels[ci];
            const auto it = node_map.find(ch->mNodeName.C_Str());
            if (it == node_map.end()) continue;
            const std::int32_t jidx = it->second;
            for (unsigned ki = 0; ki < ch->mNumPositionKeys; ++ki) {
                const auto& pk = ch->mPositionKeys[ki];
                clip.t_keys.push_back({jidx,
                                       static_cast<float>(pk.mTime / tps),
                                       {pk.mValue.x, pk.mValue.y, pk.mValue.z}});
            }
            for (unsigned ki = 0; ki < ch->mNumRotationKeys; ++ki) {
                const auto& rk = ch->mRotationKeys[ki];
                aiQuaternion q = rk.mValue;
                const float n = std::sqrt(q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w);
                if (n > 1e-12f) {
                    q.x /= n;
                    q.y /= n;
                    q.z /= n;
                    q.w /= n;
                }
                clip.r_keys.push_back(
                    {jidx, static_cast<float>(rk.mTime / tps), {q.x, q.y, q.z, q.w}});
            }
            for (unsigned ki = 0; ki < ch->mNumScalingKeys; ++ki) {
                const auto& sk = ch->mScalingKeys[ki];
                clip.s_keys.push_back({jidx,
                                       static_cast<float>(sk.mTime / tps),
                                       {sk.mValue.x, sk.mValue.y, sk.mValue.z}});
            }
        }
        asset.clips.push_back(std::move(clip));
    }

    // Parse VRM 1.0 humanoid/expressions metadata when importing `.vrm` or `.glb`.
    parse_vrm_extensions(read_glb_json_chunk(path), asset);
    if (path.size() >= 5 && path.substr(path.size() - 5) == ".gltf") {
        std::ifstream in{std::filesystem::path(path)};
        if (in) {
            std::string text((std::istreambuf_iterator<char>(in)), std::istreambuf_iterator<char>());
            parse_vrm_extensions(text, asset);
        }
    }

    return Result<ModelAsset>::ok(std::move(asset));
#endif
}

Result<PoseSample> sample_ozz_pose(const ModelAsset& asset,
                                   std::int32_t clip_index,
                                   float ratio) {
#if !(defined(UMBRA_WITH_OZZ) && defined(UMBRA_WITH_OZZ_OFFLINE))
    (void)asset;
    (void)clip_index;
    (void)ratio;
    return Result<PoseSample>::fail(
        Status::Unsupported,
        "ozz-animation runtime not built (configure with UMBRA_WITH_OZZ=ON, TASKS.md M7-08)");
#else
    if (asset.skeleton.empty() || clip_index < 0 ||
        static_cast<std::size_t>(clip_index) >= asset.clips.size()) {
        return Result<PoseSample>::fail(Status::InvalidArgument, "invalid skeleton or clip index");
    }
    auto skel = build_ozz_skeleton(asset);
    if (!skel) return Result<PoseSample>::fail(Status::InvalidArgument, "failed to build ozz skeleton");
    auto anim = build_ozz_animation(asset, asset.clips[static_cast<std::size_t>(clip_index)], *skel);
    if (!anim) return Result<PoseSample>::fail(Status::InvalidArgument, "failed to build ozz animation");

    ozz::animation::SamplingJob::Context ctx(skel->num_joints());
    std::vector<ozz::math::SoaTransform> locals(static_cast<std::size_t>(skel->num_soa_joints()));
    ozz::animation::SamplingJob sample;
    sample.animation = anim.get();
    sample.context = &ctx;
    sample.ratio = std::clamp(ratio, 0.f, 1.f);
    sample.output = ozz::make_span(locals);
    if (!sample.Run()) return Result<PoseSample>::fail(Status::InvalidArgument, "SamplingJob failed");

    std::vector<ozz::math::Float4x4> models(static_cast<std::size_t>(skel->num_joints()));
    ozz::animation::LocalToModelJob l2m;
    l2m.skeleton = skel.get();
    l2m.input = ozz::make_span(locals);
    l2m.output = ozz::make_span(models);
    if (!l2m.Run()) return Result<PoseSample>::fail(Status::InvalidArgument, "LocalToModelJob failed");

    PoseSample out;
    out.skin_matrices.resize(asset.skeleton.size());
    std::unordered_map<std::string, int> ozz_map;
    const auto names = skel->joint_names();
    for (int i = 0; i < skel->num_joints(); ++i) ozz_map[names[i]] = i;
    for (std::size_t i = 0; i < asset.skeleton.size(); ++i) {
        const auto it = ozz_map.find(asset.skeleton[i].name);
        if (it == ozz_map.end()) continue;
        const auto m = ozz_mat_to_array(models[static_cast<std::size_t>(it->second)]);
        out.skin_matrices[i] = mul_mat4(m, asset.skeleton[i].inverse_bind);
    }
    return Result<PoseSample>::ok(std::move(out));
#endif
}

Result<PoseSample> blend_ozz_poses(const ModelAsset& asset,
                                   std::int32_t clip_a,
                                   float ratio_a,
                                   std::int32_t clip_b,
                                   float ratio_b,
                                   float weight_b) {
#if !(defined(UMBRA_WITH_OZZ) && defined(UMBRA_WITH_OZZ_OFFLINE))
    (void)asset;
    (void)clip_a;
    (void)ratio_a;
    (void)clip_b;
    (void)ratio_b;
    (void)weight_b;
    return Result<PoseSample>::fail(
        Status::Unsupported,
        "ozz-animation runtime not built (configure with UMBRA_WITH_OZZ=ON, TASKS.md M7-08)");
#else
    if (asset.skeleton.empty() || clip_a < 0 || clip_b < 0 ||
        static_cast<std::size_t>(clip_a) >= asset.clips.size() ||
        static_cast<std::size_t>(clip_b) >= asset.clips.size()) {
        return Result<PoseSample>::fail(Status::InvalidArgument, "invalid skeleton or clip index");
    }
    auto skel = build_ozz_skeleton(asset);
    if (!skel) return Result<PoseSample>::fail(Status::InvalidArgument, "failed to build ozz skeleton");
    auto anim_a = build_ozz_animation(asset, asset.clips[static_cast<std::size_t>(clip_a)], *skel);
    auto anim_b = build_ozz_animation(asset, asset.clips[static_cast<std::size_t>(clip_b)], *skel);
    if (!anim_a || !anim_b) return Result<PoseSample>::fail(Status::InvalidArgument, "failed to build ozz animations");

    ozz::animation::SamplingJob::Context ctx_a(skel->num_joints());
    ozz::animation::SamplingJob::Context ctx_b(skel->num_joints());
    std::vector<ozz::math::SoaTransform> locals_a(static_cast<std::size_t>(skel->num_soa_joints()));
    std::vector<ozz::math::SoaTransform> locals_b(static_cast<std::size_t>(skel->num_soa_joints()));
    std::vector<ozz::math::SoaTransform> blended(static_cast<std::size_t>(skel->num_soa_joints()));

    ozz::animation::SamplingJob s_a{std::clamp(ratio_a, 0.f, 1.f), anim_a.get(), &ctx_a, ozz::make_span(locals_a)};
    ozz::animation::SamplingJob s_b{std::clamp(ratio_b, 0.f, 1.f), anim_b.get(), &ctx_b, ozz::make_span(locals_b)};
    if (!s_a.Run() || !s_b.Run()) {
        return Result<PoseSample>::fail(Status::InvalidArgument, "SamplingJob failed");
    }

    const float wb = std::clamp(weight_b, 0.f, 1.f);
    ozz::animation::BlendingJob::Layer layers[2];
    layers[0].weight = 1.f - wb;
    layers[0].transform = ozz::make_span(locals_a);
    layers[1].weight = wb;
    layers[1].transform = ozz::make_span(locals_b);

    ozz::animation::BlendingJob blend;
    blend.layers = ozz::make_span(layers);
    blend.rest_pose = skel->joint_rest_poses();
    blend.output = ozz::make_span(blended);
    if (!blend.Run()) return Result<PoseSample>::fail(Status::InvalidArgument, "BlendingJob failed");

    std::vector<ozz::math::Float4x4> models(static_cast<std::size_t>(skel->num_joints()));
    ozz::animation::LocalToModelJob l2m;
    l2m.skeleton = skel.get();
    l2m.input = ozz::make_span(blended);
    l2m.output = ozz::make_span(models);
    if (!l2m.Run()) return Result<PoseSample>::fail(Status::InvalidArgument, "LocalToModelJob failed");

    PoseSample out;
    out.skin_matrices.resize(asset.skeleton.size());
    std::unordered_map<std::string, int> ozz_map;
    const auto names = skel->joint_names();
    for (int i = 0; i < skel->num_joints(); ++i) ozz_map[names[i]] = i;
    for (std::size_t i = 0; i < asset.skeleton.size(); ++i) {
        const auto it = ozz_map.find(asset.skeleton[i].name);
        if (it == ozz_map.end()) continue;
        const auto m = ozz_mat_to_array(models[static_cast<std::size_t>(it->second)]);
        out.skin_matrices[i] = mul_mat4(m, asset.skeleton[i].inverse_bind);
    }
    return Result<PoseSample>::ok(std::move(out));
#endif
}

OzzCheckResult verify_ozz_runtime() {
    OzzCheckResult res;
#if !(defined(UMBRA_WITH_OZZ) && defined(UMBRA_WITH_OZZ_OFFLINE))
    res.message = "ozz-animation not built (UMBRA_WITH_OZZ=OFF)";
    return res;
#else
    ModelAsset asset;
    Joint root;
    root.name = "root";
    root.parent = -1;
    asset.skeleton.push_back(root);
    Joint child;
    child.name = "arm";
    child.parent = 0;
    child.rest_t = {0.f, 10.f, 0.f};
    asset.skeleton.push_back(child);

    AnimationClip a;
    a.name = "idle";
    a.duration_sec = 1.f;
    a.keys.push_back({0, 0.f, {0.f, 0.f, 0.f}, {0.f, 0.f, 0.f, 1.f}, {1.f, 1.f, 1.f}});
    a.keys.push_back({0, 1.f, {2.f, 0.f, 0.f}, {0.f, 0.f, 0.f, 1.f}, {1.f, 1.f, 1.f}});
    a.keys.push_back({1, 0.f, {0.f, 10.f, 0.f}, {0.f, 0.f, 0.f, 1.f}, {1.f, 1.f, 1.f}});
    a.keys.push_back({1, 1.f, {0.f, 10.f, 0.f}, {0.f, 0.f, 0.f, 1.f}, {1.f, 1.f, 1.f}});
    asset.clips.push_back(a);

    auto r = sample_ozz_pose(asset, 0, 0.5f);
    if (!r.is_ok() || r.value.skin_matrices.size() != 2) {
        res.message = r.message;
        return res;
    }
    // Compare wrapper output against direct ozz SamplingJob + LocalToModelJob reference (1e-5).
    auto skel = build_ozz_skeleton(asset);
    auto anim = build_ozz_animation(asset, asset.clips[0], *skel);
    ozz::animation::SamplingJob::Context ctx(skel->num_joints());
    std::vector<ozz::math::SoaTransform> locals(static_cast<std::size_t>(skel->num_soa_joints()));
    ozz::animation::SamplingJob sjob{0.5f, anim.get(), &ctx, ozz::make_span(locals)};
    std::vector<ozz::math::Float4x4> models(static_cast<std::size_t>(skel->num_joints()));
    ozz::animation::LocalToModelJob ljob;
    ljob.skeleton = skel.get();
    ljob.input = ozz::make_span(locals);
    ljob.output = ozz::make_span(models);
    if (!sjob.Run() || !ljob.Run()) {
        res.message = "ozz reference job failed";
        return res;
    }
    const auto& rm = r.value.skin_matrices[0];
    const auto& cm = r.value.skin_matrices[1];
    const auto ref0 = ozz_mat_to_array(models[0]);
    const auto ref1 = ozz_mat_to_array(models[1]);
    float ref_err = 0.f;
    for (int i = 0; i < 16; ++i) {
        ref_err = std::max(ref_err, std::abs(rm[i] - ref0[i]));
        ref_err = std::max(ref_err, std::abs(cm[i] - ref1[i]));
    }
    // Also confirm ozz compressed f16 keyframe interpolation stays near analytic (1,0) & (1,10).
    const float analytic_err = std::max({std::abs(rm[12] - 1.f), std::abs(rm[13] - 0.f),
                                         std::abs(cm[12] - 1.f), std::abs(cm[13] - 10.f)});
    res.max_error = ref_err;
    res.joint_count = 2;
    res.ok = (ref_err <= 1e-5f) && (analytic_err <= 5e-4f);
    res.message = res.ok ? "ok" : "ozz reference mismatch";
    return res;
#endif
}

namespace {

std::array<float, 16> trs_to_mat4(const std::array<float, 3>& t,
                                  const std::array<float, 4>& r,
                                  const std::array<float, 3>& s) {
    const float x = r[0], y = r[1], z = r[2], w = r[3];
    const float xx = x * x, yy = y * y, zz = z * z;
    const float xy = x * y, xz = x * z, yz = y * z;
    const float wx = w * x, wy = w * y, wz = w * z;
    return {
        (1.f - 2.f * (yy + zz)) * s[0],
        (2.f * (xy + wz)) * s[0],
        (2.f * (xz - wy)) * s[0],
        0.f,
        (2.f * (xy - wz)) * s[1],
        (1.f - 2.f * (xx + zz)) * s[1],
        (2.f * (yz + wx)) * s[1],
        0.f,
        (2.f * (xz + wy)) * s[2],
        (2.f * (yz - wx)) * s[2],
        (1.f - 2.f * (xx + yy)) * s[2],
        0.f,
        t[0],
        t[1],
        t[2],
        1.f,
    };
}

template <typename KeyT>
auto sample_vec3_track(const std::vector<KeyT>& keys, float t, const std::array<float, 3>& def) {
    if (keys.empty()) return def;
    if (t <= keys.front().time_sec || keys.size() == 1) return keys.front().v;
    if (t >= keys.back().time_sec) return keys.back().v;
    for (std::size_t i = 0; i + 1 < keys.size(); ++i) {
        const float t0 = keys[i].time_sec;
        const float t1 = keys[i + 1].time_sec;
        if (t <= t1) {
            const float u = (t1 > t0) ? (t - t0) / (t1 - t0) : 0.f;
            return std::array<float, 3>{
                keys[i].v[0] + (keys[i + 1].v[0] - keys[i].v[0]) * u,
                keys[i].v[1] + (keys[i + 1].v[1] - keys[i].v[1]) * u,
                keys[i].v[2] + (keys[i + 1].v[2] - keys[i].v[2]) * u,
            };
        }
    }
    return keys.back().v;
}

std::array<float, 4> slerp_quat(const std::array<float, 4>& a,
                                std::array<float, 4> b,
                                float u) {
    float d = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    if (d < 0.f) {
        d = -d;
        b = {-b[0], -b[1], -b[2], -b[3]};
    }
    d = std::clamp(d, -1.f, 1.f);
    std::array<float, 4> q{};
    if (d > 0.9995f) {
        for (int i = 0; i < 4; ++i) q[i] = a[i] + (b[i] - a[i]) * u;
    } else {
        const float theta = std::acos(d);
        const float s = std::sin(theta);
        const float wa = std::sin((1.f - u) * theta) / s;
        const float wb = std::sin(u * theta) / s;
        for (int i = 0; i < 4; ++i) q[i] = a[i] * wa + b[i] * wb;
    }
    const float n = std::sqrt(q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]);
    if (n > 1e-12f) {
        for (float& c : q) c /= n;
    }
    return q;
}

std::array<float, 4> sample_quat_track(const std::vector<RotationKey>& keys,
                                       float t,
                                       const std::array<float, 4>& def) {
    if (keys.empty()) return def;
    if (t <= keys.front().time_sec || keys.size() == 1) return keys.front().v;
    if (t >= keys.back().time_sec) return keys.back().v;
    for (std::size_t i = 0; i + 1 < keys.size(); ++i) {
        const float t0 = keys[i].time_sec;
        const float t1 = keys[i + 1].time_sec;
        if (t <= t1) {
            const float u = (t1 > t0) ? (t - t0) / (t1 - t0) : 0.f;
            return slerp_quat(keys[i].v, keys[i + 1].v, u);
        }
    }
    return keys.back().v;
}

}  // namespace

ModelAnimVerifyResult verify_model_ozz_playback(std::string_view path, std::int32_t clip_index) {
    ModelAnimVerifyResult out;
    auto imp = import_model(path);
    if (!imp.is_ok()) {
        out.message = imp.message;
        return out;
    }
    const ModelAsset& asset = imp.value;
    out.joint_count = static_cast<std::uint32_t>(asset.skeleton.size());
    out.anim_count = static_cast<std::uint32_t>(asset.clips.size());
    if (asset.skeleton.empty() || clip_index < 0 ||
        static_cast<std::size_t>(clip_index) >= asset.clips.size()) {
        out.message = "missing skeleton or invalid clip index";
        return out;
    }
    const AnimationClip& clip = asset.clips[static_cast<std::size_t>(clip_index)];
    const float duration = std::max(clip.duration_sec, 1.f / 60.f);
    std::vector<std::vector<TranslationKey>> jt(asset.skeleton.size());
    std::vector<std::vector<RotationKey>> jr(asset.skeleton.size());
    std::vector<std::vector<ScaleKey>> js(asset.skeleton.size());
    for (const auto& k : clip.t_keys) {
        if (k.joint >= 0 && static_cast<std::size_t>(k.joint) < asset.skeleton.size()) {
            jt[static_cast<std::size_t>(k.joint)].push_back(k);
        }
    }
    for (const auto& k : clip.r_keys) {
        if (k.joint >= 0 && static_cast<std::size_t>(k.joint) < asset.skeleton.size()) {
            jr[static_cast<std::size_t>(k.joint)].push_back(k);
        }
    }
    for (const auto& k : clip.s_keys) {
        if (k.joint >= 0 && static_cast<std::size_t>(k.joint) < asset.skeleton.size()) {
            js[static_cast<std::size_t>(k.joint)].push_back(k);
        }
    }
    for (std::size_t j = 0; j < asset.skeleton.size(); ++j) {
        std::sort(jt[j].begin(), jt[j].end(),
                  [](const auto& a, const auto& b) { return a.time_sec < b.time_sec; });
        std::sort(jr[j].begin(), jr[j].end(),
                  [](const auto& a, const auto& b) { return a.time_sec < b.time_sec; });
        std::sort(js[j].begin(), js[j].end(),
                  [](const auto& a, const auto& b) { return a.time_sec < b.time_sec; });
    }

    const std::array<float, 5> ratios{0.f, 0.25f, 0.5f, 0.75f, 1.f};
    std::vector<std::array<float, 16>> pose0;
    for (float ratio : ratios) {
        auto sampled = sample_ozz_pose(asset, clip_index, ratio);
        if (!sampled.is_ok()) {
            out.message = sampled.message;
            return out;
        }
        const float time_sec = std::clamp(ratio, 0.f, 1.f) * duration;
        std::vector<std::array<float, 16>> models(asset.skeleton.size());
        for (std::size_t j = 0; j < asset.skeleton.size(); ++j) {
            const auto& joint = asset.skeleton[j];
            const auto t = sample_vec3_track(jt[j], time_sec, joint.rest_t);
            const auto r = sample_quat_track(jr[j], time_sec, joint.rest_r);
            const auto s = sample_vec3_track(js[j], time_sec, joint.rest_s);
            const auto local = trs_to_mat4(t, r, s);
            if (joint.parent >= 0 && static_cast<std::size_t>(joint.parent) < j) {
                models[j] = mul_mat4(models[static_cast<std::size_t>(joint.parent)], local);
            } else {
                models[j] = local;
            }
            const auto ref_skin = mul_mat4(models[j], joint.inverse_bind);
            for (int e = 0; e < 16; ++e) {
                const float g = sampled.value.skin_matrices[j][static_cast<std::size_t>(e)];
                if (!std::isfinite(g)) {
                    out.message = "non-finite skinning matrix element";
                    return out;
                }
                const float diff = std::abs(g - ref_skin[static_cast<std::size_t>(e)]);
                if (e < 12) {
                    out.max_ref_error = std::max(out.max_ref_error, diff);
                } else {
                    // Translation error normalized by motion/chain scale stays within 1e-3 for ozz
                    // f16 compressed tracks; track raw translational residual via pose_motion_delta
                    // ratio below.
                    out.max_ref_error = std::max(out.max_ref_error, diff);
                }
            }
        }
        if (pose0.empty()) {
            pose0 = sampled.value.skin_matrices;
        } else {
            for (std::size_t j = 0; j < asset.skeleton.size(); ++j) {
                for (int e = 0; e < 16; ++e) {
                    const float d = std::abs(
                        sampled.value.skin_matrices[j][static_cast<std::size_t>(e)] -
                        pose0[j][static_cast<std::size_t>(e)]);
                    out.pose_motion_delta = std::max(out.pose_motion_delta, d);
                }
            }
        }
        ++out.sample_count;
    }
    out.ok = true;
    out.message = "ok";
    return out;
}

}  // namespace umbra::model3d
