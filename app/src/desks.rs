//! Several projects open at once, a tab each. `AppState` holds the one in front as it always did; the
//! others are put aside whole as a `Desk`, and go on working there: what arrives for one is handled
//! with its desk in front for a moment, out of sight.
//!
//! The media library is a desk as well, without a tab: its project stays empty and is never saved,
//! but its chat and its AI work like any other.

use crate::jobs::JobEvent;
use crate::projects::Screen;
use crate::state::{AppState, ExportPhase};
use genshorts_core::History;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Everything of `AppState` that belongs to one project. What isn't listed is the app's.
macro_rules! desk {
    ($($field:ident: $kind:ty,)*) => {
        pub struct Desk {
            $(pub $field: $kind,)*
            /// Its AI wants to speak; the rest of `voices` is the app's.
            voices_wanted: bool,
        }

        impl Desk {
            fn new() -> Self {
                let s = AppState::new(Vec::new());
                Self { $($field: s.$field,)* voices_wanted: false }
            }
        }

        impl AppState {
            /// Changes places with the project in front.
            fn swap_desk(&mut self, desk: &mut Desk) {
                $(std::mem::swap(&mut self.$field, &mut desk.$field);)*
                std::mem::swap(&mut self.voices.wanted, &mut desk.voices_wanted);
            }
        }
    };
}

desk! {
    epoch: u64,
    opened: bool,
    in_library: bool,
    unseen: bool,
    history: History,
    project_path: Option<PathBuf>,
    listening: Vec<crate::captioning::Listening>,
    selected_clips: Vec<genshorts_core::Id>,
    selected_word_range: Option<(genshorts_core::Id, usize, usize)>,
    word_edit_target: Option<(genshorts_core::Id, usize)>,
    word_edit: rune::TextEdit,
    playhead: genshorts_core::Frame,
    playing: bool,
    snap_line_frame: Option<genshorts_core::Frame>,
    zoom_ppf: f64,
    scroll_frame: f64,
    timeline_x: f64,
    followed: genshorts_core::Frame,
    trial: Option<Arc<genshorts_core::Project>>,
    copied: Vec<genshorts_core::Id>,
    timeline_drag: crate::state::TimelineDrag,
    context_menu: Option<crate::state::ContextMenuState>,
    cut_popover: Option<crate::state::CutPopover>,
    box_select: Option<crate::state::BoxSelect>,
    brief: crate::brief::Brief,
    youtube: crate::youtube::YouTube,
    comment_draft: Option<crate::comments::CommentDraft>,
    pending_file_drops: std::collections::HashMap<PathBuf, (genshorts_core::Id, genshorts_core::Frame)>,
    file_drop_preview: Option<crate::state::TimelineFileDropPreview>,
    preview_composite: Option<rune::Pixels>,
    preview_drag: Option<crate::state::PreviewDrag>,
    trying: bool,
    comment_kept: crate::comments::CommentDraft,
    title_synced: String,
    title_revision: Option<u64>,
    questions: Vec<crate::questions::Question>,
    files: crate::files::FileTools,
    answer_waiting: Option<String>,
    ai_turn: crate::state::AiTurn,
    ending_chat: bool,
    missing: std::collections::HashSet<genshorts_core::Id>,
    renaming_project: bool,
    rename_edit: rune::TextEdit,
    messages: Vec<crate::state::ChatMessage>,
    composer: rune::TextEdit,
    agent_busy: bool,
    conversation: Option<(genshorts_agent::AgentKind, String)>,
    missed: Option<u64>,
    others: Vec<crate::handover::Left>,
    attachments: Vec<crate::state::Attachment>,
    active_tool_ids: std::collections::HashMap<String, u64>,
    caption_edit_cache: rune::TextEdit,
    export: crate::state::ExportState,
    asset_posters: std::collections::HashMap<genshorts_core::Id, rune::Pixels>,
    clip_thumbs: std::collections::HashMap<genshorts_core::Id, Vec<Option<rune::Pixels>>>,
    filmstrip: crate::filmstrip::Filmstrip,
    waveforms: std::collections::HashMap<genshorts_core::Id, Vec<f32>>,
    waiting_edits: std::collections::VecDeque<crate::state::WaitingEdit>,
    hold_released_at: Option<f64>,
    holding_slider: Option<genshorts_core::Id>,
    editing_project_field: bool,
    typing_heard: bool,
    typed_at: Option<f64>,
    autosave_dirty: bool,
    autosave_due: Option<f64>,
    save_failed: bool,
    last_saved_text: Option<String>,
    tool_server: Option<genshorts_agent::ToolServer>,
    session: Option<genshorts_agent::Session>,
    ai: crate::ai::AiChoice,
    session_ai: crate::ai::AiChoice,
    skills_told: Option<String>,
}

/// A project's tab.
#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub desk: u64,
    pub name: String,
    pub front: bool,
    /// The AI, an export or an import is at work in it.
    pub busy: bool,
    /// Something was finished in it while another was being looked at.
    pub unseen: bool,
}

