//! Undo/redo command stack (`docs/ARCHITECTURE.md` §4 rule 1, §9.2 budget).
//!
//! Every mutation of a [`Project`] made by the UI, a script, or the CLI goes
//! through a [`Command`]. Commands are reversible, may coalesce (slider drags
//! become one undo step), and can be grouped into a single atomic transaction.

use crate::project::Project;
use crate::{CoreError, CoreResult};
use std::fmt::Debug;

/// A reversible edit. `apply` must be deterministic and `revert(apply(p)) == p`.
pub trait Command: Debug + Send {
    /// Human-readable label for Edit > Undo "<label>" and the history panel.
    fn label(&self) -> String;
    fn apply(&mut self, project: &mut Project) -> CoreResult<()>;
    fn revert(&mut self, project: &mut Project) -> CoreResult<()>;
    /// Try to absorb `next` (same target, consecutive drag). Return `true` if merged.
    fn merge(&mut self, _next: &dyn Command) -> bool {
        false
    }
    /// Downcast hook used by `merge` implementations.
    fn as_any(&self) -> &dyn std::any::Any;
}

#[derive(Debug)]
struct Entry {
    label: String,
    commands: Vec<Box<dyn Command>>,
}

/// Linear history with redo branch truncation, grouping and a clean marker.
#[derive(Debug)]
pub struct UndoStack {
    done: Vec<Entry>,
    undone: Vec<Entry>,
    open_group: Option<Entry>,
    limit: usize,
    clean_depth: Option<usize>,
    /// Bumped by every execute, undo and redo (viewers re-render when it changes).
    revision: u64,
}

impl Default for UndoStack {
    fn default() -> Self {
        Self::new(1000)
    }
}

impl UndoStack {
    #[must_use]
    pub fn new(limit: usize) -> Self {
        Self {
            done: Vec::new(),
            undone: Vec::new(),
            open_group: None,
            limit: limit.max(1),
            clean_depth: Some(0),
            revision: 0,
        }
    }

    /// Apply `cmd` and record it. Fails atomically: on error the project is unchanged.
    pub fn execute(&mut self, project: &mut Project, mut cmd: Box<dyn Command>) -> CoreResult<()> {
        cmd.apply(project)?;
        self.revision += 1;
        self.undone.clear();
        if let Some(group) = self.open_group.as_mut() {
            group.commands.push(cmd);
            return Ok(());
        }
        if let Some(last) = self.done.last_mut()
            && last.commands.len() == 1
            && last.commands[0].merge(cmd.as_ref())
        {
            return Ok(());
        }
        let label = cmd.label();
        self.push(Entry { label, commands: vec![cmd] });
        Ok(())
    }

    /// Begin an atomic group (e.g. "Ripple Delete" touching several tracks).
    pub fn begin_group(&mut self, label: impl Into<String>) {
        if self.open_group.is_none() {
            self.open_group = Some(Entry { label: label.into(), commands: Vec::new() });
        }
    }

    /// Begin a pointer gesture (M3-11): every command until [`Self::end_group`] (mouse release)
    /// is one undo step, labelled by its first command.
    pub fn begin_gesture(&mut self) {
        self.begin_group("");
    }

    pub fn end_group(&mut self) {
        if let Some(mut g) = self.open_group.take()
            && !g.commands.is_empty()
        {
            if g.label.is_empty() {
                g.label = g.commands[0].label();
            }
            self.push(g);
        }
    }

    fn push(&mut self, e: Entry) {
        self.done.push(e);
        if self.done.len() > self.limit {
            self.done.remove(0);
            self.clean_depth = self.clean_depth.and_then(|d| d.checked_sub(1));
        }
    }

    pub fn undo(&mut self, project: &mut Project) -> CoreResult<String> {
        self.end_group();
        let mut e = self.done.pop().ok_or(CoreError::NothingToUndo)?;
        self.revision += 1;
        for c in e.commands.iter_mut().rev() {
            c.revert(project)?;
        }
        let label = e.label.clone();
        self.undone.push(e);
        Ok(label)
    }

