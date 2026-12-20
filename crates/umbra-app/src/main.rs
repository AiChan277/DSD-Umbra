//! DSD Umbra entry point.
//!
//! ```text
//! umbra-app [PROJECT.umbra]                         GUI shell (M1-09)
//! umbra-app --render-test SCENE.umbra --frame N --out OUT.png [--backend cpu-reference|gpu]
//! umbra-app --make-test-scene NAME --out SCENE.umbra
//! umbra-app --validate-shaders [--shaders DIR]
//! umbra-app --info
//! umbra-app --av-sync-test [--seconds 60]           VG-EDT-003 (M3-10)
//! ```
//!
//! Exit codes (stable, used by `tools/ci.ps1` and the agent gates):
//! `0` success · `1` error · `2` usage error · `3` feature not available yet (see docs/STATUS.md).

mod audio_out;
mod blend;
mod color_graph_gpu;
mod gui;
mod hardware;
mod layers;
mod mem_report;
mod render_gpu;
mod render_ref;
mod scenes;
mod scopes_gpu;
mod text;
mod transitions;

use clap::{Parser, ValueEnum};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use umbra_gpu::device::{AdapterSelector, GpuBackend, GpuConfig, enumerate_adapters};
use umbra_ui::hardware::{format_bytes, format_usage_bytes};

/// Export hybrid-laptop discrete-GPU preference symbols (`GV-7`, M1-13).
#[cfg(target_os = "windows")]
#[used]
#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static NvOptimusEnablement: u32 = 1;

/// Export AMD Switchable Graphics high-performance preference (`GV-7`, M1-13).
#[cfg(target_os = "windows")]
#[used]
#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static AmdPowerXpressRequestHighPerformance: i32 = 1;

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
    /// GPU backend when `--backend gpu` is used (auto, dx12, vulkan, metal).
    #[arg(long, value_name = "NAME")]
    gpu_backend: Option<String>,
    /// GPU adapter selector (auto, warp, index, or name substring).
    #[arg(long, value_name = "SELECTOR")]
    gpu_adapter: Option<String>,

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
    /// Include per-adapter hardware video codec probe matrix (`--info --codecs`).
    #[arg(long)]
    codecs: bool,
    /// Emit `--info --codecs` matrix as machine-readable JSON (`VG-HW-001`).
    #[arg(long)]
    json: bool,

    /// Probe a media container/sequence via FFmpeg and print JSON (`EMAD 7`, M2-01).
    #[arg(long, value_name = "FILE")]
    probe: Option<PathBuf>,

    /// Run automated GUI smoke test (all 6 pages, tear-off Scopes OS window, re-dock, exit 0).
    #[arg(long)]
    gui_smoke: bool,
    /// Hide OS window while running GUI / smoke verification (offscreen-capable).
    #[arg(long)]
    offscreen: bool,
    /// Workspace preset id or path stem to open with (e.g. umbra-default, dual-monitor-grading).
    #[arg(long, default_value = "umbra-default")]
    workspace: String,
    /// Theme id override (e.g. umbra-dark, umbra-dark-compact); defaults to the workspace preset's theme.
    #[arg(long)]
    theme: Option<String>,
    /// Keymap preset id (davinci, premiere, blender). Overrides workspace preset keymap.
    #[arg(long)]
    keymap: Option<String>,
    /// Optional user keymap overlay TOML path (defaults to `<data>/keymap.toml` in GUI mode).
    #[arg(long, value_name = "PATH")]
    keymap_overlay: Option<PathBuf>,
    /// Optional window dimensions `WIDTHxHEIGHT` (physical pixels when `--offscreen` or given explicitly).
    #[arg(long, value_name = "WxH")]
    window_size: Option<String>,
    /// Draw a 10 000-clip timeline during `--gui-smoke` and check the 2 ms CPU budget (M3-03).
    #[arg(long)]
    bench_timeline: bool,
    /// Run a Rhai script through the GUI command dispatcher at the end of `--gui-smoke`
    /// (EMAD 12.5, M3 gate 5).
    #[arg(long, value_name = "FILE", requires = "gui_smoke")]
    script: Option<PathBuf>,
    /// Save PNG captures of each visited page during `--gui-smoke` (layout PAR).
    #[arg(long, value_name = "DIR")]
    screenshot_dir: Option<PathBuf>,
    /// Simulate GPU device loss after N rendered frames to verify recovery (`GV-9`, M1-13).
    #[arg(long, value_name = "FRAMES")]
    debug_lose_device_after: Option<u32>,

    /// Benchmark hardware/compute decode + upload + RGBA32F conversion on a media file (`M2-13`).
    #[arg(long, value_name = "FILE")]
    decode_bench: Option<PathBuf>,
    /// Measure A/V sync on the audio output (VG-EDT-003, M3-10) for `--seconds`.
    #[arg(long)]
    av_sync_test: bool,
    /// Benchmark all five GPU video scopes at 1080p 60 Hz (`VG-CLR-008`, M4-10) for `--seconds`.
    #[arg(long)]
    scope_bench: bool,
    /// Benchmark real-time 1080p 24p playback of a Stage timeline scene (M6 gate row 4).
    #[arg(long, value_name = "SCENE")]
    playback_bench: Option<PathBuf>,
    /// Duration in seconds for `--decode-bench`, `--av-sync-test`, and `--scope-bench`.
    #[arg(long, default_value_t = 5.0)]
    seconds: f64,

    /// Print per-pool GPU memory, process RAM and OS video memory (`ME-10`, `VG-MEM-001`). Alone:
    /// idle report; with `--decode-bench`: after the run, checked against the ARCH 9.5 targets.
    #[arg(long)]
    mem_report: bool,
    /// Run every render graph in N vertical tiles (`ME-4`, `VG-MEM-002`).
    #[arg(long, value_name = "N")]
    debug_force_tiles: Option<u32>,

    /// Headless Deliver render (`EMAD 6.6`, M7-15): project path.
    #[arg(long, value_name = "PROJECT")]
    render: Option<PathBuf>,
    /// Timeline name for `--render`.
    #[arg(long, value_name = "NAME")]
    timeline: Option<String>,
    /// Render preset id (e.g. `prores-422-hq`, `youtube-1080p`) for `--render`.
    #[arg(long, value_name = "PRESET")]
    preset: Option<String>,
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

fn resolve_shaders_dir(requested: &Path) -> anyhow::Result<PathBuf> {
    if requested.is_dir() {
        return Ok(requested.to_path_buf());
    }
    if requested == Path::new("shaders") {
        let mut candidates = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            for anc in exe.ancestors().skip(1) {
                candidates.push(anc.join("shaders"));
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            for anc in cwd.ancestors().skip(1) {
                candidates.push(anc.join("shaders"));
            }
        }
        candidates.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders"));
        for c in candidates {
            if c.join("common/bindings.wgsl").is_file() {
                return Ok(c);
            }
        }
    }
    anyhow::bail!("shaders directory not found: {}", requested.display())
}

