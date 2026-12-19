//! Command registry and keymaps (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §12.4).
//!
//! Every user action is a command with a stable dotted id (`edit.ripple_delete`).
//! Menus, toolbar buttons, keymaps, the command palette, Lua/Rhai macros and
//! the CLI all invoke the same dispatcher. Keymaps are TOML files in
//! `assets/keymaps/`; a user overlay (`<data>/keymap.toml`) adds or removes
//! bindings on top of the active preset (`davinci`, `premiere`, `blender`).

use crate::pages::Page;
use dear_imgui_rs::{Key, KeyMods, Ui};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use thiserror::Error;

include!(concat!(env!("OUT_DIR"), "/builtin_keymaps.rs"));

/// Context scope within which a shortcut binding applies (`EMAD 12.4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CommandContext {
    Global,
    Page(Page),
}

impl CommandContext {
    /// Default execution scope inferred from a command id's prefix.
    #[must_use]
    pub const fn from_command_id(id: &str) -> Self {
        let b = id.as_bytes();
        if starts_with_bytes(b, b"media.") {
            Self::Page(Page::Media)
        } else if starts_with_bytes(b, b"photo.") {
            Self::Page(Page::Photo)
        } else if starts_with_bytes(b, b"cut.") {
            Self::Page(Page::Cut)
        } else if starts_with_bytes(b, b"edit.") {
            Self::Page(Page::Edit)
        } else if starts_with_bytes(b, b"stage.") {
            Self::Page(Page::Stage)
        } else if starts_with_bytes(b, b"color.") {
            Self::Page(Page::Color)
        } else if starts_with_bytes(b, b"audio.") {
            Self::Page(Page::Audio)
        } else if starts_with_bytes(b, b"deliver.") {
            Self::Page(Page::Deliver)
        } else {
            Self::Global
        }
    }

    /// Human-readable scope label shown in the Command Palette and Keyboard Customisation dialog.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Global => "Global",
            Self::Page(Page::Media) => "Media",
            Self::Page(Page::Photo) => "Photo",
            Self::Page(Page::Cut) => "Cut",
            Self::Page(Page::Edit) => "Edit",
            Self::Page(Page::Stage) => "Stage",
            Self::Page(Page::Color) => "Color",
            Self::Page(Page::Audio) => "Audio",
            Self::Page(Page::Deliver) => "Deliver",
        }
    }
}

const fn starts_with_bytes(haystack: &[u8], prefix: &[u8]) -> bool {
    if haystack.len() < prefix.len() {
        return false;
    }
    let mut i = 0;
    while i < prefix.len() {
        if haystack[i] != prefix[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether a command currently has a live handler or is intentionally disabled
/// with its owning task id (`R-02` / `M1-10` acceptance).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandAvailability {
    Active,
    DisabledUntil { task: &'static str, reason: &'static str },
}

impl CommandAvailability {
    #[must_use]
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Active)
    }
}

/// Full metadata entry for a registered command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub category: &'static str,
    pub context: CommandContext,
    pub availability: CommandAvailability,
}

const fn spec(
    id: &'static str,
    title: &'static str,
    category: &'static str,
    availability: CommandAvailability,
) -> CommandSpec {
    CommandSpec { id, title, category, context: CommandContext::from_command_id(id), availability }
}

const ACTIVE: CommandAvailability = CommandAvailability::Active;

const fn until(task: &'static str, reason: &'static str) -> CommandAvailability {
    CommandAvailability::DisabledUntil { task, reason }
}

