//! Many projects, one open at a time: listing, creating, switching and trashing them.

use crate::captioning::all_selected;
use crate::handover::Left;
use crate::jobs::{self, ProjectCard};
use crate::questions::{Asked, Question};
use crate::state::{AppState, ChatMessage, ExportPhase, ExportState};
use rune::{Pixels, TextEdit, Tx};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use genshorts_agent::AgentKind;
use genshorts_core::{AssetKind, EditCommand, History, Project};

/// The field a project's name is typed in.
pub const RENAME_KEY: &str = "title-rename-input";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Screen {
    /// Pick an AI, or carry on without one.
    Welcome,
    Home,
    #[default]
    Editor,
}

/// A project's conversation while it isn't open.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Chat {
    messages: Vec<ChatMessage>,
    conversation: Option<(AgentKind, String)>,
    #[serde(default)]
    missed: Option<u64>,
    #[serde(default)]
    others: Vec<Left>,
    /// What the AI asked and nobody has answered yet.
    #[serde(default)]
    questions: Vec<Asked>,
    /// A message that was typed and not sent.
    #[serde(default)]
    draft: String,
}

#[derive(Default)]
pub struct Shelf {
    pub cards: Vec<ProjectCard>,
    pub loaded: bool,
    /// The one to delete, once the user has said they're sure.
    pub deleting: Option<ProjectCard>,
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
            .chain((2..).map(|n| first.with_file_name(format!("{stem} {n}.genshorts"))))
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
        self.keep_answer();
        if let Some(path) = self.project_path.clone().filter(|_| !self.messages.is_empty()) {
            let chat = self.chat();
            (self.messages, self.conversation) = Default::default();
            (self.missed, self.others) = Default::default();
            if self.keep_settings
                && let Some(sender) = self.jobs_sender()
            {
                jobs::spawn_save_chat(sender, path.clone(), Some(chat.clone()));
            }
            self.shelf.chats.insert(path, chat);
        }
        self.drop_waiting_edits("Another project was opened before this edit could be applied.");
        self.cut_popover = None;
        self.box_select = None;
        self.release_holds();
        self.end_session();
        self.stop_listening();
        self.close_tabs();
        // Whatever is still running was for this project; its results no longer count.
        self.epoch += 1;
        true
    }

    fn chat(&self) -> Chat {
        Chat {
            messages: self.messages.clone(),
            conversation: self.conversation.clone(),
            missed: self.missed,
            others: self.others.clone(),
            questions: self.questions.iter().map(Question::asked).collect(),
            draft: self.composer.text.clone(),
        }
    }

    /// Keeps the conversation for the next time the app runs.
    pub fn save_chat(&self) {
        if self.keep_settings
            && let (Some(sender), Some(path)) = (self.jobs_sender(), self.project_path.clone())
        {
            jobs::spawn_save_chat(sender, path, Some(self.chat()));
        }
    }

    /// A conversation read from disk, unless this run of the app has a newer one.
    pub fn remember_chat(&mut self, path: &Path, chat: Option<Chat>) {
        let Some(chat) = chat else { return };
        if self.shelf.chats.contains_key(path) || self.project_path.as_deref() == Some(path) {
            return;
        }
        self.next_msg_id = chat.messages.iter().map(|m| m.id + 1).fold(self.next_msg_id, u64::max);
        self.shelf.chats.insert(path.to_path_buf(), chat);
    }

    /// Forgets the conversation, which can't be taken back. What was edited stays.
    pub fn new_chat(&mut self) {
        self.ending_chat = false;
        if self.agent_busy {
            return;
        }
        self.end_session();
        self.conversation = None;
        self.missed = None;
        self.others.clear();
        self.messages.clear();
        self.questions.clear();
        self.voices.wanted = false;
        self.ai_turn = Default::default();
        if self.keep_settings
            && let (Some(sender), Some(path)) = (self.jobs_sender(), self.project_path.clone())
        {
            jobs::spawn_save_chat(sender, path, None);
        }
    }

    pub fn report_missing(&mut self, missing: Vec<genshorts_core::Id>) {
        let any = !missing.is_empty();
        self.missing = missing.into_iter().collect();
        if any {
            self.open_missing_dialog();
        }
    }

    /// An imported file that is one the project lost takes its place. True when it was.
    pub fn reconnect(&mut self, path: &Path, duration: f64) -> bool {
        let p = self.history.project();
        let found = p.assets.iter().find(|a| {
            self.missing.contains(&a.id) && a.path.file_name() == path.file_name() && (a.duration - duration).abs() < 0.2
        });
        let Some((id, image, audio)) = found.map(|a| (a.id.clone(), a.kind == AssetKind::Image, a.has_audio)) else {
            return false;
        };
        let relink = EditCommand::RelinkAsset { asset: id.clone(), path: path.to_path_buf() };
        if !self.learn(&relink) {
            return false;
        }
        self.missing.remove(&id);
        self.pending_file_drops.remove(path);
        if let Some(sender) = self.jobs_sender() {
            let thumbs = if image { 1 } else { (duration.ceil() as usize).clamp(4, 16) };
            jobs::spawn_asset_analysis(sender, id, path.to_path_buf(), image, audio, duration, thumbs);
        }
        self.push_toast(format!("Reconnected {}", path.file_name().unwrap_or_default().to_string_lossy()), false);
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
        self.filmstrip.clear();
        self.trial = None;
        self.timeline_x = 0.0;
        self.copied.clear();
        self.waveforms.clear();
        self.pending_file_drops.clear();
        self.file_drop_preview = None;
        self.attachments.clear();
        self.brief = Default::default();
        (self.my_styles.naming, self.my_styles.deleting, self.my_styles.importing) = (None, None, None);
        self.comment_draft = None;
        self.active_tool_ids.clear();
        self.last_saved_text = None;
        self.save_failed = false;
        self.cancel_timeline_drag();
        self.export = ExportState::new(&name);
        self.rename_edit = TextEdit::new(&name);
        self.preview_composite = None;

        self.answer_waiting = None;
        self.ai_turn = Default::default();
        self.missing.clear();
        self.files.reset_for_project(path.is_some());
        self.preview_drag = None;
        self.comment_kept = Default::default();
        self.ending_chat = false;
        let chat = path.as_ref().and_then(|p| self.shelf.chats.remove(p)).unwrap_or_default();
        (self.messages, self.conversation) = (chat.messages, chat.conversation);
        (self.missed, self.others) = (chat.missed, chat.others);
        self.questions = chat.questions.into_iter().map(Question::from).collect();
        self.voices.wanted = false;
        self.composer = TextEdit::new(&chat.draft);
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
            self.start_with_my_style();
        }
    }

    pub fn open_loaded_project(&mut self, project: Project, path: PathBuf) {
        if !self.leave_project() {
            return;
        }
        self.show_project(project, Some(path.clone()));
        self.screen = Screen::Editor;
        self.recent_projects.retain(|p| *p != path);
        self.recent_projects.insert(0, path.clone());
        let Some(sender) = self.jobs_sender() else { return };
        if self.keep_settings {
            jobs::spawn_record_recent_project(sender.clone(), path);
        }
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
            // It may have been left before its captions were written.
            self.write_captions_for(&a.id);
        }
    }

    pub fn start_renaming(&mut self, tx: &mut Tx) {
        self.rename_edit = all_selected(&self.history.project().name);
        self.renaming_project = true;
        tx.focus(RENAME_KEY, false);
    }

    /// Takes over the typed name. An empty one isn't a name.
    pub fn finish_renaming(&mut self) {
        let name = self.rename_edit.text.trim().to_string();
        if std::mem::take(&mut self.renaming_project) && !name.is_empty() && name != self.history.project().name {
            let _ = self.apply_edit("Rename project", &[EditCommand::Rename { name }]);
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

    pub fn trash_project(&mut self, card: ProjectCard) {
        self.shelf.cards.retain(|c| c.path != card.path);
        self.shelf.chats.remove(&card.path);
        self.recent_projects.retain(|p| *p != card.path);
        let Some(sender) = self.jobs_sender() else { return };
        // The next project may get the same name.
        jobs::spawn_save_chat(sender.clone(), card.path.clone(), None);
        jobs::spawn_trash_project(sender, card.path, card.name);
    }
}
