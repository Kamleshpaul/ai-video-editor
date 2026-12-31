//! Undo/redo. Snapshots, because projects are small and it makes every edit trivially undoable.
use crate::edit::{EditCommand, EditError, EditOutcome};
use crate::model::Project;
use std::sync::Arc;

/// The current project plus undo and redo stacks (at most 200 steps).
pub struct History {
    current: Arc<Project>,
    undo: Vec<(String, Arc<Project>)>,
    redo: Vec<(String, Arc<Project>)>,
    /// Steps too old to be undone any more.
    forgotten: usize,
    revision: u64,
}

impl History {
    pub fn new(project: Project) -> Self {
        Self { current: Arc::new(project), undo: Vec::new(), redo: Vec::new(), forgotten: 0, revision: 0 }
    }

    pub fn project(&self) -> &Arc<Project> {
        &self.current
    }

    /// Bumped by every change, undo and redo.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Applies all commands or none, as ONE undo step called `label`.
    pub fn apply(&mut self, label: &str, commands: &[EditCommand]) -> Result<Vec<EditOutcome>, EditError> {
        let mut next = (*self.current).clone();
        let mut out = Vec::with_capacity(commands.len());
        for (i, c) in commands.iter().enumerate() {
            out.push(crate::edit::apply(&mut next, c).map_err(|e| e.at(i))?);
        }
        if next != *self.current {
            self.undo.push((label.into(), std::mem::replace(&mut self.current, Arc::new(next))));
            if self.undo.len() > 200 {
                self.undo.remove(0);
                self.forgotten += 1;
            }
            self.redo.clear();
            self.revision += 1;
        }
        Ok(out)
    }

    /// The project with `commands` applied, without keeping it: what an edit in progress looks like.
    pub fn preview(&self, commands: &[EditCommand]) -> Result<Project, EditError> {
        let mut next = (*self.current).clone();
        for (i, c) in commands.iter().enumerate() {
            crate::edit::apply(&mut next, c).map_err(|e| e.at(i))?;
        }
        Ok(next)
    }

    /// Records something found out about the project rather than done to it, such as what is said
    /// in a clip. It is no undo step, and undoing or redoing other edits keeps it.
    pub fn learn(&mut self, command: &EditCommand) -> Result<(), EditError> {
        let mut next = (*self.current).clone();
        crate::edit::apply(&mut next, command)?;
        self.current = Arc::new(next);
        for (_, past) in self.undo.iter_mut().chain(&mut self.redo) {
            // A step from before the clip was imported has nothing to record it on.
            let mut known = (**past).clone();
            if crate::edit::apply(&mut known, command).is_ok() {
                *past = Arc::new(known);
            }
        }
        self.revision += 1;
        Ok(())
    }

    /// Like [`History::apply`], but part of the step before it: typing one title is one undo.
    pub fn apply_joined(&mut self, commands: &[EditCommand]) -> Result<(), EditError> {
        let next = self.preview(commands)?;
        if next != *self.current {
            self.current = Arc::new(next);
            self.redo.clear();
            self.revision += 1;
        }
        Ok(())
    }

    /// How many steps lead here. The difference to an earlier depth is how many were made since.
    pub fn depth(&self) -> usize {
        self.forgotten + self.undo.len()
    }

    /// Label of the undone step.
    pub fn undo(&mut self) -> Option<String> {
        let (label, prev) = self.undo.pop()?;
        self.redo.push((label.clone(), std::mem::replace(&mut self.current, prev)));
        self.revision += 1;
        Some(label)
    }

    pub fn redo(&mut self) -> Option<String> {
        let (label, next) = self.redo.pop()?;
        self.undo.push((label.clone(), std::mem::replace(&mut self.current, next)));
        self.revision += 1;
        Some(label)
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|(l, _)| l.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|(l, _)| l.as_str())
    }
}
