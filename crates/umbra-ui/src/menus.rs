//! Menu bar layout generated from the command catalog (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` 12.4,
//! task M3-00c).
//!
//! Every menu item is a catalog command id (`commands::COMMAND_SPECS`), so the menu bar, the
//! Command Palette, the Keyboard Customization dialog and the keymaps share one source of titles,
//! shortcuts and availability. A command that is not implemented yet is drawn disabled with its
//! owning task id in the tooltip. Menu order and grouping follow Resolve 21.1.1 (survey section 4)
//! with the Umbra page names (Stage for Fusion, Audio for Fairlight, UI_TOKENS 8.3).

/// One entry of a menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuEntry {
    /// A catalog command.
    Command(&'static str),
    Separator,
    /// A nested menu.
    Submenu(&'static str, &'static [MenuEntry]),
    /// Items that come from user data at run time.
    Dynamic(DynamicMenu),
}

/// Run-time menu content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DynamicMenu {
    /// User workspace presets saved in `<data>/workspaces/`.
    UserWorkspacePresets,
}

/// One top-level menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuDef {
    /// Key into the locale `menus` table.
    pub id: &'static str,
    /// Fallback title when the locale has no entry.
    pub title: &'static str,
    pub entries: &'static [MenuEntry],
}

use MenuEntry::{Command as C, Dynamic as D, Separator as S, Submenu as Sub};

const LOAD_PRESET: &[MenuEntry] = &[
    C("window.load_workspace_default"),
    C("window.load_workspace_dual"),
    C("window.load_workspace_stage"),
    C("window.load_workspace_compact"),
    S,
    D(DynamicMenu::UserWorkspacePresets),
];

const KEYMAP_PRESET: &[MenuEntry] =
    &[C("window.keymap_default"), C("window.keymap_premiere"), C("window.keymap_blender")];