/// Complete registry of command specs (`EMAD 12.4`).
pub const COMMAND_SPECS: &[CommandSpec] = &[
    spec("page.media", "Switch to Media page", "Workspace", ACTIVE),
    spec("page.photo", "Switch to Photo page", "Workspace", ACTIVE),
    spec("page.cut", "Switch to Cut page", "Workspace", ACTIVE),
    spec("page.edit", "Switch to Edit page", "Workspace", ACTIVE),
    spec("page.stage", "Switch to Stage page", "Workspace", ACTIVE),
    spec("page.color", "Switch to Color page", "Workspace", ACTIVE),
    spec("page.audio", "Switch to Audio page", "Workspace", ACTIVE),
    spec("page.deliver", "Switch to Deliver page", "Workspace", ACTIVE),
    spec("app.undo", "Undo", "Edit", ACTIVE),
    spec("app.redo", "Redo", "Edit", ACTIVE),
    spec("app.new_project", "New project", "File", ACTIVE),
    spec("app.save", "Save project", "File", ACTIVE),
    spec("app.project_manager", "Project Manager", "File", ACTIVE),
    spec("app.project_settings", "Project Settings", "File", ACTIVE),
    spec("app.import_media", "Import media", "File", ACTIVE),
    spec("app.preferences", "Preferences", "App", ACTIVE),
    spec("app.command_palette", "Command palette", "App", ACTIVE),
    spec("app.keyboard_customization", "Keyboard customization", "App", ACTIVE),
    spec("app.quit", "Exit", "File", ACTIVE),
    spec("window.tear_off_panel", "Move focused panel to a new window", "Workspace", ACTIVE),
    spec("window.save_workspace", "Save workspace preset", "Workspace", ACTIVE),
    spec("window.reset_workspace", "Reset UI layout", "Workspace", ACTIVE),
    spec("window.load_workspace_default", "Workspace: Umbra Default", "Workspace", ACTIVE),
    spec("window.load_workspace_dual", "Workspace: Dual Monitor Grading", "Workspace", ACTIVE),
    spec("window.load_workspace_stage", "Workspace: Stage Animator", "Workspace", ACTIVE),
    spec("window.load_workspace_compact", "Workspace: Compact Laptop", "Workspace", ACTIVE),
    spec("window.keymap_default", "DaVinci Resolve", "Workspace", ACTIVE),
    spec("window.keymap_premiere", "Keymap: Premiere Pro", "Workspace", ACTIVE),
    spec("window.keymap_blender", "Keymap: Blender", "Workspace", ACTIVE),
    spec("view.show_page_navigation", "Show page navigation", "View", ACTIVE),
    spec("view.show_page_icons_and_labels", "Page bar: Icons and labels", "View", ACTIVE),
    spec("view.show_page_icons_only", "Page bar: Icons only", "View", ACTIVE),
    spec("transport.play_forward", "Play forward (J/K/L: L)", "Playback", ACTIVE),
    spec("transport.play_reverse", "Play reverse (J)", "Playback", ACTIVE),
    spec("transport.stop", "Stop (K)", "Playback", ACTIVE),
    spec("transport.toggle_play", "Play / Stop", "Playback", ACTIVE),
    spec("transport.prev_frame", "Previous frame", "Playback", ACTIVE),
    spec("transport.next_frame", "Next frame", "Playback", ACTIVE),
    spec("transport.prev_edit", "Previous edit", "Playback", ACTIVE),
    spec("transport.next_edit", "Next edit", "Playback", ACTIVE),
    spec("mark.in", "Mark in", "Mark", ACTIVE),
    spec("mark.out", "Mark out", "Mark", ACTIVE),
    spec("mark.clear_in_out", "Clear in and out", "Mark", ACTIVE),
    spec("mark.add_marker", "Add marker", "Mark", ACTIVE),
    spec("edit.insert", "Insert edit", "Timeline", ACTIVE),
    spec("edit.overwrite", "Overwrite edit", "Timeline", ACTIVE),
    spec("edit.replace", "Replace edit", "Timeline", ACTIVE),
    spec("edit.place_on_top", "Place on top", "Timeline", ACTIVE),
    spec("edit.append", "Append to end of timeline", "Timeline", ACTIVE),
    spec("edit.blade", "Split clip at playhead", "Timeline", ACTIVE),
    spec("edit.ripple_delete", "Ripple delete", "Edit", ACTIVE),
    spec("edit.lift", "Lift", "Edit", ACTIVE),
    spec("edit.extract", "Extract", "Edit", ACTIVE),
    spec("edit.delete", "Delete (lift)", "Edit", ACTIVE),
    spec("edit.select_mode", "Selection mode", "Trim", ACTIVE),
    spec("edit.trim_mode", "Trim edit mode", "Trim", ACTIVE),
    spec("edit.blade_mode", "Blade edit mode", "Trim", ACTIVE),
    spec("edit.slip", "Slip", "Trim", ACTIVE),
    spec("edit.slide", "Slide", "Trim", ACTIVE),
    spec("edit.roll", "Roll edit", "Trim", ACTIVE),
    spec("edit.ripple_trim_start", "Ripple trim start to playhead", "Trim", ACTIVE),
    spec("edit.ripple_trim_end", "Ripple trim end to playhead", "Trim", ACTIVE),
    spec("edit.select_clips_forward", "Select clips forward", "Timeline", ACTIVE),
    spec("edit.link_toggle", "Toggle linked selection", "Timeline", ACTIVE),
    spec("edit.snapping_toggle", "Toggle snapping", "Timeline", ACTIVE),
    spec("edit.add_transition", "Add standard transition", "Timeline", ACTIVE),
    spec(
        "edit.compound_clip",
        "New compound clip",
        "Clip",
        until("M3-07", "Compound clip creation wired in M3-07"),
    ),
    spec("edit.retime_controls", "Retime controls", "Clip", ACTIVE),
    spec(
        "color.add_serial",
        "Add serial node",
        "Color",
        until("M4-04", "Color node graph editor wired in M4-04"),
    ),
    spec(
        "color.add_serial_before",
        "Add serial node before",
        "Color",
        until("M4-04", "Color node graph editor wired in M4-04"),
    ),
    spec(
        "color.add_parallel",
        "Add parallel node",
        "Color",
        until("M4-04", "Color node graph editor wired in M4-04"),
    ),
    spec(
        "color.add_layer",
        "Add layer node",
        "Color",
        until("M4-04", "Color node graph editor wired in M4-04"),
    ),
    spec(
        "color.add_outside",
        "Add outside node",
        "Color",
        until("M4-04", "Color node graph editor wired in M4-04"),
    ),
    spec(
        "color.add_splitter_combiner",
        "Add splitter/combiner nodes",
        "Color",
        until("M4-04", "Color node graph editor wired in M4-04"),
    ),
    spec(
        "color.append_node",
        "Append node at end of tree",
        "Color",
        until("M4-04", "Color node graph editor wired in M4-04"),
    ),
    spec(
        "color.add_serial_cpw",
        "Add serial node with circular window",
        "Color",
        until("M4-04", "Color node graph editor wired in M4-04"),
    ),
    spec(
        "color.add_serial_lpw",
        "Add serial node with linear window",
        "Color",
        until("M4-04", "Color node graph editor wired in M4-04"),
    ),
    spec(
        "color.add_serial_ppw",
        "Add serial node with polygon window",
        "Color",
        until("M4-04", "Color node graph editor wired in M4-04"),
    ),
    spec(
        "color.add_serial_pcw",
        "Add serial node with curve window",
        "Color",
        until("M4-04", "Color node graph editor wired in M4-04"),
    ),
    spec(
        "color.toggle_node",
        "Enable/disable current node",
        "Color",
        until("M4-04", "Color node toggle wired in M4-04"),
    ),
    spec(
        "color.toggle_all_nodes",
        "Enable/disable all nodes",
        "Color",
        until("M4-04", "Color node tree toggle wired in M4-04"),
    ),
    spec(
        "color.bypass_all",
        "Bypass all grades",
        "Color",
        until("M4-11", "Grade bypass viewer toggle wired in M4-11"),
    ),
    spec(
        "color.highlight",
        "Highlight (qualifier view)",
        "Color",
        until("M4-11", "Highlight qualifier view wired in M4-11"),
    ),
    spec(
        "color.highlight_bw",
        "Highlight black and white",
        "Color",
        until("M4-11", "Highlight B/W view wired in M4-11"),
    ),
    spec(
        "color.grab_still",
        "Grab still",
        "Color",
        until("M5-07", "Gallery still capture wired in M5-07"),
    ),
    spec(
        "color.split_wipe",
        "Toggle split-screen wipe",
        "Color",
        until("M4-11", "Color split-screen wipe wired in M4-11"),
    ),
    spec(
        "color.reset_node",
        "Reset selected node",
        "Color",
        until("M4-04", "Color node reset wired in M4-04"),
    ),
    spec(
        "color.prev_node",
        "Previous node",
        "Color",
        until("M4-04", "Color node selection wired in M4-04"),
    ),
    spec(
        "color.next_node",
        "Next node",
        "Color",
        until("M4-04", "Color node selection wired in M4-04"),
    ),
    spec(
        "stage.toggle_quad_view",
        "Toggle Camera/Top/Side split view",
        "Stage",
        until("M6-02", "Stage multiplane quad view wired in M6-02"),
    ),
    spec(
        "stage.add_keyframe",
        "Add keyframe",
        "Stage",
        until("M6-01", "Stage property keyframing wired in M6-01"),
    ),
    spec(
        "stage.graph_editor",
        "Toggle graph editor",
        "Stage",
        until("M6-08", "Stage curve graph editor wired in M6-08"),
    ),
    spec(
        "deliver.add_to_queue",
        "Add to render queue",
        "Playback",
        until("M7-15", "Deliver queue wired in M7-15"),
    ),
    spec(
        "deliver.render_all",
        "Render all",
        "Playback",
        until("M7-15", "Deliver execution wired in M7-15"),
    ),
    spec("media.new_bin", "New Bin", "File", ACTIVE),
    spec("timeline.new_timeline", "New Timeline", "File", ACTIVE),
    spec("app.import_timeline", "Import Timeline", "File", ACTIVE),
    spec("app.export_timeline", "Export Timeline", "File", ACTIVE),
    spec("media.relink", "Relink Media", "File", ACTIVE),
    spec("edit.cut", "Cut", "Edit", ACTIVE),
    spec("edit.copy", "Copy", "Edit", ACTIVE),
    spec("edit.paste", "Paste", "Edit", ACTIVE),
    spec("edit.paste_attributes", "Paste Attributes", "Edit", ACTIVE),
    spec("edit.select_all", "Select All", "Edit", ACTIVE),
    spec("edit.deselect_all", "Deselect All", "Edit", ACTIVE),
    spec("edit.fit_to_fill", "Fit to Fill", "Edit", ACTIVE),
    spec("edit.ripple_overwrite", "Ripple Overwrite", "Edit", ACTIVE),
    spec("edit.dynamic_trim", "Dynamic Trim Mode", "Trim", ACTIVE),
    spec("edit.extend_edit", "Extend Edit", "Trim", ACTIVE),
    spec("edit.nudge_left", "Nudge One Frame Left", "Trim", ACTIVE),
    spec("edit.nudge_right", "Nudge One Frame Right", "Trim", ACTIVE),
    spec("timeline.auto_select_toggle", "Auto Select", "Timeline", ACTIVE),
    spec("timeline.settings", "Timeline Settings", "Timeline", ACTIVE),
    spec("clip.enable_toggle", "Enable Clip", "Clip", ACTIVE),
    spec("clip.change_speed", "Change Clip Speed", "Clip", ACTIVE),
    spec("clip.color", "Clip Color", "Clip", ACTIVE),
    spec("mark.clear_in", "Clear In", "Mark", ACTIVE),
    spec("mark.clear_out", "Clear Out", "Mark", ACTIVE),
    spec("mark.prev_marker", "Previous Marker", "Mark", ACTIVE),
    spec("mark.next_marker", "Next Marker", "Mark", ACTIVE),
    spec(
        "view.cinema_mode",
        "Cinema Viewer",
        "View",
        until("M3-02", "Full-screen viewer with the source viewer in M3-02"),
    ),
    spec("view.scopes", "Video Scopes", "View", until("M4-11", "GPU scopes in M4-11")),
    spec("playback.loop_toggle", "Loop", "Playback", until("M3-10", "Playback engine in M3-10")),
    spec(
        "playback.proxy_toggle",
        "Use Proxy Media if Available",
        "Playback",
        until("M3-10", "Playback proxy switching in M3-10"),
    ),
    spec(
        "playback.render_cache",
        "Render Cache",
        "Playback",
        until("M3-10", "Render cache playback in M3-10"),
    ),
    spec("audio.mixer", "Mixer", "Audio", until("M7-11", "EQ, dynamics and bus mix in M7-11")),
    spec(
        "audio.normalize_levels",
        "Normalize Audio Levels",
        "Audio",
        until("M7-11", "Audio page processing in M7-11"),
    ),
    spec("view.safe_area", "Safe Area", "View", ACTIVE),
    // Cut page (M3-16): edit buttons, insert mode menu, Source Tape, multiview, libraries.
    spec("cut.smart_insert", "Smart Insert", "Edit", ACTIVE),
    spec("cut.append", "Append", "Edit", ACTIVE),
    spec("cut.ripple_overwrite", "Ripple Overwrite", "Edit", ACTIVE),
    spec("cut.close_up", "Close Up", "Edit", ACTIVE),
    spec("cut.place_on_top", "Place On Top", "Edit", ACTIVE),
    spec("cut.source_overwrite", "Source Overwrite", "Edit", ACTIVE),
    spec("cut.insert_video_audio", "Insert Video and Audio", "Edit", ACTIVE),
    spec("cut.insert_video", "Insert Video Only", "Edit", ACTIVE),
    spec("cut.insert_audio", "Insert Audio Only", "Edit", ACTIVE),
    spec("cut.source_tape", "Source Tape", "View", ACTIVE),
    spec("cut.multiview", "Multiview", "View", ACTIVE),
    spec("edit.add_title", "Add Text title", "Timeline", ACTIVE),
    spec("edit.add_solid", "Add Solid Color", "Timeline", ACTIVE),
    spec("timeline.zoom_in", "Zoom In", "View", ACTIVE),
    spec("timeline.zoom_out", "Zoom Out", "View", ACTIVE),
    spec("timeline.zoom_fit", "Zoom to Fit", "View", ACTIVE),
    spec("help.memory", "Memory", "Help", ACTIVE),
    spec("help.about", "About DSD Umbra", "Help", ACTIVE),
    spec(
        "script.console",
        "Toggle script console",
        "Workspace",
        until("M7-17", "Lua/Rhai script console wired in M7-17"),
    ),
    // M3-PAR: Select Clips Forward on this track [RM21 p.900] and the Photo page shortcuts
    // [RM21 p.580].
    spec(
        "edit.select_clips_forward_track",
        "Select clips forward on this track",
        "Timeline",
        ACTIVE,
    ),
    spec("photo.rating_0", "Clear rating", "Photo", ACTIVE),
    spec("photo.rating_1", "Rate 1 star", "Photo", ACTIVE),
    spec("photo.rating_2", "Rate 2 stars", "Photo", ACTIVE),
    spec("photo.rating_3", "Rate 3 stars", "Photo", ACTIVE),
    spec("photo.rating_4", "Rate 4 stars", "Photo", ACTIVE),
    spec("photo.rating_5", "Rate 5 stars", "Photo", ACTIVE),
    spec("photo.good", "Tag good take", "Photo", ACTIVE),
    spec("photo.reject", "Tag rejected take", "Photo", ACTIVE),
    spec("photo.rotate_left", "Rotate left", "Photo", ACTIVE),
    spec("photo.rotate_right", "Rotate right", "Photo", ACTIVE),
    spec("photo.flip_h", "Flip horizontal", "Photo", ACTIVE),
    spec("photo.flip_v", "Flip vertical", "Photo", ACTIVE),
    spec("photo.reset", "Reset photo", "Photo", ACTIVE),
    spec(
        "photo.remove_effects",
        "Remove all photo effects",
        "Photo",
        until("M6-09", "Photo page effects arrive in M6-09"),
    ),
    spec("photo.reset_all", "Remove and reset all", "Photo", ACTIVE),
    spec("photo.next", "Select next photo", "Photo", ACTIVE),
    spec("photo.prev", "Select previous photo", "Photo", ACTIVE),
    spec(
        "photo.effects_search",
        "Effects search",
        "Photo",
        until("M6-09", "Photo page effects arrive in M6-09"),
    ),
];

