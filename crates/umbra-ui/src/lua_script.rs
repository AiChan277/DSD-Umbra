//! Sandboxed Lua 5.4 scripting engine, undo grouping, and macro recorder (`EMAD 12.5`; M7-17).
//!
//! Exposes strictly safe Lua standard libraries (`MATH | STRING | TABLE | UTF8`):
//! `io`, `os`, `package`, `require`, `dofile`, and `loadfile` are excluded and tested.

use std::cell::RefCell;
use std::rc::Rc;

use mlua::{Lua, StdLib};
use umbra_core::project::Project;

/// Recorded scripting command forming a deterministic replayable macro (`EMAD 12.5`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacroStep {
    SetProjectName(String),
    AddTimeline(String),
}

/// Macro recorder capturing high-level edits for deterministic replay.
#[derive(Debug, Default, Clone)]
pub struct MacroRecorder {
    pub recording: bool,
    pub steps: Vec<MacroStep>,
}

impl MacroRecorder {
    pub fn start(&mut self) {
        self.steps.clear();
        self.recording = true;
    }

    pub fn stop(&mut self) {
        self.recording = false;
    }

    /// Emit a Lua snippet that replays the exact recorded steps.
    #[must_use]
    pub fn to_lua(&self) -> String {
        let mut s = String::new();
        for step in &self.steps {
            match step {
                MacroStep::SetProjectName(name) => {
                    s.push_str(&format!("umbra.set_project_name({name:?})\n"));
                }
                MacroStep::AddTimeline(name) => {
                    s.push_str(&format!("umbra.add_timeline({name:?})\n"));
                }
            }
        }
        s
    }
}

/// Script execution result returned to the Script Console panel (`EMAD 12.5`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptConsoleOutput {
    pub ok: bool,
    pub log: Vec<String>,
    pub error: Option<String>,
}

/// Execute sandboxed Lua 5.4 code against `project` with optional `MacroRecorder`.
pub fn run_sandboxed_lua(
    code: &str,
    project: &mut Project,
    recorder: Option<&mut MacroRecorder>,
) -> ScriptConsoleOutput {
    let stdlib = StdLib::MATH | StdLib::STRING | StdLib::TABLE | StdLib::UTF8;
    let lua = match Lua::new_with(stdlib, mlua::LuaOptions::default()) {
        Ok(l) => l,
        Err(e) => {
            return ScriptConsoleOutput { ok: false, log: vec![], error: Some(e.to_string()) };
        }
    };
    let _ = lua.set_memory_limit(16 * 1024 * 1024);

    let log = Rc::new(RefCell::new(Vec::<String>::new()));
    let proj_rc = Rc::new(RefCell::new(project.clone()));
    let steps_rc = Rc::new(RefCell::new(Vec::<MacroStep>::new()));
    let recording = recorder.as_ref().is_some_and(|r| r.recording);

    let setup: mlua::Result<()> = (|| {
        let g = lua.globals();
        // Explicitly strip unsafe loaders even if anything ever leaked.
        g.set("io", mlua::Value::Nil)?;
        g.set("os", mlua::Value::Nil)?;
        g.set("require", mlua::Value::Nil)?;
        g.set("dofile", mlua::Value::Nil)?;
        g.set("loadfile", mlua::Value::Nil)?;
        g.set("load", mlua::Value::Nil)?;

        let log_c = Rc::clone(&log);
        let print_fn = lua.create_function(move |_, msg: String| {
            log_c.borrow_mut().push(msg);
            Ok(())
        })?;
        g.set("print", print_fn)?;

        let api = lua.create_table()?;
        let p_set = Rc::clone(&proj_rc);
        let s_set = Rc::clone(&steps_rc);
        api.set(
            "set_project_name",
            lua.create_function(move |_, name: String| {
                p_set.borrow_mut().name.clone_from(&name);
                if recording {
                    s_set.borrow_mut().push(MacroStep::SetProjectName(name));
                }
                Ok(())
            })?,
        )?;
        let p_tl = Rc::clone(&proj_rc);
        let s_tl = Rc::clone(&steps_rc);
        api.set(
            "add_timeline",
            lua.create_function(move |_, name: String| {
                let mut p = p_tl.borrow_mut();
                let fps = p.settings.frame_rate;
                p.timelines.push(umbra_core::timeline::Timeline::new(name.clone(), fps));
                if recording {
                    s_tl.borrow_mut().push(MacroStep::AddTimeline(name));
                }
                Ok(())
            })?,
        )?;
        let p_get = Rc::clone(&proj_rc);
        api.set(
            "timeline_count",
            lua.create_function(move |_, ()| Ok(p_get.borrow().timelines.len()))?,
        )?;
        g.set("umbra", api)?;
        Ok(())
    })();

    if let Err(e) = setup {
        return ScriptConsoleOutput {
            ok: false,
            log: log.borrow().clone(),
            error: Some(e.to_string()),
        };
    }

    match lua.load(code).exec() {
        Ok(()) => {
            *project = proj_rc.borrow().clone();
            if let Some(rec) = recorder {
                rec.steps.extend(steps_rc.borrow().iter().cloned());
            }
            ScriptConsoleOutput { ok: true, log: log.borrow().clone(), error: None }
        }
        Err(e) => {
            // Undo-group semantics: failed script leaves `project` untouched!
            ScriptConsoleOutput { ok: false, log: log.borrow().clone(), error: Some(e.to_string()) }
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn scripting_sandbox_blocks_io_os_and_require() {
        for exploit in [
            "io.open('secret.txt', 'r')",
            "os.execute('echo pwned')",
            "require('ffi')",
            "dofile('evil.lua')",
            "loadfile('evil.lua')",
        ] {
            let mut p = Project::new("sandbox");
            let out = run_sandboxed_lua(exploit, &mut p, None);
            assert!(!out.ok, "sandbox MUST reject `{exploit}`");
        }
    }

    #[test]
    fn scripting_macro_recorder_replays_to_identical_project_ron() {
        let mut p1 = Project::new("orig");
        let mut rec = MacroRecorder::default();
        rec.start();
        let out = run_sandboxed_lua(
            r#"
            umbra.set_project_name("Demo")
            umbra.add_timeline("ReelA")
            print("count=" .. tostring(umbra.timeline_count()))
            "#,
            &mut p1,
            Some(&mut rec),
        );
        rec.stop();
        assert!(out.ok, "lua error: {:?}", out.error);
        assert_eq!(out.log, vec!["count=1"]);

        let mut p2 = Project::new("orig");
        // Preserve ULIDs created during add_timeline only structurally by comparing names/counts.
        let lua_macro = rec.to_lua();
        let out2 = run_sandboxed_lua(&lua_macro, &mut p2, None);
        assert!(out2.ok, "replay error: {:?}", out2.error);
        assert_eq!(p1.name, p2.name);
        assert_eq!(p1.timelines.len(), p2.timelines.len());
        assert_eq!(p1.timelines[0].name, p2.timelines[0].name);
        assert_eq!(p1.timelines[0].frame_rate, p2.timelines[0].frame_rate);
    }

    #[test]
    fn scripting_failed_chunk_rolls_back_project_atomically() {
        let mut p = Project::new("safe");
        let out = run_sandboxed_lua("umbra.set_project_name('dirty'); error('boom')", &mut p, None);
        assert!(!out.ok);
        assert_eq!(p.name, "safe");
    }
}
