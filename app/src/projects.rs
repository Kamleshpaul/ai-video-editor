//! Many projects, one open at a time: listing, creating, switching and trashing them.

use crate::jobs::{self, ProjectCard};
use crate::state::{AppState, ChatMessage, ExportPhase, ExportState};
use rune::{Pixels, TextEdit};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use t3_video_agent::AgentKind;
use t3_video_core::{AssetKind, History, Project};
use t3_video_media::CancelToken;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Screen {
    /// Pick an AI, or carry on without one.
    Welcome,
    Home,
    #[default]
    Editor,
}

/// A project's conversation while another project is open.
pub struct Chat {
    messages: Vec<ChatMessage>,
    conversation: Option<(AgentKind, String)>,
}

#[derive(Default)]
pub struct Shelf {
    pub cards: Vec<ProjectCard>,
    pub loaded: bool,
    /// With the time of the save they show.
    pub posters: HashMap<PathBuf, (SystemTime, Pixels)>,
    chats: HashMap<PathBuf, Chat>,
    /// Names given out this session; the file itself may not have been written yet.
    claimed: HashSet<PathBuf>,
}

impl AppState {
    /// A file name no other project has, so a new "Untitled reel" never replaces the last one.
    pub fn claim_project_path(&mut self, name: &str) -> PathBuf {
        let first = jobs::default_project_path(name);
        let stem = first.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let path = std::iter::once(first.clone())
            .chain((2..).map(|n| first.with_file_name(format!("{stem} {n}.t3video"))))
            .find(|p| !self.shelf.claimed.contains(p) && !p.exists())
            .unwrap_or(first);
        self.shelf.claimed.insert(path.clone());
        path
    }

    /// Puts the open project away. False if it can't be left right now.
    fn leave_project(&mut self) -> bool {
        if self.export.phase == ExportPhase::Running {
            self.push_toast("Wait for the export to finish, or cancel it first", true);
            return false;
        }
        if self.autosave_dirty {
            self.save_now();
        }
        if self.playing {
            self.pause();
        }
        if let Some(path) = self.project_path.clone().filter(|_| !self.messages.is_empty()) {
            let chat = Chat {
                messages: std::mem::take(&mut self.messages),
                conversation: self.conversation.take(),
            };
            self.shelf.chats.insert(path, chat);
        }
        self.end_session();
        for cancel in self.transcribing.drain(..) {
            cancel.cancel();
        }
        // Whatever is still running was for this project; its results no longer count.
        self.epoch += 1;
        true
    }

    fn show_project(&mut self, project: Project, path: Option<PathBuf>) {
        let name = project.name.clone();
        self.history = History::new(project);
        self.selected_clips.clear();
        self.selected_word_range = None;
        self.word_edit_target = None;
        self.context_menu = None;
        self.renaming_project = false;
        self.playhead = 0;
        self.playing = false;
        self.asset_posters.clear();
        self.clip_thumbs.clear();
        self.waveforms.clear();
        self.transcription_progress.clear();
        self.pending_file_drops.clear();
        self.file_drop_preview = None;
        self.attachments.clear();
        self.brief = Default::default();
        self.comment_draft = None;
        self.active_tool_ids.clear();
        self.composer = TextEdit::new("");
        self.last_saved_text = None;
        self.cancel_timeline_drag();
        self.export = ExportState::new(&name);
        self.rename_edit = TextEdit::new(&name);
        self.preview_composite = None;

        let chat = path.as_ref().and_then(|p| self.shelf.chats.remove(p));
        (self.messages, self.conversation) = chat.map(|c| (c.messages, c.conversation)).unwrap_or_default();
        self.project_path = path;
        self.after_project_change();
        // Nothing has been edited yet.
        self.autosave_dirty = false;
        self.autosave_due = None;
    }

    #[cfg(test)]
    pub fn show_for_test(&mut self, project: Project, path: PathBuf) {
        self.show_project(project, Some(path));
        self.screen = Screen::Editor;
    }

    pub fn new_project(&mut self) {
        if self.leave_project() {
            self.show_project(Project::default(), None);
            self.screen = Screen::Editor;
        }
    }

    pub fn open_loaded_project(&mut self, project: Project, path: PathBuf) {
        if !self.leave_project() {
            return;
        }
        self.show_project(project, Some(path.clone()));
        self.screen = Screen::Editor;
        if self.keep_settings {
            jobs::record_recent_project(&path);
        }
        let Some(sender) = self.jobs_sender() else { return };
        for r in self.history.project().references.clone() {
            if let Some(path) = r.path {
                jobs::spawn_poster(sender.clone(), r.id, path);
            }
        }
        for a in self.history.project().assets.clone() {
            let image = a.kind == AssetKind::Image;
            let thumbs = if image { 1 } else { (a.duration.ceil() as usize).clamp(4, 16) };
            jobs::spawn_asset_analysis(
                sender.clone(), a.id.clone(), a.path.clone(), image, a.has_audio, a.duration, thumbs,
            );
            // Left before its captions were written.
            if a.has_audio && a.transcript.is_none() && self.transcription_unavailable.is_none() {
                self.start_transcribing(a.id, a.path);
            }
        }
    }

    pub fn go_home(&mut self) {
        if self.screen == Screen::Editor {
            if !self.leave_project() {
                return;
            }
            self.show_project(Project::default(), None);
        }
        self.screen = Screen::Home;
        self.refresh_projects();
    }

    pub fn refresh_projects(&mut self) {
        let Some(sender) = self.jobs_sender() else { return };
        let have = self.shelf.posters.iter().map(|(p, (at, _))| (p.clone(), *at)).collect();
        jobs::spawn_list_projects(sender, have);
    }

    pub fn trash_project(&mut self, path: &Path) {
        let Some(sender) = self.jobs_sender() else { return };
        self.shelf.cards.retain(|c| c.path != path);
        self.shelf.chats.remove(path);
        jobs::spawn_trash_project(sender, path.to_path_buf());
    }

    pub fn track_transcription(&mut self) -> CancelToken {
        let cancel = CancelToken::default();
        self.transcribing.push(cancel.clone());
        cancel
    }
}
