//! GUI application shell (`winit` 0.30 + `dear-imgui-rs` 0.24 + `dear-imgui-wgpu` 0.24).
//! Renders on the shared `umbra_gpu::device::GpuDevice` and supports native multi-viewport
//! panel tear-off (`docs/ARCHITECTURE.md` §10, ADR-0002).

use crate::hardware::{self, build_hardware_status_snapshot, collect_adapter_rows};
use crate::render_gpu::ViewerGpuSession;
use crate::scenes;
use anyhow::Context as _;
use dear_imgui_rs::{ConfigFlags, Context, Key, TextureId};
use dear_imgui_wgpu::multi_viewport::WinitViewportRoute;
use dear_imgui_wgpu::{
    ExternalTextureId, FramebufferExtent, GammaMode, WgpuInitInfo, WgpuRenderer,
    WgpuViewportSurfaceConfig,
};
use dear_imgui_winit::{HiDpiMode, WinitPlatform};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use umbra_core::project::Project;
use umbra_ffi::{DxgiAdapterMemoryInfo, DxgiBudgetWatcher};
use umbra_gpu::device::{AdapterSelector, GpuBackend, GpuConfig, GpuDevice};
use umbra_gpu::error::GpuError;
use umbra_gpu::memory::{GpuTexture, MemPool};
use umbra_gpu::wgpu;
use umbra_ui::commands::{KeymapPresetId, default_user_overlay_path};
use umbra_ui::hardware::HardwareBackendChoice;
use umbra_ui::i18n::LocaleStrings;
use umbra_ui::icons;
use umbra_ui::pages::{Page, Panel};
use umbra_ui::panels::ShellRenderHandles;
use umbra_ui::photo_page::{PhotoBackend, QuickExport};
use umbra_ui::shell::UiShellState;
use umbra_ui::theme::Theme;
use umbra_ui::workspace::{MonitorBounds, WorkspacePreset, default_user_workspaces_dir};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowAttributes, WindowId};

/// Clip count of the `--bench-timeline` fixture (M3-03 Accept).
pub const BENCH_TIMELINE_CLIPS: usize = 10_000;
/// CPU budget of one timeline draw (M3-03 Accept).
pub const BENCH_TIMELINE_TARGET_MS: f64 = 2.0;

/// Options launching the Umbra GUI (interactive or `--gui-smoke`).
#[derive(Debug, Clone)]
pub struct GuiOptions {
    pub gpu_config: GpuConfig,
    pub project_path: Option<PathBuf>,
    pub theme_id: Option<String>,
    pub workspace_id: String,
    pub keymap_id: Option<String>,
    pub keymap_overlay: Option<PathBuf>,
    pub initial_page: Page,
    pub smoke: bool,
    pub offscreen: bool,
    pub screenshot_dir: Option<PathBuf>,
    pub window_size: [u32; 2],
    pub physical_size: bool,
    pub lose_device_after: Option<u32>,
    /// Draw a 10 000-clip timeline on the Edit page during `--gui-smoke` (M3-03).
    pub bench_timeline: bool,
    /// Rhai script run at the end of `--gui-smoke` (EMAD 12.5, M3 gate 5).
    pub script: Option<PathBuf>,
}

impl Default for GuiOptions {
    fn default() -> Self {
        Self {
            gpu_config: GpuConfig::default(),
            project_path: None,
            theme_id: None,
            workspace_id: "umbra-default".to_owned(),
            keymap_id: None,
            keymap_overlay: None,
            initial_page: Page::Edit,
            smoke: false,
            offscreen: false,
            screenshot_dir: None,
            window_size: [1280, 720],
            physical_size: false,
            lose_device_after: None,
            bench_timeline: false,
            script: None,
        }
    }
}

/// Summary reported when `--gui-smoke` completes cleanly.
#[derive(Debug, Clone)]
pub struct GuiSmokeReport {
    pub adapter_name: String,
    pub backend: String,
    pub pages_visited: Vec<Page>,
    pub workspace_roundtrip: bool,
    pub viewer_pick_ok: bool,
    pub viewer_pick_summary: String,
    pub monitors: usize,
    pub missing_monitor_fallback: bool,
    pub tear_off_os_windows: usize,
    pub redocked_os_windows: usize,
    pub shortcut_shift_6_page: Option<Page>,
    pub device_loss_recoveries: u64,
    pub budget_watcher_registered: bool,
    pub post_loss_golden_ok: Option<bool>,
    pub idle_frames: usize,
    pub idle_p50_ms: f64,
    pub idle_p95_ms: f64,
    pub idle_max_ms: f64,
    pub idle_target_ms: Option<f64>,
    /// Slowest timeline draw on the Edit page with `--bench-timeline`, in CPU milliseconds.
    pub timeline_bench_max_ms: Option<f64>,
    /// Lines printed by the `--script` run.
    pub script_output: Option<Vec<String>>,
}

/// Idle UI frame-time p95 budget in milliseconds (`ARCHITECTURE.md` §6.1.1, §12).
///
/// Software CPU rasterizers (`wgpu::DeviceType::Cpu`, such as Microsoft WARP in
/// headless CI) do not carry a hardware frame-time budget (`None`).
#[must_use]
pub const fn idle_p95_target_ms(device_type: wgpu::DeviceType) -> Option<f64> {
    match device_type {
        wgpu::DeviceType::DiscreteGpu => Some(8.0),
        wgpu::DeviceType::IntegratedGpu
        | wgpu::DeviceType::VirtualGpu
        | wgpu::DeviceType::Other => Some(16.6),
        wgpu::DeviceType::Cpu => None,
    }
}

/// Enforce the idle p95 frame-time budget for the active adapter class.
pub fn evaluate_idle_smoke_budget(
    device_type: wgpu::DeviceType,
    p50_ms: f64,
    p95_ms: f64,
    max_ms: f64,
    adapter_name: &str,
) -> Result<(), String> {
    if let Some(target_ms) = idle_p95_target_ms(device_type)
        && p95_ms > target_ms
    {
        return Err(format!(
            "idle UI p95 {p95_ms:.3} ms exceeds {target_ms:.1} ms target for {device_type:?} adapter \"{adapter_name}\" (p50={p50_ms:.3} ms, max={max_ms:.3} ms)"
        ));
    }
    Ok(())
}

fn wait_for_gpu_completion(gpu: &GpuDevice) {
    let (tx, rx) = std::sync::mpsc::channel();
    gpu.queue().on_submitted_work_done(move || {
        let _ = tx.send(());
    });
    let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
    let _ = rx.recv();
}

#[derive(Debug)]
enum SmokePhase {
    Warmup(u32),
    WalkPages(usize, u32),
    VerifyWorkspaceRoundTrip,
    VerifyViewerPick,
    IdleMeasure(Vec<f64>),
    WaitTearOff(u32),
    WaitRedock(u32),
    WaitShortcutShift6(u32),
    VerifyPostLossRecovery(u32),
    RunScript,
    Finished,
}

#[derive(Debug)]
struct SmokeDriver {
    phase: SmokePhase,
    loaded_preset: WorkspacePreset,
    tear_off_target: Option<Panel>,
    baseline_os_windows: usize,
    workspace_roundtrip: bool,
    viewer_pick_ok: bool,
    viewer_pick_summary: String,
    pages_visited: Vec<Page>,
    tear_off_os_windows: usize,
    redocked_os_windows: usize,
    shortcut_shift_6_page: Option<Page>,
    expect_device_loss_recovery: bool,
    post_loss_golden_ok: Option<bool>,
    pending_screenshot_page: Option<Page>,
    screenshot_dir: Option<PathBuf>,
    report: Option<GuiSmokeReport>,
    failure: Option<String>,
    timeline_ms: Vec<f64>,
    script: Option<umbra_ui::script::ScriptRun>,
    script_output: Option<Vec<String>>,
}

impl SmokeDriver {
    fn new(
        loaded_preset: WorkspacePreset,
        screenshot_dir: Option<PathBuf>,
        expect_device_loss_recovery: bool,
    ) -> Self {
        Self {
            phase: SmokePhase::Warmup(0),
            loaded_preset,
            tear_off_target: None,
            baseline_os_windows: 1,
            workspace_roundtrip: false,
            viewer_pick_ok: false,
            viewer_pick_summary: String::new(),
            pages_visited: Vec::new(),
            tear_off_os_windows: 0,
            redocked_os_windows: 0,
            shortcut_shift_6_page: None,
            expect_device_loss_recovery,
            post_loss_golden_ok: None,
            pending_screenshot_page: None,
            screenshot_dir,
            report: None,
            failure: None,
            timeline_ms: Vec::new(),
            script: None,
            script_output: None,
        }
    }