/// Legacy `(id, title)` command slice retained for compatibility (`EMAD 12.4`).
pub const COMMANDS: &[(&str, &str)] = &[
    ("page.media", "Switch to Media page"),
    ("page.photo", "Switch to Photo page"),
    ("page.cut", "Switch to Cut page"),
    ("page.edit", "Switch to Edit page"),
    ("page.stage", "Switch to Stage page"),
    ("page.color", "Switch to Color page"),
    ("page.audio", "Switch to Audio page"),
    ("page.deliver", "Switch to Deliver page"),
    ("app.undo", "Undo"),
    ("app.redo", "Redo"),
    ("app.new_project", "New project"),
    ("app.save", "Save project"),
    ("app.project_manager", "Project Manager"),
    ("app.project_settings", "Project Settings"),
    ("app.import_media", "Import media"),
    ("app.preferences", "Preferences"),
    ("app.command_palette", "Command palette"),
    ("app.keyboard_customization", "Keyboard customization"),
    ("app.quit", "Exit"),
    ("window.tear_off_panel", "Move focused panel to a new window"),
    ("window.save_workspace", "Save workspace preset"),
    ("window.reset_workspace", "Reset UI layout"),
    ("window.load_workspace_default", "Workspace: Umbra Default"),
    ("window.load_workspace_dual", "Workspace: Dual Monitor Grading"),
    ("window.load_workspace_stage", "Workspace: Stage Animator"),
    ("window.load_workspace_compact", "Workspace: Compact Laptop"),
    ("window.keymap_default", "DaVinci Resolve"),
    ("window.keymap_premiere", "Keymap: Premiere Pro"),
    ("window.keymap_blender", "Keymap: Blender"),
    ("view.show_page_navigation", "Show page navigation"),
    ("view.show_page_icons_and_labels", "Page bar: Icons and labels"),
    ("view.show_page_icons_only", "Page bar: Icons only"),
    ("transport.play_forward", "Play forward (J/K/L: L)"),
    ("transport.play_reverse", "Play reverse (J)"),
    ("transport.stop", "Stop (K)"),
    ("transport.toggle_play", "Play / Stop"),
    ("transport.prev_frame", "Previous frame"),
    ("transport.next_frame", "Next frame"),
    ("transport.prev_edit", "Previous edit"),
    ("transport.next_edit", "Next edit"),
    ("mark.in", "Mark in"),
    ("mark.out", "Mark out"),
    ("mark.clear_in_out", "Clear in and out"),
    ("mark.add_marker", "Add marker"),
    ("edit.insert", "Insert edit"),
    ("edit.overwrite", "Overwrite edit"),
    ("edit.replace", "Replace edit"),
    ("edit.place_on_top", "Place on top"),
    ("edit.append", "Append to end of timeline"),
    ("edit.blade", "Split clip at playhead"),
    ("edit.ripple_delete", "Ripple delete"),
    ("edit.lift", "Lift"),
    ("edit.extract", "Extract"),
    ("edit.delete", "Delete (lift)"),
    ("edit.select_mode", "Selection mode"),
    ("edit.trim_mode", "Trim edit mode"),
    ("edit.blade_mode", "Blade edit mode"),
    ("edit.slip", "Slip"),
    ("edit.slide", "Slide"),
    ("edit.roll", "Roll edit"),
    ("edit.ripple_trim_start", "Ripple trim start to playhead"),
    ("edit.ripple_trim_end", "Ripple trim end to playhead"),
    ("edit.select_clips_forward", "Select clips forward"),
    ("edit.link_toggle", "Toggle linked selection"),
    ("edit.snapping_toggle", "Toggle snapping"),
    ("edit.add_transition", "Add standard transition"),
    ("edit.compound_clip", "New compound clip"),
    ("edit.retime_controls", "Retime controls"),
    ("color.add_serial", "Add serial node"),
    ("color.add_serial_before", "Add serial node before"),
    ("color.add_parallel", "Add parallel node"),
    ("color.add_layer", "Add layer node"),
    ("color.add_outside", "Add outside node"),
    ("color.add_splitter_combiner", "Add splitter/combiner nodes"),
    ("color.append_node", "Append node at end of tree"),
    ("color.add_serial_cpw", "Add serial node with circular window"),
    ("color.add_serial_lpw", "Add serial node with linear window"),
    ("color.add_serial_ppw", "Add serial node with polygon window"),
    ("color.add_serial_pcw", "Add serial node with curve window"),
    ("color.toggle_node", "Enable/disable current node"),
    ("color.toggle_all_nodes", "Enable/disable all nodes"),
    ("color.bypass_all", "Bypass all grades"),
    ("color.highlight", "Highlight (qualifier view)"),
    ("color.highlight_bw", "Highlight black and white"),
    ("color.grab_still", "Grab still"),
    ("color.split_wipe", "Toggle split-screen wipe"),
    ("color.reset_node", "Reset selected node"),
    ("color.prev_node", "Previous node"),
    ("color.next_node", "Next node"),
    ("stage.toggle_quad_view", "Toggle Camera/Top/Side split view"),
    ("stage.add_keyframe", "Add keyframe"),
    ("stage.graph_editor", "Toggle graph editor"),
    ("deliver.add_to_queue", "Add to render queue"),
    ("deliver.render_all", "Render all"),
    ("media.new_bin", "New Bin"),
    ("timeline.new_timeline", "New Timeline"),
    ("app.import_timeline", "Import Timeline"),
    ("app.export_timeline", "Export Timeline"),
    ("media.relink", "Relink Media"),
    ("edit.cut", "Cut"),
    ("edit.copy", "Copy"),
    ("edit.paste", "Paste"),
    ("edit.paste_attributes", "Paste Attributes"),
    ("edit.select_all", "Select All"),
    ("edit.deselect_all", "Deselect All"),
    ("edit.fit_to_fill", "Fit to Fill"),
    ("edit.ripple_overwrite", "Ripple Overwrite"),
    ("edit.dynamic_trim", "Dynamic Trim Mode"),
    ("edit.extend_edit", "Extend Edit"),
    ("edit.nudge_left", "Nudge One Frame Left"),
    ("edit.nudge_right", "Nudge One Frame Right"),
    ("timeline.auto_select_toggle", "Auto Select"),
    ("timeline.settings", "Timeline Settings"),
    ("clip.enable_toggle", "Enable Clip"),
    ("clip.change_speed", "Change Clip Speed"),
    ("clip.color", "Clip Color"),
    ("mark.clear_in", "Clear In"),
    ("mark.clear_out", "Clear Out"),
    ("mark.prev_marker", "Previous Marker"),
    ("mark.next_marker", "Next Marker"),
    ("view.cinema_mode", "Cinema Viewer"),
    ("view.scopes", "Video Scopes"),
    ("playback.loop_toggle", "Loop"),
    ("playback.proxy_toggle", "Use Proxy Media if Available"),
    ("playback.render_cache", "Render Cache"),
    ("audio.mixer", "Mixer"),
    ("audio.normalize_levels", "Normalize Audio Levels"),
    ("view.safe_area", "Safe Area"),
    ("cut.smart_insert", "Smart Insert"),
    ("cut.append", "Append"),
    ("cut.ripple_overwrite", "Ripple Overwrite"),
    ("cut.close_up", "Close Up"),
    ("cut.place_on_top", "Place On Top"),
    ("cut.source_overwrite", "Source Overwrite"),
    ("cut.insert_video_audio", "Insert Video and Audio"),
    ("cut.insert_video", "Insert Video Only"),
    ("cut.insert_audio", "Insert Audio Only"),
    ("cut.source_tape", "Source Tape"),
    ("cut.multiview", "Multiview"),
    ("edit.add_title", "Add Text title"),
    ("edit.add_solid", "Add Solid Color"),
    ("timeline.zoom_in", "Zoom In"),
    ("timeline.zoom_out", "Zoom Out"),
    ("timeline.zoom_fit", "Zoom to Fit"),
    ("help.memory", "Memory"),
    ("help.about", "About DSD Umbra"),
    ("script.console", "Toggle script console"),
    ("edit.select_clips_forward_track", "Select clips forward on this track"),
    ("photo.rating_0", "Clear rating"),
    ("photo.rating_1", "Rate 1 star"),
    ("photo.rating_2", "Rate 2 stars"),
    ("photo.rating_3", "Rate 3 stars"),
    ("photo.rating_4", "Rate 4 stars"),
    ("photo.rating_5", "Rate 5 stars"),
    ("photo.good", "Tag good take"),
    ("photo.reject", "Tag rejected take"),
    ("photo.rotate_left", "Rotate left"),
    ("photo.rotate_right", "Rotate right"),
    ("photo.flip_h", "Flip horizontal"),
    ("photo.flip_v", "Flip vertical"),
    ("photo.reset", "Reset photo"),
    ("photo.remove_effects", "Remove all photo effects"),
    ("photo.reset_all", "Remove and reset all"),
    ("photo.next", "Select next photo"),
    ("photo.prev", "Select previous photo"),
    ("photo.effects_search", "Effects search"),
];

