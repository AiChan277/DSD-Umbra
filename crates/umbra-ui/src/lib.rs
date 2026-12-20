//! # umbra-ui
//!
//! UI-side contracts (`docs/ARCHITECTURE.md` §10). M1 renders them with
//! Dear ImGui (docking + multi-viewport) through `dear-imgui-rs` on the engine's
//! `wgpu` device (ADR-0002). Everything here is renderer-agnostic and testable headless:
//!
//! * [`pages`] — the six bottom-switcher pages and their panels.
//! * [`theme`] — theme & density engine (TOML), tokens mirrored in `docs/UI_TOKENS.md`.
//! * [`icons`] — build-time SDF icon atlas built from `docs/design/icons/**/*.svg`.
//! * [`commands`] — command registry + keymap presets (DaVinci / Premiere / Blender).
//! * [`workspace`] — multi-window workspace presets (tear-off layout persistence).

pub mod color_palettes;
pub mod commands;
pub mod composite_page;
pub mod cut_page;
pub mod deliver;
pub mod graph_editor;
pub mod hardware;
pub mod i18n;
pub mod icons;
pub mod inspector;
pub mod lua_script;
pub mod menus;
pub mod node_editor;
pub mod pages;
pub mod panel_content;
pub mod panels;
pub mod photo_page;
pub mod preferences;
pub mod project_manager;
pub mod rig_editor;
pub mod scopes_panel;
pub mod script;
pub mod shell;
pub mod theme;
pub mod timeline_view;
pub mod viewer;
pub mod workspace;
