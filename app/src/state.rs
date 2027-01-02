//! Application state owned by the UI thread. Every mutation to the project goes through
//! `History::apply` via `AppState::apply_edit`.

use crate::ai::{AiChoice, Picker, Settings};
use crate::brief::Brief;
use crate::comments::CommentDraft;
use crate::projects::{Screen, Shelf};
use crate::jobs::{
    self, JobBridge, JobEvent, JobSender, Zone, thumb_to_pixels,
};
use crate::surface;
use crate::theme::{Theme, genshorts_theme};
use crate::toolhost::{self, GenshortsToolHost};
use rune::{NativeSurface, Pixels, TextEdit, Tx, Waker};
use rune_kit::KitTheme;
use genshorts_agent::{AgentEvent, AgentInfo, AgentKind, Session, SessionConfig, ToolServer};
use genshorts_core::{
    AssetKind, Clip, ClipContent, EditCommand, EditError, EditOutcome, Fit, Frame, History, Id, Project,
    TrackKind,
};
use genshorts_media::{CancelToken, ExportCodec, ExportSettings, FontInfo, PreviewPlayer};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InspectorTab {
    Style,
    Clip,
    Captions,
}

impl InspectorTab {
    pub fn index(self) -> usize {
        match self {
            Self::Style => 0,
            Self::Clip => 1,
            Self::Captions => 2,
        }
    }
    pub fn from_index(i: usize) -> Self {
        match i {
            1 => Self::Clip,
            2 => Self::Captions,
            _ => Self::Style,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AspectPreset {
    Reel9x16,
    Square1x1,
    Portrait4x5,
    Landscape16x9,
}

impl AspectPreset {
    pub const ALL: [Self; 4] = [
        Self::Reel9x16,
        Self::Square1x1,
        Self::Portrait4x5,
        Self::Landscape16x9,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Reel9x16 => "9:16 Reel",
            Self::Square1x1 => "1:1 Square",
            Self::Portrait4x5 => "4:5 Portrait",
            Self::Landscape16x9 => "16:9 Wide",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Reel9x16 => "9:16",
            Self::Square1x1 => "1:1",
            Self::Portrait4x5 => "4:5",
            Self::Landscape16x9 => "16:9",
        }
    }

    pub fn size(self) -> (u32, u32) {
        match self {
            Self::Reel9x16 => (1080, 1920),
            Self::Square1x1 => (1080, 1080),
            Self::Portrait4x5 => (1080, 1350),
            Self::Landscape16x9 => (1920, 1080),
        }
    }

    pub fn from_canvas(w: u32, h: u32) -> Self {
        if w == h {
            Self::Square1x1
        } else if w * 5 == h * 4 {
            Self::Portrait4x5
        } else if w > h {
            Self::Landscape16x9
        } else {
            Self::Reel9x16
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportPhase {
    Configure,
    Running,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportPreset {
    Reels,
    Shorts,
    TikTok,
    Custom,
}

impl ExportPreset {
    pub const ALL: [Self; 4] = [Self::Reels, Self::Shorts, Self::TikTok, Self::Custom];
}

pub struct ExportState {
    pub open: bool,
    pub phase: ExportPhase,
    pub preset: ExportPreset,
    pub filename: TextEdit,
    /// The name made from the project's, to tell whether another has been typed.
    suggested: String,
    pub folder: PathBuf,
    pub short_side: u32,
    pub fps: u32,
    pub codec: ExportCodec,
    pub progress: f32,
    pub output_path: Option<PathBuf>,
    pub cancel: Option<CancelToken>,
    pub error: Option<String>,
    pub checks: Vec<genshorts_core::Finding>,
}

impl ExportState {
    pub fn new(project_name: &str) -> Self {
        let suggested = Self::name_for(project_name);
        Self {
            open: false,
            phase: ExportPhase::Configure,
            preset: ExportPreset::Reels,
            filename: TextEdit::new(&suggested),
            suggested,
            folder: crate::os::videos_dir(),
            short_side: 1080,
            fps: 30,
            codec: ExportCodec::H264,
            progress: 0.0,
            output_path: None,
            cancel: None,
            error: None,
            checks: Vec::new(),
        }
    }

    fn name_for(project: &str) -> String {
        let name = jobs::file_name(project).to_lowercase();
        let words: Vec<&str> = name.split([' ', '-']).filter(|w| !w.is_empty()).collect();
        format!("{}.mp4", if words.is_empty() { "reel".into() } else { words.join("-") })
    }

    /// Follows the project's name, which the AI may have changed, unless another was typed.
    fn suggest_name(&mut self, project: &str) {
        let name = Self::name_for(project);
        if self.filename.text == self.suggested {
            self.filename = TextEdit::new(&name);
        }
        self.suggested = name;
    }

    /// Where the video goes, unless there is one by that name already.
    pub fn full_output_path(&self) -> PathBuf {
        let typed = self.filename.text.trim();
        let ending = typed.len().saturating_sub(4);
        let stem = if typed.get(ending..).is_some_and(|e| e.eq_ignore_ascii_case(".mp4")) { &typed[..ending] } else { typed };
        let name = jobs::file_name(stem);
        self.folder.join(format!("{}.mp4", if name.is_empty() { "reel" } else { &name }))
    }

    /// The platforms all take the same file; Custom starts from it and shows every setting.
    pub fn apply_preset(&mut self, preset: ExportPreset) {
        self.preset = preset;
        if preset != ExportPreset::Custom {
            self.short_side = 1080;
            self.fps = 30;
            self.codec = ExportCodec::H264;
        }
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, Hash)]
#[allow(dead_code)]
pub enum ChatRole {
    User,
    Assistant,
    Tool {
        id: String,
        label: String,
        ok: Option<bool>,
        undoable: bool,
    },
}

#[derive(Clone, Debug, Hash, serde::Serialize, serde::Deserialize)]
pub struct ChatMessage {
    pub id: u64,
    pub role: ChatRole,
    pub text: String,
    /// The model, version and effort a message was sent to.
    pub sent_to: Option<String>,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct Attachment {
    pub id: Id,
    pub label: String,
    pub path: PathBuf,
    pub is_font: bool,
}

#[derive(Clone, Debug)]
pub struct ToastItem {
    pub id: u64,
    pub message: String,
    pub error: bool,
    pub expires_at: f64,
    pub show_path: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TimelineDragPayload {
    Asset {
        asset_id: Id,
        kind: AssetKind,
        duration: Frame,
        name: String,
    },
    Clip {
        clip_id: Id,
        origin_track: Id,
        origin_start: Frame,
        kind: TrackKind,
        duration: Frame,
        label: String,
    },
    /// A transition or effect from the strip.
    Look(crate::hand::Look),
}

#[derive(Clone, Debug, PartialEq)]
pub enum DropPlacement {
    /// Will give this clip a transition into it, or an effect.
    Onto { clip: Id, look: crate::hand::Look },
    /// Will insert on `v1` at `frame`, pushing later clips right.
    InsertLine {
        track_id: Id,
        frame: Frame,
        duration: Frame,
    },
    /// Will place a clip of `duration` starting at `frame` on `effective_track`.
    /// When `effective_track` is `None`, `creates_track` is `true` (core creates a new track).
    GhostClip {
        hovered_track: Id,
        effective_track: Option<Id>,
        frame: Frame,
        duration: Frame,
        label: String,
        creates_track: bool,
    },
    /// Lane cannot accept the dragged item (wrong kind, locked track, or occupied non-v1 move).
    Refused {
        track_id: Id,
        frame: Option<Frame>,
        duration: Option<Frame>,
        reason: &'static str,
    },
}

#[derive(Clone, Debug)]
pub struct TimelineFileDropPreview {
    pub track_id: Id,
    pub frame: Frame,
    pub accepted: bool,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub enum TimelineDrag {
    None,
    Scrub,
    AddAsset {
        asset_id: Id,
        kind: AssetKind,
        duration: Frame,
        name: String,
        placement: Option<DropPlacement>,
        preview_pos: Option<[f32; 2]>,
    },
    MoveClip {
        clip_id: Id,
        origin_start: Frame,
        origin_track: Id,
        kind: TrackKind,
        duration: Frame,
        label: String,
        grab_offset_px: f32,
        placement: Option<DropPlacement>,
        preview_pos: Option<[f32; 2]>,
    },
    AddLook {
        look: crate::hand::Look,
        placement: Option<DropPlacement>,
    },
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub enum ContextMenuKind {
    Clip(Id),
    /// The cut into this clip.
    Cut(Id),
    EmptyTimeline { frame: Frame },
}

#[derive(Clone, Debug)]
pub struct ContextMenuState {
    pub kind: ContextMenuKind,
    pub pos: [f32; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct CutPopover {
    pub left_clip: Id,
    pub right_clip: Id,
    pub pos: [f32; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoxSelect {
    /// Start and current points in `tl-lanes-stack` coordinates (already respects scroll & zoom).
    pub start: [f32; 2],
    pub current: [f32; 2],
    /// Selection before this drag began (for Shift-add and Escape restore).
    pub base: Vec<Id>,
    pub additive: bool,
    /// True once pointer moved past the drag threshold.
    pub active: bool,
}

pub struct WaitingEdit {
    pub req: crate::jobs::ToolRequest,
    pub queued_at: f64,
    pub epoch: u64,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
/// A clip being moved or resized in the preview.
pub struct PreviewDrag {
    pub clip: Id,
    pub scaling: bool,
    pub start: Placement,
    pub live: Placement,
    pub snap_x: bool,
    pub snap_y: bool,
}

/// Where a clip sits on the canvas: its centre as fractions of the canvas, and how much larger
/// it is than its own size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}

/// What the AI changed in its last turn.
#[derive(Default)]
pub struct AiTurn {
    /// Steps that could be undone when the turn began.
    from: usize,
    /// The row in the thread of each of its edits.
    rows: Vec<u64>,
    /// The project right after its last edit.
    revision: u64,
}

pub struct AppState {
    pub theme: KitTheme,
    pub history: History,
    pub project_path: Option<PathBuf>,
    pub recent_projects: Vec<PathBuf>,
    pub screen: Screen,
    pub welcome_from: Screen,
    pub shelf: Shelf,
    /// Which project this is, for as long as it is open. What is made for it says so.
    pub epoch: u64,
    pub last_epoch: u64,
    /// False when there is no project in front at all, only an empty place for one.
    pub opened: bool,
    /// The media library is in front, not a project.
    pub in_library: bool,
    /// Something was finished while the person looked at something else.
    pub unseen: bool,
    /// The other open projects, and all of them in the order of their tabs.
    pub parked: Vec<crate::desks::Desk>,
    pub desk_order: Vec<u64>,
    /// The one in front is there only for a moment, and the person doesn't see it.
    pub behind: bool,
    /// The project to close, once the person has said they're sure.
    pub closing_desk: Option<u64>,
    pub listening: Vec<crate::captioning::Listening>,
    pub pending_open_paths: Vec<PathBuf>,
    pub open_empty_window: bool,

    // Selection & playback
    pub selected_clips: Vec<Id>,
    pub selected_word_range: Option<(Id, usize, usize)>,
    pub word_edit_target: Option<(Id, usize)>,
    pub word_edit: TextEdit,
    pub playhead: Frame,
    pub playing: bool,
    pub safe_areas: bool,
    pub snap_enabled: bool,
    pub snap_line_frame: Option<Frame>,

    // Layout dimensions
    pub agent_width: f32,
    pub inspector_width: f32,
    pub timeline_height: f32,
    pub inspector_open: bool,
    pub inspector_tab: InspectorTab,

    // Timeline view
    pub zoom_ppf: f64,
    pub scroll_frame: f64,
    pub timeline_viewport_w: f32,
    /// How far the timeline is scrolled sideways, in points.
    pub timeline_x: f64,
    /// The playhead when the timeline last made sure it was in view.
    pub followed: Frame,
    pub needle: crate::hand::Needle,
    pub cues: crate::hand::CueCache,
    /// The project with a trim that is still being dragged.
    pub trial: Option<Arc<Project>>,
    pub strip: crate::hand::Strip,
    pub copied: Vec<Id>,
    pub timeline_drag: TimelineDrag,
    pub context_menu: Option<ContextMenuState>,
    pub cut_popover: Option<CutPopover>,
    pub box_select: Option<BoxSelect>,
    pub drop_hover: bool,
    pub brief: Brief,
    pub my_styles: crate::my_style::MyStyles,
    pub youtube: crate::youtube::YouTube,
    pub comment_draft: Option<CommentDraft>,
    pub pending_file_drops: HashMap<PathBuf, (Id, Frame)>,
    pub file_drop_preview: Option<TimelineFileDropPreview>,

    // Preview
    pub preview_surface: NativeSurface,
    pub preview_frame_seq: u64,
    pub preview_composite: Option<Pixels>,
    pub preview_drag: Option<PreviewDrag>,
    /// The canvas on screen, in points.
    pub preview_size: (f32, f32),
    /// While set, edits are only shown in the preview: a slider or clip is still being dragged.
    pub trying: bool,
    /// Only the video, over the whole screen.
    pub watching: bool,
    /// A comment put away before it was added.
    pub comment_kept: CommentDraft,
    /// The title in `caption_edit_cache` as the project has it, and the revision typing it made.
    pub(crate) title_synced: String,
    pub title_revision: Option<u64>,
    pub questions: Vec<crate::questions::Question>,
    pub voices: crate::voices::Voices,
    pub connect: crate::connect::Connect,
    pub files: crate::files::FileTools,
    pub library: crate::library::Library,
    pub skills: crate::skills::Skills,
    pub extras: crate::servers::Extras,
    /// An answer given before the AI's turn was over.
    pub answer_waiting: Option<String>,
    /// Nobody is watching: a command-line run.
    pub unattended: bool,
    pub ai_turn: AiTurn,
    /// The user wants a new chat and is asked whether they're sure.
    pub ending_chat: bool,
    /// Assets whose file isn't where it was.
    pub missing: std::collections::HashSet<Id>,

    // Titlebar controls
    pub aspect_menu_open: bool,
    pub theme_menu_open: bool,
    pub recent_menu_open: bool,
    pub renaming_project: bool,
    pub rename_edit: TextEdit,

    // Agent thread
    pub messages: Vec<ChatMessage>,
    pub next_msg_id: u64,
    pub composer: TextEdit,
    pub agent_busy: bool,
    pub detected_agents: Vec<AgentInfo>,
    pub detecting_agents: bool,
    pub settings: Settings,
    /// False when running for the command line, which shouldn't change the app's choices.
    pub keep_settings: bool,
    pub agent_picker_open: bool,
    pub picker: Picker,
    /// The agent's own id for this project's conversation, to continue it later.
    pub conversation: Option<(AgentKind, String)>,
    /// The first message that AI hasn't been told of. None: it was there all along.
    pub missed: Option<u64>,
    /// Conversations with other AIs about this project, to go back to.
    pub others: Vec<crate::handover::Left>,
    pub attachments: Vec<Attachment>,
    pub active_tool_ids: HashMap<String, u64>,

    // Inspector helpers
    pub fonts: Vec<FontInfo>,
    pub font_search: TextEdit,
    pub font_picker_open: bool,
    pub caption_edit_cache: TextEdit,

    // Export
    pub export: ExportState,

    // Media caches
    pub asset_posters: HashMap<Id, Pixels>,
    pub clip_thumbs: HashMap<Id, Vec<Option<Pixels>>>,
    pub filmstrip: crate::filmstrip::Filmstrip,
    pub waveforms: HashMap<Id, Vec<f32>>,
    /// Why this computer can't write captions.
    pub transcription_unavailable: Option<String>,

    // Toasts & updates
    pub toasts: Vec<ToastItem>,
    pub next_toast_id: u64,
    pub now_secs: f64,
    pub update_notice: Option<crate::updates::UpdateNotice>,
    pub update_check_due: Option<f64>,
    pub update_check_started: bool,

    // Holding / deferred AI edits
    pub waiting_edits: std::collections::VecDeque<WaitingEdit>,
    pub hold_released_at: Option<f64>,
    /// Clip id being adjusted with a slider, or empty string for a style slider.
    pub holding_slider: Option<Id>,
    /// A title's field has the cursor (not the chat box).
    pub editing_project_field: bool,
    /// A key was pressed in a field that changes the project since the last poll, and when one
    /// last was. A cursor left in a field holds nothing.
    pub typing_heard: bool,
    pub typed_at: Option<f64>,

    // Autosave
    pub autosave_dirty: bool,
    pub autosave_due: Option<f64>,
    /// The last save didn't work, and the person knows.
    pub save_failed: bool,
    pub last_saved_text: Option<String>,

    // Headless scene flag
    pub scene_mode: bool,
    /// The scene's picture is a frame of a real project, not a drawn one.
    pub scene_rendered: bool,

    // Runtime handles (never initialized during headless scene rendering)
    pub waker: Option<Waker>,
    pub jobs: Option<JobBridge>,
    pub player: Option<PreviewPlayer>,
    player_error: Option<String>,
    pub tool_server: Option<ToolServer>,
    pub session: Option<Session>,
    /// What `session` was started with.
    /// The AI this project is edited with.
    pub ai: AiChoice,
    pub session_ai: AiChoice,
    /// The skills this chat's AI was last told of.
    pub skills_told: Option<String>,
}

impl AppState {
    pub fn new(pending_open_paths: Vec<PathBuf>) -> Self {
        let project = Project::default();
        let name = project.name.clone();
        Self {
            theme: genshorts_theme(Theme::System),
            history: History::new(project),
            project_path: None,
            recent_projects: Vec::new(),
            screen: Screen::Editor,
            welcome_from: Screen::Home,
            shelf: Shelf::default(),
            epoch: 0,
            last_epoch: 0,
            opened: true,
            in_library: false,
            unseen: false,
            parked: Vec::new(),
            desk_order: vec![0],
            behind: false,
            closing_desk: None,
            listening: Vec::new(),
            pending_open_paths,
            open_empty_window: false,

            selected_clips: Vec::new(),
            selected_word_range: None,
            word_edit_target: None,
            word_edit: TextEdit::new(""),
            playhead: 0,
            playing: false,
            safe_areas: false,
            snap_enabled: true,
            snap_line_frame: None,

            agent_width: 344.0,
            inspector_width: 280.0,
            timeline_height: 256.0,
            inspector_open: true,
            inspector_tab: InspectorTab::Style,

            zoom_ppf: 2.2,
            scroll_frame: 0.0,
            timeline_viewport_w: 900.0,
            timeline_x: 0.0,
            followed: 0,
            needle: crate::hand::Needle::default(),
            cues: crate::hand::CueCache::default(),
            trial: None,
            strip: Default::default(),
            copied: Vec::new(),
            timeline_drag: TimelineDrag::None,
            context_menu: None,
            cut_popover: None,
            box_select: None,
            drop_hover: false,
            brief: Brief::default(),
            my_styles: Default::default(),
            youtube: Default::default(),
            comment_draft: None,
            pending_file_drops: HashMap::new(),
            file_drop_preview: None,

            preview_surface: NativeSurface::new(),
            preview_frame_seq: 0,
            preview_composite: None,
            preview_drag: None,
            preview_size: (300.0, 533.0),
            trying: false,
            watching: false,
            comment_kept: CommentDraft::default(),
            title_synced: String::new(),
            title_revision: None,
            questions: Vec::new(),
            voices: Default::default(),
            connect: Default::default(),
            files: Default::default(),
            library: Default::default(),
            skills: Default::default(),
            extras: Default::default(),
            answer_waiting: None,
            unattended: false,
            ai_turn: AiTurn::default(),
            ending_chat: false,
            missing: Default::default(),

            aspect_menu_open: false,
            theme_menu_open: false,
            recent_menu_open: false,
            renaming_project: false,
            rename_edit: TextEdit::new(&name),

            messages: Vec::new(),
            next_msg_id: 1,
            composer: TextEdit::new(""),
            agent_busy: false,
            detected_agents: Vec::new(),
            detecting_agents: false,
            settings: Settings::default(),
            keep_settings: false,
            agent_picker_open: false,
            picker: Picker::default(),
            conversation: None,
            missed: None,
            others: Vec::new(),
            attachments: Vec::new(),
            active_tool_ids: HashMap::new(),

            fonts: Vec::new(),
            font_search: TextEdit::new(""),
            font_picker_open: false,
            caption_edit_cache: TextEdit::new(""),

            export: ExportState::new(&name),

            asset_posters: HashMap::new(),
            clip_thumbs: HashMap::new(),
            filmstrip: Default::default(),
            waveforms: HashMap::new(),
            transcription_unavailable: None,

            toasts: Vec::new(),
            next_toast_id: 1,
            now_secs: 0.0,
            update_notice: None,
            update_check_due: None,
            update_check_started: false,
            waiting_edits: std::collections::VecDeque::new(),
            hold_released_at: None,
            holding_slider: None,
            editing_project_field: false,
            typing_heard: false,
            typed_at: None,

            autosave_dirty: false,
            autosave_due: None,
            save_failed: false,
            last_saved_text: None,

            scene_mode: false,
            scene_rendered: false,

            waker: None,
            jobs: None,
            player: None,
            player_error: None,
            tool_server: None,
            session: None,
            ai: Default::default(),
            session_ai: Default::default(),
            skills_told: None,
        }
    }

    pub fn setup_runtime(&mut self, waker: Waker) {
        self.waker = Some(waker.clone());
        self.preview_surface.set_waker(waker.clone());

        if self.scene_mode {
            return;
        }

        let bridge = JobBridge::new();
        bridge.sender.set_waker(waker);
        let sender = bridge.sender.clone();
        self.jobs = Some(bridge);

        // Start PreviewPlayer safely (sibling crate may still be a stub during parallel dev).
        let p_sender = sender.clone();
        if let Ok(player) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let p = PreviewPlayer::new(Arc::new(move |frame| {
                p_sender.send(JobEvent::PreviewFrame(frame));
            }));
            p.set_project(Arc::clone(self.history.project()));
            p
        })) {
            self.player = Some(player);
        }

        // Background discovery: agents + fonts.
        self.settings = jobs::load_settings();
        self.ai = self.usual_ai();
        self.theme = genshorts_theme(self.settings.theme);
        self.keep_settings = !self.open_empty_window;
        if !self.open_empty_window
            && !cfg!(debug_assertions)
            && !cfg!(test)
            && crate::updates::should_check(&self.settings, crate::updates::unix_now())
        {
            self.update_check_due = Some(self.now_secs + crate::updates::START_DELAY_SECS);
        }
        self.look_for_agents();
        jobs::spawn_load_fonts(sender.clone());
        crate::my_style::spawn_load(sender.clone(), self.my_styles.folder.clone());
        crate::skills::spawn_load(sender.clone(), self.skills.folder.clone());
        crate::servers::spawn_load(sender.clone(), self.extras.servers_file.clone());
        if !self.open_empty_window {
            crate::youtube::spawn_tidy(sender.clone());
        }

        // Open CLI arguments or reopen last project.
        let pending = std::mem::take(&mut self.pending_open_paths);
        if !pending.is_empty() {
            let (proj_files, media_files): (Vec<_>, Vec<_>) = pending
                .into_iter()
                .partition(|p| jobs::is_project(p));
            for p in &proj_files {
                jobs::spawn_load_project(sender.clone(), p.clone());
            }
            if proj_files.is_empty() {
                self.brief.reading += media_files.len();
                jobs::spawn_probe(sender.clone(), media_files, true);
            }
            jobs::spawn_load_recent_projects(sender);
        } else if !self.open_empty_window {
            self.opened = false;
            self.desk_order.clear();
            self.screen = if self.settings.welcomed { Screen::Home } else { Screen::Welcome };
            self.refresh_projects();
        }
    }

    pub fn jobs_sender(&self) -> Option<JobSender> {
        self.jobs.as_ref().map(|b| b.sender.for_epoch(self.epoch))
    }

    /// Each project has its own, so an AI's edits can only reach the project it was asked about.
    fn start_tool_server(&mut self) {
        let Some(sender) = self.jobs_sender().filter(|_| self.tool_server.is_none() && self.waker.is_some()) else { return };
        let host = Arc::new(GenshortsToolHost::new(sender));
        let started = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ToolServer::start(host)));
        self.tool_server = started.ok().and_then(Result::ok);
    }

    pub fn is_empty(&self) -> bool {
        let p = self.history.project();
        p.assets.is_empty() && p.tracks.iter().all(|t| t.clips.is_empty())
    }

    /// What to call the project in front in a message, when it isn't the one the person sees.
    fn say_which(&self, message: String) -> String {
        match (self.behind, self.in_library) {
            (false, _) => message,
            (true, true) => format!("Media library: {message}"),
            (true, false) => format!("{}: {message}", self.history.project().name),
        }
    }

    pub fn push_toast(&mut self, message: impl Into<String>, error: bool) {
        let message = self.say_which(message.into());
        let id = self.next_toast_id;
        self.next_toast_id += 1;
        let ttl = if error { 6.0 } else { 3.5 };
        self.toasts.push(ToastItem {
            id,
            message,
            error,
            expires_at: self.now_secs + ttl,
            show_path: None,
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn push_toast_with_show(&mut self, message: impl Into<String>, path: PathBuf) {
        let message = self.say_which(message.into());
        let id = self.next_toast_id;
        self.next_toast_id += 1;
        self.toasts.push(ToastItem {
            id,
            message,
            error: false,
            expires_at: self.now_secs + 6.0,
            show_path: Some(path),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn dismiss_toast(&mut self, id: u64) {
        self.toasts.retain(|t| t.id != id);
    }

    /// Edits the project, or says on screen why it can't be done.
    pub fn apply_edit(&mut self, label: &str, commands: &[EditCommand]) -> Result<Vec<EditOutcome>, String> {
        if self.trying {
            if let Ok(project) = self.history.preview(commands)
                && let Some(player) = &self.player
            {
                player.set_project(Arc::new(project));
            }
            return Ok(Vec::new());
        }
        self.edit(label, commands).inspect_err(|why| self.push_toast(why.clone(), true))
    }

    fn edit(&mut self, label: &str, commands: &[EditCommand]) -> Result<Vec<EditOutcome>, String> {
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.history.apply(label, commands)))
            .unwrap_or_else(|e| Err(EditError::new(format!("Edit failed: {}", jobs::panic_message(e)))));
        let outcomes = done.map_err(|e| e.to_string())?;
        self.after_project_change();
        Ok(outcomes)
    }

    pub fn apply_edit_from_agent(
        &mut self,
        label: &str,
        commands: &[EditCommand],
    ) -> Result<Vec<EditOutcome>, String> {
        self.sync_title();
        // What went wrong is for the AI to read: it puts it right and tries again.
        let outcomes = self.edit(label, commands)?;
        let summary = outcomes
            .iter()
            .map(|o| o.summary.as_str())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        // A long list says less than the agent's own words for it.
        let display = if !summary.is_empty() && (outcomes.len() <= 3 || label.trim().is_empty()) {
            summary
        } else {
            label.to_string()
        };
        let msg_id = self.next_msg_id;
        self.next_msg_id += 1;
        self.messages.push(ChatMessage {
            id: msg_id,
            role: ChatRole::Tool {
                id: format!("edit-{msg_id}"),
                label: display,
                ok: Some(true),
                undoable: true,
            },
            text: String::new(),
            sent_to: None,
        });
        self.ai_turn.rows.push(msg_id);
        self.ai_turn.revision = self.history.revision();
        Ok(outcomes)
    }

    /// The AI takes back its own last edit, or an older step the person asked it to, but never
    /// what they did while it was working.
    pub fn undo_by_agent(&mut self) -> Result<String, String> {
        self.sync_title();
        if !self.ai_turn.rows.is_empty() && self.ai_turn.revision != self.history.revision() {
            return Err("The person has edited since your last edit, and undo would take that back. Change what you did with `edit_timeline` instead.".into());
        }
        let label = self.history.undo().ok_or("Nothing to undo.")?;
        self.after_project_change();
        self.ai_turn.rows.pop();
        self.ai_turn.revision = self.history.revision();
        Ok(label)
    }

    /// Takes in what was found out about a file. Not an edit: undoing something else must not lose
    /// it, nor does it end a title being typed.
    pub fn learn(&mut self, fact: &EditCommand) -> bool {
        let ai_was_last = self.undoable_message().is_some();
        let typing = self.title_revision == Some(self.history.revision());
        if self.history.learn(fact).is_err() {
            return false;
        }
        self.after_project_change();
        if ai_was_last {
            self.ai_turn.revision = self.history.revision();
        }
        if typing {
            self.title_revision = Some(self.history.revision());
        }
        true
    }

    /// Writes a title being typed into the project, or shows one that was changed elsewhere.
    /// Typing one title is one undo step.
    pub fn sync_title(&mut self) {
        let Some(clip) = self.selected_clip() else { return };
        let ClipContent::Text { text, .. } = &clip.content else { return };
        let (id, text) = (clip.id.clone(), text.clone());
        let typed = self.caption_edit_cache.text.clone();
        if typed == self.title_synced {
            if text != typed {
                self.caption_edit_cache = TextEdit::new(&text);
                self.title_synced = text;
            }
            return;
        }
        // An empty title isn't one; wait for the next letter.
        if typed.trim().is_empty() {
            return;
        }
        let edit = EditCommand::UpdateClip {
            clip: id,
            volume: None,
            fade_in: None,
            fade_out: None,
            transform: None,
            fit: None,
            motion: None,
            color: None,
            text: Some(typed.clone()),
            style: None,
            behind: None,
            duck: None,
            glide: None,
        };
        if self.title_revision == Some(self.history.revision()) {
            if self.history.apply_joined(&[edit]).is_ok() {
                self.after_project_change();
            }
        } else {
            let _ = self.apply_edit("Edit title", &[edit]);
        }
        self.title_revision = Some(self.history.revision());
        self.title_synced = typed;
    }

    /// The row whose edit is the newest thing that happened, so "Undo" there means it.
    pub fn undoable_message(&self) -> Option<u64> {
        self.ai_turn.rows.last().copied().filter(|_| self.ai_turn.revision == self.history.revision())
    }

    /// How many edits the AI's finished turn made, while nothing else has happened since.
    pub fn undoable_turn(&self) -> Option<usize> {
        let edits = self.ai_turn.rows.len();
        let untouched = self.undoable_message().is_some() && self.history.depth() == self.ai_turn.from + edits;
        (!self.agent_busy && edits > 1 && untouched).then_some(edits)
    }

    pub fn undo_ai_turn(&mut self) {
        let Some(edits) = self.undoable_turn() else { return };
        for _ in 0..edits {
            self.history.undo();
        }
        self.after_project_change();
        self.push_toast("Undid the AI's edit", false);
    }

    pub fn after_project_change(&mut self) {
        let proj = Arc::clone(self.history.project());
        if let Some(player) = &self.player {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                player.set_project(Arc::clone(&proj));
            }));
        }
        // Keep playhead within project bounds (plus small tail tolerance).
        let max_f = proj.duration().max(0);
        if self.playhead > max_f {
            self.playhead = max_f;
        }
        // Drop selection ids that no longer exist.
        self.selected_clips.retain(|id| proj.clip(id).is_some());
        if let Some(pop) = &self.cut_popover
            && (proj.clip(&pop.left_clip).is_none() || proj.clip(&pop.right_clip).is_none())
        {
            self.cut_popover = None;
        }
        self.sanitize_holds();

        // Autosave soon after the last edit: quitting doesn't wait for it.
        if !self.scene_mode {
            self.autosave_dirty = true;
            self.autosave_due = Some(self.now_secs + 0.4);
        }
    }

    pub fn undo(&mut self) -> Option<String> {
        self.sync_title();
        let label = self.history.undo()?;
        self.after_project_change();
        self.push_toast(format!("Undid {label}"), false);
        Some(label)
    }

    pub fn redo(&mut self) -> Option<String> {
        let label = self.history.redo()?;
        self.after_project_change();
        self.push_toast(format!("Redid {label}"), false);
        Some(label)
    }

    pub fn save_now(&mut self) {
        if self.in_library {
            (self.autosave_dirty, self.autosave_due) = (false, None);
            return;
        }
        let Some(sender) = self.jobs_sender() else {
            return;
        };
        let path = match self.project_path.clone() {
            Some(path) => path,
            None => {
                let name = self.history.project().name.clone();
                self.claim_project_path(&name)
            }
        };
        self.project_path = Some(path.clone());
        self.autosave_dirty = false;
        self.autosave_due = None;
        let keep_previous = self.prepare_save_backup();
        jobs::spawn_save_project(sender, Arc::clone(self.history.project()), path, self.keep_settings, keep_previous);
    }

    /// The last thing before the app closes: nothing that was done is lost. *Blocking.*
    pub fn close(&mut self) {
        self.each_desk(|s| {
            s.step_back();
            s.shut();
        });
        jobs::spawn_to_the_end(|| crate::servers::shared_manager().shutdown_all());
        jobs::finish(std::time::Duration::from_secs(5));
    }

    /// Whether to close now. A video that is being written is worth asking twice for.
    pub fn may_close(&mut self) -> bool {
        const ASK: &str = "Still exporting. Quit again to stop it.";
        let mut busy = false;
        self.each_desk(|s| busy |= s.export.phase == ExportPhase::Running || s.youtube.is_importing());
        if !busy || self.toasts.iter().any(|t| t.message == ASK) {
            return true;
        }
        self.push_toast(ASK, true);
        false
    }

    /// How saving is going, for the title bar.
    pub fn saving_status(&self) -> Option<&str> {
        if self.save_failed {
            Some("Not saved")
        } else if self.autosave_dirty {
            Some("Saving…")
        } else {
            self.last_saved_text.as_deref()
        }
    }

    pub fn seek(&mut self, frame: Frame) {
        let max_f = self.history.project().duration().max(0);
        let clamped = frame.clamp(0, max_f);
        self.playhead = clamped;
        if let Some(player) = &self.player {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                player.seek(clamped);
            }));
        }
    }

    pub fn step_frames(&mut self, delta: Frame) {
        self.pause();
        self.seek(self.playhead + delta);
    }

    pub fn toggle_watching(&mut self, tx: &mut Tx) {
        if self.watching {
            self.stop_watching(tx);
        } else if self.history.project().duration() > 0 {
            self.watching = true;
            tx.set_full_screen(true);
        }
    }

    pub fn stop_watching(&mut self, tx: &mut Tx) {
        if std::mem::take(&mut self.watching) {
            tx.set_full_screen(false);
        }
    }

    pub fn toggle_play(&mut self) {
        if self.playing {
            self.pause();
        } else {
            self.play();
        }
    }

    pub fn play(&mut self) {
        let dur = self.history.project().duration();
        if dur == 0 {
            return;
        }
        if self.playhead >= dur {
            self.seek(0);
        }
        self.playing = true;
        if let Some(player) = &self.player {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                player.play();
            }));
        }
    }

    pub fn pause(&mut self) {
        self.playing = false;
        if let Some(player) = &self.player {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                player.pause();
            }));
        }
    }

    pub fn split_at_playhead(&mut self) {
        let clip = if self.selected_clips.len() == 1 {
            Some(self.selected_clips[0].clone())
        } else {
            None
        };
        let _ = self.apply_edit(
            "Split clip",
            &[EditCommand::Split {
                at: self.playhead,
                clip,
            }],
        );
    }

    pub fn delete_selected(&mut self) {
        // Selected words are cut out of the video, while they are what is being looked at.
        let words_shown = self.inspector_open && self.inspector_tab == InspectorTab::Captions;
        if let Some((asset_id, start_i, end_i)) = self.selected_word_range.take().filter(|_| words_shown) {
            let (lo, hi) = if start_i <= end_i {
                (start_i, end_i)
            } else {
                (end_i, start_i)
            };
            let _ = self.apply_edit(
                "Cut transcript words",
                &[EditCommand::CutWords {
                    asset: asset_id,
                    ranges: vec![(lo, hi)],
                }],
            );
            return;
        }
        if self.selected_clips.is_empty() {
            return;
        }
        // Those that are gone leave the selection by themselves; on a locked track they stay in it.
        let clips = self.selected_clips.clone();
        let label = if clips.len() == 1 {
            "Delete clip"
        } else {
            "Delete clips"
        };
        // The story closes up. Titles, overlays and music stay where they belong in it.
        let on_story = |id: &Id| self.history.project().clip(id).is_some_and(|(t, _)| t.id == "v1");
        let (story, others): (Vec<Id>, Vec<Id>) = clips.into_iter().partition(on_story);
        let mut commands = Vec::new();
        if !others.is_empty() {
            commands.push(EditCommand::DeleteClips { clips: others, ripple: false });
        }
        if !story.is_empty() {
            commands.push(EditCommand::DeleteClips { clips: story, ripple: true });
        }
        let _ = self.apply_edit(label, &commands);
    }

    pub fn select_clip(&mut self, id: Id, extend: bool) {
        self.sync_title();
        if extend {
            if let Some(pos) = self.selected_clips.iter().position(|x| x == &id) {
                self.selected_clips.remove(pos);
            } else {
                self.selected_clips.push(id);
            }
        } else {
            self.selected_clips = vec![id];
        }
        self.selected_word_range = None;
        if let Some(clip) = self.selected_clip().cloned() {
            if let ClipContent::Text { text, .. } = &clip.content {
                self.caption_edit_cache = TextEdit::new(text);
                self.title_synced = text.clone();
                self.title_revision = None;
            }
            self.inspector_tab = InspectorTab::Clip;
            self.inspector_open = true;
        }
    }

    pub fn cancel_timeline_drag(&mut self) {
        self.timeline_drag = TimelineDrag::None;
        self.snap_line_frame = None;
        self.file_drop_preview = None;
        self.end_trial();
    }

    pub fn deselect_all(&mut self) {
        self.sync_title();
        self.selected_clips.clear();
        self.selected_word_range = None;
        self.word_edit_target = None;
        self.context_menu = None;
        self.aspect_menu_open = false;
        self.theme_menu_open = false;
        self.recent_menu_open = false;
        self.agent_picker_open = false;
        self.font_picker_open = false;
        self.cancel_timeline_drag();
    }

    pub fn selected_clip(&self) -> Option<&Clip> {
        let id = self.selected_clips.first()?;
        self.history.project().clip(id).map(|(_, c)| c)
    }

    pub fn import_paths_at(&mut self, paths: &[PathBuf], track_id: &str, frame: Frame) {
        let target_frame = frame.max(0);
        for path in paths {
            let ext = jobs::ending(path);
            if jobs::is_picture(&ext) || jobs::is_sound(&ext) {
                self.pending_file_drops
                    .insert(path.clone(), (track_id.to_string(), target_frame));
            }
        }
        self.file_drop_preview = None;
        self.add_files(paths, Zone::Footage);
    }

    pub fn import_paths(&mut self, paths: &[PathBuf]) {
        let is_project = |p: &PathBuf| jobs::is_project(p);
        if paths.iter().any(is_project) {
            for project in paths.iter().filter(|p| is_project(p)) {
                self.open_project_file(project.clone());
            }
            return;
        }
        if let Some(style) = paths.iter().find(|p| crate::my_style::is_style_file(p)) {
            self.begin_import_style(style.clone());
            return;
        }
        if self.screen == Screen::Library {
            return self.library_add(paths);
        }
        self.add_files(paths, Zone::Footage);
    }

    /// Files given to the AI with a message: pictures and videos to edit like, and fonts. Anything
    /// else, such as a song, is something to use in the video.
    pub fn attach_paths(&mut self, paths: &[PathBuf]) {
        let Some(sender) = self.jobs_sender() else {
            return;
        };
        let mut others = Vec::new();
        for path in paths {
            let ext = jobs::ending(path);
            let is_font = matches!(ext.as_str(), "ttf" | "otf" | "ttc");
            let id = if is_font {
                jobs::spawn_register_font(sender.clone(), path.clone());
                format!("att-{}", self.next_msg_id)
            } else if jobs::is_picture(&ext) {
                let add = EditCommand::AddReference { path: Some(path.clone()), note: String::new() };
                let Ok(added) = self.apply_edit("Add style reference", &[add]) else { continue };
                let Some(id) = added.into_iter().flat_map(|o| o.created).next() else { continue };
                jobs::spawn_poster(sender.clone(), id.clone(), path.clone());
                id
            } else {
                others.push(path.clone());
                continue;
            };
            self.next_msg_id += 1;
            let label = path.file_name().map_or_else(|| "file".into(), |name| name.to_string_lossy().into_owned());
            self.attachments.push(Attachment { id, label, path: path.clone(), is_font });
        }
        if !others.is_empty() {
            self.import_paths(&others);
        }
    }

    /// Takes a file off the message. A reference leaves the project with it; a font can stay.
    pub fn detach(&mut self, id: &str) {
        let Some(at) = self.attachments.iter().position(|a| a.id == id) else { return };
        if !self.attachments.remove(at).is_font {
            let _ = self.apply_edit("Remove reference", &[EditCommand::RemoveReference { reference: id.to_string() }]);
        }
    }

    pub fn open_export(&mut self) {
        // What is exported is the project, so that is what shows behind it.
        self.show_tab(None);
        self.export.open = true;
        if self.export.phase != ExportPhase::Running {
            self.export.phase = ExportPhase::Configure;
            self.export.error = None;
            self.export.suggest_name(&self.history.project().name);
            self.export.checks = genshorts_core::check_project(self.history.project());
        }
    }

    pub fn start_export(&mut self) {
        let Some(sender) = self.jobs_sender() else {
            return;
        };
        let cancel = CancelToken::default();
        let settings = ExportSettings {
            short_side: self.export.short_side,
            fps: self.export.fps,
            codec: self.export.codec,
            bitrate: None,
        };
        self.export.phase = ExportPhase::Running;
        self.export.progress = 0.0;
        self.export.error = None;
        self.export.output_path = None;
        self.export.cancel = Some(cancel.clone());
        jobs::spawn_export(
            sender,
            Arc::clone(self.history.project()),
            self.export.full_output_path(),
            settings,
            cancel,
        );
    }

    pub fn cancel_export(&mut self) {
        if let Some(c) = &self.export.cancel {
            c.cancel();
        }
        self.export.cancel = None;
        self.export.phase = ExportPhase::Configure;
        self.export.progress = 0.0;
    }

    pub fn send_prompt(&mut self, text: &str) {
        let prompt = text.trim().to_string();
        if prompt.is_empty() || self.agent_busy {
            return;
        }
        if !self.agent_ready() {
            self.composer = TextEdit::new(&prompt);
            return;
        }
        self.composer = TextEdit::new("");
        self.questions.clear();
        let details = self.first_message_note();
        self.send_message(&prompt, &details);
    }

    /// Whether a message can go out. If not, says so or offers to connect an AI.
    pub fn agent_ready(&mut self) -> bool {
        if self.session.is_some() || self.current_agent().is_some() {
            return true;
        }
        if self.detecting_agents {
            self.push_toast("Still looking for your AI. Try again in a few seconds.", false);
        } else {
            self.open_welcome();
        }
        false
    }

    /// Sends `prompt`, which the thread shows, with `details` only the agent reads.
    pub fn send_message(&mut self, prompt: &str, details: &str) {
        // Before this message is part of it.
        if let Some(kind) = self.current_agent().map(|a| a.kind) {
            self.go_over_to(kind);
        }
        let (missed, whole) = (self.missed_chat(), self.whole_chat());
        let msg_id = self.next_msg_id;
        self.next_msg_id += 1;
        self.messages.push(ChatMessage {
            id: msg_id,
            role: ChatRole::User,
            text: prompt.to_string(),
            sent_to: self.current_model_label(),
        });

        self.ai_turn = AiTurn { from: self.history.depth(), ..Default::default() };

        // Build attachment context note.
        let att_note = if self.attachments.is_empty() {
            String::new()
        } else {
            let lines: Vec<String> = self
                .attachments
                .iter()
                .map(|a| {
                    if a.is_font {
                        format!("- Font added: {}", a.label)
                    } else {
                        format!("- Style reference {}: {}", a.id, a.label)
                    }
                })
                .collect();
            self.attachments.clear();
            format!("\n\nAttached:\n{}", lines.join("\n"))
        };
        let mut full_message = format!("{prompt}{att_note}");
        if !details.is_empty() {
            full_message.push_str(&format!("\n\n{details}"));
        }
        let (new_skills, skills) = self.skills_to_tell();
        let with = |chat: Option<String>, skills: &str| {
            let parts = [full_message.as_str(), chat.as_deref().unwrap_or_default(), skills];
            parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n")
        };
        let (full_message, anew) = (with(missed, &new_skills), with(whole, &skills));

        // The choice can change on its own, when an AI turns out to be signed out.
        if self.session.is_some() && self.session_ai != self.ai {
            self.end_session();
        }
        if let Some(session) = &self.session {
            self.agent_busy = true;
            if let Err(e) = session.send_with(&full_message, &anew) {
                self.agent_failed(e);
            }
            return;
        }

        // Otherwise start one with the chosen agent.
        let Some((kind, program, version)) = self.current_agent().and_then(|a| Some((a.kind, a.path.clone()?, a.version.clone()))) else {
            return;
        };
        let Some(sender) = self.jobs_sender() else {
            return;
        };
        // Some agents sell each effort as a model of its own.
        let effort = self.current_effort().cloned();
        let own_model = effort.as_ref().and_then(|e| e.model.clone());
        let effort = effort.filter(|e| e.model.is_none()).map(|e| e.id);
        self.start_tool_server();
        let Some(server) = &self.tool_server else {
            return self.agent_failed("The AI can't reach the timeline. Quit Genshorts and open it again.".into());
        };
        let mcp_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("genshorts"));
        // Tests run in a binary of their own, which has no `mcp` command.
        #[cfg(test)]
        let mcp_exe = mcp_exe.ancestors().nth(2).unwrap_or(&mcp_exe).join("genshorts");
        let token = match self.token_in_use(kind) {
            Ok(token) => token,
            Err(why) => return self.agent_failed(why),
        };
        let config = SessionConfig {
            kind,
            program,
            version,
            model: own_model.or_else(|| self.ai.1.clone()),
            effort,
            cwd: jobs::agent_dir(),
            mcp_exe,
            socket: server.socket().to_path_buf(),
            desk: if self.in_library { genshorts_agent::Desk::Library } else { genshorts_agent::Desk::Editor },
            resume: self.conversation.as_ref().filter(|(k, _)| *k == kind).map(|(_, id)| id.clone()),
            token,
        };
        self.session_ai = self.ai.clone();
        let cb_sender = sender.clone();
        let created = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Session::new(
                config,
                Arc::new(move |ev| {
                    cb_sender.send(JobEvent::AgentEvent(ev));
                }),
            )
        }));
        match created {
            Ok(session) => {
                self.agent_busy = true;
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| session.send_with(&full_message, &anew))) {
                    Ok(Ok(())) => self.session = Some(session),
                    Ok(Err(e)) => self.agent_failed(e),
                    Err(e) => self.agent_failed(jobs::panic_message(e)),
                }
            }
            Err(payload) => self.agent_failed(jobs::panic_message(payload)),
        }
    }

    /// The skills this AI hasn't heard of yet, and all of them for when it turns out to know nothing.
    /// They are told once, and again when the person has changed them.
    pub(crate) fn skills_to_tell(&mut self) -> (String, String) {
        let all = if self.in_library { String::new() } else { self.skills_note() };
        let known = self.conversation.is_some() && self.skills_told.as_ref() == Some(&all);
        self.skills_told = Some(all.clone());
        (if known { String::new() } else { all.clone() }, all)
    }

    pub fn stop_agent(&mut self) {
        self.drop_waiting_edits("Stopped before this edit could be applied.");
        self.nobody_waits();
        self.keep_answer();
        if let Some(session) = &self.session {
            // Still busy until its `Finished` arrives: it can't take a message before that.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| session.stop()));
        } else {
            self.agent_busy = false;
        }
    }

    /// An answer that was to go out when this turn is over goes where it can be sent, or changed.
    pub(crate) fn keep_answer(&mut self) {
        let Some(answer) = self.answer_waiting.take() else { return };
        let typed = self.composer.text.trim();
        self.composer = TextEdit::new(&if typed.is_empty() { answer } else { format!("{answer}\n\n{typed}") });
    }

    /// Ends the turn and says why in the thread, where it stays readable.
    pub(crate) fn agent_failed(&mut self, why: String) {
        self.turn_over();
        self.note_done();
        self.keep_answer();
        let id = self.next_msg_id;
        self.next_msg_id += 1;
        self.messages.push(ChatMessage { id, role: ChatRole::Assistant, text: format!("**Couldn't finish.** {why}"), sent_to: None });
        self.save_chat();
    }

    /// The AI isn't waiting for an answer any more.
    pub(crate) fn nobody_waits(&mut self) {
        if self.in_library {
            self.library_ai_left();
        } else {
            crate::servers::shared_manager().cancel_for(self.epoch);
        }
    }

    /// Nothing more is coming, so no step may look as if it were still running.
    fn turn_over(&mut self) {
        self.drop_waiting_edits("This turn ended before this edit could be applied.");
        self.nobody_waits();
        self.agent_busy = false;
        self.active_tool_ids.clear();
        for m in &mut self.messages {
            if let ChatRole::Tool { ok: ok @ None, .. } = &mut m.role {
                *ok = Some(false);
            }
        }
    }

    pub fn starter_prompts(&self) -> Vec<&'static str> {
        if self.in_library {
            return vec!["Sort everything into folders", "Find files no project uses", "Give these files clear names"];
        }
        let p = self.history.project();
        let has_transcript = p.assets.iter().any(|a| a.transcript.is_some());
        let has_refs = !p.references.is_empty();
        let has_video = p.assets.iter().any(|a| a.kind == AssetKind::Video);
        let mut out = Vec::new();
        if has_transcript || has_video {
            out.push("Cut the pauses and add captions");
            out.push("Make a 15 s teaser");
        }
        if has_refs {
            out.push("Match my reference style");
        } else {
            out.push("Add a punchy hook title");
        }
        if p.assets.len() > 1 {
            out.push("Build a tight beat-cut edit");
        }
        out.truncate(3);
        out
    }

    pub fn poll(&mut self, secs: f64) -> bool {
        self.now_secs = secs;
        if std::mem::take(&mut self.typing_heard) {
            self.typed_at = Some(secs);
        }
        let mut dirty = false;
        self.sync_title();
        self.reap_idle_servers(secs);

        // Expire old toasts.
        let prev_toasts = self.toasts.len();
        self.toasts.retain(|t| t.expires_at > secs);
        if self.toasts.len() != prev_toasts {
            dirty = true;
        }

        // Sync playhead while playing.
        if self.playing
            && let Some(player) = &self.player {
                if let Ok(pos) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    player.position()
                }))
                {
                    self.playhead = pos;
                }
                if let Ok(is_playing) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    player.is_playing()
                }))
                    && !is_playing {
                        self.playing = false;
                        dirty = true;
                    }
            }

        dirty |= self.follow_cutter();

        // Say once when the preview has a problem, not on every frame it persists.
        let player_error = self.player.as_ref().and_then(PreviewPlayer::error);
        if player_error != self.player_error {
            if let Some(message) = &player_error {
                self.push_toast(message.clone(), true);
            }
            self.player_error = player_error;
            dirty = true;
        }

        // Debounced autosave.
        if self.autosave_dirty
            && let Some(due) = self.autosave_due
                && secs >= due {
                    self.save_now();
                    dirty = true;
                }

        // Delayed one-shot release version check (release builds only).
        if !self.update_check_started
            && let Some(due) = self.update_check_due
            && secs >= due
        {
            self.update_check_due = None;
            self.update_check_started = true;
            if let Some(sender) = self.jobs_sender() {
                crate::updates::spawn_check(sender, env!("CARGO_PKG_VERSION"));
            }
        }

        // Flush or time out AI edits waiting on a drag/slider/field edit.
        dirty |= self.tick_waiting_edits(secs);
        dirty |= self.poll_desks(secs);

        let events = match &self.jobs {
            Some(bridge) => bridge.drain(),
            None => return dirty | self.move_needle(),
        };
        // A new frame of video shows itself; nothing around it has changed.
        dirty |= events.iter().any(|(_, ev)| !matches!(ev, JobEvent::PreviewFrame(_) | JobEvent::YouTube(crate::youtube::Event::Frame(_))));
        for (epoch, ev) in events {
            self.deliver(epoch, ev);
        }
        self.load_details();
        dirty | self.move_needle()
    }

    pub(crate) fn handle_job_event(&mut self, ev: JobEvent) {
        match ev {
            JobEvent::Probed {
                path,
                auto_place,
                result,
            } => {
                self.brief.reading = self.brief.reading.saturating_sub(1);
                match result {
                Ok(info) => {
                    let is_image = info.kind == AssetKind::Image;
                    let has_audio = info.has_audio;
                    let duration = info.duration;
                    let landscape = info.width > info.height && info.height > 0;
                    if self.reconnect(&path, duration) {
                        return;
                    }
                    let dropped = self.pending_file_drops.remove(&path);
                    let mut asset = info.into_asset(&path);
                    asset.credit = self.youtube.credit_for(&path);
                    let asset_name = asset.name.clone();
                    let kind = asset.kind;
                    let out = self.apply_edit(
                        &format!("Import {asset_name}"),
                        &[EditCommand::AddAsset { asset }],
                    );
                    if let Ok(outcomes) = out
                        && let Some(asset_id) =
                            outcomes.first().and_then(|o| o.created.first()).cloned()
                        {
                            if let Some((drop_track, drop_at)) = dropped {
                                let want_kind = match kind {
                                    AssetKind::Audio => TrackKind::Audio,
                                    AssetKind::Video | AssetKind::Image => TrackKind::Video,
                                };
                                let track_ok = self
                                    .history
                                    .project()
                                    .track(&drop_track)
                                    .is_some_and(|t| t.kind == want_kind && !t.locked);
                                if track_ok {
                                    let fit = if matches!(kind, AssetKind::Video | AssetKind::Image)
                                    {
                                        if landscape {
                                            Some(Fit::BlurFit)
                                        } else {
                                            Some(Fit::Fill)
                                        }
                                    } else {
                                        None
                                    };
                                    if let Ok(placed) = self.apply_edit(
                                        &format!("Place {asset_name}"),
                                        &[EditCommand::AddClip {
                                            asset: asset_id.clone(),
                                            track: Some(drop_track.clone()),
                                            at: Some(drop_at.max(0)),
                                            source_in: 0.0,
                                            source_out: None,
                                            fit,
                                        }],
                                    )
                                        && let Some(cid) = placed
                                            .first()
                                            .and_then(|o| o.created.first())
                                            .cloned()
                                    {
                                        // Files dropped together follow each other.
                                        let end = self.history.project().clip(&cid).map(|(_, c)| c.end());
                                        for (track, at) in self.pending_file_drops.values_mut() {
                                            if *track == drop_track && *at == drop_at {
                                                *at = end.unwrap_or(*at);
                                            }
                                        }
                                        self.select_clip(cid, false);
                                    }
                                }
                            } else if auto_place
                                && matches!(kind, AssetKind::Video | AssetKind::Image)
                            {
                                let fit = if landscape {
                                    Some(Fit::BlurFit)
                                } else {
                                    Some(Fit::Fill)
                                };
                                let _ = self.apply_edit(
                                    &format!("Place {asset_name}"),
                                    &[EditCommand::AddClip {
                                        asset: asset_id.clone(),
                                        track: Some("v1".into()),
                                        at: None,
                                        source_in: 0.0,
                                        source_out: None,
                                        fit,
                                    }],
                                );
                            }
                            // A file that was in the library already has all this.
                            let seen = self.asset_posters.contains_key(&asset_id) || self.waveforms.contains_key(&asset_id);
                            if let Some(sender) = self.jobs_sender().filter(|_| !seen) {
                                let thumb_count = if is_image {
                                    1
                                } else {
                                    (duration.ceil() as usize).clamp(4, 16)
                                };
                                jobs::spawn_asset_analysis(
                                    sender,
                                    asset_id.clone(),
                                    path,
                                    is_image,
                                    has_audio,
                                    duration,
                                    thumb_count,
                                );
                            }
                            self.write_captions_for(&asset_id);
                        }
                }
                Err(e) => {
                    self.pending_file_drops.remove(&path);
                    self.push_toast(format!("Couldn't import file: {e}"), true);
                }
                }
            }
            JobEvent::FilesSorted(sorted) => self.files_sorted(sorted),
            JobEvent::Poster { asset_id, image } => {
                if let Some(px) = thumb_to_pixels(&image) {
                    self.asset_posters.insert(asset_id, px);
                    self.filmstrip.changed();
                }
            }
            JobEvent::Thumbnail {
                asset_id,
                index,
                image,
            } => {
                if let Some(px) = thumb_to_pixels(&image) {
                    let entry = self.clip_thumbs.entry(asset_id).or_default();
                    if entry.len() <= index {
                        entry.resize(index + 1, None);
                    }
                    entry[index] = Some(px);
                    self.filmstrip.changed();
                }
            }
            JobEvent::Detail(moment, image) => {
                self.filmstrip.got(moment, image.as_ref().and_then(thumb_to_pixels));
            }
            JobEvent::DetailsDone => self.filmstrip.done(),
            JobEvent::Waveform { asset_id, peaks } => {
                self.waveforms.insert(asset_id, peaks);
                self.filmstrip.changed();
            }
            JobEvent::TranscribeProgress { asset_id, progress } => self.listened(&asset_id, progress),
            JobEvent::Transcribed { asset_id, result, song } => self.heard(&asset_id, result, song),
            JobEvent::TranscribeUnavailable(reason) => self.cannot_listen(reason),
            JobEvent::FontsLoaded(list) => {
                self.fonts = list;
            }
            JobEvent::FontRegistered { path, result } => match result {
                Ok(family) => {
                    let _ = self.apply_edit("Add font", &[EditCommand::AddFont { path }]);
                    if let Some(sender) = self.jobs_sender() {
                        jobs::spawn_load_fonts(sender);
                    }
                    self.push_toast(format!("Added font {family}"), false);
                }
                Err(e) => self.push_toast(format!("Couldn't add font: {e}"), true),
            },
            JobEvent::AgentFound(agent) => self.agent_found(agent),
            JobEvent::AgentsDetected(agents) => self.agents_detected(agents),
            JobEvent::Connect(event) => self.connect_event(event),
            JobEvent::AgentEvent(ae) => self.handle_agent_event(ae),
            JobEvent::ExportProgress(p) => {
                self.export.progress = p.clamp(0.0, 1.0);
            }
            JobEvent::ExportDone(result) => {
                self.export.cancel = None;
                self.note_done();
                match result {
                    Ok(path) => {
                        if self.behind {
                            self.push_toast_with_show("The video is ready", path.clone());
                        }
                        self.export.phase = ExportPhase::Done;
                        self.export.progress = 1.0;
                        self.export.output_path = Some(path);
                    }
                    Err(e) => {
                        self.export.phase = ExportPhase::Configure;
                        self.export.error = Some(e.clone());
                        self.push_toast(format!("Export failed: {e}"), true);
                    }
                }
            }
            JobEvent::CoverSaved { path, result } => match result {
                Ok(()) => self.push_toast_with_show("Saved cover image", path),
                Err(e) => self.push_toast(format!("Couldn't save cover: {e}"), true),
            },
            JobEvent::Saved { path, result } => match result {
                Ok(()) => {
                    // It may have been saved on the way out.
                    if self.project_path.as_ref() == Some(&path) {
                        self.save_failed = false;
                        self.last_saved_text = Some("Saved".into());
                    }
                    self.recent_projects.retain(|p| p != &path);
                    self.recent_projects.insert(0, path);
                    if self.screen == Screen::Home {
                        self.refresh_projects();
                    }
                }
                Err(e) => {
                    let open = self.project_path.as_ref() == Some(&path);
                    if !open || !std::mem::replace(&mut self.save_failed, true) {
                        self.push_toast(format!("Couldn't save project: {e}"), true);
                    }
                    if open {
                        // The disk may have room again, or the folder be back.
                        self.autosave_dirty = true;
                        self.autosave_due.get_or_insert(self.now_secs + 5.0);
                    }
                }
            },
            JobEvent::VoicesWanted { reply_tx } => crate::voices::ask_for_voices(self, &reply_tx),
            JobEvent::Voices(event) => self.voices_event(event),
            JobEvent::Files(event) => self.files_event(event),
            JobEvent::Library(event) => self.library_event(event),
            JobEvent::Skills(event) => self.skills_event(event),
            JobEvent::Servers(event) => self.servers_event(event),
            JobEvent::ServerMediaAdded { path, info, reply_tx } => toolhost::server_media_added(self, &path, info, &reply_tx),
            JobEvent::SoundMade { path, seconds, credit, transcript, about, reply_tx } => {
                crate::toolhost::sound_made(self, &path, seconds, credit, transcript, about, &reply_tx);
            }
            JobEvent::GraphicMade { path, size, shown, about, reply_tx } => toolhost::graphic_made(self, &path, size, shown, about, &reply_tx),
            JobEvent::SoundLevelled { result, speech, reply_tx } => toolhost::sound_levelled(self, result, speech, reply_tx),
            JobEvent::ProjectLoaded { path, result } => match result {
                Ok(loaded) => {
                    self.remember_chat(&path, loaded.chat);
                    self.open_loaded_project(loaded.project, path);
                    self.report_missing(loaded.missing);
                }
                Err(e) => self.push_toast(format!("Couldn't open project: {e}"), true),
            },
            JobEvent::LibraryChat(chat) => self.library_chat_loaded(chat),
            JobEvent::ToolCall(req) => {
                self.receive_tool_call(req);
            }
            JobEvent::UpdateChecked { checked_at, notice } => {
                self.settings.last_update_check = Some(checked_at);
                self.save_settings();
                if self.settings.check_updates
                    && let Some(n) = notice
                    && crate::updates::allowed_url(&n.url)
                    && self.settings.dismissed_update.as_deref() != Some(n.version.as_str())
                {
                    self.update_notice = Some(n);
                }
            }
            JobEvent::MyStyles(list) => self.my_styles_loaded(list),
            JobEvent::StyleImported(result) => self.style_import_read(result),
            JobEvent::StyleAdded { style, missing_fonts } => self.style_added(style, missing_fonts),
            JobEvent::Recent(paths) => self.recent_projects = paths,
            JobEvent::ProjectsListed(cards) => {
                self.shelf.cards = cards;
                self.shelf.loaded = true;
            }
            JobEvent::ProjectPoster { path, modified, image } => {
                if let Some(px) = thumb_to_pixels(&image) {
                    self.shelf.posters.insert(path, (modified, px));
                }
            }
            JobEvent::ProjectsChanged => self.refresh_projects(),
            JobEvent::YouTube(event) => self.youtube_event(event),
            JobEvent::PreviewFrame(frame) => {
                self.preview_frame_seq = self.preview_frame_seq.wrapping_add(1);
                let _ = surface::push_shared_buffer(
                    &self.preview_surface,
                    &frame.buffer,
                    self.preview_frame_seq,
                );
                if self.playing {
                    self.playhead = frame.frame;
                }
            }
            JobEvent::Toast { message, error } => {
                self.push_toast(message, error);
            }
        }
    }

    pub fn handle_agent_event(&mut self, ev: AgentEvent) {
        match ev {
            AgentEvent::Started { session_id } => {
                self.agent_busy = true;
                self.conversation = self.session_ai.0.map(|kind| (kind, session_id));
            }
            AgentEvent::Text(chunk) => {
                if let Some(last) = self.messages.last_mut()
                    && matches!(last.role, ChatRole::Assistant) {
                        last.text.push_str(&chunk);
                        return;
                    }
                // What sets it apart from the message before is of no use at the top of its own.
                let chunk = chunk.trim_start();
                if chunk.is_empty() {
                    return;
                }
                let id = self.next_msg_id;
                self.next_msg_id += 1;
                self.messages.push(ChatMessage {
                    id,
                    role: ChatRole::Assistant,
                    text: chunk.to_string(),
                    sent_to: None,
                });
            }
            AgentEvent::Thinking(_) => {}
            AgentEvent::ToolStarted { id, name, .. } => {
                // Skip duplicate row if `edit_timeline` already added a human-labeled row.
                if name == "edit_timeline" {
                    return;
                }
                let msg_id = self.next_msg_id;
                self.next_msg_id += 1;
                let label = humanize_tool_name(&name);
                self.messages.push(ChatMessage {
                    id: msg_id,
                    role: ChatRole::Tool {
                        id: id.clone(),
                        label,
                        ok: None,
                        undoable: matches!(name.as_str(), "set_style" | "apply_style"),
                    },
                    text: String::new(),
                    sent_to: None,
                });
                self.active_tool_ids.insert(id, msg_id);
            }
            AgentEvent::ToolFinished { id, ok } => {
                if let Some(msg_id) = self.active_tool_ids.remove(&id)
                    && let Some(m) = self.messages.iter_mut().find(|m| m.id == msg_id)
                        && let ChatRole::Tool { ok: slot, .. } = &mut m.role {
                            *slot = Some(ok);
                        }
            }
            AgentEvent::Finished => {
                self.missed = None;
                self.turn_over();
                self.note_done();
                self.save_chat();
                if let Some(answer) = self.answer_waiting.take() {
                    self.send_message(&answer, "");
                }
            }
            AgentEvent::Failed(msg) => self.agent_failed(msg),
        }
    }

    pub fn open_project_file(&mut self, path: PathBuf) {
        // Reading it again would lose what was done since it was last saved.
        if let Some(desk) = self.desk_of(&path) {
            self.show_desk(desk);
            return;
        }
        if let Some(sender) = self.jobs_sender() {
            jobs::spawn_load_project(sender, path);
        }
    }

    // --- New version notice ---

    pub fn should_show_update_notice(&self) -> bool {
        self.update_notice.is_some()
            && self.settings.check_updates
            && !self.export.open
            && self.export.phase != ExportPhase::Running
            && !self.agent_busy
    }

    pub fn dismiss_update_notice(&mut self) {
        if let Some(notice) = self.update_notice.take() {
            self.settings.dismissed_update = Some(notice.version);
            self.save_settings();
        }
    }

    pub fn set_check_updates(&mut self, on: bool) {
        self.settings.check_updates = on;
        if !on {
            self.update_notice = None;
            self.update_check_due = None;
        }
        self.save_settings();
    }

    // --- Waiting AI edits while the person is holding a drag, slider, or project field ---

    pub const EDIT_SETTLE_SECS: f64 = 0.25;
    pub const EDIT_MAX_WAIT_SECS: f64 = 20.0;
    /// This long after the last key, typing has paused.
    pub const TYPING_SECS: f64 = 2.0;

    /// True while the person is dragging, trimming, sliding, or typing in a field that changes
    /// the project. Typing in the chat box does not count.
    pub fn is_editing_held(&self) -> bool {
        self.is_dragging() || self.typing_until().is_some()
    }

    /// The cursor is in a field that changes the project.
    pub fn in_project_field(&self) -> bool {
        self.editing_project_field || self.word_edit_target.is_some() || self.renaming_project
    }

    /// When the typing going on now counts as paused, or None when nobody types.
    fn typing_until(&self) -> Option<f64> {
        if !self.in_project_field() {
            return None;
        }
        let last = if self.typing_heard { Some(self.now_secs) } else { self.typed_at };
        last.map(|at| at + Self::TYPING_SECS).filter(|until| *until > self.now_secs)
    }

    /// Something is held with the pointer: a clip, an edge, a slider or a frame in the preview.
    pub fn is_dragging(&self) -> bool {
        !matches!(self.timeline_drag, TimelineDrag::None | TimelineDrag::Scrub)
            || self.active_clip().is_some()
            || self.trying
            || self.preview_drag.is_some()
            || self.holding_slider.is_some()
    }

    /// Clears holds whose target clip or asset no longer exists in the project.
    pub fn sanitize_holds(&mut self) {
        let proj = Arc::clone(self.history.project());
        if let Some(id) = self.active_clip().map(str::to_string)
            && proj.clip(&id).is_none()
        {
            self.set_active_clip(None);
            self.end_trial();
        }
        if let Some(drag) = &self.preview_drag
            && proj.clip(&drag.clip).is_none()
        {
            self.preview_drag = None;
        }
        if let TimelineDrag::MoveClip { clip_id, .. } = &self.timeline_drag
            && proj.clip(clip_id).is_none()
        {
            self.timeline_drag = TimelineDrag::None;
            self.snap_line_frame = None;
        }
        if let Some(id) = &self.holding_slider
            && !id.is_empty()
            && proj.clip(id).is_none()
        {
            self.holding_slider = None;
        }
        if let Some((asset, _)) = &self.word_edit_target
            && proj.asset(asset).is_none()
        {
            self.word_edit_target = None;
        }
    }

    /// Lets go of any drag, trim, slider or selection box (the window lost focus, or Escape), so
    /// the AI never stays waiting. What is being typed stays.
    pub fn release_holds(&mut self) {
        if let Some(b) = self.box_select.take()
            && b.active
        {
            self.selected_clips = b.base;
        }
        self.cancel_timeline_drag();
        self.preview_drag = None;
        self.set_active_clip(None);
        self.end_trial();
        self.trying = false;
        self.holding_slider = None;
    }

    pub fn drop_waiting_edits(&mut self, reason: &str) {
        while let Some(item) = self.waiting_edits.pop_front() {
            let _ = item.req.reply_tx.send(genshorts_agent::ToolReply::error(reason));
        }
        self.hold_released_at = None;
    }

    pub fn receive_tool_call(&mut self, req: crate::jobs::ToolRequest) {
        if !self.agent_busy {
            let _ = req.reply_tx.send(genshorts_agent::ToolReply::error("This edit was stopped."));
            return;
        }
        if self.in_library {
            return crate::library::handle_library_tool(self, req);
        }
        self.sanitize_holds();
        if is_mutating_tool(&req.name) && (self.is_editing_held() || !self.waiting_edits.is_empty()) {
            self.hold_released_at = None;
            self.waiting_edits.push_back(WaitingEdit {
                req,
                queued_at: self.now_secs,
                epoch: self.epoch,
            });
            return;
        }
        toolhost::handle_tool_call(self, req);
    }

    pub fn next_waiting_edit_wake(&self) -> Option<f64> {
        let front = self.waiting_edits.front()?;
        let timeout_at = front.queued_at + Self::EDIT_MAX_WAIT_SECS;
        if self.is_dragging() {
            Some(timeout_at)
        } else if let Some(until) = self.typing_until() {
            Some(until.min(timeout_at))
        } else {
            let settle_at = self.hold_released_at.unwrap_or(self.now_secs) + Self::EDIT_SETTLE_SECS;
            Some(settle_at.min(timeout_at))
        }
    }

    pub fn tick_waiting_edits(&mut self, secs: f64) -> bool {
        if self.waiting_edits.is_empty() {
            self.hold_released_at = None;
            return false;
        }
        self.sanitize_holds();
        if !self.is_editing_held() {
            let released = *self.hold_released_at.get_or_insert(secs);
            if secs >= released + Self::EDIT_SETTLE_SECS {
                let mut changed = false;
                while let Some(item) = self.waiting_edits.pop_front() {
                    if item.epoch != self.epoch {
                        let _ = item.req.reply_tx.send(genshorts_agent::ToolReply::error(
                            "Another project was opened before this edit could be applied.",
                        ));
                    } else if !self.agent_busy {
                        let _ = item.req.reply_tx.send(genshorts_agent::ToolReply::error(
                            "This edit was stopped.",
                        ));
                    } else {
                        toolhost::handle_tool_call(self, item.req);
                    }
                    changed = true;
                }
                self.hold_released_at = None;
                return changed;
            }
            return false;
        }
        self.hold_released_at = None;
        let mut changed = false;
        while let Some(front) = self.waiting_edits.front() {
            if secs - front.queued_at < Self::EDIT_MAX_WAIT_SECS {
                break;
            }
            let Some(item) = self.waiting_edits.pop_front() else { break };
            if item.epoch != self.epoch {
                let _ = item.req.reply_tx.send(genshorts_agent::ToolReply::error(
                    "Another project was opened before this edit could be applied.",
                ));
            } else if !self.agent_busy {
                let _ = item.req.reply_tx.send(genshorts_agent::ToolReply::error(
                    "This edit was stopped.",
                ));
            } else if self.edit_touches_held(&item.req.name, &item.req.arguments) {
                let _ = item.req.reply_tx.send(genshorts_agent::ToolReply::error(
                    "The person is still editing this part of the video. Please try again in a moment.",
                ));
            } else {
                toolhost::handle_tool_call(self, item.req);
            }
            changed = true;
        }
        changed
    }

    fn edit_touches_held(&self, name: &str, args: &serde_json::Value) -> bool {
        let mut held_clips: Vec<&str> = Vec::new();
        if let TimelineDrag::MoveClip { clip_id, .. } = &self.timeline_drag {
            held_clips.push(clip_id.as_str());
        }
        if let Some(id) = self.active_clip() {
            held_clips.push(id);
        }
        if let Some(d) = &self.preview_drag {
            held_clips.push(d.clip.as_str());
        }
        if let Some(id) = &self.holding_slider
            && !id.is_empty()
        {
            held_clips.push(id.as_str());
        }
        if self.editing_project_field {
            for id in &self.selected_clips {
                held_clips.push(id.as_str());
            }
        }
        let held_asset = self.word_edit_target.as_ref().map(|(a, _)| a.as_str());
        let style_slider = self.holding_slider.as_deref() == Some("");
        let proj = self.history.project();
        let held_on_v1 = held_clips
            .iter()
            .any(|id| proj.clip(id).is_some_and(|(t, _)| t.id == "v1"));

        match name {
            "undo" => true,
            "level_sound" => !held_clips.is_empty(),
            "set_style" | "apply_style" => style_slider,
            "edit_timeline" => {
                let Some(edits) = args.get("edits").and_then(serde_json::Value::as_array) else {
                    return true;
                };
                edits.iter().any(|edit| {
                    let op = edit.get("op").and_then(serde_json::Value::as_str).unwrap_or("");
                    if matches!(
                        op,
                        "cut_range"
                            | "cut_words"
                            | "remove_silences"
                            | "restore_cut"
                            | "set_canvas"
                            | "set_all_transitions"
                            | "remove_asset"
                            | "remove_track"
                            | "update_track"
                    ) {
                        return true;
                    }
                    if op == "rename" && self.renaming_project {
                        return true;
                    }
                    if matches!(op, "set_style" | "patch_style") && style_slider {
                        return true;
                    }
                    if op == "edit_word"
                        && held_asset.is_some()
                        && edit.get("asset").and_then(serde_json::Value::as_str) == held_asset
                    {
                        return true;
                    }
                    // These can push the held clip along, and it is let go at the place it had.
                    if held_on_v1
                        && matches!(op, "add_clip" | "split" | "delete_clips" | "trim" | "move_clip" | "duplicate_clip" | "set_speed")
                    {
                        return true;
                    }
                    if let Some(cid) = edit.get("clip").and_then(serde_json::Value::as_str)
                        && held_clips.contains(&cid)
                    {
                        return true;
                    }
                    if let Some(clips) = edit.get("clips").and_then(serde_json::Value::as_array)
                        && clips.iter().any(|v| v.as_str().is_some_and(|c| held_clips.contains(&c)))
                    {
                        return true;
                    }
                    false
                })
            }
            _ => false,
        }
    }

    #[allow(dead_code)]
    pub fn track_has_audio(&self, track_id: &str) -> bool {
        self.history
            .project()
            .track(track_id)
            .is_some_and(|t| t.kind == TrackKind::Audio)
    }
}