    /// The last verification passed: run the `--script` next if one was given, else finish.
    fn after_checks(&self) -> SmokePhase {
        if self.script.is_some() { SmokePhase::RunScript } else { SmokePhase::Finished }
    }

    fn pre_frame(&mut self, shell: &mut UiShellState, imgui: &mut Context) {
        self.pending_screenshot_page = None;
        match &mut self.phase {
            SmokePhase::Warmup(f) => {
                if *f >= 3 {
                    self.phase = SmokePhase::WalkPages(0, 0);
                    shell.set_page(Page::ALL[0]);
                }
            }
            SmokePhase::WalkPages(idx, f) => {
                let page = Page::ALL[*idx];
                shell.set_page(page);
                if *f == 3 {
                    if self.screenshot_dir.is_some() {
                        self.pending_screenshot_page = Some(page);
                    }
                    if !self.pages_visited.contains(&page) {
                        self.pages_visited.push(page);
                    }
                }
            }
            SmokePhase::VerifyWorkspaceRoundTrip => {
                shell.set_page(Page::Color);
            }
            SmokePhase::VerifyViewerPick => {
                shell.set_page(Page::Color);
                shell.viewer_mut().pick_center();
            }
            SmokePhase::IdleMeasure(_) => {
                shell.set_page(Page::Color);
            }
            SmokePhase::WaitTearOff(f) => {
                shell.set_page(Page::Color);
                if *f == 0 {
                    let target = if shell.is_panel_torn_off(Page::Color, Panel::Scopes) {
                        Panel::NodeGraph
                    } else {
                        Panel::Scopes
                    };
                    self.tear_off_target = Some(target);
                    // Place torn-off panel cleanly inside monitor 0 with NO_AUTO_MERGE.
                    shell.tear_off_panel(Page::Color, target, Some([80.0, 80.0]));
                }
            }
            SmokePhase::WaitRedock(f) => {
                shell.set_page(Page::Color);
                if *f == 0
                    && let Some(target) = self.tear_off_target
                {
                    shell.redock_panel(Page::Color, target);
                }
            }
            SmokePhase::WaitShortcutShift6(f) => {
                if *f == 0 {
                    // Leave Color first, then verify Shift+6 returns active_page to Color (M1-10).
                    shell.set_page(Page::Media);
                } else if *f == 1 {
                    let io = imgui.io_mut();
                    io.add_key_event(Key::ModShift, true);
                    io.add_key_event(Key::LeftShift, true);
                    io.add_key_event(Key::Key6, true);
                } else if *f == 2 {
                    let io = imgui.io_mut();
                    io.add_key_event(Key::Key6, false);
                    io.add_key_event(Key::LeftShift, false);
                    io.add_key_event(Key::ModShift, false);
                }
            }
            SmokePhase::VerifyPostLossRecovery(_) => {
                shell.set_page(Page::Color);
                shell.viewer_mut().pick_center();
            }
            SmokePhase::RunScript => shell.set_page(Page::Edit),
            SmokePhase::Finished => {}
        }
    }

    fn post_frame(
        &mut self,
        shell: &mut UiShellState,
        platform: &WinitPlatform,
        gpu: &GpuDevice,
        recovery_count: u64,
        frame_ms: f64,
    ) {
        let os_windows = platform.window_snapshots().map(|s| s.len()).unwrap_or(1);
        match &mut self.phase {
            SmokePhase::Warmup(f) => {
                *f += 1;
            }
            SmokePhase::WalkPages(idx, f) => {
                // The first Edit frame builds the dock layout; later frames are steady state.
                if Page::ALL[*idx] == Page::Edit && *f >= 1 {
                    self.timeline_ms.push(shell.panel_content_mut().timeline.last_draw_ms);
                }
                *f += 1;
                if *f >= 4 {
                    if *idx + 1 < Page::ALL.len() {
                        *idx += 1;
                        *f = 0;
                    } else {
                        self.phase = SmokePhase::VerifyWorkspaceRoundTrip;
                    }
                }
            }
            SmokePhase::VerifyWorkspaceRoundTrip => {
                let tmp = std::env::temp_dir().join("umbra_vg_ui_003_roundtrip.toml");
                let res: Result<(), String> = (|| {
                    let expected = self.loaded_preset.normalized();
                    let exported = shell.export_workspace_preset(&self.loaded_preset.name)?;
                    exported.save(&tmp)?;
                    let reloaded = WorkspacePreset::load_from_path(&tmp)?.normalized();
                    let expected_toml = expected.to_toml_string()?;
                    let reloaded_toml = reloaded.to_toml_string()?;
                    if expected_toml != reloaded_toml {
                        return Err(format!(
                            "workspace roundtrip mismatch for '{}'\nexpected:\n{expected_toml}\ngot:\n{reloaded_toml}",
                            expected.name
                        ));
                    }
                    Ok(())
                })();
                let _ = std::fs::remove_file(&tmp);
                match res {
                    Ok(()) => {
                        self.workspace_roundtrip = true;
                        self.baseline_os_windows = os_windows;
                        self.phase = SmokePhase::VerifyViewerPick;
                    }
                    Err(e) => {
                        self.failure = Some(e);
                        self.phase = SmokePhase::Finished;
                    }
                }
            }
            SmokePhase::VerifyViewerPick => {
                let Some(picked) = shell.viewer().picked else {
                    self.failure = Some("viewer pixel picker has no sample".to_owned());
                    self.phase = SmokePhase::Finished;
                    return;
                };
                // Verify solid_grey scene-linear (0.18) and display value equal to golden (125).
                let mut golden_px = [125_u8, 125, 125, 255];
                let golden_path = Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../tests/golden/expected/solid_grey_f0.png");
                if golden_path.is_file()
                    && let Ok(img) = image::open(&golden_path)
                {
                    let rgba = img.to_rgba8();
                    golden_px = rgba.get_pixel(rgba.width() / 2, rgba.height() / 2).0;
                }
                let lin_ok = picked.scene_linear[..3].iter().all(|&v| (v - 0.18).abs() < 1e-4)
                    && (picked.scene_linear[3] - 1.0).abs() < 1e-4;
                if !lin_ok || picked.display_u8 != golden_px {
                    self.failure = Some(format!(
                        "viewer center pick mismatch: scene_linear={:?} display_u8={:?} expected_golden={golden_px:?}",
                        picked.scene_linear, picked.display_u8
                    ));
                    self.phase = SmokePhase::Finished;
                    return;
                }
                self.viewer_pick_ok = true;
                self.viewer_pick_summary = format!(
                    "scene=[{:.3},{:.3},{:.3}] disp=[{},{},{}]",
                    picked.scene_linear[0],
                    picked.scene_linear[1],
                    picked.scene_linear[2],
                    picked.display_u8[0],
                    picked.display_u8[1],
                    picked.display_u8[2],
                );
                self.phase = SmokePhase::IdleMeasure(Vec::with_capacity(32));
            }
            SmokePhase::IdleMeasure(samples) => {
                samples.push(frame_ms);
                if samples.len() >= 30 {
                    self.baseline_os_windows = os_windows;
                    self.phase = SmokePhase::WaitTearOff(0);
                }
            }
            SmokePhase::WaitTearOff(f) => {
                *f += 1;
                let target = self.tear_off_target.unwrap_or(Panel::Scopes);
                let sep = shell
                    .panel_observation(Page::Color, target)
                    .is_some_and(|o| o.in_separate_os_window);
                if sep && os_windows > self.baseline_os_windows {
                    self.tear_off_os_windows = os_windows;
                    self.phase = SmokePhase::WaitRedock(0);
                } else if *f >= 30 {
                    self.failure = Some(format!(
                        "{target:?} panel did not tear off into its own OS window within 30 frames (sep={sep}, os_windows={os_windows}, baseline={})",
                        self.baseline_os_windows
                    ));
                    self.phase = SmokePhase::Finished;
                }
            }
            SmokePhase::WaitRedock(f) => {
                *f += 1;
                let target = self.tear_off_target.unwrap_or(Panel::Scopes);
                let obs = shell.panel_observation(Page::Color, target);
                let redocked = obs.is_some_and(|o| o.is_docked && !o.in_separate_os_window);
                if redocked && os_windows == self.baseline_os_windows {
                    self.redocked_os_windows = os_windows;
                    self.phase = SmokePhase::WaitShortcutShift6(0);
                } else if *f >= 30 {
                    self.failure = Some(format!(
                        "{target:?} panel did not re-dock within 30 frames (obs={obs:?}, os_windows={os_windows}, baseline={})",
                        self.baseline_os_windows
                    ));
                    self.phase = SmokePhase::Finished;
                }
            }
            SmokePhase::WaitShortcutShift6(f) => {
                *f += 1;
                if *f >= 2 && shell.active_page() == Page::Color {
                    self.shortcut_shift_6_page = Some(shell.active_page());
                    if self.expect_device_loss_recovery {
                        self.phase = SmokePhase::VerifyPostLossRecovery(0);
                    } else {
                        self.phase = self.after_checks();
                    }
                } else if *f >= 15 {
                    self.failure = Some(format!(
                        "Shift+6 shortcut did not switch to Color page (active_page={:?})",
                        shell.active_page()
                    ));
                    self.phase = SmokePhase::Finished;
                }
            }
            SmokePhase::VerifyPostLossRecovery(f) => {
                *f += 1;
                if recovery_count >= 1
                    && shell.viewer().notice.is_some()
                    && let Some(picked) = shell.viewer().picked
                {
                    let mut golden_px = [125_u8, 125, 125, 255];
                    let golden_path = Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../tests/golden/expected/solid_grey_f0.png");
                    if golden_path.is_file()
                        && let Ok(img) = image::open(&golden_path)
                    {
                        let rgba = img.to_rgba8();
                        golden_px = rgba.get_pixel(rgba.width() / 2, rgba.height() / 2).0;
                    }
                    let lin_ok = picked.scene_linear[..3].iter().all(|&v| (v - 0.18).abs() < 1e-4)
                        && (picked.scene_linear[3] - 1.0).abs() < 1e-4;
                    if lin_ok && picked.display_u8 == golden_px {
                        self.post_loss_golden_ok = Some(true);
                        self.phase = self.after_checks();
                    } else if *f >= 30 {
                        self.post_loss_golden_ok = Some(false);
                        self.failure = Some(format!(
                            "post-recovery viewer pick mismatch: scene={:?} disp={:?} golden={golden_px:?}",
                            picked.scene_linear, picked.display_u8
                        ));
                        self.phase = SmokePhase::Finished;
                    }
                } else if *f >= 60 {
                    self.post_loss_golden_ok = Some(false);
                    self.failure = Some(format!(
                        "device-loss recovery did not complete within 60 frames (recoveries={recovery_count}, notice={:?})",
                        shell.viewer().notice
                    ));
                    self.phase = SmokePhase::Finished;
                }
            }
            SmokePhase::RunScript => {
                // One script request per frame, so the GUI draws between commands.
                let result = self.script.as_mut().and_then(|s| s.pump(shell));
                match result {
                    Some(Ok(lines)) => {
                        self.script_output = Some(lines);
                        self.phase = SmokePhase::Finished;
                    }
                    Some(Err(e)) => {
                        self.failure = Some(format!("--script failed: {e}"));
                        self.phase = SmokePhase::Finished;
                    }
                    None => {}
                }
            }
            SmokePhase::Finished => {}
        }

        if matches!(self.phase, SmokePhase::Finished)
            && self.failure.is_none()
            && self.report.is_none()
        {
            let _ = gpu;
        }
    }
}