/// Look up the static spec for `id`.
#[must_use]
pub fn command_spec(id: &str) -> Option<CommandSpec> {
    COMMAND_SPECS.iter().copied().find(|spec| spec.id == id)
}

/// Command id corresponding to switching to `page`.
#[must_use]
pub const fn page_command_id(page: Page) -> &'static str {
    match page {
        Page::Media => "page.media",
        Page::Photo => "page.photo",
        Page::Cut => "page.cut",
        Page::Edit => "page.edit",
        Page::Stage => "page.stage",
        Page::Color => "page.color",
        Page::Audio => "page.audio",
        Page::Deliver => "page.deliver",
    }
}

/// Built-in keymap presets (`assets/keymaps/`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum KeymapPresetId {
    Davinci,
    Premiere,
    Blender,
}

impl KeymapPresetId {
    pub const ALL: [Self; 3] = [Self::Davinci, Self::Premiere, Self::Blender];

    #[must_use]
    pub const fn stem(self) -> &'static str {
        match self {
            Self::Davinci => "davinci",
            Self::Premiere => "premiere",
            Self::Blender => "blender",
        }
    }

    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Davinci => "DaVinci Resolve",
            Self::Premiere => "Premiere Pro",
            Self::Blender => "Blender",
        }
    }

    #[must_use]
    pub const fn command_id(self) -> &'static str {
        match self {
            Self::Davinci => "window.keymap_default",
            Self::Premiere => "window.keymap_premiere",
            Self::Blender => "window.keymap_blender",
        }
    }

    /// Parse a preset identifier from CLI, TOML preset field, or display name.
    pub fn from_name(s: &str) -> Result<Self, KeymapError> {
        let trimmed = s.trim();
        if trimmed.eq_ignore_ascii_case("davinci")
            || trimmed.eq_ignore_ascii_case("DaVinci Resolve")
            || trimmed.eq_ignore_ascii_case("default")
        {
            return Ok(Self::Davinci);
        }
        let lower = trimmed.to_ascii_lowercase();
        match lower.as_str() {
            "premiere" | "premiere pro" | "adobe premiere pro" => Ok(Self::Premiere),
            "blender" => Ok(Self::Blender),
            _ => Err(KeymapError::UnknownPreset(s.to_owned())),
        }
    }
}

#[derive(Debug, Error)]
pub enum KeymapError {
    #[error("toml parse error: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("toml encode error: {0}")]
    TomlEncode(#[from] toml::ser::Error),
    #[error("i/o error at {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("unknown command id '{0}'")]
    UnknownCommand(String),
    #[error("unknown keymap preset '{0}'")]
    UnknownPreset(String),
    #[error("chord '{chord}' bound twice in {context} scope ({a} and {b})")]
    Duplicate { chord: String, context: &'static str, a: String, b: String },
    #[error("bad chord '{0}'")]
    BadChord(String),
}

/// Kind of binding conflict detected across active bindings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictKind {
    SameContext,
    ShadowsGlobal,
}

/// Recorded collision between two bound commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingConflict {
    pub chord: String,
    pub context: CommandContext,
    pub existing_command: String,
    pub conflicting_command: String,
    pub kind: ConflictKind,
}

#[derive(Debug, Deserialize)]
struct KeymapFile {
    name: String,
    #[serde(default)]
    inherits: Option<String>,
    /// command id -> list of chords
    bindings: BTreeMap<String, Vec<String>>,
}

