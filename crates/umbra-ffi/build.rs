//! Builds the native C++20 libraries with CMake, then compiles the cxx bridge
//! shim against them (ARCHITECTURE §4.2).

use std::path::{Path, PathBuf};

fn feature_enabled(feature: &str, vcpkg_dir: Option<&Path>, probe_lib: &str, auto: bool) -> bool {
    let cargo_flag =
        std::env::var_os(format!("CARGO_FEATURE_{}", feature.to_uppercase())).is_some();
    let force_no_native = std::env::var("UMBRA_FORCE_NO_NATIVE").as_deref() == Ok("1");
    if cargo_flag {
        return true;
    }
    if force_no_native || !auto {
        return false;
    }
    vcpkg_dir.is_some_and(|dir| dir.join("lib").join(probe_lib).is_file())
}

fn on_off(flag: bool) -> &'static str {
    if flag { "ON" } else { "OFF" }
}

fn copy_dlls_if_needed(src_bin: &Path, dst_dir: &Path) {
    if !src_bin.is_dir() {
        return;
    }
    let _ = std::fs::create_dir_all(dst_dir);
    let Ok(entries) = std::fs::read_dir(src_bin) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_dll = path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"));
        if !is_dll {
            continue;
        }
        let Some(name) = path.file_name() else {
            continue;
        };
        let target = dst_dir.join(name);
        let needs_copy = match (std::fs::metadata(&path), std::fs::metadata(&target)) {
            (Ok(src_m), Ok(dst_m)) => {
                src_m.len() != dst_m.len() || src_m.modified().ok() > dst_m.modified().ok()
            }
            _ => true,
        };
        if needs_copy {
            let _ = std::fs::copy(&path, &target);
        }
    }
}

fn cmake_fwd(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn clean_cmake_path(path: PathBuf) -> PathBuf {
    let abs = path.canonicalize().unwrap_or(path);
    #[cfg(windows)]
    {
        if let Some(s) = abs.to_str()
            && let Some(stripped) = s.strip_prefix(r"\\?\")
        {
            return PathBuf::from(stripped);
        }
    }
    abs
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let root = clean_cmake_path(manifest.join("../.."));
    let cpp = root.join("cpp");

    let triplet = if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        "x64-windows"
    } else {
        "x64-linux"
    };
    let installed_root = std::env::var_os("VCPKG_INSTALLED_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("vcpkg_installed"));
    let vcpkg_dir_candidate = clean_cmake_path(installed_root.join(triplet));
    let vcpkg_dir = vcpkg_dir_candidate.is_dir().then_some(vcpkg_dir_candidate.as_path());

    let use_ffmpeg = feature_enabled("ffmpeg", vcpkg_dir, "avformat.lib", true);
    let use_ocio = feature_enabled("ocio", vcpkg_dir, "OpenColorIO.lib", true);
    let use_assimp = feature_enabled("assimp", vcpkg_dir, "assimp-vc143-mt.lib", true);
    let use_ozz = feature_enabled("ozz", vcpkg_dir, "ozz_animation.lib", true);

    // 1. CMake: static libs + headers into OUT_DIR. Always RelWithDebInfo + /MD
    //    so the CRT matches Rust's on MSVC (HR-05).
    let mut cfg = cmake::Config::new(&root);
    cfg.profile("RelWithDebInfo")
        .define("UMBRA_BUILD_FOR_CARGO", "ON")
        .define("BUILD_TESTING", "OFF")
        .define("UMBRA_WITH_FFMPEG", on_off(use_ffmpeg))
        .define("UMBRA_WITH_OCIO", on_off(use_ocio))
        .define("UMBRA_WITH_ASSIMP", on_off(use_assimp))
        .define("UMBRA_WITH_OZZ", on_off(use_ozz));
    if let Some(dir) = vcpkg_dir {
        cfg.define("CMAKE_PREFIX_PATH", cmake_fwd(dir))
            .define("CMAKE_MODULE_PATH", cmake_fwd(&dir.join("share/ffmpeg")))
            .define("CMAKE_MAP_IMPORTED_CONFIG_RELWITHDEBINFO", "RELEASE")
            .define("CMAKE_MAP_IMPORTED_CONFIG_MINSIZEREL", "RELEASE")
            .define("VCPKG_MANIFEST_INSTALL", "OFF")
            .define("VCPKG_INSTALLED_DIR", cmake_fwd(&installed_root));
    }
    let dst = cfg.build();

    println!("cargo:rustc-link-search=native={}", dst.join("lib").display());
    for lib in ["umbra_media_io", "umbra_color_ocio", "umbra_model_3d", "umbra_common"] {
        println!("cargo:rustc-link-lib=static={lib}");
    }

    if let Some(dir) = vcpkg_dir
        && (use_ffmpeg || use_ocio || use_assimp || use_ozz)
    {
        println!("cargo:rustc-link-search=native={}", dir.join("lib").display());
        println!("cargo:rustc-link-search=native={}", dir.join("bin").display());
        if use_ffmpeg {
            for lib in
                ["avformat", "avcodec", "avutil", "swscale", "swresample", "avfilter", "avdevice"]
            {
                println!("cargo:rustc-link-lib=dylib={lib}");
            }
        }
        if use_ocio {
            println!("cargo:rustc-link-lib=dylib=OpenColorIO");
        }
        if use_assimp {
            println!("cargo:rustc-link-lib=dylib=assimp-vc143-mt");
        }
        if use_ozz {
            println!("cargo:rustc-link-lib=dylib=ozz_animation");
            println!("cargo:rustc-link-lib=dylib=ozz_base");
            if dir.join("lib").join("ozz_animation_offline.lib").is_file() {
                println!("cargo:rustc-link-lib=dylib=ozz_animation_offline");
            }
        }

        // Stage runtime DLLs next to Cargo executables (`target/<profile>{,/deps}`).
        if let Some(out_dir) = std::env::var_os("OUT_DIR").map(PathBuf::from)
            && let Some(profile_dir) = out_dir
                .ancestors()
                .find(|p| p.file_name().is_some_and(|n| n == "build"))
                .and_then(|build_dir| build_dir.parent())
        {
            let bin_dir = dir.join("bin");
            copy_dlls_if_needed(&bin_dir, profile_dir);
            copy_dlls_if_needed(&bin_dir, &profile_dir.join("deps"));
        }
    }

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-lib=dxgi");
        println!("cargo:rustc-link-lib=d3d11");
        println!("cargo:rustc-link-lib=d3d12");
    }

    // 2. cxx bridge shim.
    cxx_build::bridge("src/lib.rs")
        .file(cpp.join("bridge/umbra_bridge.cc"))
        .include(&cpp)
        .include(cpp.join("bridge"))
        .include(dst.join("include"))
        .std("c++20")
        .flag_if_supported("/EHsc")
        .flag_if_supported("/utf-8")
        .flag_if_supported("/Zc:__cplusplus")
        .compile("umbra_ffi_bridge");

    println!("cargo:rerun-if-env-changed=UMBRA_FORCE_NO_NATIVE");
    println!("cargo:rerun-if-env-changed=VCPKG_INSTALLED_DIR");
    println!("cargo:rerun-if-changed=src/lib.rs");
    println!("cargo:rerun-if-changed={}", cpp.display());
    println!("cargo:rerun-if-changed={}", root.join("CMakeLists.txt").display());
}
