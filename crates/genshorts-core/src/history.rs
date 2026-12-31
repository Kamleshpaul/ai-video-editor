//! Undo/redo. Snapshots share unchanged transcripts behind `Arc`, so big transcripts aren't
//! duplicated per undo step or cloned on the UI thread by [`History::learn`].
use crate::edit::{EditCommand, EditError, EditOutcome};
use crate::model::{Asset, Id, Project, Transcript};
use std::collections::HashMap;
use std::sync::Arc;

/// A past or future project state whose transcripts live behind `Arc`.
struct Snapshot {
    /// Project with every asset's `transcript` set to `None`.
    project: Project,
    /// Shared transcripts keyed by asset id; missing means `None`.
    transcripts: HashMap<Id, Arc<Transcript>>,
}

/// The current project plus undo and redo stacks (at most 200 steps).
pub struct History {
    current: Arc<Project>,
    /// Shared `Arc` handle for each asset's transcript currently in `current`.
    current_transcripts: HashMap<Id, Arc<Transcript>>,
    undo: Vec<(String, Snapshot)>,
    redo: Vec<(String, Snapshot)>,
    /// Steps too old to be undone any more.
    forgotten: usize,
    revision: u64,
}

fn clone_shell(project: &Project) -> Project {
    let mut assets = Vec::with_capacity(project.assets.len());
    for a in &project.assets {
        assets.push(Asset {
            id: a.id.clone(),
            path: a.path.clone(),
            name: a.name.clone(),
            kind: a.kind,
            duration: a.duration,
            width: a.width,
            height: a.height,
            fps: a.fps,
            has_audio: a.has_audio,
            transcript: None,
            credit: a.credit.clone(),
        });
    }
    Project {
        version: project.version,
        name: project.name.clone(),
        canvas: project.canvas,
        assets,
        tracks: project.tracks.clone(),
        style: project.style.clone(),
        captions: project.captions.clone(),
        references: project.references.clone(),
        comments: project.comments.clone(),
        next_id: project.next_id,
    }
}

fn strip_transcripts(project: &mut Project) {
    for asset in &mut project.assets {
        asset.transcript = None;
    }
}

fn asset_eq_shell(next: &Asset, cur: &Asset) -> bool {
    next.id == cur.id
        && next.path == cur.path
        && next.name == cur.name
        && next.kind == cur.kind
        && next.duration == cur.duration
        && next.width == cur.width
        && next.height == cur.height
        && next.fps == cur.fps
        && next.has_audio == cur.has_audio
        && next.credit == cur.credit
        && (next.transcript.is_none() || next.transcript == cur.transcript)
}

/// Compares `next` (a shell clone after non-transcript commands) against `cur`.
fn shell_eq(next: &Project, cur: &Project) -> bool {
    next.version == cur.version
        && next.name == cur.name
        && next.canvas == cur.canvas
        && next.assets.len() == cur.assets.len()
        && next.assets.iter().zip(&cur.assets).all(|(a, b)| asset_eq_shell(a, b))
        && next.tracks == cur.tracks
        && next.style == cur.style
        && next.captions == cur.captions
        && next.references == cur.references
        && next.comments == cur.comments
        && next.next_id == cur.next_id
}

fn extract_transcripts(
    project: &Project,
    existing: &HashMap<Id, Arc<Transcript>>,
) -> HashMap<Id, Arc<Transcript>> {
    let mut out = HashMap::with_capacity(project.assets.len());
    for asset in &project.assets {
        if let Some(t) = &asset.transcript {
            let shared = match existing.get(&asset.id) {
                Some(prev) if **prev == *t => Arc::clone(prev),
                _ => Arc::new(t.clone()),
            };
            out.insert(asset.id.clone(), shared);
        }
    }
    out
}

fn fill_transcripts(project: &mut Project, transcripts: &HashMap<Id, Arc<Transcript>>) {
    for asset in &mut project.assets {
        if asset.transcript.is_none()
            && let Some(t) = transcripts.get(&asset.id)
        {
            asset.transcript = Some((**t).clone());
        }
    }
}