/// User overlay file stored at `<data>/keymap.toml` (`EMAD 12.4`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct KeymapOverlay {
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub add: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub remove: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub bindings: BTreeMap<String, Vec<String>>,
}

impl KeymapOverlay {
    /// Load overlay TOML from `path`.
    pub fn load(path: &Path) -> Result<Self, KeymapError> {
        let text = std::fs::read_to_string(path)
            .map_err(|source| KeymapError::Io { path: path.to_path_buf(), source })?;
        Ok(toml::from_str(&text)?)
    }

    /// Load overlay from `path` if it exists, otherwise return an empty overlay.
    pub fn load_optional(path: &Path) -> Result<Self, KeymapError> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        Self::load(path)
    }

    /// Serialize overlay TOML and write it to `path`, creating parent directories.
    pub fn save(&self, path: &Path) -> Result<(), KeymapError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|source| KeymapError::Io { path: parent.to_path_buf(), source })?;
        }
        let body = toml::to_string_pretty(self)?;
        let header = "# DSD Umbra user keymap overlay (<data>/keymap.toml).\n\n";
        std::fs::write(path, format!("{header}{body}"))
            .map_err(|source| KeymapError::Io { path: path.to_path_buf(), source })?;
        Ok(())
    }

    /// Add `chord` to `cmd_id` inside this overlay (removing any pending unbind for it).
    pub fn add_binding(&mut self, cmd_id: &str, chord: &str) -> Result<(), KeymapError> {
        if command_spec(cmd_id).is_none() {
            return Err(KeymapError::UnknownCommand(cmd_id.to_owned()));
        }
        let norm = normalize_chord(chord)?;
        if let Some(removed) = self.remove.get_mut(cmd_id) {
            removed.retain(|c| c != &norm);
            if removed.is_empty() {
                self.remove.remove(cmd_id);
            }
        }
        let added = self.add.entry(cmd_id.to_owned()).or_default();
        if !added.contains(&norm) {
            added.push(norm);
        }
        Ok(())
    }

    /// Remove `chord` from `cmd_id` inside this overlay (and drop from pending additions).
    pub fn remove_binding(&mut self, cmd_id: &str, chord: &str) -> Result<(), KeymapError> {
        if command_spec(cmd_id).is_none() {
            return Err(KeymapError::UnknownCommand(cmd_id.to_owned()));
        }
        let norm = normalize_chord(chord)?;
        if let Some(added) = self.add.get_mut(cmd_id) {
            added.retain(|c| c != &norm);
            if added.is_empty() {
                self.add.remove(cmd_id);
            }
        }
        if let Some(replaced) = self.bindings.get_mut(cmd_id) {
            replaced.retain(|c| c != &norm);
        }
        let removed = self.remove.entry(cmd_id.to_owned()).or_default();
        if !removed.contains(&norm) {
            removed.push(norm);
        }
        Ok(())
    }
}

/// Default per-user configuration directory `<data>` (`EMAD 12.4`).
#[must_use]
pub fn default_user_data_dir() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata).join("DSD Umbra");
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("dsd-umbra");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".config").join("dsd-umbra");
    }
    std::env::temp_dir().join("dsd-umbra")
}

/// Default per-user keymap overlay path (`<data>/keymap.toml`).
#[must_use]
pub fn default_user_overlay_path() -> PathBuf {
    default_user_data_dir().join("keymap.toml")
}

const MODS: [&str; 4] = ["Ctrl", "Alt", "Shift", "Cmd"];

fn normalize_key_token(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    if t.len() == 1 {
        let ch = t.chars().next()?;
        if ch.is_ascii_alphanumeric() {
            return Some(ch.to_ascii_uppercase().to_string());
        }
        return matches!(ch, ',' | '.' | '\\' | '[' | ']' | ';' | '\'' | '-' | '=' | '/' | '`')
            .then(|| t.to_owned());
    }
    let lower = t.to_ascii_lowercase();
    let canonical = match lower.as_str() {
        "space" => "Space",
        "left" | "leftarrow" => "Left",
        "right" | "rightarrow" => "Right",
        "up" | "uparrow" => "Up",
        "down" | "downarrow" => "Down",
        "backspace" => "Backspace",
        "delete" | "del" => "Delete",
        "insert" | "ins" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pageup" | "pgup" => "PageUp",
        "pagedown" | "pgdn" => "PageDown",
        "enter" | "return" => "Enter",
        "escape" | "esc" => "Escape",
        "tab" => "Tab",
        "f1" => "F1",
        "f2" => "F2",
        "f3" => "F3",
        "f4" => "F4",
        "f5" => "F5",
        "f6" => "F6",
        "f7" => "F7",
        "f8" => "F8",
        "f9" => "F9",
        "f10" => "F10",
        "f11" => "F11",
        "f12" => "F12",
        _ => return Some(t.to_owned()),
    };
    Some(canonical.to_owned())
}

