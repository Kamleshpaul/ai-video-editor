//! Undo/redo. Snapshots, because projects are small and it makes every edit trivially undoable.
use crate::edit::{EditCommand, EditError, EditOutcome};
use crate::model::Project;
use std::sync::Arc;

/// The current project plus undo and redo stacks (at most 200 steps).
pub struct History {
    current: Arc<Project>,
    undo: Vec<(String, Arc<Project>)>,
    redo: Vec<(String, Arc<Project>)>,
    revision: u64,
}

impl History {
    pub fn new(project: Project) -> Self {
        Self { current: Arc::new(project), undo: Vec::new(), redo: Vec::new(), revision: 0 }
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
            }
            self.redo.clear();
            self.revision += 1;
        }
        Ok(out)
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
