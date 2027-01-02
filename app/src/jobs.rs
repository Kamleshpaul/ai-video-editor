//! Background job runner using plain threads, channels, `catch_unwind`, and a Rune `Waker`.
//! Never blocks the UI thread and never lets a worker panic (or sibling `todo!()`) kill the app.

use crate::ai::Settings;
use rune::Waker;
use genshorts_agent::{AgentEvent, AgentInfo, AgentKind, ToolReply};
use genshorts_core::{Id, Project, Transcript};
use genshorts_media::{CancelToken, ExportSettings, FontInfo, MediaInfo, PlayerFrame, ThumbImage};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime};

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
        /// The words are sung: nobody wants them as captions unless they asked for them.
        song: bool,
    },
    TranscribeUnavailable(String),
    FontsLoaded(Vec<FontInfo>),
    FontRegistered {
        path: PathBuf,
        result: Result<String, String>,
    },
    /// One of them, as far as it is known by now.
    AgentFound(AgentInfo),
    AgentsDetected(Vec<AgentInfo>),
    /// Installing an agent, signing in to it and its tokens.
    Connect(crate::connect::Event),
    /// A sound the AI asked for is in a file; it still has to join the project.
    SoundMade { path: PathBuf, seconds: f64, credit: Option<String>, transcript: Option<genshorts_core::Transcript>, about: serde_json::Value, reply_tx: Sender<ToolReply> },
    /// `shown` are PNGs of it, and `about` what else to say of it.
    GraphicMade { path: PathBuf, size: (u32, u32), shown: Vec<Vec<u8>>, about: serde_json::Value, reply_tx: Sender<ToolReply> },
    SoundLevelled {
        result: Result<(Vec<genshorts_core::EditCommand>, Vec<genshorts_media::loudness::Measured>), String>,
        speech: bool,
        reply_tx: Option<Sender<ToolReply>>,
    },
    AgentEvent(AgentEvent),
    ExportProgress(f32),
    ExportDone(Result<PathBuf, String>),
    CoverSaved {
        path: PathBuf,
        result: Result<(), String>,
    },
    Saved {
        path: PathBuf,
        result: Result<(), String>,
    },
    ProjectLoaded {
        path: PathBuf,
        result: Result<LoadedProject, String>,
    },
    ProjectsListed(Vec<ProjectCard>),
    /// The projects opened last, newest first.
    Recent(Vec<PathBuf>),
    ProjectPoster {
        path: PathBuf,
        modified: SystemTime,
        image: ThumbImage,
    },
    /// A project was moved to the Trash, or couldn't be.
    ProjectsChanged,
    /// The person's own styles, read from their files.
    MyStyles(Vec<genshorts_core::MyStyle>),
    /// A `.genshortsstyle` file was read and checked, waiting for confirmation.
    StyleImported(Result<crate::my_style::PendingImport, String>),
    /// An imported style and its fonts were written to disk.
    StyleAdded {
        style: genshorts_core::MyStyle,
        missing_fonts: Vec<String>,
    },
    /// Searching, downloading and cutting YouTube videos.
    YouTube(crate::youtube::Event),
    /// The AI wants to speak, and the voices aren't here.
    VoicesWanted { reply_tx: Sender<ToolReply> },
    Voices(crate::voices::Event),
    Files(crate::files::Event),
    Library(crate::library::Event),
    Skills(crate::skills::Event),
    Servers(crate::servers::Event),
    ServerMediaAdded { path: PathBuf, info: MediaInfo, reply_tx: Sender<ToolReply> },
    LibraryChat(crate::projects::Chat),
    ToolCall(ToolRequest),
    PreviewFrame(PlayerFrame),
    Toast {
        message: String,
        error: bool,
    },
    UpdateChecked {
        checked_at: u64,
        notice: Option<crate::updates::UpdateNotice>,
    },
}

