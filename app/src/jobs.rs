//! Background job runner using plain threads, channels, `catch_unwind`, and a Rune `Waker`.
//! Never blocks the UI thread and never lets a worker panic (or sibling `todo!()`) kill the app.

use crate::ai::Settings;
use rune::Waker;
use genshorts_agent::{AgentEvent, AgentInfo, ToolReply};
use genshorts_core::{Frame, Id, Project, Transcript};
use genshorts_media::{CancelToken, ExportSettings, FontInfo, MediaInfo, PlayerFrame, ThumbImage};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::SystemTime;

/// A tool call forwarded from the MCP `ToolServer` thread to the UI thread.
pub struct ToolRequest {
    pub name: String,
    pub arguments: serde_json::Value,
    pub reply_tx: Sender<ToolReply>,
}

/// Messages delivered from worker threads to the UI thread via `poll`.
#[allow(clippy::large_enum_variant)]
pub enum JobEvent {
    Probed {
        path: PathBuf,
        auto_place: bool,
        result: Result<MediaInfo, String>,
    },
    FilesSorted(Sorted),
    Poster {
        asset_id: Id,
        image: ThumbImage,
    },
    Thumbnail {
        asset_id: Id,
        index: usize,
        image: ThumbImage,
    },
    /// A picture the timeline asked for when zoomed in, or None if it couldn't be made.
    Detail(crate::filmstrip::Moment, Option<ThumbImage>),
    DetailsDone,
    Waveform {
        asset_id: Id,
        peaks: Vec<f32>,
    },
    TranscribeProgress {
        asset_id: Id,
        progress: f32,
    },
    Transcribed {
        asset_id: Id,
        result: Result<Transcript, String>,
    },
    TranscribeUnavailable(String),
    FontsLoaded(Vec<FontInfo>),
    FontRegistered {
        path: PathBuf,
        result: Result<String, String>,
    },
    AgentsDetected(Vec<AgentInfo>),
    /// A sound the AI asked for is in a file; it still has to join the project.
    SoundMade { path: PathBuf, seconds: f64, credit: Option<String>, about: serde_json::Value, reply_tx: Sender<ToolReply> },
    GraphicMade { path: PathBuf, size: (u32, u32), shown: Vec<u8>, reply_tx: Sender<ToolReply> },
    SoundLevelled {
        result: Result<(Vec<genshorts_core::EditCommand>, Vec<genshorts_media::loudness::Measured>), String>,
        speech: bool,
        reply_tx: Option<Sender<ToolReply>>,
    },
    AgentEvent(AgentEvent),
    ExportProgress(f32),
    ExportDone(Result<PathBuf, String>),
    Saved {
        path: PathBuf,
        result: Result<(), String>,
    },
    ProjectLoaded {
        path: PathBuf,
        result: Result<LoadedProject, String>,
    },
    ProjectsListed(Vec<ProjectCard>),
    ProjectPoster {
        path: PathBuf,
        modified: SystemTime,
        image: ThumbImage,
    },
    /// A project was moved to the Trash, or couldn't be.
    ProjectsChanged,
    ToolCall(ToolRequest),
    PreviewFrame(PlayerFrame),
    Toast {
        message: String,
        error: bool,
    },
}

impl JobEvent {
    /// About one project's contents, so meaningless once another is open.
    pub fn is_about_project(&self) -> bool {
        matches!(
            self,
            Self::Probed { .. }
                | Self::FilesSorted(_)
                | Self::Poster { .. }
                | Self::Thumbnail { .. }
                | Self::Waveform { .. }
                | Self::Detail(..)
                | Self::DetailsDone
                | Self::TranscribeProgress { .. }
                | Self::Transcribed { .. }
                | Self::FontRegistered { .. }
                | Self::AgentEvent(_)
        )
    }
}

/// A project as the home screen shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectCard {
    pub path: PathBuf,
    pub name: String,
    pub modified: SystemTime,
    pub seconds: f64,
    pub clips: usize,
}