fn is_mutating_tool(name: &str) -> bool {
    matches!(name, "edit_timeline" | "set_style" | "apply_style" | "level_sound" | "undo")
}

fn humanize_tool_name(name: &str) -> String {
    match name {
        "get_project" => "Read timeline".into(),
        "get_transcript" => "Read transcript".into(),
        "set_style" => "Updated look".into(),
        "list_styles" => "Checked style presets".into(),
        "apply_style" => "Applied style preset".into(),
        "list_fonts" => "Searched fonts".into(),
        "view_frame" => "Reviewed frame".into(),
        "check_video" => "Checking the video".into(),
        "watch_video" => "Watching the video".into(),
        "ask_user" => "Asked you".into(),
        "make_sound" => "Made a sound".into(),
        "make_voice" => "Made a voice".into(),
        "search_sounds" => "Searched for free sounds".into(),
        "download_sound" => "Downloaded a sound".into(),
        "make_graphic" => "Drew a graphic".into(),
        "make_3d" => "Made a 3D graphic".into(),
        "make_map" => "Made a map".into(),
        "save_style" => "Remembered your style".into(),
        "level_sound" => "Balanced the sound".into(),
        "listen" => "Checked the sound".into(),
        "list_media" => "Looked through the files".into(),
        "view_media" => "Looked at files".into(),
        "arrange_media" => "Arranged the files".into(),
        "delete_media" => "Asked you about deleting".into(),
        "use_skill" => "Opened a skill".into(),
        "extra_tools" => "Looked at extra tools".into(),
        "use_tool" => "Used an extra tool".into(),
        "add_result" => "Added a file".into(),
        "view_asset" => "Inspected clip".into(),
        "view_reference" => "Checked reference".into(),
        "transcribe" => "Transcribed audio".into(),
        "undo" => "Undid last edit".into(),
        other => other.replace('_', " "),
    }
}

/// Format frames as `MM:SS.FF` (zero-padded tabular timecode).
pub fn format_tc(frame: Frame, fps: u32) -> String {
    let fps = fps.max(1) as i64;
    let f = frame.max(0);
    let total_secs = f / fps;
    let ff = f % fps;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins:02}:{secs:02}.{ff:02}")
}

/// Format seconds cleanly (`0:14`, `1:02`).
pub fn format_secs(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as i64;
    format!("{}:{:02}", s / 60, s % 60)
}

#[allow(dead_code)]
fn _path_helper(_p: &Path) {}