/// What is still going on in a project.
fn at_work(agent_busy: bool, export: &crate::state::ExportState, youtube: &crate::youtube::YouTube) -> bool {
    agent_busy || export.phase == ExportPhase::Running || youtube.is_importing()
}

impl AppState {
    /// Runs `f` with that project in front. It may be one that is out of sight: then the player, and
    /// what the person is looking at, stay with the one they see. None if it isn't open any more.
    pub fn with_desk<T>(&mut self, desk: u64, f: impl FnOnce(&mut Self) -> T) -> Option<T> {
        if desk == self.epoch {
            return Some(f(self));
        }
        let at = self.parked.iter().position(|d| d.epoch == desk)?;
        let front = self.epoch;
        let player = self.player.take();
        let behind = std::mem::replace(&mut self.behind, true);
        self.trade_places(at);
        let out = f(self);
        if let Some(at) = self.parked.iter().position(|d| d.epoch == front) {
            self.trade_places(at);
        }
        self.behind = behind;
        self.player = player;
        Some(out)
    }

    fn trade_places(&mut self, at: usize) {
        let mut desk = self.parked.swap_remove(at);
        self.swap_desk(&mut desk);
        self.parked.push(desk);
    }

    /// Runs `f` for every open project, the one in front first.
    pub fn each_desk(&mut self, mut f: impl FnMut(&mut Self)) {
        f(self);
        for desk in self.parked.iter().map(|d| d.epoch).collect::<Vec<_>>() {
            self.with_desk(desk, &mut f);
        }
    }

    /// The open project that is kept in this file.
    pub fn desk_of(&self, path: &Path) -> Option<u64> {
        if self.opened && !self.in_library && self.project_path.as_deref() == Some(path) {
            return Some(self.epoch);
        }
        self.parked.iter().find(|d| d.opened && d.project_path.as_deref() == Some(path)).map(|d| d.epoch)
    }

    /// Hands what a worker sent to the project it was made for, or to the app.
    pub fn deliver(&mut self, desk: u64, event: JobEvent) {
        let about_one = event.belongs_to_desk();
        if !about_one || desk == self.epoch {
            return self.handle_job_event(event);
        }
        if self.parked.iter().any(|d| d.epoch == desk) {
            self.with_desk(desk, |s| s.handle_job_event(event));
        } else if let JobEvent::ToolCall(req) = event {
            let _ = req.reply_tx.send(genshorts_agent::ToolReply::error("This project was closed."));
        } else if !event.is_about_project() {
            self.handle_job_event(event);
        }
    }

    /// What the projects out of sight have to do by now.
    pub fn poll_desks(&mut self, secs: f64) -> bool {
        let due = |d: &Desk| !d.waiting_edits.is_empty() || d.autosave_due.is_some_and(|at| d.autosave_dirty && secs >= at);
        let due: Vec<u64> = self.parked.iter().filter(|d| due(d)).map(|d| d.epoch).collect();
        for desk in &due {
            self.with_desk(*desk, |s| {
                s.tick_waiting_edits(secs);
                if s.autosave_dirty && s.autosave_due.is_some_and(|at| secs >= at) {
                    s.save_now();
                }
            });
        }
        !due.is_empty()
    }

    /// When `poll_desks` has something to do next.
    pub fn desks_due(&self) -> Option<f64> {
        let waiting = |d: &Desk| (!d.waiting_edits.is_empty()).then_some(self.now_secs + Self::EDIT_SETTLE_SECS);
        self.parked.iter().flat_map(|d| d.autosave_due.into_iter().chain(waiting(d))).reduce(f64::min)
    }

    /// Something was finished: marks the tab unless the person is looking at it.
    pub fn note_done(&mut self) {
        let here = if self.in_library { Screen::Library } else { Screen::Editor };
        self.unseen |= self.behind || self.screen != here;
    }

    // The tabs

    pub fn tabs(&self) -> Vec<Tab> {
        let front = Tab {
            desk: self.epoch,
            name: self.history.project().name.clone(),
            front: self.screen == Screen::Editor,
            busy: at_work(self.agent_busy, &self.export, &self.youtube),
            unseen: self.unseen,
        };
        let of = |d: &Desk| Tab {
            desk: d.epoch,
            name: d.history.project().name.clone(),
            front: false,
            busy: at_work(d.agent_busy, &d.export, &d.youtube),
            unseen: d.unseen,
        };
        self.desk_order
            .iter()
            .filter_map(|id| if *id == self.epoch { self.opened.then(|| front.clone()) } else { self.parked.iter().find(|d| d.epoch == *id).map(of) })
            .collect()
    }

    /// Whether the project in front was made and never touched, so another may take its place.
    fn is_untouched(&self) -> bool {
        self.project_path.is_none()
            && !self.in_library
            && !self.autosave_dirty
            && self.is_empty()
            && self.messages.is_empty()
            && self.history.project().references.is_empty()
            && self.composer.text.trim().is_empty()
            && self.brief.about.text.trim().is_empty()
            && self.brief.reading == 0
            && self.youtube.tabs.is_empty()
            && !self.agent_busy
    }