/// Shared handle cloned by workers, `PreviewPlayer`, `Session`, and `ToolHost`.
#[derive(Clone)]
pub struct JobSender {
    tx: Sender<(u64, JobEvent)>,
    /// Which project was open when the work began.
    epoch: u64,
    /// Which one is open now.
    current: Arc<AtomicU64>,
    waker: Arc<Mutex<Option<Waker>>>,
}

impl JobSender {
    pub fn send(&self, event: JobEvent) {
        let _ = self.tx.send((self.epoch, event));
        if let Ok(guard) = self.waker.lock()
            && let Some(w) = guard.as_ref() {
                w();
            }
    }

    pub fn for_epoch(&self, epoch: u64) -> Self {
        self.current.store(epoch, Ordering::Relaxed);
        Self { epoch, ..self.clone() }
    }

    /// Whether the project this was for has been left.
    fn is_stale(&self) -> bool {
        self.current.load(Ordering::Relaxed) != self.epoch
    }

    pub fn set_waker(&self, waker: Waker) {
        if let Ok(mut guard) = self.waker.lock() {
            *guard = Some(waker);
        }
    }
}

pub struct JobBridge {
    pub sender: JobSender,
    rx: Receiver<(u64, JobEvent)>,
}

impl JobBridge {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            sender: JobSender {
                tx,
                epoch: 0,
                current: Arc::new(AtomicU64::new(0)),
                waker: Arc::new(Mutex::new(None)),
            },
            rx,
        }
    }

    pub fn drain(&self) -> Vec<(u64, JobEvent)> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
        out
    }
}

impl Default for JobBridge {
    fn default() -> Self {
        Self::new()
    }
}

pub fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&'static str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "Unexpected internal error".to_string()
    }
}

/// Runs `f` on a background thread with `catch_unwind`; panics become a toast.
pub fn spawn_guarded<F>(sender: JobSender, label: &'static str, f: F)
where
    F: FnOnce(JobSender) + Send + 'static,
{
    thread::spawn(move || guarded(sender, label, f));
}

fn guarded(sender: JobSender, label: &'static str, f: impl FnOnce(JobSender)) {
    let s2 = sender.clone();
    if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(s2))) {
        let msg = panic_message(payload);
        let friendly = if msg.contains("not yet implemented") {
            format!("{label} isn't ready yet ({msg})")
        } else {
            format!("{label} failed: {msg}")
        };
        sender.send(JobEvent::Toast {
            message: friendly,
            error: true,
        });
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// Work on files that waits its turn. A folder of a hundred photos read all at once would take
/// every core and hundreds of megabytes, and the window would stutter.
struct Queue {
    /// Pictures, then everything that can wait for them.
    waiting: Mutex<(VecDeque<Job>, VecDeque<Job>)>,
    more: Condvar,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    Picture,
    Later,
}

impl Queue {
    fn start(workers: usize) -> Arc<Self> {
        let queue = Arc::new(Self { waiting: Mutex::default(), more: Condvar::new() });
        for _ in 0..workers {
            let queue = Arc::clone(&queue);
            thread::spawn(move || {
                loop {
                    queue.next()();
                }
            });
        }
        queue
    }

    /// Half the cores, so the window and the preview have the others.
    fn shared() -> &'static Arc<Self> {
        static SHARED: OnceLock<Arc<Queue>> = OnceLock::new();
        SHARED.get_or_init(|| {
            let cores = thread::available_parallelism().map_or(2, |n| n.get());
            Self::start((cores / 2).clamp(1, 4))
        })
    }

    fn next(&self) -> Job {
        let mut waiting = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let (pictures, later) = &mut *waiting;
            if let Some(job) = pictures.pop_front().or_else(|| later.pop_front()) {
                return job;
            }
            waiting = self.more.wait(waiting).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// Runs `f` when its turn comes, unless its project has been left by then.
    fn add(&self, turn: Turn, sender: JobSender, label: &'static str, f: impl FnOnce(JobSender) + Send + 'static) {
        let job: Job = Box::new(move || {
            if !sender.is_stale() {
                guarded(sender, label, f);
            }
        });
        let mut waiting = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        match turn {
            Turn::Picture => waiting.0.push_back(job),
            Turn::Later => waiting.1.push_back(job),
        }
        drop(waiting);
        self.more.notify_one();
    }
}

/// Probes files one after another, so they land in the order they were given.
pub fn spawn_probe(sender: JobSender, paths: Vec<PathBuf>, auto_place: bool) {
    spawn_guarded(sender, "Importing files", move |s| {
        for path in paths {
            let result = genshorts_media::probe(&path).map_err(|e| e.to_string());
            s.send(JobEvent::Probed { path, auto_place, result });
        }
    });
}

/// Where on the start screen something was dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Footage,
    Broll,
    References,
}