/// The complete menu bar, left to right.
pub const MENU_BAR: &[MenuDef] = &[
    MenuDef {
        id: "file",
        title: "File",
        entries: &[
            C("app.new_project"),
            C("media.new_bin"),
            C("timeline.new_timeline"),
            S,
            C("app.save"),
            C("app.project_manager"),
            C("app.project_settings"),
            S,
            C("app.import_media"),
            C("app.import_timeline"),
            C("app.export_timeline"),
            C("media.relink"),
            S,
            C("app.preferences"),
            C("app.keyboard_customization"),
            C("app.command_palette"),
            S,
            C("app.quit"),
        ],
    },
    MenuDef {
        id: "edit",
        title: "Edit",
        entries: &[
            C("app.undo"),
            C("app.redo"),
            S,
            C("edit.cut"),
            C("edit.copy"),
            C("edit.paste"),
            C("edit.paste_attributes"),
            C("edit.delete"),
            C("edit.ripple_delete"),
            C("edit.lift"),
            C("edit.extract"),
            S,
            C("edit.select_all"),
            C("edit.deselect_all"),
            S,
            C("edit.insert"),
            C("edit.overwrite"),
            C("edit.replace"),
            C("edit.fit_to_fill"),
            C("edit.place_on_top"),
            C("edit.append"),
            C("edit.ripple_overwrite"),
            S,
            C("cut.smart_insert"),
            C("cut.append"),
            C("cut.ripple_overwrite"),
            C("cut.close_up"),
            C("cut.place_on_top"),
            C("cut.source_overwrite"),
            S,
            C("cut.insert_video_audio"),
            C("cut.insert_video"),
            C("cut.insert_audio"),
        ],
    },
    MenuDef {
        id: "trim",
        title: "Trim",
        entries: &[
            C("edit.select_mode"),
            C("edit.trim_mode"),
            C("edit.dynamic_trim"),
            C("edit.blade_mode"),
            S,
            C("edit.slip"),
            C("edit.slide"),
            C("edit.roll"),
            C("edit.ripple_trim_start"),
            C("edit.ripple_trim_end"),
            C("edit.extend_edit"),
            S,
            C("edit.nudge_left"),
            C("edit.nudge_right"),
        ],
    },
    MenuDef {
        id: "timeline",
        title: "Timeline",
        entries: &[
            C("edit.blade"),
            // Timeline > Select Clips Forward > On This Track / On All Tracks [RM21 p.900].
            Sub(
                "Select Clips Forward",
                &[C("edit.select_clips_forward_track"), C("edit.select_clips_forward")],
            ),
            C("edit.add_transition"),
            C("edit.add_title"),
            C("edit.add_solid"),
            S,
            C("edit.snapping_toggle"),
            C("edit.link_toggle"),
            C("timeline.auto_select_toggle"),
            S,
            C("timeline.settings"),
        ],
    },
    MenuDef {
        id: "clip",
        title: "Clip",
        entries: &[
            C("clip.enable_toggle"),
            C("edit.compound_clip"),
            S,
            C("edit.retime_controls"),
            C("clip.change_speed"),
            S,
            C("clip.color"),
            S,
            // Photo page shortcuts [RM21 p.580]; their menu location in Resolve is PAR-PHO-3.
            Sub(
                "Photo",
                &[
                    C("photo.rating_0"),
                    C("photo.rating_1"),
                    C("photo.rating_2"),
                    C("photo.rating_3"),
                    C("photo.rating_4"),
                    C("photo.rating_5"),
                    S,
                    C("photo.good"),
                    C("photo.reject"),
                    S,
                    C("photo.rotate_left"),
                    C("photo.rotate_right"),
                    C("photo.flip_h"),
                    C("photo.flip_v"),
                    S,
                    C("photo.reset"),
                    C("photo.remove_effects"),
                    C("photo.reset_all"),
                    S,
                    C("photo.next"),
                    C("photo.prev"),
                    C("photo.effects_search"),
                ],
            ),
        ],
    },
    MenuDef {
        id: "mark",
        title: "Mark",
        entries: &[
            C("mark.in"),
            C("mark.out"),
            C("mark.clear_in"),
            C("mark.clear_out"),
            C("mark.clear_in_out"),
            S,
            C("mark.add_marker"),
            C("mark.prev_marker"),
            C("mark.next_marker"),
        ],
    },
    MenuDef {
        id: "view",
        title: "View",
        entries: &[
            C("view.safe_area"),
            C("cut.source_tape"),
            C("cut.multiview"),
            S,
            C("timeline.zoom_in"),
            C("timeline.zoom_out"),
            C("timeline.zoom_fit"),
            C("view.cinema_mode"),
            C("view.scopes"),
            S,
            C("view.show_page_navigation"),
            C("view.show_page_icons_and_labels"),
            C("view.show_page_icons_only"),
        ],
    },
    MenuDef {
        id: "playback",
        title: "Playback",
        entries: &[
            C("transport.play_forward"),
            C("transport.play_reverse"),
            C("transport.stop"),
            C("transport.toggle_play"),
            C("playback.loop_toggle"),
            S,
            C("transport.prev_frame"),
            C("transport.next_frame"),
            C("transport.prev_edit"),
            C("transport.next_edit"),
            S,
            C("playback.proxy_toggle"),
            C("playback.render_cache"),
        ],
    },
    MenuDef {
        id: "stage",
        title: "Stage",
        entries: &[C("stage.toggle_quad_view"), C("stage.add_keyframe"), C("stage.graph_editor")],
    },
    MenuDef {
        id: "color",
        title: "Color",
        entries: &[
            C("color.add_serial"),
            C("color.add_serial_before"),
            C("color.add_parallel"),
            C("color.add_layer"),
            C("color.add_outside"),
            C("color.add_splitter_combiner"),
            C("color.append_node"),
            S,
            C("color.add_serial_cpw"),
            C("color.add_serial_lpw"),
            C("color.add_serial_ppw"),
            C("color.add_serial_pcw"),
            S,
            C("color.toggle_node"),
            C("color.toggle_all_nodes"),
            C("color.bypass_all"),
            C("color.highlight"),
            C("color.highlight_bw"),
            C("color.grab_still"),
            C("color.split_wipe"),
            C("color.enhanced_viewer"),
            C("color.unmix"),
            C("color.reset_node"),
            C("color.prev_node"),
            C("color.next_node"),
        ],
    },
    MenuDef {
        id: "audio",
        title: "Audio",
        entries: &[C("audio.mixer"), C("audio.normalize_levels")],
    },
    MenuDef {
        id: "deliver",
        title: "Deliver",
        entries: &[C("deliver.add_to_queue"), C("deliver.render_all")],
    },
    MenuDef {
        id: "workspace",
        title: "Workspace",
        entries: &[
            C("page.media"),
            C("page.photo"),
            C("page.cut"),
            C("page.edit"),
            C("page.composite"),
            C("page.stage"),
            C("page.color"),
            C("page.audio"),
            C("page.deliver"),
            S,
            Sub("Load Preset", LOAD_PRESET),
            Sub("Keymap Preset", KEYMAP_PRESET),
            S,
            C("window.tear_off_panel"),
            C("window.save_workspace"),
            C("window.reset_workspace"),
            C("script.console"),
        ],
    },
    MenuDef { id: "help", title: "Help", entries: &[C("help.memory"), C("help.about")] },
];