pub fn resolve_assets_dir() -> anyhow::Result<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors().skip(1) {
            candidates.push(anc.join("assets"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for anc in cwd.ancestors().skip(1) {
            candidates.push(anc.join("assets"));
        }
    }
    candidates.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"));
    for c in candidates {
        if c.join("themes/umbra-dark.toml").is_file() {
            return Ok(c);
        }
    }
    anyhow::bail!("assets directory not found")
}

/// Launch the interactive GUI window or run the scripted `--gui-smoke` verification.
pub fn run_gui(options: GuiOptions) -> anyhow::Result<Option<GuiSmokeReport>> {
    let assets_dir = resolve_assets_dir()?;
    let shaders_dir = resolve_shaders_near(&assets_dir)?;
    let strings = LocaleStrings::load(&assets_dir.join("i18n"), "en")?;
    let preset = load_preset(&assets_dir.join("workspaces"), &options.workspace_id)?;
    let effective_theme_id = options.theme_id.as_deref().unwrap_or(&preset.theme);
    let theme = Theme::load(&assets_dir.join("themes"), effective_theme_id)?;
    let project = if let Some(ref ppath) = options.project_path {
        umbra_core::io::load(ppath)?
    } else {
        scenes::build("solid_grey")?
    };
    let gpu = GpuDevice::new(&options.gpu_config)?;
    let (dxgi_info, _, budgets) = hardware::query_adapter_memory(gpu.info());
    gpu.ledger().apply_budgets(&budgets);
    let budget_watcher =
        DxgiBudgetWatcher::open(gpu.info().vendor, gpu.info().device, &gpu.info().name);
    let viewer_gpu = ViewerGpuSession::new(&gpu, shaders_dir, Some(budgets.render_graph_bytes));

    let preset_loaded = preset.clone();
    let mut shell = UiShellState::new(preset, theme.clone(), strings)?;
    let adapters = collect_adapter_rows(GpuBackend::Auto);
    shell.set_hardware_selection(
        backend_to_ui(options.gpu_config.backend),
        selector_to_ui(&options.gpu_config.selector),
    );
    shell.set_hardware_status(build_hardware_status_snapshot(hardware::HardwareStatusArgs {
        gpu: &gpu,
        dxgi: &dxgi_info,
        adapters,
        graph_budget_bytes: viewer_gpu.budget_bytes(),
        watcher_registered: budget_watcher.is_registered(),
        budget_change_events: 0,
        recovery_count: 0,
        last_notice: None,
    }));
    shell.set_deliver_probe_snapshot(cached_deliver_probe_snapshot(gpu.info()));
    shell
        .viewer_mut()
        .set_source_dimensions(project.settings.timeline_width, project.settings.timeline_height);
    shell.configure_workspaces(
        Some(assets_dir.join("workspaces")),
        if options.smoke { None } else { Some(default_user_workspaces_dir()) },
        Some(assets_dir.join("themes")),
    );
    let preset_override =
        options.keymap_id.as_deref().map(KeymapPresetId::from_name).transpose()?;
    let overlay_path = if options.keymap_overlay.is_some() {
        options.keymap_overlay.clone()
    } else if options.smoke {
        None
    } else {
        Some(default_user_overlay_path())
    };
    shell.configure_keymaps(Some(&assets_dir.join("keymaps")), preset_override, overlay_path)?;
    shell.set_page(options.initial_page);
    if options.bench_timeline {
        shell.panel_content_mut().bench_timeline =
            Some(umbra_ui::timeline_view::bench_timeline(BENCH_TIMELINE_CLIPS));
    }
    // The probe only reads the file being imported, so `--gui-smoke --script` imports too.
    shell.set_media_probe(umbra_ui::shell::MediaProbe(Arc::new(probe_metadata)));
    // Preferences (`EMAD 2.6`) and the Project Manager at boot (`EMAD 2.5`). `--gui-smoke`
    // never touches the user's preferences or library.
    if !options.smoke {
        let data = umbra_ui::commands::default_user_data_dir();
        let reload_last = match shell.configure_preferences(data.join("preferences.toml")) {
            Ok(p) => p.user.ui_settings.reload_last_project,
            Err(e) => {
                tracing::warn!("preferences unreadable, using defaults: {e}");
                false
            }
        };
        shell.set_audio_output(crate::audio_out::output());
        shell.set_photo_backend(photo_backend());
        if options.project_path.is_none() {
            match umbra_core::library::ProjectLibrary::open(data.join("projects")) {
                Ok(library) => {
                    shell.configure_project_library(library, data.join("exports"), reload_last);
                }
                Err(e) => tracing::warn!("project library unavailable: {e}"),
            }
        }
    }

    let event_loop = EventLoop::new().context("failed to create winit event loop")?;
    event_loop.set_control_flow(if options.smoke { ControlFlow::Poll } else { ControlFlow::Wait });

    let mut app = GuiRunner {
        options,
        assets_dir,
        gpu,
        dxgi_info,
        budget_watcher,
        budget_change_events: 0,
        recovery_count: 0,
        rendered_frames: 0,
        simulated_loss_done: false,
        last_hw_notice: None,
        project,
        viewer_gpu,
        viewer_frame: 0,
        viewer_dirty: true,
        viewer_shown: None,
        shell,
        runtime: None,
        smoke_idle_samples: Vec::new(),
        smoke_driver: None,
        exit_error: None,
        memory_refreshed: None,
    };
    if app.options.smoke {
        app.smoke_driver = Some(SmokeDriver::new(
            preset_loaded,
            app.options.screenshot_dir.clone(),
            app.options.lose_device_after.is_some(),
        ));
        if let (Some(path), Some(driver)) = (app.options.script.clone(), app.smoke_driver.as_mut())
        {
            let source = std::fs::read_to_string(&path)
                .with_context(|| format!("--script {}", path.display()))?;
            let base = path.parent().map(Path::to_path_buf).unwrap_or_default();
            driver.script =
                Some(umbra_ui::script::ScriptRun::start(source, base).map_err(anyhow::Error::msg)?);
        }
    }

    event_loop.run_app(&mut app).context("winit event loop failed")?;
    if let Some(err) = app.exit_error {
        anyhow::bail!("{err}");
    }
    if let Some(ref driver) = app.smoke_driver {
        if let Some(ref err) = driver.failure {
            anyhow::bail!("{err}");
        }
        return Ok(driver.report.clone());
    }
    Ok(None)
}

fn load_preset(workspaces_dir: &Path, id: &str) -> anyhow::Result<WorkspacePreset> {
    WorkspacePreset::load(workspaces_dir, id).map_err(|e| anyhow::anyhow!("{e}"))
}

fn select_surface_format(caps: &wgpu::SurfaceCapabilities) -> anyhow::Result<wgpu::TextureFormat> {
    if let Some(&f) = caps.formats.iter().find(|f| {
        matches!(f, wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Rgba8UnormSrgb)
    }) {
        return Ok(f);
    }
    if let Some(&f) = caps.formats.iter().find(|f| f.is_srgb()) {
        return Ok(f);
    }
    caps.formats.first().copied().context("surface exposed zero supported texture formats")
}

fn select_present_mode(
    caps: &wgpu::SurfaceCapabilities,
    prefer_no_vsync: bool,
) -> wgpu::PresentMode {
    if prefer_no_vsync {
        for m in [wgpu::PresentMode::Immediate, wgpu::PresentMode::Mailbox] {
            if caps.present_modes.contains(&m) {
                return m;
            }
        }
    } else if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
        return wgpu::PresentMode::Mailbox;
    }
    wgpu::PresentMode::Fifo
}