/// Dropped files and folders, taken apart by what they are for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sorted {
    pub footage: Vec<PathBuf>,
    pub broll: Vec<PathBuf>,
    pub references: Vec<PathBuf>,
    pub fonts: Vec<PathBuf>,
    /// Files past the most that are taken at once.
    pub left_out: usize,
}

impl Sorted {
    const MOST: usize = 120;

    pub fn is_empty(&self) -> bool {
        self.footage.is_empty() && self.broll.is_empty() && self.references.is_empty() && self.fonts.is_empty()
    }

    /// Looks through folders. One named "b-roll" or "reference" says what its files are for.
    pub fn sort(paths: &[PathBuf], zone: Zone) -> Self {
        let mut sorted = Self::default();
        for path in paths {
            sorted.take(path, zone, 0);
        }
        sorted
    }

    fn take(&mut self, path: &Path, zone: Zone, depth: usize) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        if name.starts_with('.') || depth > 5 {
            return;
        }
        if path.is_dir() {
            if depth > 0 && matches!(name.as_str(), "output" | "outputs" | "export" | "exports") {
                return;
            }
            let zone = match zone {
                Zone::Footage if name.contains("reference") || name == "style" => Zone::References,
                Zone::Footage if ["b-roll", "broll", "b roll", "b_roll"].iter().any(|b| name.contains(b)) => Zone::Broll,
                zone => zone,
            };
            let mut inside: Vec<PathBuf> =
                std::fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path()).collect();
            inside.retain(|p| !p.is_symlink());
            inside.sort();
            for path in inside {
                self.take(&path, zone, depth + 1);
            }
            return;
        }
        let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        let picture = matches!(
            ext.as_str(),
            "mp4" | "mov" | "m4v" | "jpg" | "jpeg" | "png" | "heic" | "webp" | "gif"
        );
        let sound = matches!(ext.as_str(), "mp3" | "m4a" | "wav" | "aiff" | "aif");
        let list = match zone {
            _ if matches!(ext.as_str(), "ttf" | "otf" | "ttc") => &mut self.fonts,
            Zone::References if picture => &mut self.references,
            Zone::Broll if picture => &mut self.broll,
            Zone::Footage | Zone::Broll if picture || sound => &mut self.footage,
            _ => return,
        };
        if list.len() < Self::MOST { list.push(path.to_path_buf()) } else { self.left_out += 1 }
    }
}

pub fn spawn_sort_files(sender: JobSender, paths: Vec<PathBuf>, zone: Zone) {
    spawn_guarded(sender, "Looking through your files", move |s| {
        s.send(JobEvent::FilesSorted(Sorted::sort(&paths, zone)));
    });
}

/// One picture of a style reference.
pub fn spawn_poster(sender: JobSender, id: Id, path: PathBuf) {
    Queue::shared().add(Turn::Picture, sender, "Reading a reference", move |s| {
        let _ = genshorts_media::thumbnails(&path, &[1.0], 180, &mut |_, image| {
            s.send(JobEvent::Poster { asset_id: id.clone(), image });
            true
        });
    });
}

