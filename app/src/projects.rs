//! Many projects: listing, creating, opening and trashing them. `desks.rs` keeps several open at once.

use crate::ai::AiChoice;
use crate::captioning::all_selected;
use crate::handover::Left;
use crate::jobs::{self, ProjectCard};
use crate::questions::{Asked, Question};
use crate::state::{AppState, ChatMessage, ExportState};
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
    Library,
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
    /// The AI chosen for this project. None in chats from before each had its own.
    #[serde(default)]
    ai: Option<AiChoice>,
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

    /// Ends everything about the project in front and keeps its chat, before another takes its place.
    pub fn shut(&mut self) {
        self.keep_answer();
        if let Some(path) = self.chat_key() {
            let chat = self.chat();
            if self.keep_settings
                && let Some(sender) = self.jobs_sender()
            {
                jobs::spawn_save_chat(sender, path.clone(), Some(chat.clone()));
            }
            self.shelf.chats.insert(path, chat);
        }
        if let Some(export) = self.export.cancel.take() {
            export.cancel();
        }
        self.drop_waiting_edits("The project was closed before this edit could be applied.");
        self.end_session();
        self.stop_listening();
        self.close_tabs();
        // Whatever is still running was for this project; its results no longer count.
        if let Some(sender) = self.jobs_sender() {
            sender.close();
        }
    }

    /// The file this chat is kept under: the project's, or the library's own name for it.
    fn chat_key(&self) -> Option<PathBuf> {
        if self.in_library { Some(jobs::library_chat()) } else { self.project_path.clone() }
    }

    /// The library's chat from the last time the app ran, unless a new one has begun.
    pub fn library_chat_loaded(&mut self, chat: Chat) {
        if !self.in_library || !self.messages.is_empty() {
            return;
        }
        self.next_msg_id = chat.messages.iter().map(|m| m.id + 1).fold(self.next_msg_id, u64::max);
        self.take_chat(chat);
    }

    fn take_chat(&mut self, chat: Chat) {
        (self.messages, self.conversation) = (chat.messages, chat.conversation);
        (self.missed, self.others) = (chat.missed, chat.others);
        self.questions = chat.questions.into_iter().map(Question::from).collect();
        self.composer = TextEdit::new(&chat.draft);
        if let Some(ai) = chat.ai {
            self.ai = ai;
            self.settle_ai();
        }
    }

    fn chat(&self) -> Chat {
        Chat {
            messages: self.messages.clone(),
            conversation: self.conversation.clone(),
            missed: self.missed,
            others: self.others.clone(),
            questions: self.questions.iter().map(Question::asked).collect(),
            draft: self.composer.text.clone(),
            ai: Some(self.ai.clone()),
        }
    }

    /// Keeps the conversation for the next time the app runs.
    pub fn save_chat(&self) {
        if self.keep_settings
            && let (Some(sender), Some(path)) = (self.jobs_sender(), self.chat_key())
        {
            jobs::spawn_save_chat(sender, path, Some(self.chat()));
        }
    }

    /// A conversation read from disk, unless this run of the app has a newer one.
    pub fn remember_chat(&mut self, path: &Path, chat: Option<Chat>) {
        let Some(chat) = chat else { return };
        if self.shelf.chats.contains_key(path) || self.desk_of(path).is_some() {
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
        self.skills_told = None;
        self.voices.wanted = false;
        self.ai_turn = Default::default();
        if self.keep_settings
            && let (Some(sender), Some(path)) = (self.jobs_sender(), self.chat_key())
        {
            let only_the_ai = Chat { ai: Some(self.ai.clone()), ..Chat::default() };
            jobs::spawn_save_chat(sender, path, Some(only_the_ai));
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

    /// Puts a project on a desk of its own, in front.
    fn show_project(&mut self, project: Project, path: Option<PathBuf>) {
        self.clear_the_front();
        let name = project.name.clone();
        self.history = History::new(project);
        (self.my_styles.naming, self.my_styles.deleting, self.my_styles.importing) = (None, None, None);
        self.export = ExportState::new(&name);
        self.rename_edit = TextEdit::new(&name);
        self.files.reset_for_project(path.is_some());
        let chat = path.as_ref().and_then(|p| self.shelf.chats.remove(p)).unwrap_or_default();
        self.take_chat(chat);
        self.project_path = path;
        self.after_project_change();
        // Nothing has been edited yet.
        self.autosave_dirty = false;
        self.autosave_due = None;
        self.seek(0);
        self.screen = Screen::Editor;
    }

    #[cfg(test)]
    pub fn show_for_test(&mut self, project: Project, path: PathBuf) {
        self.show_project(project, Some(path));
    }

    pub fn new_project(&mut self) {
        self.show_project(Project::default(), None);
        self.start_with_my_style();
    }

    pub fn open_loaded_project(&mut self, project: Project, path: PathBuf) {
        // Opened twice before it was read once: the one that is open may have newer edits.
        if let Some(desk) = self.desk_of(&path) {
            self.show_desk(desk);
            return;
        }
        self.show_project(project, Some(path.clone()));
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

    /// The open projects stay open, and what goes on in them goes on.
    pub fn go_home(&mut self) {
        self.step_back();
        self.screen = Screen::Home;
        self.refresh_projects();
    }

    pub fn refresh_projects(&mut self) {
        let Some(sender) = self.jobs_sender() else { return };
        let have = self.shelf.posters.iter().map(|(p, (at, _))| (p.clone(), *at)).collect();
        jobs::spawn_list_projects(sender, have);
    }

    pub fn trash_project(&mut self, card: ProjectCard) {
        if let Some(desk) = self.desk_of(&card.path) {
            // Saving it on the way out would bring the file back.
            self.with_desk(desk, |s| {
                (s.autosave_dirty, s.project_path, s.renaming_project) = (false, None, false);
                s.selected_clips.clear();
                s.messages.clear();
            });
            self.close_desk_now(desk);
        }
        self.shelf.cards.retain(|c| c.path != card.path);
        self.shelf.chats.remove(&card.path);
        self.recent_projects.retain(|p| *p != card.path);
        let Some(sender) = self.jobs_sender() else { return };
        // The next project may get the same name.
        jobs::spawn_save_chat(sender.clone(), card.path.clone(), None);
        jobs::spawn_trash_project(sender, card.path, card.name);
    }
}