/// Normalize `"shift+ctrl+K"` -> `"Ctrl+Shift+K"`.
pub fn normalize_chord(s: &str) -> Result<String, KeymapError> {
    let parts: Vec<&str> = s.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    let (raw_key, mods) = parts.split_last().ok_or_else(|| KeymapError::BadChord(s.to_owned()))?;
    let mut flags = [false; 4];
    for m in mods {
        let idx = MODS
            .iter()
            .position(|x| x.eq_ignore_ascii_case(m))
            .ok_or_else(|| KeymapError::BadChord(s.to_owned()))?;
        flags[idx] = true;
    }
    let key = normalize_key_token(raw_key).ok_or_else(|| KeymapError::BadChord(s.to_owned()))?;
    let mut out = String::new();
    for (i, m) in MODS.iter().enumerate() {
        if flags[i] {
            out.push_str(m);
            out.push('+');
        }
    }
    out.push_str(&key);
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap {
    pub name: String,
    pub inherits: Option<String>,
    /// normalized chord -> command id (flat convenience index)
    pub by_chord: BTreeMap<String, String>,
    /// `(CommandContext, normalized chord)` -> command id (`EMAD 12.4` context isolation)
    pub by_context: BTreeMap<(CommandContext, String), String>,
    /// command id -> normalized chords bound to that command
    pub by_command: BTreeMap<String, Vec<String>>,
    /// Collisions detected when loading with an overlay or merging contexts.
    pub conflicts: Vec<BindingConflict>,
}

impl Keymap {
    /// Parse a preset TOML file strictly, rejecting duplicates within the same `CommandContext`.
    pub fn from_toml(s: &str) -> Result<Self, KeymapError> {
        let f: KeymapFile = toml::from_str(s)?;
        let mut by_command: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (cmd, chords) in f.bindings {
            if command_spec(&cmd).is_none() {
                return Err(KeymapError::UnknownCommand(cmd));
            }
            let entry = by_command.entry(cmd).or_default();
            for c in chords {
                let norm = normalize_chord(&c)?;
                if !entry.contains(&norm) {
                    entry.push(norm);
                }
            }
        }
        Self::compile(f.name, f.inherits, by_command, true)
    }

    fn compile(
        name: String,
        inherits: Option<String>,
        by_command: BTreeMap<String, Vec<String>>,
        strict_context_duplicates: bool,
    ) -> Result<Self, KeymapError> {
        let mut by_chord = BTreeMap::new();
        let mut by_context: BTreeMap<(CommandContext, String), String> = BTreeMap::new();
        let mut conflicts = Vec::new();

        for (cmd, chords) in &by_command {
            let ctx = CommandContext::from_command_id(cmd);
            for norm in chords {
                if let Some(prev) = by_context.get(&(ctx, norm.clone())) {
                    if prev != cmd {
                        if strict_context_duplicates {
                            return Err(KeymapError::Duplicate {
                                chord: norm.clone(),
                                context: ctx.label(),
                                a: prev.clone(),
                                b: cmd.clone(),
                            });
                        }
                        conflicts.push(BindingConflict {
                            chord: norm.clone(),
                            context: ctx,
                            existing_command: prev.clone(),
                            conflicting_command: cmd.clone(),
                            kind: ConflictKind::SameContext,
                        });
                    }
                } else {
                    by_context.insert((ctx, norm.clone()), cmd.clone());
                }
                by_chord.entry(norm.clone()).or_insert_with(|| cmd.clone());
            }
        }

        // Record cross-scope shadows (a Page chord also bound Globally) as informational warnings.
        for ((ctx, norm), cmd) in &by_context {
            if let CommandContext::Page(_) = ctx
                && let Some(global_cmd) = by_context.get(&(CommandContext::Global, norm.clone()))
            {
                conflicts.push(BindingConflict {
                    chord: norm.clone(),
                    context: *ctx,
                    existing_command: global_cmd.clone(),
                    conflicting_command: cmd.clone(),
                    kind: ConflictKind::ShadowsGlobal,
                });
            }
        }

        Ok(Self { name, inherits, by_chord, by_context, by_command, conflicts })
    }

    /// Built-in preset compiled into the binary (fallback if disk assets are absent).
    pub fn builtin(id: KeymapPresetId) -> Result<Self, KeymapError> {
        let raw = match id {
            KeymapPresetId::Davinci => BUILTIN_KEYMAP_DEFAULT,
            KeymapPresetId::Premiere => BUILTIN_KEYMAP_PREMIERE,
            KeymapPresetId::Blender => BUILTIN_KEYMAP_BLENDER,
        };
        Self::from_toml(raw)
    }

    /// Load a preset from `<keymaps_dir>/<stem>.toml` or fall back to built-in TOML.
    pub fn load_preset(
        keymaps_dir: Option<&Path>,
        id: KeymapPresetId,
    ) -> Result<Self, KeymapError> {
        if let Some(dir) = keymaps_dir {
            let path = dir.join(format!("{}.toml", id.stem()));
            if path.is_file() {
                let text = std::fs::read_to_string(&path)
                    .map_err(|source| KeymapError::Io { path, source })?;
                return Self::from_toml(&text);
            }
        }
        Self::builtin(id)
    }

    /// Return a new keymap formed by applying `overlay` atop `self`.
    pub fn with_overlay(&self, overlay: &KeymapOverlay) -> Result<Self, KeymapError> {
        let mut by_command = self.by_command.clone();
        for (cmd, chords) in &overlay.bindings {
            if command_spec(cmd).is_none() {
                return Err(KeymapError::UnknownCommand(cmd.clone()));
            }
            let mut normalized = Vec::with_capacity(chords.len());
            for c in chords {
                let norm = normalize_chord(c)?;
                if !normalized.contains(&norm) {
                    normalized.push(norm);
                }
            }
            by_command.insert(cmd.clone(), normalized);
        }
        for (cmd, chords) in &overlay.remove {
            if command_spec(cmd).is_none() {
                return Err(KeymapError::UnknownCommand(cmd.clone()));
            }
            if let Some(entry) = by_command.get_mut(cmd) {
                for c in chords {
                    let norm = normalize_chord(c)?;
                    entry.retain(|existing| existing != &norm);
                }
            }
        }
        for (cmd, chords) in &overlay.add {
            if command_spec(cmd).is_none() {
                return Err(KeymapError::UnknownCommand(cmd.clone()));
            }
            let entry = by_command.entry(cmd.clone()).or_default();
            for c in chords {
                let norm = normalize_chord(c)?;
                if !entry.contains(&norm) {
                    entry.push(norm);
                }
            }
        }
        Self::compile(self.name.clone(), self.inherits.clone(), by_command, false)
    }

    /// Flat lookup independent of page context.
    #[must_use]
    pub fn command_for(&self, chord: &str) -> Option<&str> {
        let norm = normalize_chord(chord).ok()?;
        self.by_chord.get(&norm).map(String::as_str)
    }

    /// Resolve a chord with active-page priority first, then Global (`EMAD 12.4`).
    #[must_use]
    pub fn resolve(&self, active_page: Page, chord: &str) -> Option<&str> {
        let norm = normalize_chord(chord).ok()?;
        self.by_context
            .get(&(CommandContext::Page(active_page), norm.clone()))
            .or_else(|| self.by_context.get(&(CommandContext::Global, norm)))
            .map(String::as_str)
    }

    /// All normalized chords currently bound to `cmd_id`.
    #[must_use]
    pub fn chords_for(&self, cmd_id: &str) -> &[String] {
        self.by_command.get(cmd_id).map_or(&[], Vec::as_slice)
    }

    /// First normalized shortcut for menu display.
    #[must_use]
    pub fn primary_shortcut(&self, cmd_id: &str) -> Option<&str> {
        self.by_command.get(cmd_id).and_then(|v| v.first()).map(String::as_str)
    }

    /// Check what conflicts inserting `chord` onto `cmd_id` would create.
    #[must_use]
    pub fn preview_conflicts(&self, cmd_id: &str, chord: &str) -> Vec<BindingConflict> {
        let Ok(norm) = normalize_chord(chord) else {
            return Vec::new();
        };
        let ctx = CommandContext::from_command_id(cmd_id);
        let mut out = Vec::new();
        if let Some(existing) = self.by_context.get(&(ctx, norm.clone()))
            && existing != cmd_id
        {
            out.push(BindingConflict {
                chord: norm.clone(),
                context: ctx,
                existing_command: existing.clone(),
                conflicting_command: cmd_id.to_owned(),
                kind: ConflictKind::SameContext,
            });
        }
        match ctx {
            CommandContext::Page(_) => {
                if let Some(existing) = self.by_context.get(&(CommandContext::Global, norm.clone()))
                    && existing != cmd_id
                {
                    out.push(BindingConflict {
                        chord: norm,
                        context: ctx,
                        existing_command: existing.clone(),
                        conflicting_command: cmd_id.to_owned(),
                        kind: ConflictKind::ShadowsGlobal,
                    });
                }
            }
            CommandContext::Global => {
                for page in Page::ALL {
                    let pctx = CommandContext::Page(page);
                    if let Some(existing) = self.by_context.get(&(pctx, norm.clone()))
                        && existing != cmd_id
                    {
                        out.push(BindingConflict {
                            chord: norm.clone(),
                            context: pctx,
                            existing_command: existing.clone(),
                            conflicting_command: cmd_id.to_owned(),
                            kind: ConflictKind::ShadowsGlobal,
                        });
                    }
                }
            }
        }
        out
    }

    /// Distinct base keys referenced by bindings (excluding modifiers), for visual keyboard hints.
    #[must_use]
    pub fn bindings_for_key_token(
        &self,
        key_token: &str,
        active_mods: &str,
    ) -> Vec<(&str, CommandContext, &str)> {
        let mut out = Vec::new();
        let wanted_chord = if active_mods.is_empty() {
            key_token.to_owned()
        } else {
            format!("{active_mods}+{key_token}")
        };
        let wanted = normalize_chord(&wanted_chord).ok();
        for ((ctx, chord), cmd) in &self.by_context {
            let base = chord.rsplit('+').next().unwrap_or(chord);
            if base.eq_ignore_ascii_case(key_token)
                && wanted.as_ref().is_none_or(|w| active_mods.is_empty() || w == chord)
            {
                out.push((chord.as_str(), *ctx, cmd.as_str()));
            }
        }
        out
    }
}

/// Convert a normalized chord string (e.g. `"Ctrl+Shift+P"`) to ImGui modifiers and key.
#[must_use]
pub fn parse_chord_to_imgui(chord: &str) -> Option<(KeyMods, Key)> {
    let norm = normalize_chord(chord).ok()?;
    let mut parts: Vec<&str> = norm.split('+').collect();
    let base = parts.pop()?;
    let mut mods = KeyMods::empty();
    for m in parts {
        match m {
            "Ctrl" => mods |= KeyMods::CTRL,
            "Alt" => mods |= KeyMods::ALT,
            "Shift" => mods |= KeyMods::SHIFT,
            "Cmd" => mods |= KeyMods::SUPER,
            _ => return None,
        }
    }
    let key = token_to_imgui_key(base)?;
    Some((mods, key))
}

#[must_use]
pub fn token_to_imgui_key(token: &str) -> Option<Key> {
    Some(match token {
        "0" => Key::Key0,
        "1" => Key::Key1,
        "2" => Key::Key2,
        "3" => Key::Key3,
        "4" => Key::Key4,
        "5" => Key::Key5,
        "6" => Key::Key6,
        "7" => Key::Key7,
        "8" => Key::Key8,
        "9" => Key::Key9,
        "A" => Key::A,
        "B" => Key::B,
        "C" => Key::C,
        "D" => Key::D,
        "E" => Key::E,
        "F" => Key::F,
        "G" => Key::G,
        "H" => Key::H,
        "I" => Key::I,
        "J" => Key::J,
        "K" => Key::K,
        "L" => Key::L,
        "M" => Key::M,
        "N" => Key::N,
        "O" => Key::O,
        "P" => Key::P,
        "Q" => Key::Q,
        "R" => Key::R,
        "S" => Key::S,
        "T" => Key::T,
        "U" => Key::U,
        "V" => Key::V,
        "W" => Key::W,
        "X" => Key::X,
        "Y" => Key::Y,
        "Z" => Key::Z,
        "F1" => Key::F1,
        "F2" => Key::F2,
        "F3" => Key::F3,
        "F4" => Key::F4,
        "F5" => Key::F5,
        "F6" => Key::F6,
        "F7" => Key::F7,
        "F8" => Key::F8,
        "F9" => Key::F9,
        "F10" => Key::F10,
        "F11" => Key::F11,
        "F12" => Key::F12,
        "Space" => Key::Space,
        "Left" => Key::LeftArrow,
        "Right" => Key::RightArrow,
        "Up" => Key::UpArrow,
        "Down" => Key::DownArrow,
        "Backspace" => Key::Backspace,
        "Delete" => Key::Delete,
        "Insert" => Key::Insert,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "Enter" => Key::Enter,
        "Escape" => Key::Escape,
        "Tab" => Key::Tab,
        "," => Key::Comma,
        "." => Key::Period,
        "\\" => Key::Backslash,
        "[" => Key::LeftBracket,
        "]" => Key::RightBracket,
        ";" => Key::Semicolon,
        "'" => Key::Apostrophe,
        "-" => Key::Minus,
        "=" => Key::Equal,
        "/" => Key::Slash,
        "`" => Key::GraveAccent,
        _ => return None,
    })
}

/// Convert a non-modifier ImGui `Key` to its canonical normalized token.
#[must_use]
pub const fn imgui_key_to_token(key: Key) -> Option<&'static str> {
    Some(match key {
        Key::Key0 => "0",
        Key::Key1 => "1",
        Key::Key2 => "2",
        Key::Key3 => "3",
        Key::Key4 => "4",
        Key::Key5 => "5",
        Key::Key6 => "6",
        Key::Key7 => "7",
        Key::Key8 => "8",
        Key::Key9 => "9",
        Key::A => "A",
        Key::B => "B",
        Key::C => "C",
        Key::D => "D",
        Key::E => "E",
        Key::F => "F",
        Key::G => "G",
        Key::H => "H",
        Key::I => "I",
        Key::J => "J",
        Key::K => "K",
        Key::L => "L",
        Key::M => "M",
        Key::N => "N",
        Key::O => "O",
        Key::P => "P",
        Key::Q => "Q",
        Key::R => "R",
        Key::S => "S",
        Key::T => "T",
        Key::U => "U",
        Key::V => "V",
        Key::W => "W",
        Key::X => "X",
        Key::Y => "Y",
        Key::Z => "Z",
        Key::F1 => "F1",
        Key::F2 => "F2",
        Key::F3 => "F3",
        Key::F4 => "F4",
        Key::F5 => "F5",
        Key::F6 => "F6",
        Key::F7 => "F7",
        Key::F8 => "F8",
        Key::F9 => "F9",
        Key::F10 => "F10",
        Key::F11 => "F11",
        Key::F12 => "F12",
        Key::Space => "Space",
        Key::LeftArrow => "Left",
        Key::RightArrow => "Right",
        Key::UpArrow => "Up",
        Key::DownArrow => "Down",
        Key::Backspace => "Backspace",
        Key::Delete => "Delete",
        Key::Insert => "Insert",
        Key::Home => "Home",
        Key::End => "End",
        Key::PageUp => "PageUp",
        Key::PageDown => "PageDown",
        Key::Enter => "Enter",
        Key::Escape => "Escape",
        Key::Tab => "Tab",
        Key::Comma => ",",
        Key::Period => ".",
        Key::Backslash => "\\",
        Key::LeftBracket => "[",
        Key::RightBracket => "]",
        Key::Semicolon => ";",
        Key::Apostrophe => "'",
        Key::Minus => "-",
        Key::Equal => "=",
        Key::Slash => "/",
        Key::GraveAccent => "`",
        _ => return None,
    })
}