impl JobEvent {
    /// For the project it was made for, wherever that is now. The rest is the app's.
    pub fn belongs_to_desk(&self) -> bool {
        self.is_about_project() || matches!(self, Self::Saved { .. } | Self::YouTube(_) | Self::ToolCall(_))
    }

    /// About one project's contents, so meaningless once it is closed.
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
                | Self::SoundMade { .. }
                | Self::VoicesWanted { .. }
                | Self::GraphicMade { .. }
                | Self::SoundLevelled { .. }
                | Self::Files(_)
                | Self::AgentEvent(_)
                | Self::ExportProgress(_)
                | Self::LibraryChat(_)
                | Self::ExportDone(_)
                | Self::ServerMediaAdded { .. }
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
    /// Which project the work is for.
    epoch: u64,
    /// The projects that were closed.
    closed: Arc<Mutex<HashSet<u64>>>,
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
        Self { epoch, ..self.clone() }
    }

    /// The project this is for is being closed: what waits for it needn't be done any more.
    pub fn close(&self) {
        self.closed.lock().unwrap_or_else(|e| e.into_inner()).insert(self.epoch);
    }

    /// Whether the project this was for has been closed.
    fn is_stale(&self) -> bool {
        self.closed.lock().unwrap_or_else(|e| e.into_inner()).contains(&self.epoch)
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
                closed: Arc::default(),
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

pub fn guarded(sender: JobSender, label: &'static str, f: impl FnOnce(JobSender)) {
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

/// Work that closing the app waits for, however it ends.
struct Unfinished;

static UNFINISHED: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

impl Unfinished {
    fn begin() -> Self {
        *UNFINISHED.0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        Self
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        *UNFINISHED.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        UNFINISHED.1.notify_all();
    }
}

/// *Blocking.* Waits for work that must not be cut short, but no longer than `most`.
pub fn finish(most: Duration) {
    let left = UNFINISHED.0.lock().unwrap_or_else(|e| e.into_inner());
    let _ = UNFINISHED.1.wait_timeout_while(left, most, |left| *left > 0);
}

/// Runs `f` on a thread that closing the app waits for.
pub fn spawn_to_the_end(f: impl FnOnce() + Send + 'static) {
    let unfinished = Unfinished::begin();
    thread::spawn(move || {
        let _unfinished = unfinished;
        f();
    });
}

/// Runs `write` for the file at `path`, unless something newer is in it by then: threads start in
/// any order, but the last thing asked for is what stays.
pub fn spawn_write(sender: JobSender, label: &'static str, path: PathBuf, write: impl FnOnce(&JobSender, &Path) + Send + 'static) {
    static ASKED: AtomicU64 = AtomicU64::new(0);
    /// The newest request each file holds.
    static WRITTEN: Mutex<BTreeMap<PathBuf, u64>> = Mutex::new(BTreeMap::new());
    let turn = ASKED.fetch_add(1, Ordering::SeqCst) + 1;
    let unfinished = Unfinished::begin();
    spawn_guarded(sender, label, move |s| {
        let _unfinished = unfinished;
        let mut written = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
        let last = written.entry(path.clone()).or_default();
        if *last < turn {
            *last = turn;
            write(&s, &path);
        }
    });
}

/// Puts `bytes` in a file whole: whatever happens meanwhile, it holds either these or what it did.
pub fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    let beside = path.with_file_name(name);
    let done = std::fs::write(&beside, bytes).and_then(|()| std::fs::rename(&beside, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    done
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
    /// Media in a format that can't be read.
    pub unreadable: Vec<PathBuf>,
}

const PICTURES: [&str; 16] = ["mp4", "mov", "m4v", "jpg", "jpeg", "png", "heic", "heif", "webp", "gif", "tif", "tiff", "bmp", "svg", "scene3d", "geomap"];
const SOUNDS: [&str; 7] = ["mp3", "m4a", "wav", "aiff", "aif", "flac", "aac"];

/// The endings a file dialog lets through.
pub fn endings(sounds: bool) -> Vec<&'static str> {
    if sounds { [&PICTURES[..], &SOUNDS[..]].concat() } else { PICTURES.to_vec() }
}

/// Whether a file with this ending, in small letters, has a picture that can be used.
pub fn is_picture(ext: &str) -> bool {
    PICTURES.contains(&ext)
}

/// Whether a file with this ending, in small letters, is sound that can be used.
pub fn is_sound(ext: &str) -> bool {
    SOUNDS.contains(&ext)
}

/// The ending of a file's name, in small letters.
pub fn ending(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_lowercase()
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
        let ext = ending(path);
        let (picture, sound) = (is_picture(&ext), is_sound(&ext));
        let list = match zone {
            _ if matches!(ext.as_str(), "ttf" | "otf" | "ttc") => &mut self.fonts,
            Zone::References if picture => &mut self.references,
            Zone::Broll if picture => &mut self.broll,
            Zone::Footage | Zone::Broll if picture || sound => &mut self.footage,
            _ => {
                // A folder also holds notes and such, which nobody expects to see.
                let media = matches!(
                    ext.as_str(),
                    "mkv" | "webm" | "avi" | "wmv" | "flv" | "mpg" | "mpeg" | "mts" | "m2ts" | "3gp" | "ogg" | "opus" | "wma" | "avif"
                );
                if media {
                    self.unreadable.push(path.to_path_buf());
                }
                return;
            }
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
    /// Says so even when a file is so odd that reading it panics, or no more would be asked for.
    struct Done(JobSender);
    impl Drop for Done {
        fn drop(&mut self) {
            self.0.send(JobEvent::DetailsDone);
        }
    }
    spawn_guarded(sender, "Loading thumbnails", move |s| {
        let _done = Done(s.clone());
        let times: Vec<f64> = moments.iter().map(|m| m.seconds()).collect();
        let slack = moments.first().map_or(0.5, |m| m.step() / 2.0).min(0.5);
        let mut got = vec![false; moments.len()];
        let _ = genshorts_media::thumbnails_within(&path, &times, 72, slack, &mut |i, image| {
            if let Some(slot) = got.get_mut(i) {
                *slot = true;
            }
            s.send(JobEvent::Detail(moments[i].clone(), Some(image)));
            true
        });
        // Not asked for again.
        for (moment, done) in moments.iter().zip(got) {
            if !done {
                s.send(JobEvent::Detail(moment.clone(), None));
            }
        }
    });
}

/// `sound_only` is for a file without a picture, which may be a song.
pub fn spawn_transcribe(
    sender: JobSender,
    asset_id: Id,
    path: PathBuf,
    sound_only: bool,
    language: Option<String>,
    cancel: CancelToken,
) {
    // One at a time: recognition is heavy, and the first may have to wait for permission.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    spawn_guarded(sender, "Transcription", move |s| {
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        // Nobody is waiting for it any more.
        if cancel.is_cancelled() {
            return;
        }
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
        let song = sound_only
            && result.as_ref().is_ok_and(|t: &Transcript| {
                genshorts_media::waveform(&path, 100).is_ok_and(|peaks| is_song(&t.words, &peaks, 100.0))
            });
        // Whoever cancelled it has moved on, perhaps to another language.
        if !cancel.is_cancelled() {
            s.send(JobEvent::Transcribed { asset_id, result, song });
        }
    });
}

/// Whether words are sung over music rather than spoken: a voice falls quiet between its words,
/// a band plays on. `peaks` holds `rate` levels for each second.
fn is_song(words: &[genshorts_core::Word], peaks: &[f32], rate: f64) -> bool {
    let place = |seconds: f64| (seconds.max(0.0) * rate) as usize;
    let mut in_words = vec![false; peaks.len()];
    for word in words {
        // The ends of words ring on a little.
        let (from, to) = (place(word.start - 0.1), place(word.end + 0.15));
        let to = to.min(peaks.len());
        in_words[from.min(to)..to].fill(true);
    }
    let level = |inside: bool| {
        let (sum, count) = peaks.iter().zip(&in_words).filter(|(_, w)| **w == inside).fold((0.0f64, 0usize), |(sum, n), (p, _)| (sum + f64::from(*p).powi(2), n + 1));
        (sum / count.max(1) as f64, count as f64 / rate)
    };
    let ((sung, sung_for), (between, between_for)) = (level(true), level(false));
    // Too little of either to tell by. A quarter of the power is 6 dB softer.
    sung_for > 1.0 && between_for > 3.0 && between > sung / 4.0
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

/// `tokens` are the agents with a token in the `store`, and whether it is the one to use.
pub fn spawn_detect_agents(sender: JobSender, tokens: Vec<(AgentKind, bool)>, store: Arc<dyn crate::secrets::Store>) {
    spawn_guarded(sender, "Finding agents", move |s| {
        let _ = std::fs::create_dir_all(agent_dir());
        let read: Vec<_> = tokens.iter().map(|(kind, _)| (*kind, store.read(*kind))).collect();
        let used: Vec<_> = read
            .iter()
            .filter(|(kind, _)| tokens.contains(&(*kind, true)))
            .filter_map(|(kind, token)| Some((*kind, token.as_ref().ok()?.clone()?)))
            .collect();
        if !read.is_empty() {
            s.send(JobEvent::Connect(crate::connect::Event::Tokens(read)));
        }
        // They take seconds to answer. Until then, what they said last time is good enough.
        let file = support_dir().join("agents.json");
        let known: Vec<AgentInfo> = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        for agent in known.iter().filter(|a| a.path.as_ref().is_some_and(|p| p.is_file())) {
            let token = used.iter().any(|(kind, _)| *kind == agent.kind);
            s.send(JobEvent::AgentFound(AgentInfo { token, ..agent.clone() }));
        }
        let agents = genshorts_agent::detect_using(&known, &used, |agent| s.send(JobEvent::AgentFound(agent.clone())));
        if agents != known && let Ok(text) = serde_json::to_vec(&agents) {
            // Without it the next launch is only a little slower.
            let _ = write_whole(&file, &text);
        }
        s.send(JobEvent::AgentsDetected(agents));
    });
}

/// The folder the AI is started in. It has nothing to read there: all it does goes through the app.
pub fn agent_dir() -> PathBuf {
    support_dir().join("agent")
}

/// Writes the video to `wanted`, or beside it when there is one by that name already.
pub fn spawn_export(
    sender: JobSender,
    project: Arc<Project>,
    wanted: PathBuf,
    settings: ExportSettings,
    cancel: CancelToken,
) {
    // Quitting gives it the time to clear away what it had made.
    let unfinished = Unfinished::begin();
    spawn_guarded(sender, "Export", move |s| {
        let _unfinished = unfinished;
        // One that was cancelled is over for the window: another may be running by now.
        let tell = |event| {
            if !cancel.is_cancelled() {
                s.send(event);
            }
        };
        let missing = crate::files::missing_used_for_export(&project);
        if !missing.is_empty() {
            tell(JobEvent::Files(crate::files::Event::MissingForExport(missing)));
            return;
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let out_path = free_path(&wanted);
            genshorts_media::export(&project, &out_path, &settings, &|p| tell(JobEvent::ExportProgress(p)), &cancel)
                .map(|()| out_path)
                .map_err(|e| e.to_string())
        }))
        .unwrap_or_else(|e| Err(panic_message(e)));
        tell(JobEvent::ExportDone(result));
    });
}