/// Every command id reachable from the menu bar, in menu order (submenus included).
#[must_use]
pub fn menu_command_ids() -> Vec<&'static str> {
    fn walk(entries: &'static [MenuEntry], out: &mut Vec<&'static str>) {
        for e in entries {
            match e {
                MenuEntry::Command(id) => out.push(id),
                MenuEntry::Submenu(_, inner) => walk(inner, out),
                MenuEntry::Separator | MenuEntry::Dynamic(_) => {}
            }
        }
    }
    let mut out = Vec::new();
    for m in MENU_BAR {
        walk(m.entries, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{COMMAND_SPECS, Keymap, KeymapPresetId, command_spec};
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    /// M3-00c Accept, part 1: every menu item maps to a catalog command, and every catalog
    /// command is reachable from the menu bar (the palette and menus show the same set).
    #[test]
    fn every_menu_item_maps_to_a_catalog_command() {
        let ids = menu_command_ids();
        let mut seen = BTreeSet::new();
        for id in &ids {
            assert!(command_spec(id).is_some(), "menu item {id} is not in COMMAND_SPECS");
            assert!(seen.insert(*id), "menu item {id} appears twice");
        }
        for spec in COMMAND_SPECS {
            assert!(seen.contains(spec.id), "catalog command {} is in no menu", spec.id);
        }
        for m in MENU_BAR {
            assert!(!m.entries.is_empty(), "menu {} is empty", m.id);
            assert!(!matches!(m.entries.first(), Some(MenuEntry::Separator)));
            assert!(!matches!(m.entries.last(), Some(MenuEntry::Separator)));
        }
    }

    /// M3-00c Accept, part 2: every catalog shortcut is unique per page context in every preset.
    /// The same chord may be bound globally and on a page; the page binding wins there (12.4).
    #[test]
    fn every_catalog_shortcut_is_unique_per_page_context() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/keymaps");
        for preset in KeymapPresetId::ALL {
            let km = Keymap::load_preset(Some(&dir), preset)?;
            let mut by_ctx: BTreeMap<(String, String), &str> = BTreeMap::new();
            for (cmd, chords) in &km.by_command {
                let spec = command_spec(cmd).ok_or_else(|| format!("{cmd} not in catalog"))?;
                for chord in chords {
                    let key = chord.to_ascii_lowercase();
                    let ctx = spec.context.label().to_owned();
                    if let Some(prev) = by_ctx.insert((ctx.clone(), key), cmd) {
                        return Err(format!(
                            "{}: {chord} bound to {prev} and {cmd} in {ctx}",
                            preset.stem()
                        )
                        .into());
                    }
                }
            }
        }
        Ok(())
    }
}