const CAPTURABLE_KEYS: &[Key] = &[
    Key::Key0,
    Key::Key1,
    Key::Key2,
    Key::Key3,
    Key::Key4,
    Key::Key5,
    Key::Key6,
    Key::Key7,
    Key::Key8,
    Key::Key9,
    Key::A,
    Key::B,
    Key::C,
    Key::D,
    Key::E,
    Key::F,
    Key::G,
    Key::H,
    Key::I,
    Key::J,
    Key::K,
    Key::L,
    Key::M,
    Key::N,
    Key::O,
    Key::P,
    Key::Q,
    Key::R,
    Key::S,
    Key::T,
    Key::U,
    Key::V,
    Key::W,
    Key::X,
    Key::Y,
    Key::Z,
    Key::F1,
    Key::F2,
    Key::F3,
    Key::F4,
    Key::F5,
    Key::F6,
    Key::F7,
    Key::F8,
    Key::F9,
    Key::F10,
    Key::F11,
    Key::F12,
    Key::Space,
    Key::LeftArrow,
    Key::RightArrow,
    Key::UpArrow,
    Key::DownArrow,
    Key::Backspace,
    Key::Delete,
    Key::Insert,
    Key::Home,
    Key::End,
    Key::PageUp,
    Key::PageDown,
    Key::Enter,
    Key::Escape,
    Key::Tab,
    Key::Comma,
    Key::Period,
    Key::Backslash,
    Key::LeftBracket,
    Key::RightBracket,
    Key::Semicolon,
    Key::Apostrophe,
    Key::Minus,
    Key::Equal,
    Key::Slash,
    Key::GraveAccent,
];

/// Current active modifier bitmask inferred from ImGui key state.
#[must_use]
pub fn pressed_mods(ui: &Ui) -> KeyMods {
    let mut mods = KeyMods::empty();
    if ui.is_key_down(Key::ModCtrl)
        || ui.is_key_down(Key::LeftCtrl)
        || ui.is_key_down(Key::RightCtrl)
    {
        mods |= KeyMods::CTRL;
    }
    if ui.is_key_down(Key::ModAlt) || ui.is_key_down(Key::LeftAlt) || ui.is_key_down(Key::RightAlt)
    {
        mods |= KeyMods::ALT;
    }
    if ui.is_key_down(Key::ModShift)
        || ui.is_key_down(Key::LeftShift)
        || ui.is_key_down(Key::RightShift)
    {
        mods |= KeyMods::SHIFT;
    }
    if ui.is_key_down(Key::ModSuper)
        || ui.is_key_down(Key::LeftSuper)
        || ui.is_key_down(Key::RightSuper)
    {
        mods |= KeyMods::SUPER;
    }
    mods
}

/// Format modifiers and a base key token into a canonical normalized chord string.
#[must_use]
pub fn format_mods_and_token(mods: KeyMods, token: &str) -> String {
    let mut out = String::new();
    if mods.contains(KeyMods::CTRL) {
        out.push_str("Ctrl+");
    }
    if mods.contains(KeyMods::ALT) {
        out.push_str("Alt+");
    }
    if mods.contains(KeyMods::SHIFT) {
        out.push_str("Shift+");
    }
    if mods.contains(KeyMods::SUPER) {
        out.push_str("Cmd+");
    }
    out.push_str(token);
    out
}

/// Poll keyboard input and return the highest-priority bound command id whose chord triggered
/// this frame (`Page(active_page)` before `Global`, `EMAD 12.4`).
#[must_use]
pub fn poll_triggered_command<'a>(
    ui: &Ui,
    keymap: &'a Keymap,
    active_page: Page,
) -> Option<&'a str> {
    let cur_mods = pressed_mods(ui);
    for scope in [CommandContext::Page(active_page), CommandContext::Global] {
        for ((ctx, chord), cmd) in &keymap.by_context {
            if *ctx != scope {
                continue;
            }
            if let Some((mods, key)) = parse_chord_to_imgui(chord)
                && cur_mods == mods
                && ui.is_key_pressed_with_repeat(key, false)
            {
                return Some(cmd.as_str());
            }
        }
    }
    None
}

