//! Background job runner using plain threads, channels, `catch_unwind`, and a Rune `Waker`.
//! Never blocks the UI thread and never lets a worker panic (or sibling `todo!()`) kill the app.

use rune::Waker;
use t3_video_agent::{AgentEvent, AgentInfo, ToolReply};
use t3_video_core::{Frame, Id, Project, Transcript};
use t3_video_media::{CancelToken, ExportSettings, FontInfo, MediaInfo, PlayerFrame, ThumbImage};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;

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
    Poster {
        asset_id: Id,
        image: ThumbImage,
    },
    Thumbnail {
        asset_id: Id,
        index: usize,
        image: ThumbImage,
    },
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
    AgentEvent(AgentEvent),
    ExportProgress(f32),
    ExportDone(Result<PathBuf, String>),
    Saved {
        path: PathBuf,
        result: Result<(), String>,
    },
    ProjectLoaded {
        path: PathBuf,
        result: Result<Project, String>,
    },
    ToolCall(ToolRequest),
    PreviewFrame(PlayerFrame),
    Toast {
        message: String,
        error: bool,
    },
}

/// Shared handle cloned by workers, `PreviewPlayer`, `Session`, and `ToolHost`.
#[derive(Clone)]
pub struct JobSender {
    tx: Sender<JobEvent>,
    waker: Arc<Mutex<Option<Waker>>>,
}

impl JobSender {
    pub fn send(&self, event: JobEvent) {
        let _ = self.tx.send(event);
        if let Ok(guard) = self.waker.lock()
            && let Some(w) = guard.as_ref() {
                w();
            }
    }

    pub fn set_waker(&self, waker: Waker) {
        if let Ok(mut guard) = self.waker.lock() {
            *guard = Some(waker);
        }
    }
}

pub struct JobBridge {
    pub sender: JobSender,
    rx: Receiver<JobEvent>,
}

impl JobBridge {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            sender: JobSender {
                tx,
                waker: Arc::new(Mutex::new(None)),
            },
            rx,
        }
    }

    pub fn drain(&self) -> Vec<JobEvent> {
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
    let s2 = sender.clone();
    thread::spawn(move || {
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
    });
}

/// Probes files one after another, so they land in the order they were given.
pub fn spawn_probe(sender: JobSender, paths: Vec<PathBuf>, auto_place: bool) {
    spawn_guarded(sender, "Importing files", move |s| {
        for path in paths {
            let result = t3_video_media::probe(&path).map_err(|e| e.to_string());
            s.send(JobEvent::Probed { path, auto_place, result });
        }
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
    spawn_guarded(s_poster, "Loading thumbnail", move |s| {
        if is_image {
            if let Ok(image) = t3_video_media::load_image(&path_poster, 320) {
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
            let _ = t3_video_media::thumbnails(&path_poster, &times, 72, &mut |idx, img| {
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
        spawn_guarded(s_wave, "Analyzing waveform", move |s| {
            if let Ok(peaks) = t3_video_media::waveform(&path_wave, 20) {
                s.send(JobEvent::Waveform {
                    asset_id: id_wave,
                    peaks,
                });
            }
        });
    }
}

pub fn spawn_transcribe(
    sender: JobSender,
    asset_id: Id,
    path: PathBuf,
    cancel: CancelToken,
) {
    // One at a time: recognition is heavy, and the first may have to wait for permission.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    spawn_guarded(sender, "Transcription", move |s| {
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(reason) = t3_video_media::transcription_available() {
            s.send(JobEvent::TranscribeUnavailable(reason));
            return;
        }
        let s_prog = s.clone();
        let id_prog = asset_id.clone();
        let result = t3_video_media::transcribe(
            &path,
            None,
            &|p| {
                s_prog.send(JobEvent::TranscribeProgress {
                    asset_id: id_prog.clone(),
                    progress: p,
                });
            },
            &cancel,
        )
        .map_err(|e| e.to_string());
        s.send(JobEvent::Transcribed { asset_id, result });
    });
}

pub fn spawn_load_fonts(sender: JobSender) {
    spawn_guarded(sender, "Loading fonts", move |s| {
        let list = t3_video_media::families();
        s.send(JobEvent::FontsLoaded(list));
    });
}

pub fn spawn_register_font(sender: JobSender, path: PathBuf) {
    spawn_guarded(sender, "Adding font", move |s| {
        let result = t3_video_media::register_font(&path).map_err(|e| e.to_string());
        s.send(JobEvent::FontRegistered { path, result });
    });
}

pub fn spawn_detect_agents(sender: JobSender) {
    spawn_guarded(sender, "Finding agents", move |s| {
        let agents = t3_video_agent::detect();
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
        let result = t3_video_media::export(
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

pub fn spawn_load_project(sender: JobSender, path: PathBuf) {
    spawn_guarded(sender, "Opening project", move |s| {
        let result = crate::cli::load_project_resolved(&path).map_err(|e| e.to_string());
        s.send(JobEvent::ProjectLoaded { path, result });
    });
}

pub fn spawn_copy_file_to_clipboard(sender: JobSender, path: PathBuf) {
    spawn_guarded(sender, "Copying file", move |s| {
        // Put the file path string onto pbcopy if Finder object copy isn't available via Rune;
        // also announce clearly.
        let status = std::process::Command::new("osascript")
            .args([
                "-e",
                &format!(
                    "set the clipboard to (POSIX file \"{}\")",
                    path.display().to_string().replace('"', "\\\"")
                ),
            ])
            .status();
        match status {
            Ok(st) if st.success() => s.send(JobEvent::Toast {
                message: "Copied video file to clipboard".into(),
                error: false,
            }),
            _ => s.send(JobEvent::Toast {
                message: "Couldn't copy video file".into(),
                error: true,
            }),
        }
    });
}

/// Default folder for autosaved T3 Video Editor projects: `~/Movies/T3 Video Editor`.
pub fn projects_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join("Movies").join("T3 Video Editor")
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
        "Untitled reel.t3video".to_string()
    } else {
        format!("{slug}.t3video")
    };
    projects_dir().join(file)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct RecentFile {
    last: Option<PathBuf>,
    recent: Vec<PathBuf>,
}

/// `~/Library/Application Support/T3 Video Editor`.
pub fn support_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join("Library")
        .join("Application Support")
        .join("T3 Video Editor")
}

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
    t3_video_media::render_png(project, frame, max_side).map_err(|e| e.to_string())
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
