//! DSD Umbra entry point.
//!
//! ```text
//! umbra-app [PROJECT.umbra]                         GUI shell (M1-09)
//! umbra-app --render-test SCENE.umbra --frame N --out OUT.png [--backend cpu-reference|gpu]
//! umbra-app --make-test-scene NAME --out SCENE.umbra
//! umbra-app --validate-shaders [--shaders DIR]
//! umbra-app --info
//! ```
//!
//! Exit codes (stable, used by `tools/ci.ps1` and the agent gates):
//! `0` success · `1` error · `2` usage error · `3` feature not available yet (see docs/STATUS.md).

mod render_ref;
mod scenes;

use clap::{Parser, ValueEnum};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Backend {
    /// CPU reference renderer (oracle for golden images).
    CpuReference,
    /// wgpu RGBA32F renderer (M1-07).
    Gpu,
}

#[derive(Debug, Parser)]
#[command(
    name = "umbra-app",
    version,
    about = "DSD Umbra — video editing, 2.5D compositing and color grading"
)]
struct Cli {
    /// Project to open in the GUI.
    project: Option<PathBuf>,

    /// Headless: render one frame of a project/scene to an image and exit.
    #[arg(long, value_name = "SCENE")]
    render_test: Option<PathBuf>,
    #[arg(long, default_value_t = 0)]
    frame: i64,
    #[arg(long, value_name = "PNG")]
    out: Option<PathBuf>,
    #[arg(long, value_enum, default_value_t = Backend::CpuReference)]
    backend: Backend,

    /// Write one of the built-in deterministic test scenes (see `scenes.rs`).
    #[arg(long, value_name = "NAME")]
    make_test_scene: Option<String>,

    /// Validate every WGSL shader with naga and exit.
    #[arg(long)]
    validate_shaders: bool,
    #[arg(long, value_name = "DIR", default_value = "shaders")]
    shaders: PathBuf,

    /// Print versions and native backend capabilities.
    #[arg(long)]
    info: bool,
}

const EXIT_UNSUPPORTED: u8 = 3;

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_target(false)
        .init();
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    if cli.info {
        print_info();
        return Ok(ExitCode::SUCCESS);
    }
    if cli.validate_shaders {
        return validate_shaders(&cli.shaders);
    }
    if let Some(name) = cli.make_test_scene {
        let out = cli.out.ok_or_else(|| anyhow::anyhow!("--make-test-scene requires --out"))?;
        let project = scenes::build(&name)?;
        umbra_core::io::save(&project, &out)?;
        println!("wrote {}", out.display());
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(scene) = cli.render_test {
        let out = cli.out.ok_or_else(|| anyhow::anyhow!("--render-test requires --out"))?;
        return match cli.backend {
            Backend::CpuReference => {
                let project = umbra_core::io::load(&scene)?;
                match render_ref::render_frame(&project, cli.frame) {
                    Ok(img) => {
                        img.save(&out)?;
                        println!(
                            "rendered frame {} of {} -> {}",
                            cli.frame,
                            scene.display(),
                            out.display()
                        );
                        Ok(ExitCode::SUCCESS)
                    }
                    Err(render_ref::RenderError::Unsupported(what)) => {
                        eprintln!("unsupported by cpu-reference renderer: {what}");
                        Ok(ExitCode::from(EXIT_UNSUPPORTED))
                    }
                    Err(e) => Err(e.into()),
                }
            }
            Backend::Gpu => {
                eprintln!(
                    "gpu backend not available yet (TASKS.md M1-07); use --backend cpu-reference"
                );
                Ok(ExitCode::from(EXIT_UNSUPPORTED))
            }
        };
    }
    eprintln!(
        "GUI shell not available yet (TASKS.md M1-09). Headless commands: --render-test, --info, --validate-shaders"
    );
    Ok(ExitCode::from(EXIT_UNSUPPORTED))
}

fn print_info() {
    println!("DSD Umbra {}", env!("CARGO_PKG_VERSION"));
    println!("project format v{}", umbra_core::PROJECT_FORMAT_VERSION);
    let m = umbra_ffi::media_backend_info();
    println!(
        "media: ffmpeg={} {} hw_decoders=[{}] hw_encoders=[{}]",
        m.ffmpeg_enabled,
        m.ffmpeg_version,
        m.hw_decoders.join(", "),
        m.hw_encoders.join(", ")
    );
    let c = umbra_ffi::color_backend_info();
    println!("color: ocio={} {} {}", c.ocio_enabled, c.ocio_version, c.message);
    let d = umbra_ffi::model3d_backend_info();
    println!("model3d: assimp={} ozz={}", d.assimp_enabled, d.ozz_enabled);
    println!("pipeline format: {}", umbra_gpu::PIPELINE_FORMAT_NAME);
    let pages: Vec<&str> = umbra_ui::pages::Page::ALL.iter().map(|p| p.title()).collect();
    println!("pages: {}", pages.join(" | "));
}

fn validate_shaders(dir: &std::path::Path) -> anyhow::Result<ExitCode> {
    let files = umbra_gpu::shader_lib::collect_wgsl(dir)?;
    let mut failed = 0usize;
    let mut ok = 0usize;
    for f in &files {
        if umbra_gpu::shader_lib::is_library(dir, f) {
            continue;
        }
        let mut src = umbra_gpu::shader_lib::preprocess(dir, f)?;
        if f.components().any(|c| c.as_os_str() == "user_fx_examples") {
            match umbra_gpu::user_fx::parse(&src) {
                Ok(m) => src = format!("{}{}", umbra_gpu::user_fx::uniform_struct(&m), src),
                Err(e) => {
                    eprintln!("FAIL {}: {e}", f.display());
                    failed += 1;
                    continue;
                }
            }
        }
        match umbra_gpu::shader_lib::validate(f, &src) {
            Ok(_) => {
                println!("ok   {}", f.display());
                ok += 1;
            }
            Err(e) => {
                eprintln!("FAIL {e}");
                failed += 1;
            }
        }
    }
    println!("{ok} passed, {failed} failed");
    Ok(if failed == 0 && ok > 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
