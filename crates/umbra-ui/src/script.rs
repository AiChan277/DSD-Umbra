//! Rhai scripts that drive the GUI shell through its command dispatcher (EMAD 12.5).
//!
//! The script runs on its own thread; every API call is a request that the GUI thread serves
//! between frames ([`ScriptRun::pump`]), so a script exercises the same code path as menus and
//! shortcuts and the window keeps drawing. Sandbox: no module loading, operation and size limits.
//! The full scripting API of EMAD 12.5 (Lua, events, macros, console) remains M7-17.

use crate::shell::{CommandOutcome, UiShellState};
use rhai::{Array, Dynamic, Engine, EvalAltResult, Map};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread::JoinHandle;

/// Operations one script may run (EMAD 12.5 operation limit).
pub const MAX_OPERATIONS: u64 = 1_000_000;
/// Longest string, array and map a script may build (EMAD 12.5 memory limit).
pub const MAX_ITEMS: usize = 65_536;

#[derive(Debug)]
enum Request {
    NewProject(String),
    Import(PathBuf),
    Source(String, i64, i64),
    Playhead(i64),
    SelectEdit(usize, usize, bool),
    SelectColorNode(u16),
    ColorGraphRon,
    Command(String),
    Clips,
    History,
    GraphAddKey(String, f64, f64),
    GraphSetHandle {
        curve: String,
        key_index: usize,
        in_dt: f64,
        in_dv: f64,
        out_dt: f64,
        out_dv: f64,
        broken: bool,
    },
    GraphEase(String, usize, String),
    GraphFrameAll,
    GraphEval(String, f64),
    GraphCurveRon(String),
    CompAddNode(String, String),
    CompConnect(String, String, u8),
    CompArrange,
    CompGraphRon,
    RigAddBone(String, Option<u16>, f32, f32, f32),
    RigBind,
    RigPoseBone(usize, f32),
    RigKeyPose(usize, f64),
    RigRon,
}

#[derive(Debug)]
enum Reply {
    Text(String),
    Clips(Vec<ClipRow>),
    Lines(Vec<String>),
}

/// One timeline clip as a script sees it.
#[derive(Debug)]
struct ClipRow {
    track: String,
    name: String,
    start: i64,
    duration: i64,
    transitions: i64,
}

type Response = Result<Reply, String>;

/// A script started by [`ScriptRun::start`]; drive it with [`ScriptRun::pump`] once per frame.
#[derive(Debug)]
pub struct ScriptRun {
    requests: Receiver<Request>,
    replies: Sender<Response>,
    thread: Option<JoinHandle<Result<Vec<String>, String>>>,
}

impl ScriptRun {
    /// Start `source` on a script thread; relative paths in the script resolve against `base`.
    pub fn start(source: String, base: PathBuf) -> Result<Self, String> {
        let (req_tx, requests) = channel();
        let (replies, reply_rx) = channel();
        let thread = std::thread::Builder::new()
            .name("umbra-script".into())
            .spawn(move || run(&source, &base, req_tx, reply_rx))
            .map_err(|e| format!("script thread: {e}"))?;
        Ok(Self { requests, replies, thread: Some(thread) })
    }

    /// Serve at most one pending request against `shell`. Returns the printed lines when the
    /// script ends, or its error.
    pub fn pump(&mut self, shell: &mut UiShellState) -> Option<Result<Vec<String>, String>> {
        match self.requests.try_recv() {
            Ok(req) => {
                // A send error means the script thread already ended; `join` below reports it.
                let _ = self.replies.send(serve(shell, req));
                None
            }
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => {
                let done = self.thread.as_ref().is_some_and(JoinHandle::is_finished);
                let thread = if done { self.thread.take() } else { None }?;
                Some(thread.join().unwrap_or_else(|_| Err("script thread panicked".to_owned())))
            }
        }
    }
}