    pub fn redo(&mut self, project: &mut Project) -> CoreResult<String> {
        let mut e = self.undone.pop().ok_or(CoreError::NothingToRedo)?;
        self.revision += 1;
        for c in &mut e.commands {
            c.apply(project)?;
        }
        let label = e.label.clone();
        self.done.push(e);
        Ok(label)
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }
    /// Labels, oldest first (History panel).
    #[must_use]
    pub fn history(&self) -> Vec<&str> {
        self.done.iter().map(|e| e.label.as_str()).collect()
    }
    /// Changes whenever the project content may have changed through this stack.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }
    pub fn mark_clean(&mut self) {
        self.clean_depth = Some(self.done.len());
    }
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.clean_depth != Some(self.done.len())
    }
}

/// Generic "set a value" command built from a getter/setter pair, used by the
/// inspector for every scalar parameter. Consecutive sets of the same `key` merge.
pub struct SetValue<T: Clone + Send + Debug + 'static> {
    pub key: String,
    pub old: Option<T>,
    pub new: T,
    pub access: fn(&mut Project) -> Option<&mut T>,
}

impl<T: Clone + Send + Debug + 'static> Debug for SetValue<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetValue").field("key", &self.key).field("new", &self.new).finish()
    }
}

impl<T: Clone + Send + Debug + 'static> Command for SetValue<T> {
    fn label(&self) -> String {
        format!("Change {}", self.key)
    }
    fn apply(&mut self, project: &mut Project) -> CoreResult<()> {
        let slot = (self.access)(project).ok_or_else(|| CoreError::NotFound(self.key.clone()))?;
        if self.old.is_none() {
            self.old = Some(slot.clone());
        }
        *slot = self.new.clone();
        Ok(())
    }
    fn revert(&mut self, project: &mut Project) -> CoreResult<()> {
        let slot = (self.access)(project).ok_or_else(|| CoreError::NotFound(self.key.clone()))?;
        if let Some(old) = &self.old {
            *slot = old.clone();
        }
        Ok(())
    }
    fn merge(&mut self, next: &dyn Command) -> bool {
        if let Some(n) = next.as_any().downcast_ref::<Self>()
            && n.key == self.key
        {
            self.new = n.new.clone();
            return true;
        }
        false
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name_access(p: &mut Project) -> Option<&mut String> {
        Some(&mut p.name)
    }

    fn set_name(v: &str) -> Box<dyn Command> {
        Box::new(SetValue { key: "name".into(), old: None, new: v.to_owned(), access: name_access })
    }

    #[test]
    fn undo_redo_roundtrip_and_merge() -> CoreResult<()> {
        let mut p = Project::new("a");
        let mut s = UndoStack::default();
        s.execute(&mut p, set_name("b"))?;
        s.execute(&mut p, set_name("c"))?; // merges with previous
        assert_eq!(s.history().len(), 1);
        assert_eq!(p.name, "c");
        s.undo(&mut p)?;
        assert_eq!(p.name, "a");
        s.redo(&mut p)?;
        assert_eq!(p.name, "c");
        assert!(s.is_dirty());
        s.mark_clean();
        assert!(!s.is_dirty());
        Ok(())
    }

    #[test]
    fn groups_are_atomic() -> CoreResult<()> {
        let mut p = Project::new("a");
        let mut s = UndoStack::default();
        s.begin_group("rename twice");
        s.execute(&mut p, set_name("b"))?;
        s.execute(&mut p, set_name("c"))?;
        s.end_group();
        assert_eq!(s.history(), vec!["rename twice"]);
        s.undo(&mut p)?;
        assert_eq!(p.name, "a");
        assert!(matches!(s.undo(&mut p), Err(CoreError::NothingToUndo)));
        Ok(())
    }
}
