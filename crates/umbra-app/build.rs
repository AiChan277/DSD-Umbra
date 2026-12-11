//! Linker exports for hybrid laptops (`docs/ARCHITECTURE.md` §6.1.1 GV-7, TASKS M1-13):
//! NVIDIA Optimus (`NvOptimusEnablement`) and AMD Switchable Graphics
//! (`AmdPowerXpressRequestHighPerformance`).

fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        println!("cargo:rustc-link-arg-bin=umbra-app=/EXPORT:NvOptimusEnablement,DATA");
        println!(
            "cargo:rustc-link-arg-bin=umbra-app=/EXPORT:AmdPowerXpressRequestHighPerformance,DATA"
        );
    }
}
