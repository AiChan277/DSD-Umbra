// M7-08 (ozz-animation runtime), M7-09 (glTF/VRM metadata), M7-10 (Assimp import).
#include <cmath>
#include <filesystem>
#include <fstream>

#include "umbra/model_3d.hpp"
#include "umbra_test.hpp"

UMBRA_TEST(model3d_ozz_sampling_and_blending) {
    const auto info = umbra::model3d::backend_info();
    if (!info.ozz_enabled) {
        const auto check = umbra::model3d::verify_ozz_runtime();
        CHECK(!check.ok);
        return;
    }
    const auto check = umbra::model3d::verify_ozz_runtime();
    if (!check.ok) {
        std::fprintf(stderr, "ozz check: %s (err=%g)\n", check.message.c_str(), check.max_error);
    }
    CHECK(check.ok);
    CHECK(check.max_error <= 1e-5f);
    CHECK(check.joint_count == 2);

    umbra::model3d::ModelAsset asset;
    umbra::model3d::Joint root;
    root.name = "root";
    root.parent = -1;
    asset.skeleton.push_back(root);
    umbra::model3d::AnimationClip a;
    a.name = "a";
    a.duration_sec = 1.f;
    a.keys.push_back({0, 0.f, {0.f, 0.f, 0.f}, {0.f, 0.f, 0.f, 1.f}, {1.f, 1.f, 1.f}});
    a.keys.push_back({0, 1.f, {0.f, 0.f, 0.f}, {0.f, 0.f, 0.f, 1.f}, {1.f, 1.f, 1.f}});
    umbra::model3d::AnimationClip b;
    b.name = "b";
    b.duration_sec = 1.f;
    b.keys.push_back({0, 0.f, {4.f, 0.f, 0.f}, {0.f, 0.f, 0.f, 1.f}, {1.f, 1.f, 1.f}});
    b.keys.push_back({0, 1.f, {4.f, 0.f, 0.f}, {0.f, 0.f, 0.f, 1.f}, {1.f, 1.f, 1.f}});
    asset.clips.push_back(a);
    asset.clips.push_back(b);

    const auto bl = umbra::model3d::blend_ozz_poses(asset, 0, 0.5f, 1, 0.5f, 0.25f);
    CHECK(bl.is_ok());
    CHECK(std::abs(bl.value.skin_matrices[0][12] - 1.f) <= 1e-5f);
}

UMBRA_TEST(model3d_assimp_imports_obj_cube) {
    const auto info = umbra::model3d::backend_info();
    const auto tmp = std::filesystem::temp_directory_path() / "umbra_test_cube.obj";
    {
        std::ofstream f(tmp);
        f << "v -1 -1 -1\nv 1 -1 -1\nv 1 1 -1\nv -1 1 -1\n"
          << "v -1 -1 1\nv 1 -1 1\nv 1 1 1\nv -1 1 1\n"
          << "f 1 2 3\nf 1 3 4\nf 5 6 7\nf 5 7 8\n"
          << "f 1 5 8\nf 1 8 4\nf 2 6 7\nf 2 7 3\n"
          << "f 4 3 7\nf 4 7 8\nf 1 2 6\nf 1 6 5\n";
    }
    const auto r = umbra::model3d::import_model(tmp.string());
    std::error_code ec;
    std::filesystem::remove(tmp, ec);
    if (!info.assimp_enabled) {
        CHECK(!r.is_ok());
        CHECK(r.status == umbra::Status::Unsupported);
        return;
    }
    CHECK(r.is_ok());
    CHECK(r.value.meshes.size() == 1);
    CHECK(r.value.skeleton.size() >= 1);
    CHECK(r.value.meshes[0].indices.size() == 36);
}