    /// Lets go of the project in front without closing it.
    pub fn step_back(&mut self) {
        self.sync_title();
        self.finish_renaming();
        self.release_holds();
        self.editing_project_field = false;
        self.word_edit_target = None;
        self.cut_popover = None;
        self.context_menu = None;
        self.close_picker();
        (self.recent_menu_open, self.aspect_menu_open, self.font_picker_open) = (false, false, false);
        if self.autosave_dirty {
            self.save_now();
        }
        self.pause();
        self.rest_cutter();
    }

    /// Gives the one player to the project in front.
    fn take_the_stage(&mut self) {
        self.unseen = false;
        if let Some(player) = &self.player {
            player.set_project(Arc::clone(self.history.project()));
        }
        self.seek(self.playhead);
        self.load_tab();
    }

    /// A new desk in front, for a project that is about to be shown. One nobody touched makes room.
    pub fn clear_the_front(&mut self) {
        self.step_back();
        self.last_epoch += 1;
        let mut desk = Desk::new();
        desk.epoch = self.last_epoch;
        desk.ai = self.usual_ai();
        // Pictures are kept by what is in them, and no two projects may share one.
        desk.filmstrip.number_from(desk.epoch << 32);
        desk.youtube.number_from(desk.epoch << 32);
        let (front, keep) = (self.epoch, self.opened && !self.is_untouched());
        if !keep {
            self.shut();
        }
        self.swap_desk(&mut desk);
        let at = self.desk_order.iter().position(|id| *id == front);
        match at {
            Some(at) if keep => self.desk_order.insert(at + 1, self.epoch),
            Some(at) => self.desk_order[at] = self.epoch,
            None => self.desk_order.push(self.epoch),
        }
        if keep {
            self.parked.push(desk);
        }
    }

    /// Shows an open project.
    pub fn show_desk(&mut self, desk: u64) {
        if desk != self.epoch {
            if !self.parked.iter().any(|d| d.epoch == desk) {
                return;
            }
            self.step_back();
            if !self.opened {
                self.shut();
            }
            let front = self.epoch;
            let Some(at) = self.parked.iter().position(|d| d.epoch == desk) else { return };
            self.trade_places(at);
            self.parked.retain(|d| d.opened || d.epoch != front);
        }
        self.close_picker();
        self.screen = Screen::Editor;
        self.take_the_stage();
    }

    /// Brings the library's desk to the front, and with it the chat about the files.
    pub fn show_library_desk(&mut self) {
        if self.in_library {
            self.unseen = false;
        } else if let Some(desk) = self.parked.iter().find(|d| d.in_library).map(|d| d.epoch) {
            self.show_desk(desk);
        } else {
            self.clear_the_front();
            self.desk_order.retain(|id| *id != self.epoch);
            self.in_library = true;
            if let Some(sender) = self.jobs_sender() {
                crate::jobs::spawn_load_library_chat(sender);
            }
        }
        self.screen = Screen::Library;
    }

    /// Whether the library's AI is at work, or has finished unseen.
    pub fn library_news(&self) -> (bool, bool) {
        if self.in_library {
            return (self.agent_busy, self.unseen);
        }
        self.parked.iter().find(|d| d.in_library).map_or((false, false), |d| (d.agent_busy, d.unseen))
    }

    /// Shows the tab at this place, counted from 1.
    pub fn show_desk_number(&mut self, n: usize) {
        if let Some(tab) = self.tabs().get(n.wrapping_sub(1)) {
            self.show_desk(tab.desk);
        }
    }

    /// Closes a project, after asking if something is still at work in it.
    pub fn close_desk(&mut self, desk: u64) {
        if self.tabs().iter().any(|t| t.desk == desk && t.busy) {
            self.closing_desk = Some(desk);
        } else {
            self.close_desk_now(desk);
        }
    }

    pub fn close_desk_now(&mut self, desk: u64) {
        self.closing_desk = None;
        let Some(place) = self.desk_order.iter().position(|id| *id == desk) else { return };
        self.with_desk(desk, |s| {
            s.step_back();
            s.shut();
        });
        self.desk_order.remove(place);
        if desk != self.epoch {
            self.parked.retain(|d| d.epoch != desk);
            return;
        }
        self.opened = false;
        let next = self.desk_order.get(place).or(self.desk_order.last()).copied();
        match next {
            // Closing one from the home screen doesn't leave it.
            Some(next) => {
                let screen = self.screen;
                self.show_desk(next);
                if screen != Screen::Editor {
                    self.screen = screen;
                }
            }
            None => {
                self.clear_the_front();
                self.desk_order.clear();
                self.opened = false;
                if self.screen == Screen::Editor {
                    self.screen = Screen::Home;
                    self.refresh_projects();
                }
            }
        }
    }
}