fn build_gpu_config(cli: &Cli) -> anyhow::Result<GpuConfig> {
    let mut cfg = GpuConfig::from_env()?;
    if let Some(ref b) = cli.gpu_backend {
        cfg.backend = b.parse::<GpuBackend>().map_err(|e| anyhow::anyhow!(e))?;
    }
    if let Some(ref a) = cli.gpu_adapter {
        cfg.selector = AdapterSelector::parse(a);
    }
    Ok(cfg)
}

fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    if let Some(n) = cli.debug_force_tiles {
        umbra_gpu::graph::set_debug_force_tiles(n);
    }
    if cli.info {
        if cli.codecs {
            return run_info_codecs(cli.json);
        }
        print_info();
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(ref media_path) = cli.probe {
        return run_probe(media_path);
    }
    if let Some(ref bench_path) = cli.decode_bench {
        let shaders_dir = resolve_shaders_dir(&cli.shaders)?;
        let gpu_cfg = build_gpu_config(&cli)?;
        return run_decode_bench(
            bench_path,
            cli.seconds,
            &gpu_cfg,
            shaders_dir,
            cli.mem_report,
            cli.json,
        );
    }
    if cli.mem_report && cli.render_test.is_none() {
        let shaders_dir = resolve_shaders_dir(&cli.shaders)?;
        let gpu_cfg = build_gpu_config(&cli)?;
        return run_idle_mem_report(&gpu_cfg, shaders_dir, cli.json);
    }
    if cli.av_sync_test {
        return audio_out::av_sync_test(cli.seconds.max(1.0) as u32);
    }
    if cli.scope_bench {
        let shaders_dir = resolve_shaders_dir(&cli.shaders)?;
        let gpu_cfg = build_gpu_config(&cli)?;
        let report =
            scopes_gpu::run_scope_bench(cli.seconds.max(1.0) as u64, &gpu_cfg, &shaders_dir)?;
        let budget_ms = if report.is_integrated { 4.0 } else { 2.0 };
        println!(
            "scope-bench: adapter=\"{}\" backend={} integrated={} frames={} p50_ms={:.3} p95_ms={:.3} max_ms={:.3} budget_ms={:.1} timestamp_query={}",
            report.adapter,
            report.backend,
            report.is_integrated,
            report.frames,
            report.p50_ms,
            report.p95_ms,
            report.max_ms,
            budget_ms,
            report.used_timestamp_query
        );
        return if report.p95_ms <= budget_ms {
            Ok(ExitCode::SUCCESS)
        } else {
            eprintln!(
                "scope-bench FAIL: p95_ms={:.3} exceeds {budget_ms:.1} ms (VG-CLR-008 / ADR-0012)",
                report.p95_ms
            );
            Ok(ExitCode::FAILURE)
        };
    }
    if let Some(ref scene_path) = cli.playback_bench {
        let shaders_dir = resolve_shaders_dir(&cli.shaders)?;
        let gpu_cfg = build_gpu_config(&cli)?;
        let file = umbra_core::io::load(scene_path)?;
        let base_dir = scene_path.parent().unwrap_or_else(|| Path::new("."));
        let mut renderer = render_gpu::GpuRenderer::new(&gpu_cfg, shaders_dir)?;
        // Warm ShaderCache pipelines once before timing steady-state 24 fps playback.
        renderer.render_frame_gpu_only(&file, 0, Some(base_dir))?;
        let target_frames = (cli.seconds.max(1.0) * 24.0).round() as usize;
        let budget_ms = 1000.0 / 24.0;
        let mut times = Vec::with_capacity(target_frames);
        let mut dropped = 0usize;
        for f in 0..target_frames {
            let t0 = std::time::Instant::now();
            renderer.render_frame_gpu_only(&file, f as i64, Some(base_dir))?;
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            if ms > budget_ms {
                dropped += 1;
            }
            times.push(ms);
        }
        times.sort_by(f64::total_cmp);
        let n = times.len().max(1);
        let p50 = times[n / 2];
        let p95 = times[(n * 95) / 100];
        let max_ms = times[n - 1];
        println!(
            "playback-bench: frames={} dropped={} budget_ms={:.3} p50_ms={:.3} p95_ms={:.3} max_ms={:.3}",
            times.len(),
            dropped,
            budget_ms,
            p50,
            p95,
            max_ms
        );
        return if dropped > 0 {
            eprintln!("playback-bench FAIL: {dropped} dropped frames (budget {budget_ms:.3} ms)");
            Ok(ExitCode::FAILURE)
        } else {
            Ok(ExitCode::SUCCESS)
        };
    }
    if cli.validate_shaders {
        let shaders_dir = resolve_shaders_dir(&cli.shaders)?;
        return validate_shaders(&shaders_dir);
    }
    if let Some(name) = cli.make_test_scene {
        let out = cli.out.ok_or_else(|| anyhow::anyhow!("--make-test-scene requires --out"))?;
        let project = scenes::build(&name)?;
        umbra_core::io::save(&project, &out)?;
        println!("wrote {}", out.display());
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(ref project_path) = cli.render {
        let out = cli.out.as_ref().ok_or_else(|| anyhow::anyhow!("--render requires --out"))?;
        let preset_id = cli.preset.as_deref().unwrap_or("prores-422-hq");
        let tl_name = cli.timeline.as_deref();
        return run_headless_deliver(project_path, tl_name, preset_id, out, &cli);
    }
    if let Some(ref scene) = cli.render_test {
        let out =
            cli.out.as_ref().ok_or_else(|| anyhow::anyhow!("--render-test requires --out"))?;
        let project = umbra_core::io::load(scene)?;
        let base_dir = scene.parent();
        let render_result = match cli.backend {
            Backend::CpuReference => render_ref::render_frame(&project, cli.frame, base_dir),
            Backend::Gpu => {
                let shaders_dir = resolve_shaders_dir(&cli.shaders)?;
                let gpu_cfg = build_gpu_config(&cli)?;
                let mut renderer = render_gpu::GpuRenderer::new(&gpu_cfg, shaders_dir)?;
                tracing::debug!(
                    adapter = %renderer.gpu().info().name,
                    pool_budget_bytes = renderer.pool_budget_bytes(),
                    "initialized headless GPU renderer"
                );
                if let Some(after) = cli.debug_lose_device_after {
                    for _ in 0..after {
                        let _ = renderer.render_frame(&project, cli.frame, base_dir)?;
                    }
                    renderer
                        .simulate_device_loss("simulated device loss (--debug-lose-device-after)");
                }
                if let Some(n) = cli.debug_force_tiles {
                    renderer.set_forced_tiles(n);
                }
                let frame = renderer.render_frame(&project, cli.frame, base_dir);
                if frame.is_ok() && cli.debug_force_tiles.is_some() {
                    println!("tiles: {}", renderer.last_tile_count());
                }
                if frame.is_ok() {
                    tracing::debug!(
                        frames_copied_cpu = renderer.frames_copied_cpu(),
                        "rendered GPU frame"
                    );
                }
                if frame.is_ok() && renderer.recovery_count() > 0 {
                    println!(
                        "device-loss: recovered={} after_frames={:?} next_frame=ok",
                        renderer.recovery_count(),
                        cli.debug_lose_device_after.unwrap_or(0)
                    );
                }
                frame
            }
        };
        return match render_result {
            Ok(img) => {
                img.save(out)?;
                println!(
                    "rendered frame {} of {} -> {}",
                    cli.frame,
                    scene.display(),
                    out.display()
                );
                Ok(ExitCode::SUCCESS)
            }
            Err(render_ref::RenderError::Unsupported(what)) => {
                let label = match cli.backend {
                    Backend::CpuReference => "cpu-reference",
                    Backend::Gpu => "gpu",
                };
                eprintln!("unsupported by {label} renderer: {what}");
                Ok(ExitCode::from(EXIT_UNSUPPORTED))
            }
            Err(e) => Err(e.into()),
        };
    }
    let gpu_cfg = build_gpu_config(&cli)?;
    let (window_size, physical_size) = if let Some(ref sz) = cli.window_size {
        (parse_window_size(sz)?, true)
    } else if cli.screenshot_dir.is_some() {
        ([1920, 1080], true)
    } else {
        ([1280, 720], false)
    };
    let options = gui::GuiOptions {
        gpu_config: gpu_cfg,
        project_path: cli.project,
        theme_id: cli.theme,
        workspace_id: cli.workspace,
        keymap_id: cli.keymap,
        keymap_overlay: cli.keymap_overlay,
        smoke: cli.gui_smoke,
        offscreen: cli.offscreen,
        screenshot_dir: cli.screenshot_dir,
        bench_timeline: cli.bench_timeline,
        script: cli.script,
        window_size,
        physical_size,
        lose_device_after: cli.debug_lose_device_after,
        ..Default::default()
    };
    if let Some(report) = gui::run_gui(options)? {
        let pages: Vec<&str> = report.pages_visited.iter().map(|p| p.title()).collect();
        let shift6 = report.shortcut_shift_6_page.map_or("none", |p| p.title());
        let ws_rt = if report.workspace_roundtrip { "ok" } else { "fail" };
        let v_pick = if report.viewer_pick_ok { "ok" } else { "fail" };
        let post_loss = match report.post_loss_golden_ok {
            Some(true) => "ok",
            Some(false) => "fail",
            None => "n/a",
        };
        let target_str =
            report.idle_target_ms.map_or_else(|| "n/a".to_owned(), |t| format!("{t:.1}"));
        println!(
            "gui-smoke: adapter=\"{}\" backend={} pages_visited={} ({}) workspace_roundtrip={} viewer_pick={} ({}) monitors={} missing_monitor_fallback={} tear_off_os_windows={} redocked_os_windows={} shortcut_shift_6={} recoveries={} dxgi_watcher={} post_loss_golden={} idle_frames={} p50_ms={:.3} p95_ms={:.3} max_ms={:.3} target_ms={}",
            report.adapter_name,
            report.backend,
            report.pages_visited.len(),
            pages.join(", "),
            ws_rt,
            v_pick,
            report.viewer_pick_summary,
            report.monitors,
            report.missing_monitor_fallback,
            report.tear_off_os_windows,
            report.redocked_os_windows,
            shift6,
            report.device_loss_recoveries,
            report.budget_watcher_registered,
            post_loss,
            report.idle_frames,
            report.idle_p50_ms,
            report.idle_p95_ms,
            report.idle_max_ms,
            target_str
        );
        if let Some(lines) = &report.script_output {
            for line in lines {
                println!("script: {line}");
            }
        }
        if let Some(ms) = report.timeline_bench_max_ms {
            println!(
                "timeline-bench: clips={} max_ms={ms:.3} target_ms={:.1}",
                gui::BENCH_TIMELINE_CLIPS,
                gui::BENCH_TIMELINE_TARGET_MS
            );
            anyhow::ensure!(
                ms <= gui::BENCH_TIMELINE_TARGET_MS,
                "timeline draw {ms:.3} ms exceeds {:.1} ms",
                gui::BENCH_TIMELINE_TARGET_MS
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn parse_window_size(s: &str) -> anyhow::Result<[u32; 2]> {
    let parts: Vec<&str> = s.split(['x', 'X']).collect();
    if parts.len() != 2 {
        anyhow::bail!("--window-size must be WIDTHxHEIGHT, got '{s}'");
    }
    let w: u32 = parts[0].trim().parse()?;
    let h: u32 = parts[1].trim().parse()?;
    if w < 320 || h < 240 {
        anyhow::bail!("--window-size must be at least 320x240");
    }
    Ok([w, h])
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
    if !m.ffmpeg_configure.is_empty() {
        println!("ffmpeg configure: {}", m.ffmpeg_configure);
    }
    let c = umbra_ffi::color_backend_info();
    println!("color: ocio={} {} {}", c.ocio_enabled, c.ocio_version, c.message);
    let d = umbra_ffi::model3d_backend_info();
    println!("model3d: assimp={} ozz={}", d.assimp_enabled, d.ozz_enabled);
    println!("pipeline format: {}", umbra_gpu::PIPELINE_FORMAT_NAME);
    let pages: Vec<&str> = umbra_ui::pages::Page::ALL.iter().map(|p| p.title()).collect();
    println!("pages: {}", pages.join(" | "));
    let adapters = enumerate_adapters(GpuBackend::Auto);
    println!("gpu adapters ({}):", adapters.len());
    for a in &adapters {
        let (dxgi, _, budgets) = hardware::query_adapter_memory(a);
        let budget_str = if dxgi.found {
            format!(
                "local_budget={} local_usage={} dedicated={} shared={} non_local_budget={} graph_pool={} policy={}",
                format_bytes(dxgi.local.budget_bytes),
                format_usage_bytes(dxgi.local.current_usage_bytes, dxgi.local.queried),
                format_bytes(dxgi.dedicated_vram_bytes),
                format_bytes(dxgi.shared_sys_bytes),
                format_bytes(dxgi.non_local.budget_bytes),
                format_bytes(budgets.render_graph_bytes),
                if budgets.integrated_shared { "integrated-shared" } else { "discrete-vram" }
            )
        } else {
            format!(
                "os_budget={} graph_pool={} policy={}",
                format_bytes(budgets.os_budget_bytes),
                format_bytes(budgets.render_graph_bytes),
                if budgets.integrated_shared { "integrated-shared" } else { "discrete-vram" }
            )
        };
        println!(
            "  [{}] \"{}\" vendor={} (0x{:04X}) device=0x{:04X} backend={:?} type={:?} driver=\"{}\" driver_info=\"{}\" limits={{max_tex_2d={}, max_tex_3d={}, max_buf={}, max_storage_buf={}, max_wg_storage={}, max_wg_invocations={}, max_bind_groups={}}} features={{ts_query={}, f32_filter={}, norm16={}}} memory={{{}}}",
            a.index,
            a.name,
            a.vendor_name,
            a.vendor,
            a.device,
            a.backend,
            a.device_type,
            a.driver,
            a.driver_info,
            a.limits.max_texture_dimension_2d,
            a.limits.max_texture_dimension_3d,
            format_bytes(a.limits.max_buffer_size),
            format_bytes(a.limits.max_storage_buffer_binding_size),
            a.limits.max_compute_workgroup_storage_size,
            a.limits.max_compute_invocations_per_workgroup,
            a.limits.max_bind_groups,
            a.supports_timestamp_query,
            a.supports_float32_filterable,
            a.supports_16bit_norm,
            budget_str,
        );
    }
}

fn run_info_codecs(json_output: bool) -> anyhow::Result<ExitCode> {
    match umbra_app::codec_matrix::probe_all_adapters_with_cache(None) {
        Ok(report) => {
            if json_output {
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(ExitCode::SUCCESS);
            }
            print_info();
            println!("codec probe cache: {}", report.cache_dir);
            for adapter in &report.adapters {
                println!(
                    "\nadapter [{}] \"{}\" ({}, driver=\"{}\", cache={})",
                    adapter.adapter_index,
                    adapter.name,
                    adapter.backend,
                    adapter.driver,
                    if adapter.cached { "hit" } else { "fresh" }
                );
                for entry in &adapter.entries {
                    let dec = if entry.decode_supported {
                        format!(
                            "{} ({}x{})",
                            entry.decode_backend, entry.decode_max_width, entry.decode_max_height
                        )
                    } else {
                        "none".to_owned()
                    };
                    let enc = if entry.encode_supported {
                        format!(
                            "{} ({}x{})",
                            entry.encode_backend, entry.encode_max_width, entry.encode_max_height
                        )
                    } else {
                        "none".to_owned()
                    };
                    let lim = if entry.session_limit == 0 {
                        "0".to_owned()
                    } else if entry.session_limit_open_ended {
                        format!("{}+", entry.session_limit)
                    } else {
                        entry.session_limit.to_string()
                    };
                    let surfaces = if entry.zero_copy_surface_types.is_empty() {
                        "-".to_owned()
                    } else {
                        entry.zero_copy_surface_types.join(",")
                    };
                    println!(
                        "  - {:<34} dec={:<24} enc={:<28} sessions={:<4} surfaces=[{}] {}",
                        entry.label, dec, enc, lim, surfaces, entry.notes
                    );
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(umbra_app::codec_matrix::CodecProbeError::Unsupported(msg)) => {
            eprintln!("unsupported by media backend: {msg}");
            Ok(ExitCode::from(EXIT_UNSUPPORTED))
        }
        Err(umbra_app::codec_matrix::CodecProbeError::Failed(msg)) => {
            anyhow::bail!("hardware codec probe failed: {msg}")
        }
    }
}

fn run_probe(path: &Path) -> anyhow::Result<ExitCode> {
    #[derive(serde::Serialize)]
    struct ProbeJson {
        path: String,
        ffmpeg_version: String,
        width: u32,
        height: u32,
        fps_num: i64,
        fps_den: i64,
        duration_frames: i64,
        vfr: bool,
        codec: String,
        profile: String,
        profile_fourcc: String,
        pixel_format: String,
        bit_depth: u8,
        audio_channels: u16,
        audio_sample_rate: u32,
        audio_duration_samples: u64,
        color_range: String,
        color_primaries: String,
        color_transfer: String,
        color_matrix: String,
        has_mastering_display: bool,
        hdr_max_luminance: f64,
        hdr_min_luminance: f64,
        hdr_max_cll: u32,
        hdr_max_fall: u32,
        start_timecode: String,
        start_timecode_frame: i64,
    }

    let path_str = path.to_string_lossy();
    match umbra_ffi::probe_media(&path_str) {
        Ok(p) => {
            let m = umbra_ffi::media_backend_info();
            let out = ProbeJson {
                path: path_str.into_owned(),
                ffmpeg_version: m.ffmpeg_version,
                width: p.width,
                height: p.height,
                fps_num: p.fps_num,
                fps_den: p.fps_den,
                duration_frames: p.duration_frames,
                vfr: p.vfr,
                codec: p.codec,
                profile: p.profile,
                profile_fourcc: p.profile_fourcc,
                pixel_format: p.pixel_format,
                bit_depth: p.bit_depth,
                audio_channels: p.audio_channels,
                audio_sample_rate: p.audio_sample_rate,
                audio_duration_samples: p.audio_duration_samples,
                color_range: p.color_range,
                color_primaries: p.color_primaries,
                color_transfer: p.color_transfer,
                color_matrix: p.color_matrix,
                has_mastering_display: p.has_mastering_display,
                hdr_max_luminance: p.hdr_max_luminance,
                hdr_min_luminance: p.hdr_min_luminance,
                hdr_max_cll: p.hdr_max_cll,
                hdr_max_fall: p.hdr_max_fall,
                start_timecode: p.start_timecode,
                start_timecode_frame: p.start_timecode_frame,
            };
            println!("{}", serde_json::to_string_pretty(&out)?);
            Ok(ExitCode::SUCCESS)
        }
        Err(umbra_ffi::FfiError::Native { status: umbra_ffi::Status::Unsupported, message }) => {
            eprintln!("unsupported by media backend: {message}");
            Ok(ExitCode::from(EXIT_UNSUPPORTED))
        }
        Err(e) => Err(e.into()),
    }
}

/// `--mem-report` alone: the idle footprint of a renderer with an empty project (ARCH 9.5).
fn run_idle_mem_report(
    gpu_cfg: &GpuConfig,
    shaders_root: PathBuf,
    json: bool,
) -> anyhow::Result<ExitCode> {
    let renderer = render_gpu::GpuRenderer::new(gpu_cfg, shaders_root)?;
    let snap = mem_report::MemSnapshot::capture(renderer.gpu());
    print_mem_report(&snap, mem_report::MemTarget::Idle, json)
}

/// Print `snap` and its ARCH 9.5 target line; failure exit code when the target is exceeded.
fn print_mem_report(
    snap: &mem_report::MemSnapshot,
    target: mem_report::MemTarget,
    json: bool,
) -> anyhow::Result<ExitCode> {
    let verdict = snap.check_target(target);
    if json {
        let mut v = snap.to_json();
        v["target"] = serde_json::json!(target.name());
        v["target_ok"] = serde_json::json!(verdict.is_ok());
        println!("{}", serde_json::to_string_pretty(&v)?);
    } else {
        print!("{}", snap.to_text());
    }
    match verdict {
        Ok(()) => {
            println!("mem-target: {} ok", target.name());
            Ok(ExitCode::SUCCESS)
        }
        Err(e) => {
            println!("mem-target: {} FAIL ({e})", target.name());
            Ok(ExitCode::FAILURE)
        }
    }
}

fn run_decode_bench(
    path: &Path,
    seconds: f64,
    gpu_cfg: &GpuConfig,
    shaders_root: PathBuf,
    mem_report: bool,
    json: bool,
) -> anyhow::Result<ExitCode> {
    use std::time::{Duration, Instant};
    use umbra_app::codec::dnx as dnx_codec;
    use umbra_app::codec::gpu_codec::GpuCodecContext;
    use umbra_app::codec::prores as prores_codec;
    use umbra_app::media_color::{
        WorkingColorTarget, create_shared_hw_device, describe_decoded_frame,
        enqueue_codec_planes_to_working_rgb, enqueue_gpu_frame_to_working_rgb,
    };
    use umbra_color::gamut;
    use umbra_color::ycbcr::InputTransfer;
    use umbra_ffi::{
        DecodeOptions as FfiDecodeOptions, DecodePreference, EncodedPacketReader, FfiError,
        MediaReader, Status, probe_media,
    };
    use umbra_gpu::device::GpuDevice;
    use umbra_gpu::graph::RenderGraph;
    use umbra_gpu::pool::TexturePool;
    use umbra_gpu::shader_cache::ShaderCache;
    use umbra_gpu::wgpu;

    let path_str = path.to_string_lossy().into_owned();
    let probe = match probe_media(&path_str) {
        Ok(p) => p,
        Err(FfiError::Native { status: Status::Unsupported, message }) => {
            eprintln!("unsupported by media backend: {message}");
            return Ok(ExitCode::from(EXIT_UNSUPPORTED));
        }
        Err(e) => return Err(e.into()),
    };

    let gpu = GpuDevice::new(gpu_cfg)?;
    let (_, _, budgets) = hardware::query_adapter_memory(gpu.info());
    gpu.ledger().apply_budgets(&budgets);
    let mut pool = TexturePool::new(budgets.render_graph_bytes);
    let mut shaders = ShaderCache::new(shaders_root);
    let target = WorkingColorTarget {
        dst_primaries: Some(&gamut::REC709),
        out_transfer: InputTransfer::Linear,
        ref_white_nits: 100.0,
    };
    let duration = Duration::from_secs_f64(seconds.max(0.25));
    let mut frames_done = 0u64;
    let mut frames_copied_cpu = 0u64;

    let codec_lc = probe.codec.to_ascii_lowercase();
    let clip_fps = if probe.fps_num > 0 && probe.fps_den > 0 {
        (probe.fps_num as f64) / (probe.fps_den as f64)
    } else {
        24.0
    };
    let frame_dt_s = 1.0 / clip_fps.max(1e-3);
    let mut dropped_frames = 0u64;
    let started: Instant;
    // Taken at the end of the run while the reader, pool and pipelines are alive.
    let mut mem_snap: Option<mem_report::MemSnapshot> = None;
    if codec_lc == "prores" || codec_lc == "dnxhd" {
        let mut pkt_reader = EncodedPacketReader::open(&path_str)?;
        let mut ctx = GpuCodecContext::new();
        let prores_opts = prores_codec::DecodeOptions::default();
        let dnx_opts = dnx_codec::DecodeOptions::default();

        // Warm up pipelines + shader compilation cleanly before timing loop.
        let warm_pkt = pkt_reader.read_next_packet()?;
        if !warm_pkt.eof && !warm_pkt.data.is_empty() {
            pool.begin_frame();
            let decoded = if codec_lc == "prores" {
                ctx.decode_prores_to_gpu_planes(
                    &gpu,
                    &mut pool,
                    &mut shaders,
                    &warm_pkt.data,
                    &prores_opts,
                )
            } else {
                ctx.decode_dnx_to_gpu_planes(
                    &gpu,
                    &mut pool,
                    &mut shaders,
                    &warm_pkt.data,
                    &dnx_opts,
                )
            }
            .map_err(|e| anyhow::anyhow!(e))?;
            let mut graph = RenderGraph::new();
            let out_id =
                enqueue_codec_planes_to_working_rgb(&mut graph, &decoded, &probe, &target)?;
            let _ = graph.execute(&gpu, &mut pool, &mut shaders, out_id)?;
            pool.end_frame();
            let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
        }
        pkt_reader.rewind()?;

        let mut in_flight = FramesInFlight::new();
        started = Instant::now();
        while started.elapsed() < duration {
            let mut pkt = pkt_reader.read_next_packet()?;
            if pkt.eof || pkt.data.is_empty() {
                pkt_reader.rewind()?;
                pkt = pkt_reader.read_next_packet()?;
                if pkt.eof || pkt.data.is_empty() {
                    break;
                }
            }
            pool.begin_frame();
            let decoded = if codec_lc == "prores" {
                ctx.decode_prores_to_gpu_planes(
                    &gpu,
                    &mut pool,
                    &mut shaders,
                    &pkt.data,
                    &prores_opts,
                )
            } else {
                ctx.decode_dnx_to_gpu_planes(&gpu, &mut pool, &mut shaders, &pkt.data, &dnx_opts)
            }
            .map_err(|e| anyhow::anyhow!(e))?;
            let mut graph = RenderGraph::new();
            let out_id =
                enqueue_codec_planes_to_working_rgb(&mut graph, &decoded, &probe, &target)?;
            let _ = graph.execute(&gpu, &mut pool, &mut shaders, out_id)?;
            pool.end_frame();
            in_flight.submitted(&gpu);
            if started.elapsed().as_secs_f64() > (frames_done as f64 + 1.0) * frame_dt_s {
                dropped_frames += 1;
            }
            frames_done += 1;
        }
        let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
        if mem_report {
            mem_snap = Some(mem_report::MemSnapshot::capture(&gpu));
        }
    } else {
        let shared_hw = create_shared_hw_device(&gpu).map_err(|e| anyhow::anyhow!(e))?;
        let opts = FfiDecodeOptions {
            target_fps_num: probe.fps_num.max(1),
            target_fps_den: probe.fps_den.max(1),
            preference: DecodePreference::HardwareAuto,
            prefer_vulkan_video: matches!(gpu.info().backend, wgpu::Backend::Vulkan),
            force_hw_failure_after_frames: -1,
        };
        let mut reader = MediaReader::open_with_shared_device(&path_str, opts, &shared_hw)?;
        let total_frames = probe.duration_frames.max(1);

        // Warm up GPU pipelines cleanly on frame 0 before measuring sustained decode throughput.
        let warm_frm = reader.read_frame_gpu(0)?;
        let warm_desc =
            describe_decoded_frame(&warm_frm.cpu_frame, "").map_err(|e| anyhow::anyhow!(e))?;
        pool.begin_frame();
        let mut warm_graph = RenderGraph::new();
        let warm_out = enqueue_gpu_frame_to_working_rgb(
            &gpu,
            &mut pool,
            &mut warm_graph,
            &warm_desc,
            &warm_frm,
            &target,
            &mut frames_copied_cpu,
        )?;
        let _ = warm_graph.execute(&gpu, &mut pool, &mut shaders, warm_out)?;
        pool.end_frame();
        let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());

        frames_copied_cpu = 0;
        let mut frame_idx = 0i64;
        let mut in_flight = FramesInFlight::new();
        started = Instant::now();
        while started.elapsed() < duration {
            let src_idx = frame_idx % total_frames;
            let frm = reader.read_frame_gpu(src_idx)?;
            let desc =
                describe_decoded_frame(&frm.cpu_frame, "").map_err(|e| anyhow::anyhow!(e))?;
            pool.begin_frame();
            let mut graph = RenderGraph::new();
            let out_id = enqueue_gpu_frame_to_working_rgb(
                &gpu,
                &mut pool,
                &mut graph,
                &desc,
                &frm,
                &target,
                &mut frames_copied_cpu,
            )?;
            let _ = graph.execute(&gpu, &mut pool, &mut shaders, out_id)?;
            pool.end_frame();
            in_flight.submitted(&gpu);
            if started.elapsed().as_secs_f64() > (frames_done as f64 + 1.0) * frame_dt_s {
                dropped_frames += 1;
            }
            frames_done += 1;
            frame_idx += 1;
        }
        let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
        let st = reader.stats();
        println!(
            "decode-bench: notice=\"{}\" hw_frames={} sw_frames={} hw_fallbacks={}",
            st.decode_notice, st.hw_frames, st.sw_frames, st.hw_fallbacks
        );
        if mem_report {
            mem_snap = Some(mem_report::MemSnapshot::capture(&gpu));
        }
    }

    let elapsed = started.elapsed().as_secs_f64().max(1e-6);
    let fps = (frames_done as f64) / elapsed;
    anyhow::ensure!(frames_done > 0, "no frames decoded in decode-bench");
    println!(
        "decode-bench: file={} codec={} adapter=\"{}\" backend={:?} size={}x{} frames={} elapsed_s={:.3} fps={:.2} dropped_frames={} frames_copied_cpu={}",
        path.display(),
        probe.codec,
        gpu.info().name,
        gpu.info().backend,
        probe.width,
        probe.height,
        frames_done,
        elapsed,
        fps,
        dropped_frames,
        frames_copied_cpu
    );
    anyhow::ensure!(
        fps >= 24.0,
        "decode-bench below 24 fps target: {fps:.2} fps (dropped_frames={dropped_frames})"
    );
    anyhow::ensure!(
        dropped_frames == 0,
        "decode-bench dropped {dropped_frames} frames against {clip_fps:.2} fps clip clock (sustained {fps:.2} fps)"
    );
    if let Some(snap) = mem_snap {
        return print_mem_report(&snap, mem_report::MemTarget::Playback4k, json);
    }
    Ok(ExitCode::SUCCESS)
}

/// Playback pipeline depth: at most [`MAX_FRAMES_IN_FLIGHT`] frames submitted and not yet
/// finished on the GPU, as in the viewer's playback loop. Without it a decoder that outruns the GPU
/// queues frames (and their decoder surfaces) without bound (ARCH 9.5).
struct FramesInFlight {
    submitted: u64,
    finished: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

const MAX_FRAMES_IN_FLIGHT: u64 = 3;

impl FramesInFlight {
    fn new() -> Self {
        Self { submitted: 0, finished: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)) }
    }

    fn submitted(&mut self, gpu: &umbra_gpu::device::GpuDevice) {
        self.submitted += 1;
        let finished = std::sync::Arc::clone(&self.finished);
        gpu.queue().on_submitted_work_done(move || {
            finished.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        });
        gpu.queue().submit(std::iter::empty());
        while self.submitted - self.finished.load(std::sync::atomic::Ordering::Acquire)
            > MAX_FRAMES_IN_FLIGHT
        {
            let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
        }
        let _ = gpu.device().poll(wgpu::PollType::Poll);
    }
}

fn validate_shaders(dir: &Path) -> anyhow::Result<ExitCode> {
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

fn mix_timeline_audio_or_exit(
    project: &umbra_core::project::Project,
    tl: &umbra_core::timeline::Timeline,
    total_frames: i64,
    base_dir: Option<&Path>,
) -> anyhow::Result<Result<(Vec<f32>, usize), ExitCode>> {
    match umbra_app::deliver_queue::mix_timeline_audio_interleaved_48k(
        project,
        tl,
        total_frames,
        base_dir,
    ) {
        Ok(mix) => Ok(Ok(mix)),
        Err(e) if e.contains("Unsupported:") => {
            eprintln!("unsupported: {e}");
            Ok(Err(ExitCode::from(EXIT_UNSUPPORTED)))
        }
        Err(e) => Err(anyhow::anyhow!(e)),
    }
}

fn run_headless_deliver(
    project_path: &Path,
    timeline_name: Option<&str>,
    preset_id: &str,
    out: &Path,
    cli: &Cli,
) -> anyhow::Result<ExitCode> {
    let presets = umbra_app::deliver_queue::load_presets_from_dir(
        &umbra_app::deliver_queue::default_presets_dir(),
    )
    .map_err(|e| anyhow::anyhow!(e))?;
    let preset = presets
        .into_iter()
        .find(|p| p.id == preset_id)
        .ok_or_else(|| anyhow::anyhow!("unknown preset '{preset_id}'"))?;
    let mut project = umbra_core::io::load(project_path)?;
    let tl_id = umbra_app::deliver_queue::select_project_timeline(&mut project, timeline_name)
        .map_err(|e| anyhow::anyhow!(e))?;
    let tl =
        project.timeline(tl_id).ok_or_else(|| anyhow::anyhow!("project has no timeline"))?.clone();
    let width = if preset.width > 0 { preset.width } else { project.settings.timeline_width };
    let height = if preset.height > 0 { preset.height } else { project.settings.timeline_height };
    let fps = tl.frame_rate;
    let total_frames = tl.duration().max(1);
    let base_dir = project_path.parent();

    if preset.container == "wav" {
        let interleaved = match mix_timeline_audio_or_exit(&project, &tl, total_frames, base_dir)? {
            Ok((samples, _)) => samples,
            Err(exit) => return Ok(exit),
        };
        umbra_app::deliver_queue::write_wav_pcm24_atomic(out, 48_000, 2, &interleaved)
            .map_err(|e| anyhow::anyhow!(e))?;
        println!("delivered {} (wav) -> {}", project_path.display(), out.display());
        return Ok(ExitCode::SUCCESS);
    }

    let shaders_dir = resolve_shaders_dir(&cli.shaders)?;
    let gpu_cfg = build_gpu_config(cli)?;
    let mut renderer = render_gpu::GpuRenderer::new(&gpu_cfg, shaders_dir)?;

    if preset.container == "exr_seq" || preset.container == "png_seq" {
        std::fs::create_dir_all(out)?;
        let is_exr = preset.container == "exr_seq";
        let chrom = match project.settings.color_science {
            umbra_core::project::ColorScience::UmbraManaged => {
                Some(umbra_app::image_seq::ExrChromaticities::uwg())
            }
            umbra_core::project::ColorScience::AcesCct => {
                Some(umbra_app::image_seq::ExrChromaticities::aces_ap1())
            }
            umbra_core::project::ColorScience::Unmanaged => None,
        };
        let batch_size =
            std::thread::available_parallelism().map_or(2, std::num::NonZeroUsize::get).clamp(2, 8);
        let mut f = 0_i64;
        while f < total_frames {
            let end = (f + batch_size as i64).min(total_frames);
            let mut frames = Vec::with_capacity((end - f) as usize);
            for idx in f..end {
                let rendered = if is_exr {
                    renderer.render_frame_scene_linear_rgba32f(&project, idx, base_dir, true)
                } else {
                    renderer.render_frame_rgba32f_with_alpha(&project, idx, base_dir)
                };
                let (rw, rh, px_raw) = match rendered {
                    Ok(v) => v,
                    Err(render_ref::RenderError::Unsupported(w)) => {
                        eprintln!("unsupported: {w}");
                        return Ok(ExitCode::from(EXIT_UNSUPPORTED));
                    }
                    Err(e) => return Err(anyhow::anyhow!("{e}")),
                };
                frames.push((idx, rw, rh, px_raw));
            }
            let write_res: Result<(), String> = std::thread::scope(|s| {
                let mut handles = Vec::with_capacity(frames.len());
                for (idx, rw, rh, px_raw) in frames {
                    handles.push(s.spawn(move || -> Result<(), String> {
                        let pixels = umbra_app::deliver_queue::resize_rgba32f_bilinear(
                            &px_raw, rw, rh, width, height,
                        );
                        if is_exr {
                            let fp = out.join(format!("frame_{idx:04}.exr"));
                            let mut f16_px = Vec::with_capacity(pixels.len() * 4);
                            for px in pixels {
                                f16_px.push(half::f16::from_f32(px[0]));
                                f16_px.push(half::f16::from_f32(px[1]));
                                f16_px.push(half::f16::from_f32(px[2]));
                                f16_px.push(half::f16::from_f32(px[3]));
                            }
                            umbra_app::image_seq::write_exr_rgba(
                                &fp,
                                width as usize,
                                height as usize,
                                umbra_app::image_seq::ExrCompression::Zip16,
                                chrom,
                                &umbra_app::image_seq::ExrPixels::Half(f16_px),
                            )
                            .map_err(|e| e.to_string())
                        } else {
                            let fp = out.join(format!("frame_{idx:04}.png"));
                            let mut bytes = Vec::with_capacity(pixels.len() * 4);
                            for px in pixels {
                                bytes
                                    .push((f64::from(px[0]).clamp(0.0, 1.0) * 255.0).round() as u8);
                                bytes
                                    .push((f64::from(px[1]).clamp(0.0, 1.0) * 255.0).round() as u8);
                                bytes
                                    .push((f64::from(px[2]).clamp(0.0, 1.0) * 255.0).round() as u8);
                                bytes
                                    .push((f64::from(px[3]).clamp(0.0, 1.0) * 255.0).round() as u8);
                            }
                            let png = umbra_app::image_seq::PngImage {
                                width,
                                height,
                                pixels: umbra_app::image_seq::PngPixels::Rgba8(bytes),
                            };
                            umbra_app::image_seq::write_png(&fp, &png).map_err(|e| e.to_string())
                        }
                    }));
                }
                for h in handles {
                    h.join().map_err(|_| "image sequence worker panicked".to_owned())??;
                }
                Ok(())
            });
            write_res.map_err(|e| anyhow::anyhow!("{e}"))?;
            f = end;
        }
        println!("delivered {total_frames} frames -> {}", out.display());
        return Ok(ExitCode::SUCCESS);
    }

    let spec = preset
        .to_encode_spec(out, width, height, fps.num, fps.den)
        .map_err(|e| anyhow::anyhow!(e))?;
    let audio_mix = if spec.audio_codec != umbra_ffi::AudioEncodeCodec::None {
        let (interleaved, total_samples) =
            match mix_timeline_audio_or_exit(&project, &tl, total_frames, base_dir)? {
                Ok(mix) => mix,
                Err(exit) => return Ok(exit),
            };
        Some((umbra_app::deliver_queue::interleaved_stereo_to_planar(&interleaved), total_samples))
    } else {
        None
    };

    let mut writer = match umbra_ffi::MediaWriter::open(&spec) {
        Ok(w) => w,
        Err(umbra_ffi::FfiError::Native { status: umbra_ffi::Status::Unsupported, message }) => {
            eprintln!("unsupported: {message}");
            return Ok(ExitCode::from(EXIT_UNSUPPORTED));
        }
        Err(e) => return Err(anyhow::anyhow!("{e}")),
    };
    let t0 = std::time::Instant::now();
    if preset.video_codec == "prores" {
        let (profile, with_alpha) = match preset.profile.as_str() {
            "4444" => (umbra_app::codec::prores::Profile::P4444, true),
            "4444xq" | "4444 xq" => (umbra_app::codec::prores::Profile::P4444Xq, true),
            "proxy" => (umbra_app::codec::prores::Profile::Proxy, false),
            "lt" => (umbra_app::codec::prores::Profile::Lt, false),
            "standard" | "422" => (umbra_app::codec::prores::Profile::Standard, false),
            _ => (umbra_app::codec::prores::Profile::Hq, false),
        };
        let mut enc_cfg = umbra_app::codec::prores::EncoderConfig::new(profile, width, height);
        enc_cfg.encode_alpha = with_alpha;
        let mut gpu_codec = umbra_app::codec::gpu_codec::GpuCodecContext::new();
        if !with_alpha {
            type Written = (Result<Vec<u8>, String>, Vec<[f32; 64]>);
            let exit_early: Option<ExitCode> =
                std::thread::scope(|scope| -> anyhow::Result<Option<ExitCode>> {
                    let mut in_flight: Option<std::thread::ScopedJoinHandle<'_, Written>> = None;
                    let mut aborted: Option<ExitCode> = None;
                    for f in 0..total_frames {
                        let stage_res = match renderer.with_rendered_frame_view(
                            &project,
                            f,
                            base_dir,
                            true,
                            false,
                            |gpu, shaders, view| {
                                let st = gpu_codec
                                    .prores_gpu_stage_from_rgba_view(gpu, shaders, view, &enc_cfg);
                                let blocks = gpu_codec.take_encode_dct_host();
                                (st, blocks)
                            },
                        ) {
                            Ok(v) => v,
                            Err(render_ref::RenderError::Unsupported(w)) => {
                                eprintln!("unsupported: {w}");
                                aborted = Some(ExitCode::from(EXIT_UNSUPPORTED));
                                break;
                            }
                            Err(e) => return Err(anyhow::anyhow!("{e}")),
                        };
                        if let Some(handle) = in_flight.take() {
                            let (pkt_res, ret_blocks) = handle
                                .join()
                                .map_err(|_| anyhow::anyhow!("ProRes slice writer panicked"))?;
                            gpu_codec.return_encode_dct_host(ret_blocks);
                            let pkt = pkt_res.map_err(|e| anyhow::anyhow!("{e}"))?;
                            writer.write_encoded_video_packet(&pkt, true)?;
                        }
                        let (stage, blocks) = stage_res;
                        let (total_blocks, plan) = stage.map_err(|e| anyhow::anyhow!("{e}"))?;
                        let cfg_ref = &enc_cfg;
                        in_flight = Some(scope.spawn(move || {
                            let pkt = umbra_app::codec::prores::write_from_dct_blocks(
                                cfg_ref,
                                &blocks[..total_blocks],
                                None,
                                10,
                                plan,
                            )
                            .map_err(|e| e.to_string());
                            (pkt, blocks)
                        }));
                    }
                    if let Some(handle) = in_flight.take() {
                        let (pkt_res, ret_blocks) = handle
                            .join()
                            .map_err(|_| anyhow::anyhow!("ProRes slice writer panicked"))?;
                        gpu_codec.return_encode_dct_host(ret_blocks);
                        if aborted.is_none() {
                            let pkt = pkt_res.map_err(|e| anyhow::anyhow!("{e}"))?;
                            writer.write_encoded_video_packet(&pkt, true)?;
                        }
                    }
                    Ok(aborted)
                })?;
            if let Some(code) = exit_early {
                return Ok(code);
            }
        } else {
            const PRORES_BATCH: i64 = 16;
            let mut start = 0_i64;
            while start < total_frames {
                let end = (start + PRORES_BATCH).min(total_frames);
                let mut batch = Vec::with_capacity((end - start) as usize);
                for f in start..end {
                    let (rw, rh, px_raw) =
                        match renderer.render_frame_rgba32f_with_alpha(&project, f, base_dir) {
                            Ok(v) => v,
                            Err(render_ref::RenderError::Unsupported(w)) => {
                                eprintln!("unsupported: {w}");
                                return Ok(ExitCode::from(EXIT_UNSUPPORTED));
                            }
                            Err(e) => return Err(anyhow::anyhow!("{e}")),
                        };
                    let pixels = umbra_app::deliver_queue::resize_rgba32f_bilinear(
                        &px_raw, rw, rh, width, height,
                    );
                    let frame = umbra_app::deliver_queue::rgba32f_to_prores_frame(
                        &pixels, width, height, profile, true,
                    )
                    .map_err(|e| anyhow::anyhow!(e))?;
                    batch.push(frame);
                }
                let (gpu, shaders) = renderer.gpu_and_shaders();
                let mut pkt_err: Option<anyhow::Error> = None;
                gpu_codec
                    .encode_prores_frames(gpu, shaders, &batch, &enc_cfg, &mut |pkt| {
                        if pkt_err.is_none()
                            && let Err(e) = writer.write_encoded_video_packet(&pkt, true)
                        {
                            pkt_err = Some(e.into());
                        }
                    })
                    .map_err(|e| anyhow::anyhow!(e))?;
                if let Some(e) = pkt_err {
                    return Err(e);
                }
                start = end;
            }
        }
    } else {
        for f in 0..total_frames {
            let (rw, rh, px_raw) = match renderer.render_frame_rgba32f(&project, f, base_dir) {
                Ok(v) => v,
                Err(render_ref::RenderError::Unsupported(w)) => {
                    eprintln!("unsupported: {w}");
                    return Ok(ExitCode::from(EXIT_UNSUPPORTED));
                }
                Err(e) => return Err(anyhow::anyhow!("{e}")),
            };
            let pixels =
                umbra_app::deliver_queue::resize_rgba32f_bilinear(&px_raw, rw, rh, width, height);
            let (pix_fmt, planes, data) = if preset.bit_depth >= 10 {
                let (pl, d) =
                    umbra_app::deliver_queue::pack_rgba32f_to_yuv422p10le(&pixels, width, height);
                ("yuv422p10le", pl, d)
            } else {
                let (pl, d) =
                    umbra_app::deliver_queue::pack_rgba32f_to_yuv420p(&pixels, width, height);
                ("yuv420p", pl, d)
            };
            writer.write_video_frame(width, height, pix_fmt, &planes, &data)?;
        }
    }
    if let Some((planar, total_s)) = audio_mix {
        writer.write_audio_planar_f32(48_000, 2, total_s as u32, &planar)?;
    }
    let summary = writer.finish()?;
    let elapsed = t0.elapsed().as_secs_f64().max(1e-6);
    let rt_x = (total_frames as f64 * fps.den as f64 / fps.num.max(1) as f64) / elapsed;
    let enc_label =
        if preset.video_codec == "prores" { "gpu-prores" } else { &summary.video_encoder };
    println!(
        "delivered {} frames ({:.2}x realtime) -> {} ({})",
        summary.frames_encoded,
        rt_x,
        out.display(),
        enc_label
    );
    Ok(ExitCode::SUCCESS)
}