/// `wanted`, or the first of "reel 2.mp4", "reel 3.mp4"… that isn't there: never over an earlier one.
pub fn free_path(wanted: &Path) -> PathBuf {
    let stem = wanted.file_stem().unwrap_or_default().to_string_lossy();
    let ext = wanted.extension().unwrap_or_default().to_string_lossy();
    std::iter::once(wanted.to_path_buf())
        .chain((2..10_000).map(|n| wanted.with_file_name(format!("{stem} {n}.{ext}"))))
        .find(|path| !path.exists())
        .unwrap_or_else(|| wanted.to_path_buf())
}

/// Saves the project, and puts it first among the recent ones if `remember`.
pub fn spawn_save_project(
    sender: JobSender,
    project: Arc<Project>,
    path: PathBuf,
    remember: bool,
    keep_previous: crate::files::KeepPrevious,
) {
    spawn_write(sender, "Saving project", path, move |s, path| {
        let prev_bytes = if keep_previous != crate::files::KeepPrevious::Skip {
            crate::files::read_previous_if_due(path, keep_previous)
        } else {
            None
        };
        let result = (|| {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            project.save(path)
        })();
        if remember && result.is_ok() {
            record_recent_project(path);
        }
        let ok = result.is_ok();
        s.send(JobEvent::Saved { path: path.to_path_buf(), result });
        if ok
            && let Some(bytes) = prev_bytes
        {
            crate::files::keep_previous_version(path, &bytes);
        }
    });
}