pub fn spawn_asset_analysis(
    sender: JobSender,
    asset_id: Id,
    path: PathBuf,
    is_image: bool,
    has_audio: bool,
    duration: f64,
    thumb_count: usize,
) {
    let s_poster = sender.clone();
    let id_poster = asset_id.clone();
    let path_poster = path.clone();
    Queue::shared().add(Turn::Picture, s_poster, "Loading thumbnail", move |s| {
        if is_image {
            if let Ok(image) = genshorts_media::load_image(&path_poster, 320) {
                s.send(JobEvent::Poster {
                    asset_id: id_poster,
                    image,
                });
            }
        } else {
            let times: Vec<f64> = if thumb_count == 0 || duration <= 0.0 {
                vec![0.0]
            } else {
                (0..thumb_count)
                    .map(|i| ((i as f64 + 0.5) / thumb_count as f64) * duration)
                    .collect()
            };
            let mut sent_poster = false;
            let _ = genshorts_media::thumbnails(&path_poster, &times, 72, &mut |idx, img| {
                if !sent_poster {
                    sent_poster = true;
                    s.send(JobEvent::Poster {
                        asset_id: id_poster.clone(),
                        image: img.clone(),
                    });
                }
                s.send(JobEvent::Thumbnail {
                    asset_id: id_poster.clone(),
                    index: idx,
                    image: img,
                });
                true
            });
        }
    });

    if has_audio && !is_image {
        let s_wave = sender.clone();
        let id_wave = asset_id.clone();
        let path_wave = path.clone();
        Queue::shared().add(Turn::Later, s_wave, "Analyzing waveform", move |s| {
            if let Ok(peaks) = genshorts_media::waveform(&path_wave, 100) {
                s.send(JobEvent::Waveform {
                    asset_id: id_wave,
                    peaks,
                });
            }
        });
    }
}

/// The pictures at `moments` of one file, in order of time.
pub fn spawn_details(sender: JobSender, path: PathBuf, moments: Vec<crate::filmstrip::Moment>) {
    spawn_guarded(sender, "Loading thumbnails", move |s| {
        let times: Vec<f64> = moments.iter().map(|m| m.seconds()).collect();
        let slack = moments.first().map_or(0.5, |m| m.step() / 2.0).min(0.5);
        let mut made = 0;
        let _ = genshorts_media::thumbnails_within(&path, &times, 72, slack, &mut |i, image| {
            made = i + 1;
            s.send(JobEvent::Detail(moments[i].clone(), Some(image)));
            true
        });
        // Not asked for again.
        for moment in &moments[made..] {
            s.send(JobEvent::Detail(moment.clone(), None));
        }
        s.send(JobEvent::DetailsDone);
    });
}

pub fn spawn_transcribe(
    sender: JobSender,
    asset_id: Id,
    path: PathBuf,
    language: Option<String>,
    cancel: CancelToken,
) {
    // One at a time: recognition is heavy, and the first may have to wait for permission.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    spawn_guarded(sender, "Transcription", move |s| {
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(reason) = genshorts_media::transcription_available() {
            s.send(JobEvent::TranscribeUnavailable(reason));
            return;
        }
        let s_prog = s.clone();
        let id_prog = asset_id.clone();
        let result = genshorts_media::transcribe(
            &path,
            language.as_deref(),
            &|p| {
                s_prog.send(JobEvent::TranscribeProgress {
                    asset_id: id_prog.clone(),
                    progress: p,
                });
            },
            &cancel,
        )
        .map_err(|e| e.to_string());
        // Whoever cancelled it has moved on, perhaps to another language.
        if !cancel.is_cancelled() {
            s.send(JobEvent::Transcribed { asset_id, result });
        }
    });
}

pub fn spawn_load_fonts(sender: JobSender) {
    spawn_guarded(sender, "Loading fonts", move |s| {
        let list = genshorts_media::families();
        s.send(JobEvent::FontsLoaded(list));
    });
}

pub fn spawn_register_font(sender: JobSender, path: PathBuf) {
    spawn_guarded(sender, "Adding font", move |s| {
        let result = genshorts_media::register_font(&path).map_err(|e| e.to_string());
        s.send(JobEvent::FontRegistered { path, result });
    });
}

pub fn spawn_detect_agents(sender: JobSender) {
    spawn_guarded(sender, "Finding agents", move |s| {
        let agents = genshorts_agent::detect();
        s.send(JobEvent::AgentsDetected(agents));
    });
}