/// Capture any pressed non-modifier chord during keyboard customization shortcut capture.
#[must_use]
pub fn capture_pressed_chord(ui: &Ui) -> Option<String> {
    let mods = pressed_mods(ui);
    for &key in CAPTURABLE_KEYS {
        if ui.is_key_pressed_with_repeat(key, false)
            && let Some(token) = imgui_key_to_token(key)
        {
            return Some(format_mods_and_token(mods, token));
        }
    }
    None
}

/// Fuzzy search scorer for Command Palette and Keyboard Customisation filtering.
/// Returns `None` when `query` characters are not a case-insensitive subsequence of `candidate`.
#[must_use]
pub fn fuzzy_match_score(query: &str, candidate: &str) -> Option<i32> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    let cand_lower = candidate.to_ascii_lowercase();
    if cand_lower == q {
        return Some(10_000);
    }
    let mut bonus = 0_i32;
    if cand_lower.starts_with(&q) {
        bonus += 2_000;
    } else if let Some(pos) = cand_lower.find(&q) {
        bonus += 1_000 - (pos as i32).min(400);
    }

    let q_chars: Vec<char> = q.chars().collect();
    let c_chars: Vec<char> = cand_lower.chars().collect();
    let mut qi = 0_usize;
    let mut last_match: Option<usize> = None;
    let mut score = bonus;

    for (ci, &ch) in c_chars.iter().enumerate() {
        if qi >= q_chars.len() {
            break;
        }
        if ch == q_chars[qi] {
            score += 20;
            if ci == 0 || matches!(c_chars.get(ci.saturating_sub(1)), Some(' ' | '.' | '_' | '/')) {
                score += 35;
            }
            if last_match.is_some_and(|prev| prev + 1 == ci) {
                score += 30;
            }
            last_match = Some(ci);
            qi += 1;
        }
    }

    (qi == q_chars.len()).then_some(score)
}

/// Collect all bound command ids across built-in presets (for M1-10 tests).
#[must_use]
pub fn all_preset_bound_commands() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for id in KeymapPresetId::ALL {
        if let Ok(km) = Keymap::builtin(id) {
            for cmd in km.by_command.keys() {
                out.insert(cmd.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_and_specs_stay_in_sync() {
        assert_eq!(COMMANDS.len(), COMMAND_SPECS.len());
        for ((cid, ctitle), spec) in COMMANDS.iter().zip(COMMAND_SPECS.iter()) {
            assert_eq!(*cid, spec.id);
            assert_eq!(*ctitle, spec.title);
            assert!(!spec.category.is_empty());
            if let CommandAvailability::DisabledUntil { task, reason } = spec.availability {
                assert!(task.starts_with('M'), "disabled task id invalid on {cid}: {task}");
                assert!(!reason.is_empty(), "disabled reason missing on {cid}");
            }
        }
    }

    #[test]
    fn normalize() -> Result<(), KeymapError> {
        assert_eq!(normalize_chord("shift+ctrl+k")?, "Ctrl+Shift+K");
        assert_eq!(normalize_chord("Alt+S")?, "Alt+S");
        assert_eq!(normalize_chord("shift+space")?, "Shift+Space");
        assert!(normalize_chord("Hyper+K").is_err());
        Ok(())
    }

    #[test]
    fn presets_load_without_conflicts() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/keymaps");
        for name in ["davinci", "premiere", "blender"] {
            let km =
                Keymap::from_toml(&std::fs::read_to_string(dir.join(format!("{name}.toml")))?)?;
            assert!(km.by_chord.len() > 20, "{name} too small");
        }
        let dv = Keymap::from_toml(&std::fs::read_to_string(dir.join("davinci.toml"))?)?;
        assert_eq!(dv.command_for("Alt+S"), Some("color.add_serial"));
        assert_eq!(dv.command_for("shift+6"), Some("page.color"));
        assert_eq!(dv.resolve(Page::Color, "shift+6"), Some("page.color"));
        assert_eq!(dv.resolve(Page::Edit, "Alt+S"), None);
        assert_eq!(dv.resolve(Page::Color, "Alt+S"), Some("color.add_serial"));
        Ok(())
    }

    #[test]
    fn every_bound_command_has_handler_or_explicit_disabled_task()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/keymaps");
        for preset in KeymapPresetId::ALL {
            let km = Keymap::load_preset(Some(&dir), preset)?;
            assert_eq!(km.name, preset.stem());
            for (cmd, chords) in &km.by_command {
                assert!(!chords.is_empty(), "empty chord list for {cmd}");
                let spec = command_spec(cmd).ok_or_else(|| {
                    format!("missing CommandSpec for '{cmd}' in {}", preset.stem())
                })?;
                match spec.availability {
                    CommandAvailability::Active => {}
                    CommandAvailability::DisabledUntil { task, reason } => {
                        assert!(!task.is_empty() && !reason.is_empty());
                    }
                }
                for chord in chords {
                    assert!(
                        parse_chord_to_imgui(chord).is_some(),
                        "unmapped ImGui chord '{chord}' for {cmd} in {}",
                        preset.stem()
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn page_context_isolation_allows_same_chord_across_pages_rejects_within_page()
    -> Result<(), Box<dyn std::error::Error>> {
        let cross_page = r#"
name = "test"
[bindings]
"color.add_splitter_combiner" = ["Alt+Y"]
"edit.select_clips_forward" = ["Alt+Y"]
"page.color" = ["Shift+6"]
"#;
        let km = Keymap::from_toml(cross_page)?;
        assert_eq!(km.resolve(Page::Color, "Alt+Y"), Some("color.add_splitter_combiner"));
        assert_eq!(km.resolve(Page::Edit, "Alt+Y"), Some("edit.select_clips_forward"));
        assert_eq!(km.resolve(Page::Media, "Alt+Y"), None);
        assert_eq!(km.resolve(Page::Edit, "Shift+6"), Some("page.color"));

        let same_page_conflict = r#"
name = "bad"
[bindings]
"color.add_serial" = ["Alt+S"]
"color.add_parallel" = ["Alt+S"]
"#;
        let res = Keymap::from_toml(same_page_conflict);
        assert!(matches!(res, Err(KeymapError::Duplicate { context: "Color", .. })));
        Ok(())
    }

    #[test]
    fn overlay_add_remove_round_trip_and_conflict_detection()
    -> Result<(), Box<dyn std::error::Error>> {
        let base = Keymap::builtin(KeymapPresetId::Davinci)?;
        let mut overlay = KeymapOverlay { preset: Some("premiere".into()), ..Default::default() };
        overlay.remove_binding("color.add_serial", "Alt+S")?;
        overlay.add_binding("color.add_serial", "Alt+Shift+S")?;
        // Deliberately introduce a same-context collision to verify conflict detection.
        overlay.add_binding("color.add_parallel", "Alt+Shift+S")?;

        let merged = base.with_overlay(&overlay)?;
        assert_eq!(merged.resolve(Page::Color, "Alt+S"), None);
        assert!(merged.conflicts.iter().any(|c| {
            c.kind == ConflictKind::SameContext
                && c.chord == "Alt+Shift+S"
                && c.context == CommandContext::Page(Page::Color)
        }));

        let tmp = std::env::temp_dir().join("umbra_test_keymap_overlay.toml");
        overlay.save(&tmp)?;
        let reloaded = KeymapOverlay::load(&tmp)?;
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(overlay, reloaded);
        Ok(())
    }

    #[test]
    fn fuzzy_search_ranks_prefix_and_subsequence() {
        let p = fuzzy_match_score("clr", "Color page: Switch to Color page").unwrap_or(-1);
        let q = fuzzy_match_score("color", "Color: Switch to Color page").unwrap_or(-1);
        assert!(p > 0);
        assert!(q > p);
        assert!(fuzzy_match_score("xyz999", "Switch to Color page").is_none());
    }
}