fn upload_icon_atlas(gpu: &GpuDevice) -> (GpuTexture, wgpu::TextureView) {
    let queue = gpu.queue();
    let rgba = icons::atlas_rgba_aa(1.0);
    let size = wgpu::Extent3d {
        width: icons::ATLAS_WIDTH,
        height: icons::ATLAS_HEIGHT,
        depth_or_array_layers: 1,
    };
    let texture = gpu.alloc_texture(
        MemPool::Viewer,
        &wgpu::TextureDescriptor {
            label: Some("umbra-icon-atlas"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
    );
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(icons::ATLAS_WIDTH * 4),
            rows_per_image: Some(icons::ATLAS_HEIGHT),
        },
        size,
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

struct LiveRuntime {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    imgui: Context,
    platform: WinitPlatform,
    route: WinitViewportRoute,
    offscreen_tex: Option<GpuTexture>,
    _icon_texture: GpuTexture,
    _icon_view: wgpu::TextureView,
    _icon_ext_id: ExternalTextureId,
    icon_tex_id: TextureId,
    viewer_ext_id: Option<ExternalTextureId>,
    viewer_tex_id: Option<TextureId>,
    font_regular: dear_imgui_rs::FontId,
    font_semibold: dear_imgui_rs::FontId,
}

impl LiveRuntime {
    fn shutdown(mut self) {
        let _ = self.route.shutdown(&mut self.imgui);
        let _ = self.platform.shutdown(&mut self.imgui);
    }
}

struct GuiRunner {
    options: GuiOptions,
    assets_dir: PathBuf,
    gpu: GpuDevice,
    dxgi_info: DxgiAdapterMemoryInfo,
    budget_watcher: DxgiBudgetWatcher,
    budget_change_events: u64,
    recovery_count: u64,
    rendered_frames: u32,
    simulated_loss_done: bool,
    last_hw_notice: Option<String>,
    project: Project,
    viewer_gpu: ViewerGpuSession,
    viewer_frame: i64,
    viewer_dirty: bool,
    /// Record playhead and project key last rendered into the viewer.
    viewer_shown: Option<(i64, (u64, u64))>,
    shell: UiShellState,
    runtime: Option<LiveRuntime>,
    smoke_idle_samples: Vec<f64>,
    smoke_driver: Option<SmokeDriver>,
    exit_error: Option<String>,
    memory_refreshed: Option<std::time::Instant>,
}

fn backend_to_ui(b: GpuBackend) -> HardwareBackendChoice {
    match b {
        GpuBackend::Auto => HardwareBackendChoice::Auto,
        GpuBackend::Dx12 => HardwareBackendChoice::Dx12,
        GpuBackend::Vulkan => HardwareBackendChoice::Vulkan,
        GpuBackend::Metal => HardwareBackendChoice::Metal,
    }
}

fn backend_from_ui(b: HardwareBackendChoice) -> GpuBackend {
    match b {
        HardwareBackendChoice::Auto => GpuBackend::Auto,
        HardwareBackendChoice::Dx12 => GpuBackend::Dx12,
        HardwareBackendChoice::Vulkan => GpuBackend::Vulkan,
        HardwareBackendChoice::Metal => GpuBackend::Metal,
    }
}

fn selector_to_ui(s: &AdapterSelector) -> String {
    match s {
        AdapterSelector::Auto => "auto".to_owned(),
        AdapterSelector::Warp => "warp".to_owned(),
        AdapterSelector::Index(i) => i.to_string(),
        AdapterSelector::Name(n) => n.clone(),
    }
}

fn resolve_shaders_near(assets_dir: &Path) -> anyhow::Result<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(parent) = assets_dir.parent() {
        candidates.push(parent.join("shaders"));
    }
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
    anyhow::bail!("shaders directory not found")
}

fn cached_deliver_probe_snapshot(
    info: &umbra_gpu::device::AdapterSummary,
) -> umbra_ui::deliver::DeliverAdapterProbeSnapshot {
    umbra_app::codec_matrix::try_read_cached_adapter_report_for_active(info)
        .map(|rep| umbra_app::deliver::deliver_snapshot_from_report(&rep))
        .unwrap_or_default()
}

impl GuiRunner {
    fn refresh_shell_hardware_status(&mut self) {
        let adapters = collect_adapter_rows(GpuBackend::Auto);
        self.shell.set_hardware_selection(
            backend_to_ui(self.options.gpu_config.backend),
            selector_to_ui(&self.options.gpu_config.selector),
        );
        self.shell.set_hardware_status(build_hardware_status_snapshot(
            hardware::HardwareStatusArgs {
                gpu: &self.gpu,
                dxgi: &self.dxgi_info,
                adapters,
                graph_budget_bytes: self.viewer_gpu.budget_bytes(),
                watcher_registered: self.budget_watcher.is_registered(),
                budget_change_events: self.budget_change_events,
                recovery_count: self.recovery_count,
                last_notice: self.last_hw_notice.clone(),
            },
        ));
        self.shell.set_deliver_probe_snapshot(cached_deliver_probe_snapshot(self.gpu.info()));
    }

    fn rebuild_gpu_runtime(
        &mut self,
        event_loop: &ActiveEventLoop,
        new_cfg: GpuConfig,
        notice: String,
        is_recovery: bool,
    ) -> anyhow::Result<()> {
        let window = self.runtime.take().map(|rt| {
            let win = Arc::clone(&rt.window);
            rt.shutdown();
            win
        });
        let new_gpu = GpuDevice::new(&new_cfg)?;
        let (dxgi_info, _, budgets) = hardware::query_adapter_memory(new_gpu.info());
        new_gpu.ledger().apply_budgets(&budgets);
        let watcher = DxgiBudgetWatcher::open(
            new_gpu.info().vendor,
            new_gpu.info().device,
            &new_gpu.info().name,
        );
        self.options.gpu_config = new_cfg;
        self.gpu = new_gpu;
        self.dxgi_info = dxgi_info;
        self.budget_watcher = watcher;
        self.viewer_gpu.rebuild(budgets.render_graph_bytes);
        self.viewer_dirty = true;
        if is_recovery {
            self.recovery_count += 1;
        }
        self.last_hw_notice = Some(notice.clone());
        self.shell.viewer_mut().set_notice(notice);
        self.refresh_shell_hardware_status();
        let rt = self.init_runtime_with_window(event_loop, window)?;
        rt.window.request_redraw();
        self.runtime = Some(rt);
        Ok(())
    }

    fn init_runtime(&mut self, event_loop: &ActiveEventLoop) -> anyhow::Result<LiveRuntime> {
        self.init_runtime_with_window(event_loop, None)
    }

    fn init_runtime_with_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        existing_window: Option<Arc<Window>>,
    ) -> anyhow::Result<LiveRuntime> {
        let window = if let Some(win) = existing_window {
            win
        } else {
            let primary_pos = event_loop.primary_monitor().map(|m| m.position());
            let monitors: Vec<MonitorBounds> = event_loop
                .available_monitors()
                .enumerate()
                .map(|(i, m)| {
                    let scale = m.scale_factor().max(1.0);
                    let p = m.position();
                    let s = m.size();
                    MonitorBounds {
                        index: i as u32,
                        origin: [
                            (f64::from(p.x) / scale).round() as i32,
                            (f64::from(p.y) / scale).round() as i32,
                        ],
                        size: [
                            (f64::from(s.width) / scale).round() as i32,
                            (f64::from(s.height) / scale).round() as i32,
                        ],
                        is_primary: primary_pos.is_some_and(|pp| pp == p) || i == 0,
                    }
                })
                .collect();
            if !monitors.is_empty() {
                self.shell.set_monitors(monitors);
            }

            let mut attrs = WindowAttributes::default()
                .with_title("DSD Umbra")
                .with_decorations(!self.options.offscreen)
                .with_visible(!self.options.offscreen);
            attrs = if self.options.physical_size {
                attrs.with_inner_size(PhysicalSize::new(
                    self.options.window_size[0],
                    self.options.window_size[1],
                ))
            } else {
                attrs.with_inner_size(LogicalSize::new(
                    f64::from(self.options.window_size[0]),
                    f64::from(self.options.window_size[1]),
                ))
            };
            Arc::new(event_loop.create_window(attrs).context("failed to create main window")?)
        };
        let phys = window.inner_size();
        let width = phys.width.max(1);
        let height = phys.height.max(1);

        let surface = self
            .gpu
            .instance()
            .create_surface(Arc::clone(&window))
            .context("failed to create main window wgpu surface")?;
        let caps = surface.get_capabilities(self.gpu.adapter());
        let format = select_surface_format(&caps)?;
        let present_mode = select_present_mode(&caps, self.options.smoke);
        let alpha_mode = caps
            .alpha_modes
            .iter()
            .copied()
            .find(|&m| m == wgpu::CompositeAlphaMode::Opaque)
            .unwrap_or(caps.alpha_modes[0]);
        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Srgb,
            width,
            height,
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: vec![],
        };
        surface.configure(self.gpu.device(), &surface_config);

        let mut imgui = Context::create();
        imgui.set_ini_filename::<PathBuf>(None).context("failed to configure imgui ini policy")?;
        let flags = imgui.io().config_flags()
            | ConfigFlags::DOCKING_ENABLE
            | ConfigFlags::VIEWPORTS_ENABLE
            | ConfigFlags::NAV_ENABLE_KEYBOARD;
        imgui.io_mut().set_config_flags(flags);
        imgui.enable_multi_viewport();

        let (font_regular, font_semibold) = UiShellState::load_fonts_into_context(
            &mut imgui,
            &self.assets_dir.join("fonts"),
            self.shell.theme(),
        )?;
        self.shell.set_dpi_scale(window.scale_factor() as f32);
        self.shell.apply_theme_to_context(&mut imgui);

        let mut platform = WinitPlatform::new(&mut imgui).context("WinitPlatform::new failed")?;
        platform
            .attach_window(Arc::clone(&window), HiDpiMode::Default, &mut imgui)
            .context("WinitPlatform::attach_window failed")?;
        platform.enable_viewports(&mut imgui).context("WinitPlatform::enable_viewports failed")?;

        let vp_surface_cfg = if self.options.smoke {
            WgpuViewportSurfaceConfig {
                present_mode: wgpu::PresentMode::AutoNoVsync,
                alpha_mode,
                desired_maximum_frame_latency: 2,
            }
        } else {
            WgpuViewportSurfaceConfig::from(&surface_config)
        };
        let init_info =
            WgpuInitInfo::new(self.gpu.device().clone(), self.gpu.queue().clone(), format)
                .with_instance(self.gpu.instance().clone())
                .with_adapter(self.gpu.adapter().clone())
                .with_viewport_surface_config(vp_surface_cfg);
        let mut renderer =
            WgpuRenderer::new(init_info, &mut imgui).context("WgpuRenderer::new failed")?;
        renderer.set_gamma_mode(GammaMode::Auto);
        let route = WinitViewportRoute::attach(&mut imgui, &platform, renderer)
            .map_err(|e| anyhow::anyhow!("WinitViewportRoute::attach failed: {e}"))?;

        let (icon_texture, icon_view) = upload_icon_atlas(&self.gpu);
        let icon_ext_id =
            route.register_external_texture(&icon_view).context("register SDF icon atlas")?;
        let icon_tex_id = icon_ext_id.texture_id();

        Ok(LiveRuntime {
            window,
            surface,
            surface_config,
            imgui,
            platform,
            route,
            offscreen_tex: None,
            _icon_texture: icon_texture,
            _icon_view: icon_view,
            _icon_ext_id: icon_ext_id,
            icon_tex_id,
            viewer_ext_id: None,
            viewer_tex_id: None,
            font_regular,
            font_semibold,
        })
    }

    fn render_frame(&mut self, event_loop: &ActiveEventLoop) {
        if self.runtime.is_none() {
            return;
        }

        if let Some(req) = self.shell.take_hardware_apply_request() {
            let new_cfg = GpuConfig {
                backend: backend_from_ui(req.backend),
                selector: AdapterSelector::parse(&req.adapter_selector),
            };
            let msg =
                format!("Switched GPU hardware ({} / {})", new_cfg.backend, req.adapter_selector);
            if let Err(e) = self.rebuild_gpu_runtime(event_loop, new_cfg, msg, false) {
                self.last_hw_notice = Some(format!("Hardware switch failed: {e}"));
                self.shell.viewer_mut().set_notice(format!("Hardware switch failed: {e}"));
                self.refresh_shell_hardware_status();
            } else {
                return;
            }
        }

        if self.gpu.is_lost() {
            let notice = format!(
                "GPU device recovered after device loss ({})",
                self.gpu.lost_reason().unwrap_or_else(|| "driver reset".to_owned())
            );
            tracing::warn!("{notice}");
            let cfg = self.options.gpu_config.clone();
            if let Err(e) = self.rebuild_gpu_runtime(event_loop, cfg, notice, true) {
                self.exit_error = Some(format!("device-loss recovery failed: {e:#}"));
                event_loop.exit();
            }
            return;
        }

        if let Some(updated) = self.budget_watcher.poll_changed() {
            let os = hardware::dxgi_to_os_snapshot(&updated);
            let budgets = self.gpu.budgets_with_os(os);
            self.gpu.ledger().apply_budgets(&budgets);
            self.viewer_gpu.set_budget(budgets.render_graph_bytes);
            self.dxgi_info = updated;
            self.budget_change_events += 1;
            self.refresh_shell_hardware_status();
        }

        let working = self.shell.viewer().working_space;
        let output = self.shell.viewer().output_display;
        // The record viewer shows the open project's timeline at the playhead (M3-10, frame
        // chosen by the audio clock while playing); without one it shows the startup scene.
        let record = self.shell.record_view().map(|(_, f, k)| (f, k));
        if record != self.viewer_shown {
            self.viewer_shown = record;
            self.viewer_dirty = true;
        }
        if self.viewer_dirty || self.shell.viewer().transform_dirty {
            let (project, frame) = match self.shell.record_view() {
                Some((p, f, _)) => (p, f),
                None => (&self.project, self.viewer_frame),
            };
            match self.viewer_gpu.render_frame(&self.gpu, project, frame, working, output) {
                Ok(recreated) => {
                    self.viewer_dirty = false;
                    self.shell.viewer_mut().transform_dirty = false;
                    let (vw, vh) = self.viewer_gpu.dimensions();
                    self.shell.viewer_mut().set_source_dimensions(vw, vh);
                    if let Some(rt) = self.runtime.as_mut()
                        && (recreated || rt.viewer_tex_id.is_none())
                        && let Some(view) = self.viewer_gpu.srgb_view()
                    {
                        if let Some(old_id) = rt.viewer_ext_id.take() {
                            let _ = rt.route.unregister_external_texture(old_id);
                        }
                        match rt.route.register_external_texture(view) {
                            Ok(ext_id) => {
                                rt.viewer_tex_id = Some(ext_id.texture_id());
                                rt.viewer_ext_id = Some(ext_id);
                            }
                            Err(e) => {
                                self.exit_error =
                                    Some(format!("register viewer external texture failed: {e}"));
                                event_loop.exit();
                                return;
                            }
                        }
                    }
                }
                Err(crate::render_ref::RenderError::Gpu(GpuError::DeviceLost(reason))) => {
                    let notice = format!("GPU device recovered after device loss ({reason})");
                    tracing::warn!("{notice}");
                    let cfg = self.options.gpu_config.clone();
                    if let Err(e) = self.rebuild_gpu_runtime(event_loop, cfg, notice, true) {
                        self.exit_error = Some(format!("device-loss recovery failed: {e:#}"));
                        event_loop.exit();
                    }
                    return;
                }
                // A frame of the user's project that cannot render (missing media, a clip kind
                // still Unsupported) is shown as a notice; the app keeps running with the project.
                Err(e) if self.viewer_shown.is_some() => {
                    self.viewer_dirty = false;
                    self.shell.viewer_mut().transform_dirty = false;
                    self.shell.viewer_mut().set_notice(format!("Viewer: {e}"));
                }
                Err(e) => {
                    self.exit_error = Some(format!("viewer render failed: {e}"));
                    event_loop.exit();
                    return;
                }
            }
        }

        let coords = self.shell.viewer().picked_coords;
        let picked = self.viewer_gpu.pick_pixel(coords[0], coords[1], working, output);
        self.shell.viewer_mut().picked = picked;

        let Some(rt) = self.runtime.as_mut() else {
            return;
        };

        let frame_start = Instant::now();
        let dpi = rt.window.scale_factor() as f32;
        self.shell.set_dpi_scale(dpi);
        self.shell.set_handles(ShellRenderHandles {
            icon_atlas_tex: Some(rt.icon_tex_id),
            viewer_tex: rt.viewer_tex_id,
            font_regular: Some(rt.font_regular),
            font_semibold: Some(rt.font_semibold),
        });

        if let Err(e) = rt.platform.prepare_frame(&mut rt.imgui, &rt.window) {
            self.exit_error = Some(format!("platform prepare_frame failed: {e}"));
            event_loop.exit();
            return;
        }

        if let Some(driver) = self.smoke_driver.as_mut() {
            driver.pre_frame(&mut self.shell, &mut rt.imgui);
        }

        // Help > Memory refreshes twice a second while open (ME-10).
        if self.shell.memory_panel_open()
            && self.memory_refreshed.is_none_or(|t| t.elapsed().as_millis() >= 500)
        {
            let snap = crate::mem_report::MemSnapshot::capture(&self.gpu);
            self.shell.set_memory_snapshot(snap.to_panel());
            self.memory_refreshed = Some(std::time::Instant::now());
        }

        let frame = rt.imgui.begin_frame();
        self.shell.draw(frame.ui());
        if let Err(e) = rt.platform.prepare_render(frame.ui(), &rt.window) {
            self.exit_error = Some(format!("platform prepare_render failed: {e}"));
            event_loop.exit();
            return;
        }

        let prepared = match rt.route.prepare(event_loop, frame) {
            Ok(p) => p,
            Err(e) => {
                self.exit_error = Some(format!("viewport prepare failed: {e}"));
                event_loop.exit();
                return;
            }
        };

        let main = match rt.route.complete_secondary(prepared, std::iter::empty()) {
            Ok(m) => m,
            Err(e) => {
                self.exit_error = Some(format!("secondary viewport completion failed: {e}"));
                event_loop.exit();
                return;
            }
        };

        // Optional screenshot capture on smoke walk (`UI_TOKENS` §8.4) BEFORE surface present.
        let screenshot_page = self.smoke_driver.as_ref().and_then(|d| d.pending_screenshot_page);

        let clear_rgba = self.shell.theme().colors.line.to_rgba_f32();
        let clear_color = wgpu::Color {
            r: f64::from(clear_rgba[0]),
            g: f64::from(clear_rgba[1]),
            b: f64::from(clear_rgba[2]),
            a: 1.0,
        };

        if let (Some(page), Some(dir)) = (screenshot_page, self.options.screenshot_dir.as_ref()) {
            let cap_sz = rt.window.inner_size();
            let cw = cap_sz.width.max(1);
            let ch = cap_sz.height.max(1);
            let spec = OffscreenCaptureSpec {
                format: rt.surface_config.format,
                width: cw,
                height: ch,
                clear_color,
                out_path: &dir.join(format!("umbra_{}.png", page.stable_id())),
            };
            if let Err(e) = capture_offscreen_page_png(&self.gpu, &rt.route, main, &spec) {
                self.exit_error = Some(format!("screenshot capture failed: {e:#}"));
                event_loop.exit();
                return;
            }
        } else if self.options.offscreen {
            let cap_sz = rt.window.inner_size();
            let cw = cap_sz.width.max(1);
            let ch = cap_sz.height.max(1);
            let needs_alloc =
                rt.offscreen_tex.as_ref().is_none_or(|t| t.width() != cw || t.height() != ch);
            if needs_alloc {
                rt.offscreen_tex = Some(self.gpu.alloc_texture(
                    MemPool::Viewer,
                    &wgpu::TextureDescriptor {
                        label: Some("umbra-ui-offscreen-target"),
                        size: wgpu::Extent3d { width: cw, height: ch, depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: rt.surface_config.format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::COPY_SRC,
                        view_formats: &[],
                    },
                ));
            }
            if let Some(ref tex) = rt.offscreen_tex {
                let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                let mut encoder =
                    self.gpu.device().create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("umbra-ui-offscreen-encoder"),
                    });
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("umbra-ui-offscreen-pass"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &view,
                            resolve_target: None,
                            depth_slice: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(clear_color),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        occlusion_query_set: None,
                        timestamp_writes: None,
                        multiview_mask: None,
                    });
                    if let Err(e) =
                        rt.route.record_main(main, &mut pass, FramebufferExtent::from_texture(tex))
                    {
                        drop(pass);
                        self.exit_error = Some(format!("record_main offscreen failed: {e}"));
                        event_loop.exit();
                        return;
                    }
                }
                self.gpu.queue().submit(std::iter::once(encoder.finish()));
                if self.options.smoke {
                    wait_for_gpu_completion(&self.gpu);
                }
            } else {
                drop(main);
            }
        } else {
            let acquired = match rt.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(tex) => Some((tex, false)),
                wgpu::CurrentSurfaceTexture::Suboptimal(tex) => Some((tex, true)),
                wgpu::CurrentSurfaceTexture::Lost => {
                    drop(main);
                    let notice =
                        "GPU swapchain/device lost; rebuilt pools, render graph, and viewer"
                            .to_owned();
                    let cfg = self.options.gpu_config.clone();
                    if let Err(e) = self.rebuild_gpu_runtime(event_loop, cfg, notice, true) {
                        self.exit_error = Some(format!("surface loss recovery failed: {e:#}"));
                        event_loop.exit();
                    }
                    return;
                }
                wgpu::CurrentSurfaceTexture::Outdated => {
                    let sz = rt.window.inner_size();
                    if sz.width > 0 && sz.height > 0 {
                        rt.surface_config.width = sz.width;
                        rt.surface_config.height = sz.height;
                        rt.surface.configure(self.gpu.device(), &rt.surface_config);
                    }
                    drop(main);
                    rt.window.request_redraw();
                    return;
                }
                wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                    None
                }
                wgpu::CurrentSurfaceTexture::Validation => {
                    drop(main);
                    self.exit_error = Some("surface validation failure".to_owned());
                    event_loop.exit();
                    return;
                }
            };

            if let Some((surface_tex, suboptimal)) = acquired {
                let view = surface_tex.texture.create_view(&wgpu::TextureViewDescriptor::default());
                let mut encoder =
                    self.gpu.device().create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("umbra-ui-main-encoder"),
                    });
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("umbra-ui-main-pass"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &view,
                            resolve_target: None,
                            depth_slice: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(clear_color),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        occlusion_query_set: None,
                        timestamp_writes: None,
                        multiview_mask: None,
                    });
                    let extent = FramebufferExtent::from_texture(&surface_tex.texture);
                    if let Err(e) = rt.route.record_main(main, &mut pass, extent) {
                        drop(pass);
                        self.exit_error = Some(format!("record_main failed: {e}"));
                        event_loop.exit();
                        return;
                    }
                }
                self.gpu.queue().submit(std::iter::once(encoder.finish()));
                if self.options.smoke {
                    wait_for_gpu_completion(&self.gpu);
                }
                self.gpu.queue().present(surface_tex);
                if suboptimal {
                    let sz = rt.window.inner_size();
                    if sz.width > 0 && sz.height > 0 {
                        rt.surface_config.width = sz.width;
                        rt.surface_config.height = sz.height;
                        rt.surface.configure(self.gpu.device(), &rt.surface_config);
                    }
                }
            } else {
                drop(main);
            }
        }

        let elapsed_ms = frame_start.elapsed().as_secs_f64() * 1000.0;
        self.rendered_frames = self.rendered_frames.saturating_add(1);

        if let Some(after) = self.options.lose_device_after
            && !self.simulated_loss_done
            && self.rendered_frames >= after
        {
            self.simulated_loss_done = true;
            self.gpu.mark_lost(format!("simulated device loss after {after} frames"));
        }

        if self.shell.quit_requested() {
            event_loop.exit();
            return;
        }

        if let Some(driver) = self.smoke_driver.as_mut() {
            let sampling_idle = matches!(driver.phase, SmokePhase::IdleMeasure(_));
            driver.post_frame(
                &mut self.shell,
                &rt.platform,
                &self.gpu,
                self.recovery_count,
                elapsed_ms,
            );
            if sampling_idle {
                self.smoke_idle_samples.push(elapsed_ms);
            }
            if matches!(driver.phase, SmokePhase::Finished) {
                if driver.failure.is_none() {
                    let mut sorted = self.smoke_idle_samples.clone();
                    sorted.sort_by(|a, b| a.total_cmp(b));
                    let p50 = percentile(&sorted, 0.50);
                    let p95 = percentile(&sorted, 0.95);
                    let max_ms = sorted.last().copied().unwrap_or(0.0);
                    let info = self.gpu.info();
                    let target_ms = idle_p95_target_ms(info.device_type);
                    if let Err(err) =
                        evaluate_idle_smoke_budget(info.device_type, p50, p95, max_ms, &info.name)
                    {
                        driver.failure = Some(err);
                    } else {
                        driver.report = Some(GuiSmokeReport {
                            adapter_name: info.name.clone(),
                            backend: format!("{:?}", info.backend),
                            pages_visited: driver.pages_visited.clone(),
                            workspace_roundtrip: driver.workspace_roundtrip,
                            viewer_pick_ok: driver.viewer_pick_ok,
                            viewer_pick_summary: driver.viewer_pick_summary.clone(),
                            monitors: self.shell.monitors().len(),
                            missing_monitor_fallback: self.shell.used_missing_monitor_fallback(),
                            tear_off_os_windows: driver.tear_off_os_windows,
                            redocked_os_windows: driver.redocked_os_windows,
                            shortcut_shift_6_page: driver.shortcut_shift_6_page,
                            device_loss_recoveries: self.recovery_count,
                            budget_watcher_registered: self.budget_watcher.is_registered(),
                            post_loss_golden_ok: driver.post_loss_golden_ok,
                            idle_frames: sorted.len(),
                            idle_p50_ms: p50,
                            idle_p95_ms: p95,
                            idle_max_ms: max_ms,
                            idle_target_ms: target_ms,
                            timeline_bench_max_ms: self
                                .options
                                .bench_timeline
                                .then(|| driver.timeline_ms.iter().copied().fold(0.0, f64::max)),
                            script_output: driver.script_output.clone(),
                        });
                    }
                }
                event_loop.exit();
                return;
            }
            rt.window.request_redraw();
        }
    }
}