pub fn spawn_export(
    sender: JobSender,
    project: Arc<Project>,
    out_path: PathBuf,
    settings: ExportSettings,
    cancel: CancelToken,
) {
    spawn_guarded(sender, "Export", move |s| {
        let s_prog = s.clone();
        let result = genshorts_media::export(
            &project,
            &out_path,
            &settings,
            &|p| {
                s_prog.send(JobEvent::ExportProgress(p));
            },
            &cancel,
        )
        .map(|()| out_path)
        .map_err(|e| e.to_string());
        s.send(JobEvent::ExportDone(result));
    });
}

pub fn spawn_save_project(sender: JobSender, project: Arc<Project>, path: PathBuf) {
    spawn_guarded(sender, "Saving project", move |s| {
        let result = (|| {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            project.save(&path)
        })();
        s.send(JobEvent::Saved { path, result });
    });
}

pub struct LoadedProject {
    pub project: Project,
    /// Assets whose file isn't there.
    pub missing: Vec<Id>,
    pub chat: Option<crate::projects::Chat>,
}

/// Where a project's conversation is kept between launches.
fn chat_path(project: &Path) -> PathBuf {
    let name: String = project.to_string_lossy().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    // Long paths don't fit in a file name; the end is what tells projects apart.
    let from = name.char_indices().rev().nth(180).map_or(0, |(i, _)| i);
    support_dir().join("chats").join(format!("{}.json", &name[from..]))
}

/// Writes a project's conversation, or forgets it.
pub fn spawn_save_chat(sender: JobSender, project: PathBuf, chat: Option<crate::projects::Chat>) {
    static ORDER: AtomicU64 = AtomicU64::new(0);
    static WRITTEN: Mutex<BTreeMap<PathBuf, u64>> = Mutex::new(BTreeMap::new());
    let turn = ORDER.fetch_add(1, Ordering::SeqCst) + 1;
    spawn_guarded(sender, "Saving the conversation", move |_| {
        let path = chat_path(&project);
        let mut written = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
        let last = written.entry(path.clone()).or_default();
        if *last > turn {
            return;
        }
        *last = turn;
        // Losing a conversation is no reason to interrupt anyone.
        let Some(chat) = chat else {
            let _ = std::fs::remove_file(path);
            return;
        };
        if let (Some(dir), Ok(json)) = (path.parent(), serde_json::to_vec(&chat)) {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(&path, json);
        }
    });
}

pub fn spawn_load_project(sender: JobSender, path: PathBuf) {
    spawn_guarded(sender, "Opening project", move |s| {
        let result = crate::cli::load_project_resolved(&path).map_err(|e| e.to_string()).map(|project| LoadedProject {
            missing: project.assets.iter().filter(|a| !a.path.exists()).map(|a| a.id.clone()).collect(),
            chat: std::fs::read(chat_path(&path)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()),
            project,
        });
        s.send(JobEvent::ProjectLoaded { path, result });
    });
}

/// Lists every saved project, newest first, then draws a picture of each one that has changed
/// since the picture we `have`.
pub fn spawn_list_projects(sender: JobSender, have: HashMap<PathBuf, SystemTime>) {
    static LATEST: AtomicU64 = AtomicU64::new(0);
    let run = LATEST.fetch_add(1, Ordering::SeqCst) + 1;
    spawn_guarded(sender, "Listing projects", move |s| {
        let mut paths = load_recent_projects().1;
        for dir in [projects_dir(), crate::os::videos_dir().join(crate::os::OLD_APP)] {
            paths.extend(std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()));
        }
        paths.retain(|p| is_project(p));
        paths.sort();
        paths.dedup();
        let mut found: Vec<(ProjectCard, Project)> = paths
            .into_iter()
            .filter_map(|path| {
                let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
                let project = crate::cli::load_project_resolved(&path).ok()?;
                let seconds = project.duration() as f64 / f64::from(project.canvas.fps.max(1));
                let clips = project.tracks.iter().map(|t| t.clips.len()).sum();
                Some((ProjectCard { path, name: project.name.clone(), modified, seconds, clips }, project))
            })
            .collect();
        found.sort_by_key(|(card, _)| std::cmp::Reverse(card.modified));
        s.send(JobEvent::ProjectsListed(found.iter().map(|(card, _)| card.clone()).collect()));

        for (card, project) in found.into_iter().take(48) {
            if LATEST.load(Ordering::SeqCst) != run {
                return;
            }
            if card.clips == 0 || have.get(&card.path) == Some(&card.modified) {
                continue;
            }
            let frame = project.duration() / 3;
            if let Ok(image) = genshorts_media::render_frame(&Arc::new(project), frame, 360) {
                s.send(JobEvent::ProjectPoster { path: card.path, modified: card.modified, image });
            }
        }
    });
}

