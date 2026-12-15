//! Timeline edit commands (`docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` section 4, tasks M3-03 to
//! M3-06). Every edit is one undo step: [`TimelineEdit`] stores the active timeline before and
//! after the change.

use crate::command::Command;
use crate::ids::TimelineId;
use crate::project::Project;
use crate::timeline::Timeline;
use crate::{CoreError, CoreResult};

/// One undoable change of a timeline: its state before and after.
#[derive(Debug, Clone)]
pub struct TimelineEdit {
    label: String,
    id: TimelineId,
    before: Timeline,
    after: Timeline,
}

impl TimelineEdit {
    /// Record what `edit` does to a copy of the active timeline of `project`.
    pub fn on_active(
        label: impl Into<String>,
        project: &Project,
        edit: impl FnOnce(&mut Timeline) -> CoreResult<()>,
    ) -> CoreResult<Self> {
        let tl = active_timeline(project)?;
        let mut after = tl.clone();
        edit(&mut after)?;
        Ok(Self { label: label.into(), id: tl.id, before: tl.clone(), after })
    }

    /// Timeline after the edit (tests and previews).
    #[must_use]
    pub const fn after(&self) -> &Timeline {
        &self.after
    }

    fn set(&self, project: &mut Project, tl: &Timeline) -> CoreResult<()> {
        let slot = project
            .timelines
            .iter_mut()
            .find(|t| t.id == self.id)
            .ok_or_else(|| CoreError::NotFound(format!("timeline {:?}", self.id)))?;
        *slot = tl.clone();
        Ok(())
    }
}

impl Command for TimelineEdit {
    fn label(&self) -> String {
        self.label.clone()
    }
    fn apply(&mut self, project: &mut Project) -> CoreResult<()> {
        self.set(project, &self.after.clone())
    }
    fn revert(&mut self, project: &mut Project) -> CoreResult<()> {
        self.set(project, &self.before.clone())
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// The active timeline of `project`.
pub fn active_timeline(project: &Project) -> CoreResult<&Timeline> {
    project
        .active_timeline
        .and_then(|id| project.timelines.iter().find(|t| t.id == id))
        .ok_or_else(|| CoreError::EditRejected("no timeline is open".to_owned()))
}

/// `timeline.new_timeline`: a timeline at the project rate with V1 and A1, made active.
#[derive(Debug, Clone)]
pub struct NewTimeline {
    timeline: Timeline,
    previous_active: Option<TimelineId>,
}

impl NewTimeline {
    /// Name it "Timeline N" with the first free N.
    #[must_use]
    pub fn new(project: &Project) -> Self {
        let mut n = project.timelines.len() + 1;
        while project.timelines.iter().any(|t| t.name == format!("Timeline {n}")) {
            n += 1;
        }
        let mut timeline = Timeline::new(format!("Timeline {n}"), project.settings.frame_rate);
        timeline.start_timecode_frame = crate::project::parse_smpte_frames(
            &project.settings.general.timeline_start_timecode,
            project.settings.frame_rate,
        )
        .unwrap_or(0);
        Self { timeline, previous_active: project.active_timeline }
    }
}

impl Command for NewTimeline {
    fn label(&self) -> String {
        format!("New timeline {}", self.timeline.name)
    }
    fn apply(&mut self, project: &mut Project) -> CoreResult<()> {
        project.timelines.push(self.timeline.clone());
        project.active_timeline = Some(self.timeline.id);
        Ok(())
    }
    fn revert(&mut self, project: &mut Project) -> CoreResult<()> {
        project.timelines.retain(|t| t.id != self.timeline.id);
        project.active_timeline = self.previous_active;
        Ok(())
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::UndoStack;

    #[test]
    fn new_timeline_uses_project_rate_and_start_timecode_and_undoes() -> CoreResult<()> {
        let mut p = Project::new("p");
        let mut undo = UndoStack::new(10);
        let c = NewTimeline::new(&p);
        undo.execute(&mut p, Box::new(c))?;
        let c = NewTimeline::new(&p);
        undo.execute(&mut p, Box::new(c))?;
        let tl = active_timeline(&p)?;
        assert_eq!(tl.name, "Timeline 2");
        assert_eq!(tl.frame_rate, p.settings.frame_rate);
        // 01:00:00:00 at the default project rate.
        let fps = p.settings.frame_rate.num / p.settings.frame_rate.den;
        assert_eq!(tl.start_timecode_frame, 3600 * fps);
        undo.undo(&mut p)?;
        assert_eq!(active_timeline(&p)?.name, "Timeline 1");
        Ok(())
    }

    #[test]
    fn timeline_edit_round_trips() -> CoreResult<()> {
        let mut p = Project::new("p");
        let mut undo = UndoStack::new(10);
        let c = NewTimeline::new(&p);
        undo.execute(&mut p, Box::new(c))?;
        let before = active_timeline(&p)?.clone();
        let edit = TimelineEdit::on_active("Rename", &p, |t| {
            t.name = "Cut".into();
            Ok(())
        })?;
        undo.execute(&mut p, Box::new(edit))?;
        assert_eq!(active_timeline(&p)?.name, "Cut");
        undo.undo(&mut p)?;
        assert_eq!(active_timeline(&p)?, &before);
        Ok(())
    }
}