fn serve(shell: &mut UiShellState, req: Request) -> Response {
    let text = |s: &str| Ok(Reply::Text(s.to_owned()));
    match req {
        Request::NewProject(name) => {
            shell.open_unsaved_project(&name);
            text(&name)
        }
        Request::Import(path) => shell
            .apply_pool_action(crate::panel_content::PoolAction::Import(vec![path]))
            .map(Reply::Text),
        Request::Source(name, mark_in, mark_out) => {
            let pool = shell.current_project().map(|p| p.media_pool.clone()).ok_or("no project")?;
            let item = pool.items.iter().find(|m| m.name == name);
            let id = item.ok_or_else(|| format!("no clip named {name} in the media pool"))?.id;
            let c = shell.panel_content_mut();
            c.pool_selected = vec![id];
            c.sync_source_clip(Some(&pool));
            c.source.mark_in = Some(mark_in);
            c.source.mark_out = Some(mark_out);
            text(&name)
        }
        Request::Playhead(frame) => {
            // Not `seek`: that clamps to the transport length, which the frame loop syncs.
            shell.panel_content_mut().record.position = frame;
            text("")
        }
        Request::SelectEdit(track, clip, head) => {
            let project = shell.current_project().ok_or("no project is open")?;
            let tl = umbra_core::edit::active_timeline(project).map_err(|e| e.to_string())?;
            let c = tl.video_tracks.get(track).and_then(|t| t.clips.get(clip));
            let id = c.ok_or_else(|| format!("no clip {clip} on video track {track}"))?.id;
            let side = if head {
                umbra_core::trim::TrimSide::Head
            } else {
                umbra_core::trim::TrimSide::Tail
            };
            shell.panel_content_mut().timeline.edit_sel =
                Some(crate::timeline_view::EditPoint { clip: id, side, roll: false });
            text("")
        }
        Request::Command(id) => match shell.dispatch_command(&id) {
            CommandOutcome::Executed(_) => text(shell.last_command_status().unwrap_or(&id)),
            other => Err(format!("{id}: {other:?}")),
        },
        Request::SelectColorNode(num) => {
            shell.select_color_node_by_number(num)?;
            text("")
        }
        Request::ColorGraphRon => {
            let project = shell.current_project().ok_or("no project is open")?;
            let owner = shell
                .panel_content()
                .color
                .active_owner(project)
                .ok_or("no clip available to grade")?;
            let default_g = umbra_core::color_graph::NodeGraph::default_clip_graph();
            let g = umbra_core::color_edit::grade_graph(project, &owner).unwrap_or(&default_g);
            let snap = umbra_core::color_edit::NodeGraphSnapshot::from_graph(g);
            Ok(Reply::Text(snap.to_ron_pretty()))
        }
        Request::Clips => {
            let project = shell.current_project().ok_or("no project is open")?;
            let tl = umbra_core::edit::active_timeline(project).map_err(|e| e.to_string())?;
            let rows = tl.video_tracks.iter().chain(&tl.audio_tracks).flat_map(|t| {
                t.clips.iter().map(|c| ClipRow {
                    track: t.name.clone(),
                    name: c.name.clone(),
                    start: c.range.start,
                    duration: c.range.duration,
                    transitions: t
                        .transitions
                        .iter()
                        .filter(|x| x.from == Some(c.id) || x.to == Some(c.id))
                        .count() as i64,
                })
            });
            Ok(Reply::Clips(rows.collect()))
        }
        Request::History => Ok(Reply::Lines(shell.project_history())),
        Request::GraphAddKey(name, t, v) => {
            let cid = shell.edit_curves_mut(|curves| {
                let id =
                    curves.iter().find(|(_, c)| c.name == name).map(|(&id, _)| id).unwrap_or_else(
                        || {
                            let c = umbra_core::keyframe::Curve::new(&name);
                            let id = c.id;
                            curves.insert(id, c);
                            id
                        },
                    );
                if let Some(c) = curves.get_mut(&id) {
                    c.set_key(umbra_core::keyframe::Key::new(t, v));
                }
                Ok(id)
            })?;
            if !shell.panel_content().graph_editor.active_curves.contains(&cid) {
                shell.panel_content_mut().graph_editor.active_curves.push(cid);
            }
            text(&name)
        }
        Request::GraphSetHandle { curve, key_index, in_dt, in_dv, out_dt, out_dv, broken } => {
            shell.edit_curves_mut(|curves| {
                let c = curves
                    .values_mut()
                    .find(|c| c.name == curve)
                    .ok_or_else(|| format!("curve not found: {curve}"))?;
                crate::graph_editor::set_key_handles(
                    c,
                    key_index,
                    umbra_core::keyframe::Handle { dt: in_dt, dv: in_dv },
                    umbra_core::keyframe::Handle { dt: out_dt, dv: out_dv },
                    broken,
                )
            })?;
            text(&curve)
        }
        Request::GraphEase(name, key_index, preset_str) => {
            let preset = match preset_str.as_str() {
                "auto" => crate::graph_editor::EasePreset::Auto,
                "linear" => crate::graph_editor::EasePreset::Linear,
                "constant" => crate::graph_editor::EasePreset::Constant,
                "ease_in" => crate::graph_editor::EasePreset::EaseIn,
                "ease_out" => crate::graph_editor::EasePreset::EaseOut,
                "ease_in_out" => crate::graph_editor::EasePreset::EaseInOut,
                other => return Err(format!("unknown ease preset {other}")),
            };
            shell.edit_curves_mut(|curves| {
                let c = curves
                    .values_mut()
                    .find(|c| c.name == name)
                    .ok_or_else(|| format!("curve not found: {name}"))?;
                crate::graph_editor::apply_ease_preset(c, key_index, preset);
                Ok(())
            })?;
            text(&preset_str)
        }
        Request::GraphFrameAll => {
            let curves = shell.current_project().ok_or("no project is open")?.curves.clone();
            shell.panel_content_mut().graph_editor.frame_all(&curves);
            text("framed")
        }
        Request::GraphEval(name, t) => {
            let project = shell.current_project().ok_or("no project is open")?;
            let c = project
                .curves
                .values()
                .find(|c| c.name == name)
                .ok_or_else(|| format!("curve not found: {name}"))?;
            Ok(Reply::Text(format!("{:.6}", c.eval(t))))
        }
        Request::GraphCurveRon(name) => {
            let project = shell.current_project().ok_or("no project is open")?;
            let c = project
                .curves
                .values()
                .find(|c| c.name == name)
                .ok_or_else(|| format!("curve not found: {name}"))?;
            let ron_s = c.to_ron_pretty()?;
            Ok(Reply::Text(ron_s))
        }
        Request::CompAddNode(tool, name) => {
            let kind = umbra_core::composite::CompNodeKind::by_name(&tool)
                .ok_or_else(|| format!("unknown Composite tool: {tool}"))?;
            let count = shell.panel_content().composite.graph.nodes.len() as f32;
            let id = shell.panel_content_mut().composite.graph.add_node(
                kind,
                &name,
                [120.0 + count * 40.0, 120.0],
            );
            shell.panel_content_mut().composite.selected = Some(id);
            text(&name)
        }
        Request::CompConnect(from_name, to_name, to_port) => {
            let g = &mut shell.panel_content_mut().composite.graph;
            let from = g
                .nodes
                .iter()
                .find(|n| n.name == from_name)
                .ok_or_else(|| format!("no node named {from_name}"))?
                .id;
            let to = g
                .nodes
                .iter()
                .find(|n| n.name == to_name)
                .ok_or_else(|| format!("no node named {to_name}"))?
                .id;
            g.connect(from, to, to_port);
            text(&format!("{from_name}->{to_name}:{to_port}"))
        }
        Request::CompArrange => {
            shell.panel_content_mut().composite.graph.auto_arrange();
            text("arranged")
        }
        Request::CompGraphRon => {
            let ron_s = shell.panel_content().composite.graph.to_ron_pretty()?;
            Ok(Reply::Text(ron_s))
        }
        Request::RigAddBone(name, parent, x, y, len) => {
            let idx = shell.panel_content_mut().rig_editor.add_bone(name, parent, [x, y], len);
            Ok(Reply::Text(idx.to_string()))
        }
        Request::RigBind => {
            shell.panel_content_mut().rig_editor.bind_nearest();
            text("bound")
        }
        Request::RigPoseBone(idx, deg) => {
            shell.panel_content_mut().rig_editor.pose_bone(idx, deg)?;
            text("posed")
        }
        Request::RigKeyPose(idx, frame) => {
            let (name, deg) = {
                let b = shell
                    .panel_content()
                    .rig_editor
                    .rig
                    .bones
                    .get(idx)
                    .ok_or_else(|| format!("no bone {idx}"))?;
                (format!("rig.{}.angle", b.name), b.angle.value)
            };
            shell.edit_curves_mut(|curves| {
                let id =
                    curves.iter().find(|(_, c)| c.name == name).map(|(&id, _)| id).unwrap_or_else(
                        || {
                            let c = umbra_core::keyframe::Curve::new(&name);
                            let id = c.id;
                            curves.insert(id, c);
                            id
                        },
                    );
                if let Some(c) = curves.get_mut(&id) {
                    c.set_key(umbra_core::keyframe::Key::new(frame, f64::from(deg)));
                }
                Ok(())
            })?;
            text(&name)
        }
        Request::RigRon => {
            let s = shell.panel_content().rig_editor.to_ron_pretty()?;
            Ok(Reply::Text(s))
        }
    }
}