pub fn spawn_trash_project(sender: JobSender, path: PathBuf) {
    spawn_guarded(sender, "Deleting", move |s| {
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let ok = crate::os::trash(&path);
        s.send(JobEvent::Toast {
            message: if ok { format!("Moved “{name}” to the {}", crate::os::TRASH) } else { format!("Couldn't move “{name}” to the {}", crate::os::TRASH) },
            error: !ok,
        });
        s.send(JobEvent::ProjectsChanged);
    });
}

pub fn load_settings() -> Settings {
    std::fs::read(support_dir().join("settings.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn spawn_save_settings(sender: JobSender, settings: Settings) {
    // In the order they were made: the last choice is the one that stays.
    static ORDER: AtomicU64 = AtomicU64::new(0);
    static WRITTEN: Mutex<u64> = Mutex::new(0);
    let turn = ORDER.fetch_add(1, Ordering::SeqCst) + 1;
    spawn_guarded(sender, "Saving settings", move |s| {
        let mut written = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
        if *written > turn {
            return;
        }
        *written = turn;
        let dir = support_dir();
        let saved = serde_json::to_vec_pretty(&settings)
            .map_err(std::io::Error::other)
            .and_then(|json| std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join("settings.json"), json)));
        if let Err(e) = saved {
            s.send(JobEvent::Toast { message: format!("Couldn't save settings: {e}"), error: true });
        }
    });
}

/// Opens Terminal on the agent's own sign-in, which may need a browser or a code.
pub fn spawn_sign_in(sender: JobSender, program: PathBuf, args: &'static [&'static str]) {
    spawn_guarded(sender, "Opening Terminal", move |s| {
        if !crate::os::sign_in(&program, args) {
            s.send(JobEvent::Toast { message: "Couldn't open Terminal".into(), error: true });
        }
    });
}

pub fn spawn_copy_file_to_clipboard(sender: JobSender, path: PathBuf) {
    spawn_guarded(sender, "Copying file", move |s| {
        let ok = crate::os::copy_file(&path);
        let message = if ok { "Copied video file to clipboard" } else { "Couldn't copy video file" };
        s.send(JobEvent::Toast { message: message.into(), error: !ok });
    });
}

/// A project file, including those made when the app was called AI Video Editor.
pub fn is_project(path: &Path) -> bool {
    path.extension().is_some_and(|e| PROJECT_EXTENSIONS.iter().any(|known| e.eq_ignore_ascii_case(known)))
}

/// The one for new projects, then the old one.
pub const PROJECT_EXTENSIONS: [&str; 2] = ["genshorts", "aivideo"];

/// Default folder for autosaved Genshorts projects: `~/Movies/Genshorts` on a Mac.
pub fn projects_dir() -> PathBuf {
    crate::os::videos_dir().join("Genshorts")
}