pub fn spawn_load_recent_projects(sender: JobSender) {
    spawn_guarded(sender, "Listing projects", |s| s.send(JobEvent::Recent(load_recent_projects())));
}

pub fn spawn_record_recent_project(sender: JobSender, path: PathBuf) {
    spawn_guarded(sender, "Remembering the project", move |_| record_recent_project(&path));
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

/// What the media library's conversation is kept under, as if it were a project.
pub fn library_chat() -> PathBuf {
    support_dir().join("media library")
}

pub fn spawn_load_library_chat(sender: JobSender) {
    spawn_guarded(sender, "Opening the library's chat", |s| {
        if let Some(chat) = std::fs::read(chat_path(&library_chat())).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()) {
            s.send(JobEvent::LibraryChat(chat));
        }
    });
}

/// Writes a project's conversation, or forgets it.
pub fn spawn_save_chat(sender: JobSender, project: PathBuf, chat: Option<crate::projects::Chat>) {
    spawn_write(sender, "Saving the conversation", chat_path(&project), move |_, path| {
        // Losing a conversation is no reason to interrupt anyone.
        let _ = match chat.map(|chat| serde_json::to_vec(&chat)) {
            Some(Ok(json)) => write_whole(path, &json),
            Some(Err(_)) => Ok(()),
            None => std::fs::remove_file(path),
        };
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    modified: SystemTime,
    len: u64,
}

fn load_project_cards(
    paths: Vec<PathBuf>,
    cache: &mut HashMap<PathBuf, (FileStamp, ProjectCard)>,
    load: &mut impl FnMut(&Path) -> Option<Project>,
) -> Vec<(ProjectCard, Option<Project>)> {
    let mut found = Vec::with_capacity(paths.len());
    let mut seen = std::collections::HashSet::with_capacity(paths.len());
    for path in paths {
        let Ok(meta) = std::fs::metadata(&path) else {
            cache.remove(&path);
            continue;
        };
        let Ok(modified) = meta.modified() else {
            cache.remove(&path);
            continue;
        };
        let stamp = FileStamp { modified, len: meta.len() };
        seen.insert(path.clone());
        if let Some((cached_stamp, card)) = cache.get(&path)
            && *cached_stamp == stamp
        {
            found.push((card.clone(), None));
            continue;
        }
        let Some(project) = load(&path) else {
            cache.remove(&path);
            continue;
        };
        let seconds = project.duration() as f64 / f64::from(project.canvas.fps.max(1));
        let clips = project.tracks.iter().map(|t| t.clips.len()).sum();
        let card = ProjectCard { path: path.clone(), name: project.name.clone(), modified, seconds, clips };
        cache.insert(path, (stamp, card.clone()));
        found.push((card, Some(project)));
    }
    cache.retain(|path, _| seen.contains(path));
    found.sort_by_key(|(card, _)| std::cmp::Reverse(card.modified));
    found
}

/// Every saved project path found in recent projects and Genshorts' folders, sorted and deduped.
pub fn list_project_paths() -> Vec<PathBuf> {
    let mut paths = load_recent_projects();
    for dir in [projects_dir(), crate::os::videos_dir().join(crate::os::OLD_APP)] {
        paths.extend(std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()));
    }
    paths.retain(|p| is_project(p));
    paths.sort();
    paths.dedup();
    paths
}

/// Lists every saved project, newest first, then draws a picture of each one that has changed
/// since the picture we `have`.
pub fn spawn_list_projects(sender: JobSender, have: HashMap<PathBuf, SystemTime>) {
    static LATEST: AtomicU64 = AtomicU64::new(0);
    static CARDS: OnceLock<Mutex<HashMap<PathBuf, (FileStamp, ProjectCard)>>> = OnceLock::new();
    let run = LATEST.fetch_add(1, Ordering::SeqCst) + 1;
    spawn_guarded(sender, "Listing projects", move |s| {
        s.send(JobEvent::Recent(load_recent_projects()));
        let paths = list_project_paths();
        let cache_cell = CARDS.get_or_init(Mutex::default);
        let mut snapshot = cache_cell.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let found = load_project_cards(paths, &mut snapshot, &mut |path| {
            crate::cli::load_project_resolved(path).ok()
        });
        if LATEST.load(Ordering::SeqCst) == run {
            *cache_cell.lock().unwrap_or_else(|e| e.into_inner()) = snapshot;
        }
        s.send(JobEvent::ProjectsListed(found.iter().map(|(card, _)| card.clone()).collect()));

        for (card, loaded) in found.into_iter().take(48) {
            if LATEST.load(Ordering::SeqCst) != run {
                return;
            }
            if card.clips == 0 || have.get(&card.path) == Some(&card.modified) {
                continue;
            }
            let Some(project) = loaded.or_else(|| crate::cli::load_project_resolved(&card.path).ok()) else {
                continue;
            };
            let frame = project.duration() / 3;
            if let Ok(image) = genshorts_media::render_frame(&Arc::new(project), frame, 360) {
                s.send(JobEvent::ProjectPoster { path: card.path, modified: card.modified, image });
            }
        }
    });
}

pub fn spawn_trash_project(sender: JobSender, path: PathBuf, name: String) {
    spawn_guarded(sender, "Deleting", move |s| {
        // Where the person can still get it back.
        let ok = rune::trash_paths([&path]).is_ok();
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
    spawn_write(sender, "Saving settings", support_dir().join("settings.json"), move |s, path| {
        let saved = serde_json::to_vec_pretty(&settings).map_err(std::io::Error::other).and_then(|json| write_whole(path, &json));
        if let Err(e) = saved {
            s.send(JobEvent::Toast { message: format!("Couldn't save settings: {e}"), error: true });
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
    let name = file_name(name);
    projects_dir().join(format!("{}.genshorts", if name.is_empty() { "Untitled reel" } else { &name }))
}

/// `name` as a file may be called on a Mac and on Windows, in any script. Empty when nothing is left.
pub fn file_name(name: &str) -> String {
    let mut kept = String::new();
    for c in name.chars() {
        let c = if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '-' } else { c };
        // A name has 255 bytes on most disks, and " 2" and an ending may follow. Hindi takes 3 a letter.
        if kept.len() + c.len_utf8() > 180 {
            break;
        }
        kept.push(c);
    }
    // One that starts with a dot is hidden; Windows drops those at the end.
    let kept = kept.trim_matches(|c: char| c == '.' || c.is_whitespace());
    // Windows keeps these for itself, whatever comes after a dot.
    let first = kept.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let port = first.strip_prefix("COM").or_else(|| first.strip_prefix("LPT")).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    if port || matches!(first.as_str(), "CON" | "PRN" | "AUX" | "NUL") { format!("{kept} reel") } else { kept.to_string() }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct RecentFile {
    recent: Vec<PathBuf>,
}

pub use crate::os::support_dir;

fn recent_file_path() -> PathBuf {
    support_dir().join("recent.json")
}

/// The projects opened last, newest first, that are still there.
fn load_recent_projects() -> Vec<PathBuf> {
    let mut recent = recent_file();
    recent.retain(|p| p.exists());
    recent
}

fn recent_file() -> Vec<PathBuf> {
    std::fs::read(recent_file_path()).ok().and_then(|bytes| serde_json::from_slice::<RecentFile>(&bytes).ok()).unwrap_or_default().recent
}

/// *Blocking.* Puts a project first among the recent ones.
fn record_recent_project(path: &Path) {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut recent = recent_file();
    // As after every save but the first.
    if recent.first().is_some_and(|first| first == path) {
        return;
    }
    recent.retain(|p| p != path && p.exists());
    recent.insert(0, path.to_path_buf());
    recent.truncate(10);
    if let Ok(json) = serde_json::to_vec_pretty(&RecentFile { recent }) {
        let _ = write_whole(&recent_file_path(), &json);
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
    fn closing_a_project_drops_what_was_waiting_for_it() {
        let bridge = JobBridge::new();
        let (queue, gate) = (Queue::start(2), Arc::new(Mutex::new(())));
        let (tx, rx) = channel();
        let shut = gate.lock().unwrap();
        let old = bridge.sender.for_epoch(1);
        hold(&queue, &old, &gate);
        old.close();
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

    #[test]
    fn project_cards_cache_skips_unchanged_files() {
        let dir = std::env::temp_dir().join(format!("genshorts-card-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p1 = dir.join("one.genshorts");
        let p2 = dir.join("two.genshorts");
        let proj1 = Project { name: "First".into(), ..Default::default() };
        proj1.save(&p1).unwrap();
        let mut proj2 = Project { name: "Second".into(), ..Default::default() };
        proj2.save(&p2).unwrap();

        let mut cache = HashMap::new();
        let scan = |cache: &mut HashMap<PathBuf, (FileStamp, ProjectCard)>, paths: Vec<PathBuf>| {
            let mut loads = 0usize;
            let found = load_project_cards(paths, cache, &mut |path| {
                loads += 1;
                Project::load(path).ok()
            });
            (loads, found)
        };

        // First scan parses both files.
        let (loads, first) = scan(&mut cache, vec![p1.clone(), p2.clone()]);
        assert_eq!(loads, 2);
        assert_eq!(first.len(), 2);
        assert!(first.iter().all(|(_, p)| p.is_some()));

        // Second scan reuses cache without loading either file.
        let (loads, second) = scan(&mut cache, vec![p1.clone(), p2.clone()]);
        assert_eq!(loads, 0);
        let cards_1: Vec<_> = first.iter().map(|(c, _)| c).collect();
        let cards_2: Vec<_> = second.iter().map(|(c, _)| c).collect();
        assert_eq!(cards_1, cards_2);
        assert!(second.iter().all(|(_, p)| p.is_none()));

        // Changing one file re-parses only that file.
        proj2.name = "Second Updated".into();
        proj2.save(&p2).unwrap();
        let (loads, third) = scan(&mut cache, vec![p1.clone(), p2.clone()]);
        assert_eq!(loads, 1);
        assert!(third.iter().any(|(c, p)| c.name == "Second Updated" && p.is_some()));
        assert!(third.iter().any(|(c, p)| c.name == "First" && p.is_none()));

        // Removing a file drops it from both results and cache.
        std::fs::remove_file(&p1).unwrap();
        let (loads, fourth) = scan(&mut cache, vec![p1.clone(), p2.clone()]);
        assert_eq!(loads, 0);
        assert_eq!(fourth.len(), 1);
        assert!(!cache.contains_key(&p1));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