impl ApplicationHandler for GuiRunner {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.runtime.is_some() {
            return;
        }
        match self.init_runtime(event_loop) {
            Ok(rt) => {
                rt.window.request_redraw();
                self.runtime = Some(rt);
            }
            Err(e) => {
                self.exit_error = Some(format!("{e:#}"));
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(rt) = self.runtime.as_mut() else {
            return;
        };
        let _ = rt.platform.handle_window_event(&mut rt.imgui, window_id, &event);

        let is_main = window_id == rt.window.id();
        match event {
            WindowEvent::CloseRequested if is_main => {
                event_loop.exit();
            }
            WindowEvent::Resized(new_size) if is_main => {
                if new_size.width > 0 && new_size.height > 0 {
                    rt.surface_config.width = new_size.width;
                    rt.surface_config.height = new_size.height;
                    rt.surface.configure(self.gpu.device(), &rt.surface_config);
                    rt.window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested if is_main => {
                self.render_frame(event_loop);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.options.offscreen && self.options.smoke {
            self.render_frame(event_loop);
        } else if let Some(rt) = self.runtime.as_ref() {
            rt.window.request_redraw();
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(rt) = self.runtime.take() {
            rt.shutdown();
        }
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p.clamp(0.0, 1.0)).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

struct OffscreenCaptureSpec<'a> {
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
    clear_color: wgpu::Color,
    out_path: &'a Path,
}

fn capture_offscreen_page_png(
    gpu: &GpuDevice,
    route: &WinitViewportRoute,
    main: dear_imgui_wgpu::multi_viewport::WgpuPreparedMainFrame<'_>,
    spec: &OffscreenCaptureSpec<'_>,
) -> anyhow::Result<()> {
    let device = gpu.device();
    let queue = gpu.queue();
    let (format, width, height, clear_color, out_path) =
        (spec.format, spec.width, spec.height, spec.clear_color, spec.out_path);
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tex = gpu.alloc_texture(
        MemPool::Viewer,
        &wgpu::TextureDescriptor {
            label: Some("umbra-ui-par-capture"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        },
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("umbra-ui-par-capture-encoder"),
    });
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("umbra-ui-par-capture-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear_color),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            occlusion_query_set: None,
            timestamp_writes: None,
            multiview_mask: None,
        });
        route
            .record_main(main, &mut pass, FramebufferExtent::from_texture(&tex))
            .map_err(|e| anyhow::anyhow!("{e}"))?;
    }
    let bytes_per_row = (width * 4).div_ceil(256) * 256;
    let buf = gpu.alloc_buffer(
        MemPool::Staging,
        &wgpu::BufferDescriptor {
            label: Some("umbra-ui-par-readback"),
            size: u64::from(bytes_per_row) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        },
    );
    encoder.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    queue.submit(std::iter::once(encoder.finish()));

    let slice = buf.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv()??;

    let mapped = slice.get_mapped_range()?;
    let is_bgra =
        matches!(format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height as usize {
        let row_start = y * bytes_per_row as usize;
        let row = &mapped[row_start..row_start + (width as usize * 4)];
        if is_bgra {
            for px in row.as_chunks::<4>().0 {
                rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
        } else {
            rgba.extend_from_slice(row);
        }
    }
    drop(mapped);
    buf.unmap();
    let img =
        image::RgbaImage::from_raw(width, height, rgba).context("failed to build PNG buffer")?;
    img.save(out_path)?;
    Ok(())
}

/// FFmpeg probe mapped to the pool's metadata (`app.import_media`, EMAD 3.1).
fn probe_metadata(path: &Path) -> Result<umbra_core::project::MediaMetadata, String> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("cin")) {
        let h = umbra_app::image_seq::read_cineon_header(path).map_err(|e| e.to_string())?;
        return Ok(umbra_core::project::MediaMetadata {
            width: h.width,
            height: h.height,
            codec: "cineon".to_owned(),
            pixel_format: "rgb10".to_owned(),
            bit_depth: h.bit_depth,
            ..umbra_core::project::MediaMetadata::default()
        });
    }
    let p = match umbra_ffi::probe_media(&path.to_string_lossy()) {
        Ok(p) => p,
        // PNG and EXR stills have native readers, so they import without FFmpeg.
        Err(e) => {
            let ext = path.extension().and_then(|s| s.to_str()).map(str::to_ascii_lowercase);
            if !matches!(ext.as_deref(), Some("png" | "exr")) {
                return Err(e.to_string());
            }
            let img =
                umbra_app::image_seq::read_image_frame(path).map_err(|n| format!("{e}; {n}"))?;
            return Ok(umbra_core::project::MediaMetadata {
                width: img.width() as u32,
                height: img.height() as u32,
                codec: ext.unwrap_or_default(),
                ..umbra_core::project::MediaMetadata::default()
            });
        }
    };
    Ok(umbra_core::project::MediaMetadata {
        width: p.width,
        height: p.height,
        frame_rate: (p.fps_num > 0 && p.fps_den > 0)
            .then_some(umbra_core::time::Rational { num: p.fps_num, den: p.fps_den }),
        duration_frames: p.duration_frames,
        codec: p.codec,
        pixel_format: p.pixel_format,
        bit_depth: p.bit_depth,
        audio_channels: p.audio_channels,
        audio_sample_rate: p.audio_sample_rate,
        start_timecode_frame: p.start_timecode_frame,
        ..umbra_core::project::MediaMetadata::default()
    })
}

/// Photo page callbacks (M3-17): the CPU reference renders the graded still for the histogram
/// and Quick Export. shortcut: CPU grade, move to the GPU renderer when stills exceed ~24 MP.
fn photo_backend() -> PhotoBackend {
    fn preview(p: &Project, id: umbra_core::ids::MediaId) -> Result<Project, String> {
        umbra_ui::photo_page::preview_project(p, id)
            .ok_or_else(|| "still is not in the pool".to_owned())
    }
    PhotoBackend {
        render: Arc::new(|p, id| {
            let img = crate::render_ref::render_frame(&preview(p, id)?, 0, None)
                .map_err(|e| e.to_string())?;
            let px = img.pixels().map(|q| q.0.map(|c| f32::from(c) / 255.0)).collect();
            Ok((img.width(), img.height(), px))
        }),
        export: Arc::new(|p, id, preset, dir| {
            let still = preview(p, id)?;
            let name = p.media_pool.item(id).map_or("still", |m| m.name.as_str()).to_owned();
            match preset {
                QuickExport::Png8 => {
                    let out = dir.join(format!("{name}_umbra.png"));
                    let img = crate::render_ref::render_frame(&still, 0, None)
                        .map_err(|e| e.to_string())?;
                    img.save(&out).map_err(|e| e.to_string())?;
                    Ok(out)
                }
                QuickExport::ExrHalf => {
                    use umbra_app::image_seq::{ExrCompression, ExrPixels, write_exr_rgba};
                    let out = dir.join(format!("{name}_umbra.exr"));
                    let px = crate::render_ref::render_linear(&still, 0, None)
                        .map_err(|e| e.to_string())?;
                    let flat: Vec<f32> = px.iter().flatten().copied().collect();
                    let (w, h) = (
                        still.settings.timeline_width as usize,
                        still.settings.timeline_height as usize,
                    );
                    write_exr_rgba(
                        &out,
                        w,
                        h,
                        ExrCompression::Zip16,
                        None,
                        &ExrPixels::half_from_rgba32f(&flat),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(out)
                }
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Import the real Cineon sequence through the app's probe and render one frame on the CPU
    /// reference (M3-19) when `UMBRA_CINEON_SAMPLES` names its folder; unset on CI.
    #[test]
    fn cineon_sample_imports_and_renders() -> Result<(), Box<dyn std::error::Error>> {
        use umbra_core::project::MediaKind;
        use umbra_core::time::{FrameRange, Rational};
        use umbra_core::timeline::{Clip, ClipSource, Timeline};
        let Some(dir) = std::env::var_os("UMBRA_CINEON_SAMPLES") else {
            eprintln!("SKIPPED gui Cineon sample import (UMBRA_CINEON_SAMPLES unset)");
            return Ok(());
        };
        let mut p = Project::new("cineon");
        let plan = umbra_core::media::plan_import(
            &p.media_pool,
            &[std::path::PathBuf::from(dir)],
            umbra_core::media::MASTER_BIN,
            &probe_metadata,
        );
        assert!(plan.skipped.is_empty(), "{:?}", plan.skipped);
        let [item] = plan.items.as_slice() else { return Err("expected one clip".into()) };
        assert_eq!(item.kind, MediaKind::ImageSequence);
        assert_eq!((item.metadata.width, item.metadata.height), (4096, 1716));
        let id = item.id;
        p.media_pool.items = plan.items;
        p.settings.timeline_width = 1024;
        p.settings.timeline_height = 429;
        let mut tl = Timeline::new("Main", Rational::FPS_24);
        tl.video_tracks[0].insert_clip(Clip::new(
            "c",
            ClipSource::Media(id),
            FrameRange::new(0, 4),
        ))?;
        p.active_timeline = Some(tl.id);
        p.timelines.push(tl);
        let img = crate::render_ref::render_frame(&p, 2, None)?;
        let lit = img.pixels().filter(|q| q.0[..3].iter().any(|&c| c > 8)).count();
        assert!(lit > img.pixels().len() / 2, "rendered frame is mostly black ({lit} lit)");
        Ok(())
    }

    #[test]
    fn idle_p95_targets_match_adapter_classes() {
        assert_eq!(idle_p95_target_ms(wgpu::DeviceType::DiscreteGpu), Some(8.0));
        assert_eq!(idle_p95_target_ms(wgpu::DeviceType::IntegratedGpu), Some(16.6));
        assert_eq!(idle_p95_target_ms(wgpu::DeviceType::Cpu), None);
    }

    #[test]
    fn idle_smoke_budget_enforces_discrete_and_integrated_limits() {
        assert!(
            evaluate_idle_smoke_budget(wgpu::DeviceType::DiscreteGpu, 3.0, 8.0, 8.5, "RTX").is_ok()
        );
        let discrete_res =
            evaluate_idle_smoke_budget(wgpu::DeviceType::DiscreteGpu, 6.0, 8.01, 9.0, "RTX");
        assert!(discrete_res.is_err());
        if let Err(err) = discrete_res {
            assert!(err.contains("8.0 ms"));
            assert!(err.contains("8.010 ms"));
        }

        assert!(
            evaluate_idle_smoke_budget(wgpu::DeviceType::IntegratedGpu, 7.0, 16.5, 17.0, "Intel")
                .is_ok()
        );
        let integrated_res =
            evaluate_idle_smoke_budget(wgpu::DeviceType::IntegratedGpu, 12.0, 16.7, 18.0, "Intel");
        assert!(integrated_res.is_err());
        if let Err(err) = integrated_res {
            assert!(err.contains("16.6 ms"));
            assert!(err.contains("16.700 ms"));
        }

        assert!(
            evaluate_idle_smoke_budget(wgpu::DeviceType::Cpu, 15.0, 25.0, 30.0, "WARP").is_ok()
        );
    }
}