/// The GUI end of the script thread: one request, one reply.
struct Bridge {
    requests: Sender<Request>,
    replies: Receiver<Response>,
}

impl Bridge {
    fn call(&self, req: Request) -> Result<Reply, Box<EvalAltResult>> {
        self.requests.send(req).map_err(|_| "the GUI closed")?;
        Ok(self.replies.recv().map_err(|_| "the GUI closed")??)
    }

    fn text(&self, req: Request) -> Result<String, Box<EvalAltResult>> {
        match self.call(req)? {
            Reply::Text(s) => Ok(s),
            other => Err(format!("unexpected reply {other:?}").into()),
        }
    }
}

fn run(
    source: &str,
    base: &Path,
    requests: Sender<Request>,
    replies: Receiver<Response>,
) -> Result<Vec<String>, String> {
    let mut engine = Engine::new();
    engine.set_module_resolver(rhai::module_resolvers::DummyModuleResolver::new());
    engine.set_max_operations(MAX_OPERATIONS);
    engine.set_max_string_size(MAX_ITEMS);
    engine.set_max_array_size(MAX_ITEMS);
    engine.set_max_map_size(MAX_ITEMS);
    engine.set_max_call_levels(64);

    let log = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let sink = Rc::clone(&log);
    engine.on_print(move |s| sink.borrow_mut().push(s.to_owned()));

    let bridge = Rc::new(Bridge { requests, replies });
    let b = Rc::clone(&bridge);
    engine.register_fn("new_project", move |name: &str| b.text(Request::NewProject(name.into())));
    let (b, base) = (Rc::clone(&bridge), base.to_path_buf());
    // `import` is a Rhai keyword, hence `import_media`.
    engine.register_fn("import_media", move |path: &str| b.text(Request::Import(base.join(path))));
    let b = Rc::clone(&bridge);
    engine.register_fn("source", move |name: &str, mark_in: i64, mark_out: i64| {
        b.text(Request::Source(name.into(), mark_in, mark_out))
    });
    let b = Rc::clone(&bridge);
    engine.register_fn("playhead", move |frame: i64| b.text(Request::Playhead(frame)).map(|_| ()));
    let b = Rc::clone(&bridge);
    engine.register_fn("select_edit", move |track: i64, clip: i64, side: &str| {
        let head = match side {
            "head" => true,
            "tail" => false,
            _ => return Err(format!("side is \"head\" or \"tail\", got {side}").into()),
        };
        let index = |v: i64| usize::try_from(v).map_err(|_| format!("negative index {v}"));
        b.text(Request::SelectEdit(index(track)?, index(clip)?, head)).map(|_| ())
    });
    let b = Rc::clone(&bridge);
    engine.register_fn("command", move |id: &str| b.text(Request::Command(id.into())));
    let b = Rc::clone(&bridge);
    engine.register_fn("select_color_node", move |num: i64| -> Result<(), Box<EvalAltResult>> {
        let n = u16::try_from(num).map_err(|_| format!("bad node number {num}"))?;
        b.text(Request::SelectColorNode(n)).map(|_| ())
    });
    let b = Rc::clone(&bridge);
    engine.register_fn("color_graph_ron", move || b.text(Request::ColorGraphRon));
    let b = Rc::clone(&bridge);
    engine.register_fn("clips", move || -> Result<Array, Box<EvalAltResult>> {
        let Reply::Clips(rows) = b.call(Request::Clips)? else {
            return Err("unexpected reply".into());
        };
        Ok(rows
            .into_iter()
            .map(|r| {
                let mut m = Map::new();
                m.insert("track".into(), r.track.into());
                m.insert("name".into(), r.name.into());
                m.insert("start".into(), r.start.into());
                m.insert("duration".into(), r.duration.into());
                m.insert("transitions".into(), r.transitions.into());
                Dynamic::from_map(m)
            })
            .collect())
    });
    let b = Rc::clone(&bridge);
    engine.register_fn("history", move || -> Result<Array, Box<EvalAltResult>> {
        let Reply::Lines(lines) = b.call(Request::History)? else {
            return Err("unexpected reply".into());
        };
        Ok(lines.into_iter().map(Dynamic::from).collect())
    });
    engine.register_fn("check", |ok: bool, what: &str| -> Result<(), Box<EvalAltResult>> {
        if ok { Ok(()) } else { Err(format!("check failed: {what}").into()) }
    });
    let b = Rc::clone(&bridge);
    engine.register_fn("graph_add_key", move |curve: &str, t: f64, v: f64| {
        b.text(Request::GraphAddKey(curve.into(), t, v)).map(|_| ())
    });
    let b = Rc::clone(&bridge);
    engine.register_fn(
        "graph_set_handle",
        move |curve: &str,
              key_index: i64,
              in_dt: f64,
              in_dv: f64,
              out_dt: f64,
              out_dv: f64,
              broken: bool|
              -> Result<(), Box<EvalAltResult>> {
            let idx = usize::try_from(key_index)
                .map_err(|_| format!("negative key index {key_index}"))?;
            b.text(Request::GraphSetHandle {
                curve: curve.into(),
                key_index: idx,
                in_dt,
                in_dv,
                out_dt,
                out_dv,
                broken,
            })
            .map(|_| ())
        },
    );
    let b = Rc::clone(&bridge);
    engine.register_fn(
        "graph_ease",
        move |curve: &str, key_index: i64, preset: &str| -> Result<(), Box<EvalAltResult>> {
            let idx = usize::try_from(key_index)
                .map_err(|_| format!("negative key index {key_index}"))?;
            b.text(Request::GraphEase(curve.into(), idx, preset.into())).map(|_| ())
        },
    );
    let b = Rc::clone(&bridge);
    engine.register_fn("graph_frame_all", move || b.text(Request::GraphFrameAll).map(|_| ()));
    let b = Rc::clone(&bridge);
    engine.register_fn(
        "graph_eval",
        move |curve: &str, t: f64| -> Result<f64, Box<EvalAltResult>> {
            let s = b.text(Request::GraphEval(curve.into(), t))?;
            s.parse::<f64>().map_err(|e| format!("bad eval '{s}': {e}").into())
        },
    );
    let b = Rc::clone(&bridge);
    engine.register_fn("graph_curve_ron", move |curve: &str| {
        b.text(Request::GraphCurveRon(curve.into()))
    });
    let b = Rc::clone(&bridge);
    engine.register_fn("comp_add_node", move |tool: &str, name: &str| {
        b.text(Request::CompAddNode(tool.into(), name.into())).map(|_| ())
    });
    let b = Rc::clone(&bridge);
    engine.register_fn(
        "comp_connect",
        move |from: &str, to: &str, port: i64| -> Result<(), Box<EvalAltResult>> {
            let p = u8::try_from(port).map_err(|_| format!("bad port {port}"))?;
            b.text(Request::CompConnect(from.into(), to.into(), p)).map(|_| ())
        },
    );
    let b = Rc::clone(&bridge);
    engine.register_fn("comp_arrange", move || b.text(Request::CompArrange).map(|_| ()));
    let b = Rc::clone(&bridge);
    engine.register_fn("comp_graph_ron", move || b.text(Request::CompGraphRon));
    let b = Rc::clone(&bridge);
    engine.register_fn(
        "rig_add_bone",
        move |name: &str,
              parent: i64,
              x: f64,
              y: f64,
              len: f64|
              -> Result<i64, Box<EvalAltResult>> {
            let p = if parent < 0 { None } else { Some(parent as u16) };
            let s = b.text(Request::RigAddBone(name.into(), p, x as f32, y as f32, len as f32))?;
            s.parse::<i64>().map_err(|e| format!("bad bone index '{s}': {e}").into())
        },
    );
    let b = Rc::clone(&bridge);
    engine.register_fn("rig_bind", move || b.text(Request::RigBind).map(|_| ()));
    let b = Rc::clone(&bridge);
    engine.register_fn(
        "rig_pose_bone",
        move |idx: i64, deg: f64| -> Result<(), Box<EvalAltResult>> {
            let i = usize::try_from(idx).map_err(|_| format!("bad bone index {idx}"))?;
            b.text(Request::RigPoseBone(i, deg as f32)).map(|_| ())
        },
    );
    let b = Rc::clone(&bridge);
    engine.register_fn(
        "rig_key_pose",
        move |idx: i64, frame: f64| -> Result<(), Box<EvalAltResult>> {
            let i = usize::try_from(idx).map_err(|_| format!("bad bone index {idx}"))?;
            b.text(Request::RigKeyPose(i, frame)).map(|_| ())
        },
    );
    let b = Rc::clone(&bridge);
    engine.register_fn("rig_ron", move || b.text(Request::RigRon));

    engine.run(source).map_err(|e| e.to_string())?;
    let lines = log.borrow().clone();
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finish(script: &str, shell: &mut UiShellState) -> Result<Vec<String>, String> {
        let mut run = ScriptRun::start(script.to_owned(), PathBuf::new())?;
        for _ in 0..100_000 {
            if let Some(r) = run.pump(shell) {
                return r;
            }
            std::thread::yield_now();
        }
        Err("script did not finish".to_owned())
    }

    fn shell() -> Result<UiShellState, Box<dyn std::error::Error>> {
        let preset = crate::workspace::builtin_presets().into_iter().next().ok_or("no presets")?.1;
        Ok(UiShellState::new(
            preset,
            crate::theme::Theme::builtin("umbra-dark")?,
            crate::i18n::LocaleStrings::builtin_en()?,
        )?)
    }

    #[test]
    fn sandbox_limits_and_errors() -> Result<(), Box<dyn std::error::Error>> {
        let mut s = shell()?;
        let r = finish("loop {}", &mut s);
        assert!(r.as_ref().is_err_and(|e| e.contains("operations")), "{r:?}");
        let r = finish(r#"import "x" as y;"#, &mut s);
        assert!(r.is_err(), "module loading is disabled");
        let r = finish(r#"command("no.such.command")"#, &mut s);
        assert!(r.as_ref().is_err_and(|e| e.contains("Unknown")), "{r:?}");
        let r = finish(r#"check(1 == 2, "maths")"#, &mut s);
        assert!(r.as_ref().is_err_and(|e| e.contains("check failed: maths")), "{r:?}");
        assert_eq!(finish(r#"print("hi");"#, &mut s)?, vec!["hi".to_owned()]);
        Ok(())
    }

    fn run_gate_script(
        filename: &str,
        expected_line: &str,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut s = shell()?;
        s.set_media_probe(crate::shell::MediaProbe(std::sync::Arc::new(|_| {
            Ok(umbra_core::project::MediaMetadata {
                width: 64,
                height: 64,
                ..umbra_core::project::MediaMetadata::default()
            })
        })));
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/ui");
        let source = std::fs::read_to_string(dir.join(filename))?;
        let mut run = ScriptRun::start(source, dir)?;
        let result = loop {
            if let Some(r) = run.pump(&mut s) {
                break r;
            }
            std::thread::yield_now();
        };
        let lines = result?;
        assert!(lines.iter().any(|l| l == expected_line), "{filename}: {lines:?}");
        Ok(())
    }

    /// The M3 gate 5 script (`tests/ui/edit_basic.rhai`) passes against the shell with a stub
    /// media probe (headless / deterministic).
    #[test]
    fn edit_basic_gate_script_passes() -> Result<(), Box<dyn std::error::Error>> {
        run_gate_script("edit_basic.rhai", "edit_basic: ok")
    }

    #[test]
    fn color_nodes_gate_script_passes() -> Result<(), Box<dyn std::error::Error>> {
        run_gate_script("color_nodes.rhai", "color_nodes: ok")
    }

    #[test]
    fn color_secondaries_gate_script_passes() -> Result<(), Box<dyn std::error::Error>> {
        run_gate_script("color_secondaries.rhai", "color_secondaries: ok")
    }

    #[test]
    fn graph_editor_gate_script_passes() -> Result<(), Box<dyn std::error::Error>> {
        run_gate_script("graph_editor.rhai", "graph_editor ok")
    }

    #[test]
    fn composite_page_gate_script_passes() -> Result<(), Box<dyn std::error::Error>> {
        run_gate_script("composite_page.rhai", "composite_page ok")
    }

    #[test]
    fn rig_editor_gate_script_passes() -> Result<(), Box<dyn std::error::Error>> {
        run_gate_script("rig_editor.rhai", "rig_editor ok")
    }
}
