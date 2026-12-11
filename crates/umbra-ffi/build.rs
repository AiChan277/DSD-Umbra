//! Builds the native C++20 libraries with CMake, then compiles the cxx bridge
//! shim against them (ARCHITECTURE §4.2).

use std::path::PathBuf;

fn on_off(feature: &str) -> &'static str {
    if std::env::var_os(format!("CARGO_FEATURE_{}", feature.to_uppercase())).is_some() {
        "ON"
    } else {
        "OFF"
    }
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let root = manifest.join("../..");
    let cpp = root.join("cpp");

    // 1. CMake: static libs + headers into OUT_DIR. Always RelWithDebInfo + /MD
    //    so the CRT matches Rust's on MSVC (HR-05).
    let dst = cmake::Config::new(&root)
        .profile("RelWithDebInfo")
        .define("UMBRA_BUILD_FOR_CARGO", "ON")
        .define("BUILD_TESTING", "OFF")
        .define("UMBRA_WITH_FFMPEG", on_off("ffmpeg"))
        .define("UMBRA_WITH_OCIO", on_off("ocio"))
        .define("UMBRA_WITH_ASSIMP", on_off("assimp"))
        .define("UMBRA_WITH_OZZ", on_off("ozz"))
        .build();
    println!("cargo:rustc-link-search=native={}", dst.join("lib").display());
    for lib in ["umbra_media_io", "umbra_color_ocio", "umbra_model_3d", "umbra_common"] {
        println!("cargo:rustc-link-lib=static={lib}");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-lib=dxgi");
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

    println!("cargo:rerun-if-changed=src/lib.rs");
    println!("cargo:rerun-if-changed={}", cpp.display());
    println!("cargo:rerun-if-changed={}", root.join("CMakeLists.txt").display());
}