pub fn default_project_path(name: &str) -> PathBuf {
    let slug: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == ' ' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim()
        .to_string();
    let file = if slug.is_empty() {
        "Untitled reel.genshorts".to_string()
    } else {
        format!("{slug}.genshorts")
    };
    projects_dir().join(file)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct RecentFile {
    last: Option<PathBuf>,
    recent: Vec<PathBuf>,
}

pub use crate::os::support_dir;

fn recent_file_path() -> PathBuf {
    support_dir().join("recent.json")
}

pub fn load_recent_projects() -> (Option<PathBuf>, Vec<PathBuf>) {
    let path = recent_file_path();
    let Ok(bytes) = std::fs::read(&path) else {
        return (None, Vec::new());
    };
    let Ok(data) = serde_json::from_slice::<RecentFile>(&bytes) else {
        return (None, Vec::new());
    };
    let recent: Vec<PathBuf> = data.recent.into_iter().filter(|p| p.exists()).collect();
    let last = data.last.filter(|p| p.exists());
    (last, recent)
}

pub fn record_recent_project(path: &Path) {
    let rec_path = recent_file_path();
    if let Some(parent) = rec_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let (_, mut list) = load_recent_projects();
    list.retain(|p| p != path);
    list.insert(0, path.to_path_buf());
    list.truncate(10);
    let payload = RecentFile {
        last: Some(path.to_path_buf()),
        recent: list,
    };
    if let Ok(json) = serde_json::to_vec_pretty(&payload) {
        let _ = std::fs::write(&rec_path, json);
    }
}

/// Converts a `ThumbImage` (premultiplied RGBA8) into a Rune `Pixels` handle.
pub fn thumb_to_pixels(img: &ThumbImage) -> Option<rune::Pixels> {
    if img.width == 0 || img.height == 0 {
        return None;
    }
    let expected = (img.width as usize) * (img.height as usize) * 4;
    if img.rgba.len() != expected {
        return None;
    }
    Some(rune::Pixels::from_rgba(img.width, img.height, img.rgba.clone()))
}

/// Helper used by `view_frame` / `view_asset` tool calls off the UI thread.
#[allow(dead_code)]
pub fn render_snapshot_png(project: &Arc<Project>, frame: Frame, max_side: u32) -> Result<Vec<u8>, String> {
    genshorts_media::render_png(project, frame, max_side).map_err(|e| e.to_string())
}

/// Prevents unused warning while keeping shutdown coordination clean.
#[allow(dead_code)]
pub struct WorkerFlag(pub Arc<AtomicBool>);
impl WorkerFlag {
    #[allow(dead_code)]
    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    /// Keeps both of a queue's workers waiting until the lock is let go.
    fn hold(queue: &Queue, sender: &JobSender, gate: &Arc<Mutex<()>>) {
        for _ in 0..2 {
            let gate = Arc::clone(gate);
            queue.add(Turn::Picture, sender.clone(), "gate", move |_| drop(gate.lock()));
        }
    }

    #[test]
    fn files_wait_their_turn_and_pictures_go_first() {
        let sender = JobBridge::new().sender.for_epoch(1);
        let (queue, gate) = (Queue::start(2), Arc::new(Mutex::new(())));
        let (busy, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (tx, rx) = channel();
        let shut = gate.lock().unwrap();
        hold(&queue, &sender, &gate);
        for i in 0..40 {
            let (busy, most, tx) = (Arc::clone(&busy), Arc::clone(&most), tx.clone());
            let turn = if i % 2 == 0 { Turn::Later } else { Turn::Picture };
            queue.add(turn, sender.clone(), "work", move |_| {
                most.fetch_max(busy.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(1));
                busy.fetch_sub(1, Ordering::SeqCst);
                let _ = tx.send(turn == Turn::Picture);
                // One bad file doesn't stop the rest.
                assert!(i != 7, "a bad file");
            });
        }
        drop(shut);
        let order: Vec<bool> = (0..40).map(|_| rx.recv_timeout(Duration::from_secs(10)).unwrap()).collect();
        assert!(most.load(Ordering::SeqCst) <= 2);
        assert!(order[..18].iter().all(|picture| *picture), "{order:?}");
    }

    #[test]
    fn leaving_a_project_drops_what_was_waiting_for_it() {
        let bridge = JobBridge::new();
        let (queue, gate) = (Queue::start(2), Arc::new(Mutex::new(())));
        let (tx, rx) = channel();
        let shut = gate.lock().unwrap();
        let old = bridge.sender.for_epoch(1);
        hold(&queue, &old, &gate);
        for sender in [old, bridge.sender.for_epoch(2)] {
            let tx = tx.clone();
            queue.add(Turn::Later, sender, "work", move |s| {
                let _ = tx.send(s.epoch);
            });
        }
        drop(shut);
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(2));
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    }
}