/// Moves matching transcripts out of `donor` into `target` (for assets where `target` has `None`
/// and both maps point to the same `Arc`), cloning any others from `target_t`, and clears
/// remaining transcripts on `donor`.
fn transfer_transcripts(
    target: &mut Project,
    target_t: &HashMap<Id, Arc<Transcript>>,
    donor: &mut Project,
    donor_t: &HashMap<Id, Arc<Transcript>>,
) {
    let mut moved: HashMap<Id, Transcript> = HashMap::new();
    for asset in &mut donor.assets {
        if let Some(t) = asset.transcript.take()
            && let (Some(dt), Some(tt)) = (donor_t.get(&asset.id), target_t.get(&asset.id))
            && Arc::ptr_eq(dt, tt)
        {
            moved.insert(asset.id.clone(), t);
        }
    }
    for asset in &mut target.assets {
        if asset.transcript.is_none() {
            if let Some(t) = moved.remove(&asset.id) {
                asset.transcript = Some(t);
            } else if let Some(tt) = target_t.get(&asset.id) {
                asset.transcript = Some((**tt).clone());
            }
        }
    }
}

fn needs_full_project(cmd: &EditCommand) -> bool {
    matches!(
        cmd,
        EditCommand::SetTranscript { .. }
            | EditCommand::EditWord { .. }
            | EditCommand::CutWords { .. }
            | EditCommand::RemoveSilences { .. }
            | EditCommand::RemoveAsset { .. }
    )
}

impl History {
    pub fn new(project: Project) -> Self {
        let current_transcripts = extract_transcripts(&project, &HashMap::new());
        Self {
            current: Arc::new(project),
            current_transcripts,
            undo: Vec::new(),
            redo: Vec::new(),
            forgotten: 0,
            revision: 0,
        }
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
        self.apply_with(label, commands, false)
    }

    fn apply_with(
        &mut self,
        label: &str,
        commands: &[EditCommand],
        join: bool,
    ) -> Result<Vec<EditOutcome>, EditError> {
        if !commands.iter().any(needs_full_project) {
            let mut next = clone_shell(&self.current);
            let mut out = Vec::with_capacity(commands.len());
            for (i, c) in commands.iter().enumerate() {
                out.push(crate::edit::apply(&mut next, c).map_err(|e| e.at(i))?);
            }
            if shell_eq(&next, &self.current) {
                return Ok(out);
            }
            let mut next_transcripts = self.current_transcripts.clone();
            for asset in &next.assets {
                if let Some(t) = &asset.transcript {
                    next_transcripts.insert(asset.id.clone(), Arc::new(t.clone()));
                }
            }
            let prev_transcripts = std::mem::replace(&mut self.current_transcripts, next_transcripts);
            let prev_shell = if let Some(cur_mut) = Arc::get_mut(&mut self.current) {
                transfer_transcripts(&mut next, &self.current_transcripts, cur_mut, &prev_transcripts);
                let prev = std::mem::replace(cur_mut, next);
                (!join).then_some(prev)
            } else {
                fill_transcripts(&mut next, &self.current_transcripts);
                let prev = (!join).then(|| clone_shell(&self.current));
                self.current = Arc::new(next);
                prev
            };
            if let Some(project) = prev_shell {
                self.push_undo(label, Snapshot { project, transcripts: prev_transcripts });
            }
            self.redo.clear();
            self.revision += 1;
            return Ok(out);
        }

        let mut next = (*self.current).clone();
        let mut out = Vec::with_capacity(commands.len());
        for (i, c) in commands.iter().enumerate() {
            out.push(crate::edit::apply(&mut next, c).map_err(|e| e.at(i))?);
        }
        if next != *self.current {
            let next_transcripts = extract_transcripts(&next, &self.current_transcripts);
            let prev_transcripts = std::mem::replace(&mut self.current_transcripts, next_transcripts);
            let prev_shell = if let Some(cur_mut) = Arc::get_mut(&mut self.current) {
                let mut prev = std::mem::replace(cur_mut, next);
                if join {
                    None
                } else {
                    strip_transcripts(&mut prev);
                    Some(prev)
                }
            } else {
                let prev = (!join).then(|| clone_shell(&self.current));
                self.current = Arc::new(next);
                prev
            };
            if let Some(project) = prev_shell {
                self.push_undo(label, Snapshot { project, transcripts: prev_transcripts });
            }
            self.redo.clear();
            self.revision += 1;
        }
        Ok(out)
    }

    fn push_undo(&mut self, label: &str, snap: Snapshot) {
        self.undo.push((label.into(), snap));
        if self.undo.len() > 200 {
            self.undo.remove(0);
            self.forgotten += 1;
        }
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
        if let EditCommand::SetTranscript { asset, .. } = command {
            let mut next = clone_shell(&self.current);
            crate::edit::apply(&mut next, command)?;
            let Some(idx) = next.assets.iter().position(|a| a.id == *asset) else {
                return Ok(());
            };
            let Some(sorted) = next.assets[idx].transcript.take() else {
                return Ok(());
            };
            let shared = Arc::new(sorted.clone());
            if let Some(cur_mut) = Arc::get_mut(&mut self.current) {
                cur_mut.assets[idx].transcript = Some(sorted);
            } else {
                fill_transcripts(&mut next, &self.current_transcripts);
                next.assets[idx].transcript = Some(sorted);
                self.current = Arc::new(next);
            }
            self.current_transcripts.insert(asset.clone(), Arc::clone(&shared));
            for (_, snap) in self.undo.iter_mut().chain(&mut self.redo) {
                // A step from before the clip was imported has nothing to record it on.
                if snap.project.assets.iter().any(|a| a.id == *asset) {
                    snap.transcripts.insert(asset.clone(), Arc::clone(&shared));
                }
            }
            self.revision += 1;
            return Ok(());
        }

        if !needs_full_project(command) {
            let mut next = clone_shell(&self.current);
            crate::edit::apply(&mut next, command)?;
            let mut next_transcripts = self.current_transcripts.clone();
            for asset in &next.assets {
                if let Some(t) = &asset.transcript {
                    next_transcripts.insert(asset.id.clone(), Arc::new(t.clone()));
                }
            }
            let prev_transcripts = std::mem::replace(&mut self.current_transcripts, next_transcripts);
            if let Some(cur_mut) = Arc::get_mut(&mut self.current) {
                transfer_transcripts(&mut next, &self.current_transcripts, cur_mut, &prev_transcripts);
                *cur_mut = next;
            } else {
                fill_transcripts(&mut next, &self.current_transcripts);
                self.current = Arc::new(next);
            }
            for (_, snap) in self.undo.iter_mut().chain(&mut self.redo) {
                if matches!(command, EditCommand::RelinkAsset { .. }) {
                    let _ = crate::edit::apply(&mut snap.project, command);
                } else {
                    let mut known = snap.project.clone();
                    if crate::edit::apply(&mut known, command).is_ok() {
                        for asset in &mut known.assets {
                            if let Some(t) = asset.transcript.take() {
                                snap.transcripts.insert(asset.id.clone(), Arc::new(t));
                            }
                        }
                        snap.project = known;
                    }
                }
            }
            self.revision += 1;
            return Ok(());
        }

        let mut next = (*self.current).clone();
        crate::edit::apply(&mut next, command)?;
        self.current_transcripts = extract_transcripts(&next, &self.current_transcripts);
        self.current = Arc::new(next);
        for (_, snap) in self.undo.iter_mut().chain(&mut self.redo) {
            let mut known = snap.project.clone();
            fill_transcripts(&mut known, &snap.transcripts);
            if crate::edit::apply(&mut known, command).is_ok() {
                snap.transcripts = extract_transcripts(&known, &snap.transcripts);
                strip_transcripts(&mut known);
                snap.project = known;
            }
        }
        self.revision += 1;
        Ok(())
    }

    /// Like [`History::apply`], but part of the step before it: typing one title is one undo.
    pub fn apply_joined(&mut self, commands: &[EditCommand]) -> Result<(), EditError> {
        self.apply_with("", commands, true)?;
        Ok(())
    }

    /// How many steps lead here. The difference to an earlier depth is how many were made since.
    pub fn depth(&self) -> usize {
        self.forgotten + self.undo.len()
    }

    fn swap_to(&mut self, target: Snapshot) -> Snapshot {
        let mut target_p = target.project;
        let prev_t = std::mem::replace(&mut self.current_transcripts, target.transcripts);
        let prev_p = if let Some(cur_mut) = Arc::get_mut(&mut self.current) {
            transfer_transcripts(&mut target_p, &self.current_transcripts, cur_mut, &prev_t);
            std::mem::replace(cur_mut, target_p)
        } else {
            fill_transcripts(&mut target_p, &self.current_transcripts);
            let prev = clone_shell(&self.current);
            self.current = Arc::new(target_p);
            prev
        };
        Snapshot { project: prev_p, transcripts: prev_t }
    }

    /// Label of the undone step.
    pub fn undo(&mut self) -> Option<String> {
        let (label, prev) = self.undo.pop()?;
        let cur = self.swap_to(prev);
        self.redo.push((label.clone(), cur));
        self.revision += 1;
        Some(label)
    }

    pub fn redo(&mut self) -> Option<String> {
        let (label, next) = self.redo.pop()?;
        let cur = self.swap_to(next);
        self.undo.push((label.clone(), cur));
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
