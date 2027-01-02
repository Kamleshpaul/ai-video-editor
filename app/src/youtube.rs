//! Bringing in parts of YouTube videos: searching, downloading, and choosing what to keep, each
//! video in a tab of its own. What is kept becomes files beside the project, imported like any other.
//!
//! Searching and downloading is done by yt-dlp, a free program that is fetched from its makers the
//! first time it is needed. No account is used, and only the search words or the link are sent.

use crate::jobs::{self, JobEvent, JobSender, Zone};
use crate::state::AppState;
use crate::surface;
use genshorts_core::{AssetKind, EditCommand, Fit, History, Project};
use genshorts_media::{CancelToken, ExportCodec, ExportSettings, MediaInfo, PlayerFrame, PreviewPlayer, ThumbImage};
use rune::{NativeSurface, Pixels, TextEdit, Tx};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const SEARCH_KEY: &str = "youtube-search";
const MAKERS: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const PROGRAM: &str = if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp_macos" };
/// YouTube changes often, and an older helper stops working with it.
const FRESH: Duration = Duration::from_secs(24 * 60 * 60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// The shortest part that can be kept, in seconds.
pub const SHORTEST: f64 = 0.2;
/// How long a new part is, in seconds.
const USUAL: f64 = 10.0;
/// How many pictures of a video its strip has.
pub const PICTURES: usize = 60;

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub seconds: f64,
}

/// Whether the program that talks to YouTube is here.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Helper {
    #[default]
    Unknown,
    Missing,
    /// With how many bytes are here by now.
    Getting(u64),
    Ready,
}

/// A part to keep, in seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    pub id: u64,
    pub from: f64,
    pub to: f64,
}

/// A downloaded video, or only its sound.
#[derive(Clone, Debug)]
pub struct Source {
    files: Vec<(PathBuf, MediaInfo)>,
    pub seconds: f64,
    pub fps: u32,
    pub size: (u32, u32),
    /// All of it, to play.
    project: Arc<Project>,
}

pub enum Stage {
    Fetching(f32),
    Ready(Source),
    Failed(String),
}

/// One video in its tab.
pub struct Cutter {
    pub id: u64,
    pub video: Found,
    pub sound_only: bool,
    pub stage: Stage,
    pub cuts: Vec<Cut>,
    pub picked: Option<u64>,
    /// In seconds, like everything here.
    pub playhead: f64,
    pub playing: bool,
    until: Option<f64>,
    /// The stretch the strip shows: where it starts and how long it is.
    pub view: (f64, f64),
    pub pictures: Vec<Option<Pixels>>,
    pub wave: Vec<f32>,
    /// How far the parts are written.
    pub importing: Option<f32>,
    /// The edge being dragged: which part, whether its start, and where it was.
    pub pulling: Option<(u64, bool, f64)>,
    pub strip_w: f32,
    stop: CancelToken,
    stop_import: CancelToken,
    next: u64,
}

#[derive(Default)]
pub struct YouTube {
    /// The import window is open.
    pub dialog: bool,
    pub hover: bool,
    pub sound_only: bool,
    pub search: TextEdit,
    pub helper: Helper,
    pub searching: bool,
    asked: u64,
    pub found: Vec<Found>,
    pub pictures: HashMap<String, Pixels>,
    pub problem: Option<String>,
    pub tabs: Vec<Cutter>,
    /// The tab on screen; None is the project's.
    pub active: Option<u64>,
    pub surface: NativeSurface,
    player: Option<PreviewPlayer>,
    frames: u64,
    next: u64,
    /// Whom to name for files that are on their way into the project.
    credits: HashMap<PathBuf, String>,
}

/// What the work in the background has to say.
pub enum Event {
    Helper(Helper, Option<String>),
    Found(u64, Result<Vec<Found>, String>),
    Picture(String, ThumbImage),
    Named(u64, Found),
    Progress(u64, f32),
    Fetched(u64, Result<Source, String>),
    Still(u64, usize, ThumbImage),
    Wave(u64, Vec<f32>),
    Written(u64, f32),
    Cut(u64, Result<Vec<PathBuf>, String>),
    Frame(PlayerFrame),
}

// The helper

fn helper_path() -> PathBuf {
    jobs::support_dir().join("Tools").join(PROGRAM)
}

fn downloads() -> PathBuf {
    jobs::support_dir().join("YouTube downloads")
}

/// *Blocking.* Downloads yt-dlp from its makers and checks it is the file they published.
fn get_helper(got: &dyn Fn(u64)) -> Result<(), String> {
    /// Two at once would write over each other.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let path = helper_path();
    if path.is_file() && !is_old(&path) {
        return Ok(());
    }
    let folder = path.parent().ok_or("there is no folder for it")?;
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let sums = crate::sounds::curl(&["--max-time".into(), "30".into(), "--url".into(), format!("{MAKERS}/SHA2-256SUMS")])?;
    let sum = published_sum(&String::from_utf8_lossy(&sums), PROGRAM).ok_or("its makers' list doesn't have it")?;
    let part = path.with_extension("part");
    let args: Vec<String> = ["--max-time", "900", "--output"].map(String::from).into_iter().chain([part.display().to_string(), "--url".into(), format!("{MAKERS}/{PROGRAM}")]).collect();
    let done = std::thread::scope(|s| {
        let download = s.spawn(|| crate::sounds::curl(&args));
        while !download.is_finished() {
            std::thread::sleep(Duration::from_millis(200));
            got(std::fs::metadata(&part).map_or(0, |m| m.len()));
        }
        download.join().unwrap_or_else(|_| Err("it stopped".into()))
    })
    .and_then(|_| {
        let bytes = std::fs::read(&part).map_err(|e| e.to_string())?;
        if rune_sha::hex_lower(&rune_sha::sha256(&bytes)) != sum {
            return Err("it arrived damaged. Try again".into());
        }
        #[cfg(unix)]
        std::fs::set_permissions(&part, std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(|e| e.to_string())?;
        std::fs::rename(&part, &path).map_err(|e| e.to_string())
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

fn published_sum(list: &str, name: &str) -> Option<String> {
    list.lines().find_map(|line| {
        let (sum, file) = line.split_once(char::is_whitespace)?;
        (file.trim().trim_start_matches('*') == name && sum.len() == 64).then(|| sum.to_lowercase())
    })
}

fn is_old(path: &Path) -> bool {
    let age = std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|at| at.elapsed().ok());
    age.is_some_and(|age| age > FRESH)
}

/// *Blocking.* Runs the helper. If that fails and it isn't from today, once more with the newest.
fn ask_youtube(args: &[String], stop: &CancelToken, on_line: &mut dyn FnMut(&str)) -> Result<(), String> {
    let mut all: Vec<String> = ["--ignore-config", "--no-warnings", "--encoding", "utf-8", "--socket-timeout", "15", "--js-runtimes", "node", "--js-runtimes", "bun", "--cache-dir"]
        .map(String::from)
        .to_vec();
    all.push(jobs::support_dir().join("Tools").join("cache").display().to_string());
    all.extend_from_slice(args);
    let path = helper_path();
    let mut go = || genshorts_agent::helper::run(&path, &all, &|| stop.is_cancelled(), on_line);
    let first = go();
    match first {
        Err(_) if !stop.is_cancelled() && is_old(&path) => match get_helper(&|_| {}) {
            Ok(()) => go(),
            Err(_) => first,
        },
        _ => first,
    }
    .map_err(|said| in_plain_words(&said))
}

/// What the helper says went wrong, for someone who has never heard of it.
fn in_plain_words(said: &str) -> String {
    let has = |words: &[&str]| words.iter().any(|w| said.contains(w));
    if has(&["getaddrinfo", "Failed to resolve", "nodename nor servname", "Network is unreachable", "timed out", "Connection refused"]) {
        return "YouTube can't be reached. Check your internet connection.".into();
    }
    if has(&["not a bot", "HTTP Error 429", "Too Many Requests"]) {
        return "YouTube wants a break from this computer. Try again in a while.".into();
    }
    if has(&["confirm your age", "age-restricted"]) {
        return "This one is only for adults who are signed in, so it can't be fetched.".into();
    }
    if has(&["Private video", "members-only", "Join this channel"]) {
        return "This video is private.".into();
    }
    if has(&["unavailable", "not available", "has been removed", "been terminated"]) {
        return "This video isn't available.".into();
    }
    let line = said.lines().rev().find_map(|l| l.trim().strip_prefix("ERROR:")).unwrap_or("it stopped without saying why").trim();
    // "[youtube] dQw4w9WgXcQ: " tells nobody anything.
    let line = if line.starts_with('[') { line.split_once(": ").map_or(line, |(_, rest)| rest) } else { line };
    format!("YouTube didn't work: {}", line.chars().take(160).collect::<String>())
}

// Searching

/// The video a link leads to: None when it isn't a link, and an error when it is some other one.
fn linked(typed: &str) -> Result<Option<String>, String> {
    let typed = typed.trim();
    let rest = typed.strip_prefix("https://").or_else(|| typed.strip_prefix("http://"));
    let bare = rest.unwrap_or(typed);
    let (host, path) = bare.split_once('/').unwrap_or((bare, ""));
    let host = host.to_lowercase();
    let name = ["www.", "m.", "music."].iter().find_map(|p| host.strip_prefix(p)).unwrap_or(&host);
    let id = match name {
        "youtu.be" => path.split(['?', '/', '#', '&']).next(),
        "youtube.com" | "youtube-nocookie.com" => match path.split_once('/') {
            Some(("shorts" | "embed" | "live" | "v", rest)) => rest.split(['?', '/', '#', '&']).next(),
            _ => path.split_once('?').and_then(|(_, q)| q.split(['&', '#']).find_map(|pair| pair.strip_prefix("v="))),
        },
        _ if rest.is_some() => return Err("That isn't a YouTube link.".into()),
        _ => return Ok(None),
    };
    match id.filter(|id| is_id(id)) {
        Some(id) => Ok(Some(id.to_string())),
        None => Err("That link doesn't lead to one video. Open the video on YouTube and copy its link.".into()),
    }
}

fn is_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// One line of what the helper knows. None for channels, lists, and what is still being broadcast.
fn read_found(line: &str) -> Option<Found> {
    let v: Value = serde_json::from_str(line).ok()?;
    let text = |key: &str| v[key].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
    let found = Found { id: text("id"), title: text("title"), channel: text("channel"), seconds: v["duration"].as_f64().unwrap_or(0.0) };
    (is_id(&found.id) && found.seconds > 0.0).then_some(found)
}

fn spawn_search(sender: JobSender, asked: u64, words: String) {
    jobs::spawn_guarded(sender, "Searching YouTube", move |s| {
        let mut list: Vec<Found> = Vec::new();
        let args = ["--flat-playlist", "--dump-json"].map(String::from).into_iter().chain([format!("ytsearch15:{words}")]).collect::<Vec<_>>();
        let done = ask_youtube(&args, &CancelToken::default(), &mut |line| list.extend(read_found(line)));
        let result = match done {
            Err(why) if list.is_empty() => Err(why),
            _ => Ok(list.clone()),
        };
        s.send(JobEvent::YouTube(Event::Found(asked, result)));
        load_pictures(&s, &list);
    });
}

/// *Blocking.* The small picture of each video. One that can't be had is left out.
fn load_pictures(s: &JobSender, list: &[Found]) {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if list.is_empty() {
        return;
    }
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let folder = std::env::temp_dir().join(format!("genshorts-pictures-{}-{n}", std::process::id()));
    if std::fs::create_dir_all(&folder).is_err() {
        return;
    }
    // By number: two ids may differ only in capitals, which makes them one file here.
    let place = |i: usize| folder.join(format!("{i}.jpg"));
    let mut args = vec!["--max-time".to_string(), "30".into()];
    for (i, video) in list.iter().enumerate() {
        args.extend(["--output".into(), place(i).display().to_string(), "--url".into(), format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", video.id)]);
    }
    let _ = crate::sounds::curl(&args);
    for (i, video) in list.iter().enumerate() {
        if let Ok(image) = genshorts_media::load_image(&place(i), 320) {
            s.send(JobEvent::YouTube(Event::Picture(video.id.clone(), image)));
        }
    }
    let _ = std::fs::remove_dir_all(folder);
}

// Downloading

/// H.264 and AAC, which every computer can play, no larger than full HD lying or standing.
const PICTURE: &str = "bv[width<=1920][height<=1920][vcodec^=avc1][protocol=https]/b[ext=mp4][vcodec^=avc1]";
const SOUND: &str = "ba[ext=m4a][protocol=https]/b[ext=mp4][vcodec^=avc1]";

fn spawn_fetch(sender: JobSender, tab: u64, video: Found, sound_only: bool, stop: CancelToken) {
    jobs::spawn_to_the_end(move || {
        jobs::guarded(sender, "Downloading from YouTube", move |s| {
            let folder = downloads().join(format!("{}-{tab}", std::process::id()));
            let fetched = fetch(&s, tab, &video, sound_only, &folder, &stop);
            if fetched.is_err() || stop.is_cancelled() {
                let _ = std::fs::remove_dir_all(&folder);
            }
            if stop.is_cancelled() {
                return;
            }
            let source = fetched.as_ref().ok().cloned();
            s.send(JobEvent::YouTube(Event::Fetched(tab, fetched)));
            if let Some(source) = source {
                look_through(&s, tab, &source, sound_only, &stop);
            }
        });
    });
}

fn fetch(s: &JobSender, tab: u64, video: &Found, sound_only: bool, folder: &Path, stop: &CancelToken) -> Result<Source, String> {
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let formats = if sound_only { SOUND.to_string() } else { format!("{PICTURE},{SOUND}") };
    let args: Vec<String> = [
        "--no-playlist", "--no-part", "--newline", "--progress", "--fixup", "never", "--match-filters", "!is_live",
        "--progress-template", "download:AT %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s",
        "--print", "before_dl:ABOUT %(.{id,title,channel,duration})j", "--print", "after_move:FILE %(filepath)s", "--format",
    ]
    .map(String::from)
    .into_iter()
    .chain([formats, "--output".into(), format!("{}/%(format_id)s.%(ext)s", folder.display().to_string().replace('%', "%%")), format!("https://www.youtube.com/watch?v={}", video.id)])
    .collect();
    let mut files: Vec<PathBuf> = Vec::new();
    let mut seconds = video.seconds;
    ask_youtube(&args, stop, &mut |line| {
        if let Some(path) = line.strip_prefix("FILE ") {
            let path = PathBuf::from(path);
            if !files.contains(&path) {
                files.push(path);
            }
        } else if let Some(about) = line.strip_prefix("ABOUT ").and_then(read_found) {
            seconds = about.seconds;
            s.send(JobEvent::YouTube(Event::Named(tab, about)));
        } else if let Some(part) = line.strip_prefix("AT ").and_then(read_progress) {
            // The picture comes first and is nearly all of it.
            let all = match (sound_only, files.len()) {
                (true, _) => part,
                (false, 0) => part * 0.93,
                _ => 0.93 + part * 0.07,
            };
            s.send(JobEvent::YouTube(Event::Progress(tab, all)));
        }
    })?;
    if files.is_empty() {
        return Err("There is no video behind this link that can be used.".into());
    }
    read_source(&files, seconds, sound_only)
}

/// "AT 1024 4096 NA": how much of it is here.
fn read_progress(line: &str) -> Option<f32> {
    let mut numbers = line.split_whitespace().map(|n| n.parse::<f64>().ok());
    let here = numbers.next()??;
    let all = numbers.flatten().find(|n| *n > 0.0)?;
    Some((here / all).clamp(0.0, 1.0) as f32)
}

/// *Blocking.* `known` is how long YouTube says it is, or 0.
fn read_source(files: &[PathBuf], known: f64, sound_only: bool) -> Result<Source, String> {
    let mut read = Vec::new();
    for path in files {
        // Windows reads these right as they are.
        if cfg!(target_os = "macos") {
            genshorts_media::count_length_once(path).map_err(|e| e.to_string())?;
        }
        read.push((path.clone(), genshorts_media::probe(path).map_err(|e| e.to_string())?));
    }
    let picture = read.iter().find(|(_, i)| i.kind == AssetKind::Video).map(|(_, i)| i.clone());
    if picture.is_none() && !sound_only {
        return Err("This video can't be read.".into());
    }
    let mut seconds = read.iter().map(|(_, i)| i.duration).fold(f64::MAX, f64::min);
    if known > 0.0 {
        // YouTube rounds to whole seconds.
        seconds = seconds.min(known + 1.0);
    }
    let even = |n: u32| (n.clamp(64, 4096) / 2) * 2;
    let size = picture.as_ref().filter(|i| i.width > 0 && i.height > 0).map_or((640, 360), |i| (even(i.width), even(i.height)));
    let fps = picture.as_ref().map_or(30, |i| (i.fps.round() as u32).clamp(12, 60));
    let mut source = Source { files: read, seconds, fps, size, project: Arc::new(Project::default()) };
    source.project = piece(&source, 0.0, seconds)?;
    Ok(source)
}

/// YouTube's sound files don't say where their sound begins, and macOS then takes its own guess off
/// the front, so they play this many seconds before the picture. Measured against the video.
const SOUND_EARLY: f64 = if cfg!(target_os = "macos") { 0.033 } else { 0.0 };

/// A project that is nothing but this part of it, at its own size and speed.
fn piece(source: &Source, from: f64, to: f64) -> Result<Arc<Project>, String> {
    let mut history = History::new(Project::default());
    let (width, height) = source.size;
    let mut edit = |command: EditCommand| history.apply("Cut", &[command]).map_err(|e| e.to_string());
    edit(EditCommand::SetCanvas { width: Some(width), height: Some(height), fps: Some(source.fps), background: None })?;
    for (path, info) in &source.files {
        let made = edit(EditCommand::AddAsset { asset: info.clone().into_asset(path) })?;
        let asset = made.into_iter().flat_map(|o| o.created).next().ok_or("the file wasn't taken")?;
        let fit = (info.kind == AssetKind::Video).then_some(Fit::Fit);
        // A sound file of its own, which belongs under the picture.
        let early = if info.kind == AssetKind::Audio && source.files.len() > 1 { SOUND_EARLY } else { 0.0 };
        let (at, source_in) = if from >= early { (0, from - early) } else { ((early * f64::from(source.fps)).round() as i64, 0.0) };
        edit(EditCommand::AddClip { asset, track: None, at: Some(at), source_in, source_out: Some((to - early).min(info.duration)), fit })?;
    }
    Ok(Arc::clone(history.project()))
}

/// The pictures and the sound of the strip.
fn look_through(s: &JobSender, tab: u64, source: &Source, sound_only: bool, stop: &CancelToken) {
    if let Some((path, _)) = source.files.iter().find(|(_, i)| i.kind == AssetKind::Video && !sound_only) {
        let times: Vec<f64> = (0..PICTURES).map(|i| (i as f64 + 0.5) / PICTURES as f64 * source.seconds).collect();
        let _ = genshorts_media::thumbnails(path, &times, 108, &mut |i, image| {
            s.send(JobEvent::YouTube(Event::Still(tab, i, image)));
            !stop.is_cancelled()
        });
    }
    if let Some((path, _)) = source.files.iter().find(|(_, i)| i.has_audio).filter(|_| !stop.is_cancelled())
        && let Ok(wave) = genshorts_media::waveform(path, 20)
    {
        s.send(JobEvent::YouTube(Event::Wave(tab, wave)));
    }
}

// Cutting

/// Writes each part as a file of its own, in their order.
fn spawn_cut(sender: JobSender, tab: u64, source: Source, sound_only: bool, cuts: Vec<Cut>, (folder, name): (PathBuf, String), stop: CancelToken) {
    jobs::spawn_to_the_end(move || {
        jobs::guarded(sender, "Cutting", move |s| {
            let mut made: Vec<PathBuf> = Vec::new();
            let result = std::fs::create_dir_all(&folder).map_err(|e| e.to_string()).and_then(|()| {
                for (i, cut) in cuts.iter().enumerate() {
                    let out = jobs::free_path(&folder.join(format!("{name} {}.{}", i + 1, if sound_only { "wav" } else { "mp4" })));
                    let told = |p: f32| s.send(JobEvent::YouTube(Event::Written(tab, (i as f32 + p) / cuts.len() as f32)));
                    write_cut(&source, sound_only, cut, &out, &told, &stop)?;
                    made.push(out);
                }
                Ok(())
            });
            if result.is_err() {
                // Half of what was asked for would only be in the way.
                for path in &made {
                    let _ = std::fs::remove_file(path);
                }
            }
            if !stop.is_cancelled() {
                s.send(JobEvent::YouTube(Event::Cut(tab, result.map(|()| made))));
            }
        });
    });
}

fn write_cut(source: &Source, sound_only: bool, cut: &Cut, out: &Path, told: &dyn Fn(f32), stop: &CancelToken) -> Result<(), String> {
    if sound_only {
        let (path, _) = source.files.iter().find(|(_, i)| i.has_audio).ok_or("This video has no sound.")?;
        return genshorts_media::cut_sound(path, cut.from, cut.to, out, stop).map_err(|e| e.to_string());
    }
    let settings = ExportSettings { short_side: source.size.0.min(source.size.1), fps: source.fps, codec: ExportCodec::H264, bitrate: None };
    genshorts_media::export(&piece(source, cut.from, cut.to)?, out, &settings, told, stop).map_err(|e| e.to_string())
}

/// Clears away downloads left by a run of the app that ended badly.
pub fn spawn_tidy(sender: JobSender) {
    jobs::spawn_guarded(sender, "Tidying up", |_| {
        for entry in std::fs::read_dir(downloads()).into_iter().flatten().flatten() {
            let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|at| at.elapsed().ok());
            if age.is_some_and(|age| age > DAY) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    });
}

impl Cutter {
    fn new(id: u64, video: Found, sound_only: bool) -> Self {
        Self {
            id,
            video,
            sound_only,
            stage: Stage::Fetching(0.0),
            cuts: Vec::new(),
            picked: None,
            playhead: 0.0,
            playing: false,
            until: None,
            view: (0.0, 1.0),
            pictures: Vec::new(),
            wave: Vec::new(),
            importing: None,
            pulling: None,
            strip_w: 0.0,
            stop: CancelToken::default(),
            stop_import: CancelToken::default(),
            next: 1,
        }
    }

    pub fn seconds(&self) -> f64 {
        if let Stage::Ready(source) = &self.stage { source.seconds } else { self.video.seconds }
    }

    fn take(&mut self, source: Source) {
        self.view = (0.0, source.seconds);
        self.pictures = vec![None; if self.sound_only { 0 } else { PICTURES }];
        self.stage = Stage::Ready(source);
        // Something to pull at says more than an empty list.
        self.cut_at(0.0);
    }

    /// A new part from here on, as long as they usually are.
    fn cut_at(&mut self, from: f64) {
        let all = self.seconds();
        let from = from.clamp(0.0, (all - SHORTEST).max(0.0));
        self.add(from, (from + USUAL).min(all));
    }

    fn add(&mut self, from: f64, to: f64) {
        let id = self.next;
        self.next += 1;
        self.cuts.push(Cut { id, from, to });
        self.picked = Some(id);
        self.sort();
    }

    fn sort(&mut self) {
        self.cuts.sort_by(|a, b| a.from.total_cmp(&b.from));
    }

    /// Puts one edge of a part somewhere. The other stays, and the part never turns inside out.
    pub fn pull(&mut self, id: u64, start: bool, to: f64) {
        let all = self.seconds();
        let Some(cut) = self.cuts.iter_mut().find(|c| c.id == id) else { return };
        if start {
            cut.from = to.clamp(0.0, (cut.to - SHORTEST).max(0.0));
        } else {
            cut.to = to.clamp((cut.from + SHORTEST).min(all), all);
        }
    }

    /// "Start here" and "End here": for the part that is picked, or a new one. Past its other
    /// edge, the whole part moves.
    fn mark(&mut self, start: bool) {
        let (at, all) = (self.playhead, self.seconds());
        let picked = self.picked;
        let Some(cut) = self.cuts.iter_mut().find(|c| Some(c.id) == picked) else {
            if start {
                self.cut_at(at);
            } else if at >= SHORTEST {
                self.add((at - USUAL).max(0.0), at);
            }
            return;
        };
        let long = cut.to - cut.from;
        if start {
            cut.from = at.min(all - SHORTEST).max(0.0);
            if cut.to < cut.from + SHORTEST {
                cut.to = (cut.from + long).min(all);
            }
        } else {
            cut.to = at.max(SHORTEST).min(all);
            if cut.from > cut.to - SHORTEST {
                cut.from = (cut.to - long).max(0.0);
            }
        }
        self.sort();
    }

    fn remove(&mut self, id: u64) {
        self.cuts.retain(|c| c.id != id);
        if self.picked == Some(id) {
            self.picked = None;
        }
    }

    /// Shows a shorter stretch (or a longer one), with the moment at `place` (0 to 1) staying put.
    pub fn zoom(&mut self, factor: f64, place: f64) {
        let (from, long) = self.view;
        let all = self.seconds();
        let new = (long / factor.max(0.01)).clamp(2.0_f64.min(all), all);
        self.view = ((from + long * place - new * place).clamp(0.0, all - new), new);
    }

    pub fn slide(&mut self, seconds: f64) {
        self.view.0 = (self.view.0 + seconds).clamp(0.0, (self.seconds() - self.view.1).max(0.0));
    }

    /// Where a moment is on the strip: 0 at its left edge and 1 at its right.
    pub fn place(&self, at: f64) -> f32 {
        ((at - self.view.0) / self.view.1.max(0.001)) as f32
    }

    pub fn length_of_cuts(&self) -> f64 {
        self.cuts.iter().map(|c| c.to - c.from).sum()
    }

    fn credit(&self) -> String {
        let by = if self.video.channel.is_empty() { String::new() } else { format!(" by {}", self.video.channel) };
        format!("\"{}\"{by} https://youtu.be/{}", self.video.title, self.video.id)
    }
}

impl YouTube {
    pub fn tab(&self) -> Option<&Cutter> {
        self.tabs.iter().find(|t| Some(t.id) == self.active)
    }

    pub fn tab_mut(&mut self) -> Option<&mut Cutter> {
        let active = self.active;
        self.tabs.iter_mut().find(|t| Some(t.id) == active)
    }

    fn numbered(&mut self, id: u64) -> Option<&mut Cutter> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn is_playing(&self) -> bool {
        self.tab().is_some_and(|t| t.playing)
    }

    pub fn is_importing(&self) -> bool {
        self.tabs.iter().any(|t| t.importing.is_some())
    }

    /// The tabs' numbers name their folders and pictures, which no two projects may share.
    pub fn number_from(&mut self, first: u64) {
        self.next = first;
    }

    /// Whom to name for a file that was cut here.
    pub fn credit_for(&mut self, path: &Path) -> Option<String> {
        self.credits.remove(path)
    }
}

impl AppState {
    /// The window to bring things in with.
    pub fn open_import(&mut self, tx: &mut Tx) {
        self.pause();
        self.pause_cutter();
        self.youtube.dialog = true;
        self.youtube.problem = None;
        tx.focus(SEARCH_KEY, false);
        if matches!(self.youtube.helper, Helper::Unknown | Helper::Missing)
            && let Some(sender) = self.jobs_sender()
        {
            jobs::spawn_guarded(sender, "Looking for yt-dlp", |s| {
                let here = if helper_path().is_file() { Helper::Ready } else { Helper::Missing };
                s.send(JobEvent::YouTube(Event::Helper(here, None)));
            });
        }
    }

    pub fn get_youtube_helper(&mut self) {
        let Some(sender) = self.jobs_sender().filter(|_| !matches!(self.youtube.helper, Helper::Getting(_))) else { return };
        self.youtube.helper = Helper::Getting(0);
        self.youtube.problem = None;
        jobs::spawn_guarded(sender, "Getting yt-dlp", |s| {
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                get_helper(&|bytes| s.send(JobEvent::YouTube(Event::Helper(Helper::Getting(bytes), None))))
            }))
            .unwrap_or_else(|e| Err(jobs::panic_message(e)));
            s.send(JobEvent::YouTube(match done {
                Ok(()) => Event::Helper(Helper::Ready, None),
                Err(why) => Event::Helper(Helper::Missing, Some(format!("yt-dlp couldn't be downloaded: {why}."))),
            }));
        });
    }

    /// Opens the video a link leads to, or looks for the words.
    pub fn search_youtube(&mut self) {
        let typed = self.youtube.search.text.trim().to_string();
        if typed.is_empty() || self.youtube.helper != Helper::Ready {
            return;
        }
        self.youtube.problem = None;
        match linked(&typed) {
            Err(why) => self.youtube.problem = Some(why),
            Ok(Some(id)) => self.open_youtube(Found { id, title: "YouTube video".into(), channel: String::new(), seconds: 0.0 }),
            Ok(None) => {
                let Some(sender) = self.jobs_sender() else { return };
                self.youtube.asked += 1;
                self.youtube.searching = true;
                spawn_search(sender, self.youtube.asked, typed);
            }
        }
    }

    /// Starts on a video in a tab of its own, or goes to the tab it has.
    pub fn open_youtube(&mut self, video: Found) {
        self.youtube.dialog = false;
        let sound_only = self.youtube.sound_only;
        if let Some(tab) = self.youtube.tabs.iter().find(|t| t.video.id == video.id && t.sound_only == sound_only) {
            self.show_tab(Some(tab.id));
            return;
        }
        self.youtube.next += 1;
        let cutter = Cutter::new(self.youtube.next, video, sound_only);
        let id = cutter.id;
        self.youtube.tabs.push(cutter);
        self.show_tab(Some(id));
        self.fetch_tab(id);
    }

    /// Downloads the video of a tab, again if it failed.
    pub fn fetch_tab(&mut self, id: u64) {
        let Some(sender) = self.jobs_sender() else { return };
        let Some(tab) = self.youtube.numbered(id) else { return };
        tab.stage = Stage::Fetching(0.0);
        spawn_fetch(sender, id, tab.video.clone(), tab.sound_only, tab.stop.clone());
    }

    /// None is the project.
    pub fn show_tab(&mut self, id: Option<u64>) {
        self.pause();
        self.pause_cutter();
        self.youtube.active = id.filter(|id| self.youtube.tabs.iter().any(|t| t.id == *id));
        self.context_menu = None;
        self.load_tab();
    }

    /// Another project is in front: nothing plays here, and its player's memory is free.
    pub fn rest_cutter(&mut self) {
        self.pause_cutter();
        self.youtube.player = None;
        self.youtube.dialog = false;
    }

    /// Gives the player the video of the tab on screen.
    pub fn load_tab(&mut self) {
        let Some(tab) = self.youtube.tab() else { return };
        let Stage::Ready(source) = &tab.stage else { return };
        let (project, at) = (Arc::clone(&source.project), (tab.playhead * f64::from(source.fps)).round() as i64);
        if self.youtube.player.is_none()
            && let (Some(sender), Some(waker)) = (self.jobs_sender(), self.waker.clone())
        {
            self.youtube.surface.set_waker(waker);
            self.youtube.player = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                PreviewPlayer::new(Arc::new(move |frame| sender.send(JobEvent::YouTube(Event::Frame(frame)))))
            }))
            .ok();
        }
        if let Some(player) = &self.youtube.player {
            player.set_project(project);
            player.seek(at);
        }
    }

    pub fn close_tab(&mut self, id: u64) {
        let Some(at) = self.youtube.tabs.iter().position(|t| t.id == id) else { return };
        if self.youtube.active == Some(id) {
            self.show_tab(None);
        }
        let tab = self.youtube.tabs.remove(at);
        tab.stop.cancel();
        tab.stop_import.cancel();
        if self.youtube.tabs.is_empty() {
            self.youtube.player = None;
        }
        // One still on its way clears up after itself.
        if matches!(tab.stage, Stage::Ready(_)) {
            jobs::spawn_to_the_end(move || {
                let _ = std::fs::remove_dir_all(downloads().join(format!("{}-{id}", std::process::id())));
            });
        }
    }

    pub fn close_tabs(&mut self) {
        for id in self.youtube.tabs.iter().map(|t| t.id).collect::<Vec<_>>() {
            self.close_tab(id);
        }
        self.youtube.dialog = false;
    }

    // Moving through it

    pub fn seek_cutter(&mut self, seconds: f64) {
        let Some(tab) = self.youtube.tab_mut() else { return };
        let Stage::Ready(source) = &tab.stage else { return };
        let fps = f64::from(source.fps);
        let frame = (seconds.clamp(0.0, source.seconds) * fps).round();
        tab.playhead = (frame / fps).min(source.seconds);
        tab.until = None;
        if let Some(player) = &self.youtube.player {
            player.seek(frame as i64);
        }
    }

    pub fn step_cutter(&mut self, frames: i32) {
        self.pause_cutter();
        let Some(tab) = self.youtube.tab() else { return };
        let Stage::Ready(source) = &tab.stage else { return };
        self.seek_cutter(tab.playhead + f64::from(frames) / f64::from(source.fps));
    }

    pub fn pause_cutter(&mut self) {
        if let Some(tab) = self.youtube.tab_mut().filter(|t| t.playing) {
            tab.playing = false;
            tab.until = None;
            if let Some(player) = &self.youtube.player {
                player.pause();
            }
        }
    }

    pub fn play_cutter(&mut self) {
        let Some(tab) = self.youtube.tab() else { return };
        if !matches!(tab.stage, Stage::Ready(_)) {
            return;
        }
        if tab.playing {
            self.pause_cutter();
            return;
        }
        if tab.playhead >= tab.seconds() - 0.05 {
            self.seek_cutter(0.0);
        }
        self.start_cutter(None);
    }

    fn start_cutter(&mut self, until: Option<f64>) {
        let Some(tab) = self.youtube.tab_mut() else { return };
        (tab.playing, tab.until) = (true, until);
        if let Some(player) = &self.youtube.player {
            player.play();
        }
    }

    /// Plays only this part, or stops it.
    pub fn play_cut(&mut self, id: u64) {
        let Some(tab) = self.youtube.tab_mut() else { return };
        let Some(cut) = tab.cuts.iter().find(|c| c.id == id).cloned() else { return };
        let stop = tab.playing && tab.picked == Some(id) && tab.until.is_some();
        tab.picked = Some(id);
        self.pause_cutter();
        if !stop {
            self.seek_cutter(cut.from);
            self.start_cutter(Some(cut.to));
        }
    }

    /// Follows the player. True when something on screen changed.
    pub fn follow_cutter(&mut self) -> bool {
        if !self.youtube.is_playing() {
            return false;
        }
        let Some((at, going)) = self.youtube.player.as_ref().map(|p| (p.position(), p.is_playing())) else { return false };
        let Some(tab) = self.youtube.tab_mut() else { return false };
        let Stage::Ready(source) = &tab.stage else { return false };
        tab.playhead = (at as f64 / f64::from(source.fps)).min(source.seconds);
        if let Some(until) = tab.until.filter(|until| tab.playhead >= *until) {
            self.pause_cutter();
            self.seek_cutter(until);
        } else if !going {
            tab.playing = false;
        }
        true
    }

    // The parts

    pub fn mark_cut(&mut self, start: bool) {
        if let Some(tab) = self.youtube.tab_mut().filter(|t| matches!(t.stage, Stage::Ready(_))) {
            tab.mark(start);
        }
    }

    pub fn add_cut(&mut self) {
        if let Some(tab) = self.youtube.tab_mut().filter(|t| matches!(t.stage, Stage::Ready(_))) {
            tab.cut_at(tab.playhead);
        }
    }

    pub fn remove_cut(&mut self, id: Option<u64>) {
        if let Some(tab) = self.youtube.tab_mut()
            && let Some(id) = id.or(tab.picked)
        {
            tab.remove(id);
        }
    }

    pub fn pick_cut(&mut self, id: u64) {
        let Some(tab) = self.youtube.tab_mut() else { return };
        tab.picked = Some(id);
        let Some(from) = tab.cuts.iter().find(|c| c.id == id).map(|c| c.from) else { return };
        // It may be outside what the strip shows.
        if !(0.0..=1.0).contains(&tab.place(from)) {
            tab.slide(from - tab.view.0 - tab.view.1 * 0.1);
        }
        self.pause_cutter();
        self.seek_cutter(from);
    }

    /// Writes the parts as files, then brings those in. With none chosen it is the whole video.
    pub fn import_cuts(&mut self) {
        self.pause_cutter();
        if self.project_path.is_none() {
            // The files go beside the project, so it has to be somewhere.
            self.save_now();
        }
        let folder = crate::toolhost::folder(self, "YouTube");
        let Some(sender) = self.jobs_sender() else { return };
        let Some(tab) = self.youtube.tab_mut().filter(|t| t.importing.is_none()) else { return };
        let Stage::Ready(source) = &tab.stage else { return };
        let mut cuts = tab.cuts.clone();
        if cuts.is_empty() {
            cuts.push(Cut { id: 0, from: 0.0, to: source.seconds });
        }
        let name: String = jobs::file_name(&tab.video.title).chars().take(50).collect();
        let name = if name.trim().is_empty() { "YouTube".to_string() } else { name.trim().to_string() };
        tab.importing = Some(0.0);
        tab.stop_import = CancelToken::default();
        spawn_cut(sender, tab.id, source.clone(), tab.sound_only, cuts, (folder, name), tab.stop_import.clone());
    }

    pub fn stop_importing_cuts(&mut self) {
        if let Some(tab) = self.youtube.tab_mut() {
            tab.stop_import.cancel();
            tab.importing = None;
        }
    }

    pub fn youtube_event(&mut self, event: Event) {
        match event {
            Event::Helper(helper, problem) => {
                let arrived = helper == Helper::Ready && matches!(self.youtube.helper, Helper::Getting(_));
                // A look that was slower than the download knows less.
                if helper == Helper::Missing && problem.is_none() && self.youtube.helper != Helper::Unknown {
                    return;
                }
                self.youtube.helper = helper;
                if problem.is_some() {
                    self.youtube.problem = problem;
                }
                if arrived && self.youtube.dialog {
                    self.search_youtube();
                }
            }
            Event::Found(asked, result) if asked == self.youtube.asked => {
                self.youtube.searching = false;
                match result {
                    Ok(list) => {
                        if list.is_empty() {
                            self.youtube.problem = Some("Nothing found. Try other words.".into());
                        }
                        self.youtube.pictures.retain(|id, _| list.iter().any(|f| f.id == *id) || self.youtube.tabs.iter().any(|t| t.video.id == *id));
                        self.youtube.found = list;
                    }
                    Err(why) => self.youtube.problem = Some(why),
                }
            }
            Event::Found(..) => {}
            Event::Picture(id, image) => {
                if let Some(px) = jobs::thumb_to_pixels(&image) {
                    self.youtube.pictures.insert(id, px);
                }
            }
            Event::Named(id, about) => {
                if let Some(tab) = self.youtube.numbered(id) {
                    tab.video = about;
                }
            }
            Event::Progress(id, part) => {
                if let Some(tab) = self.youtube.numbered(id)
                    && let Stage::Fetching(now) = &mut tab.stage
                {
                    *now = part;
                }
            }
            Event::Fetched(id, result) => {
                let Some(tab) = self.youtube.numbered(id) else { return };
                match result {
                    Ok(source) => tab.take(source),
                    Err(why) => tab.stage = Stage::Failed(why),
                }
                if self.youtube.active == Some(id) {
                    self.load_tab();
                }
            }
            Event::Still(id, i, image) => {
                if let Some(tab) = self.youtube.numbered(id)
                    && let Some(slot) = tab.pictures.get_mut(i)
                {
                    *slot = jobs::thumb_to_pixels(&image);
                }
            }
            Event::Wave(id, wave) => {
                if let Some(tab) = self.youtube.numbered(id) {
                    tab.wave = wave;
                }
            }
            Event::Written(id, part) => {
                if let Some(now) = self.youtube.numbered(id).and_then(|t| t.importing.as_mut()) {
                    *now = part;
                }
            }
            Event::Cut(id, result) => self.cuts_written(id, result),
            Event::Frame(frame) => {
                self.youtube.frames = self.youtube.frames.wrapping_add(1);
                let _ = surface::push_shared_buffer(&self.youtube.surface, &frame.buffer, self.youtube.frames);
            }
        }
    }

    fn cuts_written(&mut self, id: u64, result: Result<Vec<PathBuf>, String>) {
        let Some(tab) = self.youtube.numbered(id) else { return };
        tab.importing = None;
        let paths = match result {
            Ok(paths) => paths,
            Err(why) => {
                self.push_toast(format!("Couldn't cut it: {why}"), true);
                return;
            }
        };
        let credit = tab.credit();
        // What is in the project needn't be brought in twice.
        tab.cuts.clear();
        tab.picked = None;
        for path in &paths {
            self.youtube.credits.insert(path.clone(), credit.clone());
        }
        self.show_tab(None);
        self.push_toast(if paths.len() == 1 { "Imported 1 part".to_string() } else { format!("Imported {} parts", paths.len()) }, false);
        self.add_files(&paths, Zone::Footage);
    }
}

/// A tab as it is once its video is here, for pictures of the app.
pub fn for_scene(id: u64, video: Found, sound_only: bool, cuts: &[(f64, f64)], picture: Option<&Pixels>) -> Cutter {
    let mut tab = Cutter::new(id, video, sound_only);
    let seconds = tab.video.seconds;
    tab.take(Source { files: Vec::new(), seconds, fps: 30, size: (1920, 1080), project: Arc::new(Project::default()) });
    tab.pictures = vec![picture.cloned(); if sound_only { 0 } else { PICTURES }];
    tab.wave = (0..(seconds * 20.0) as usize).map(|i| { let x = i as f32; (0.35 + 0.3 * (x * 0.11).sin() * (x * 0.017).cos() + 0.25 * (x * 1.7).sin().abs()).clamp(0.03, 1.0) }).collect();
    tab.cuts.clear();
    for (from, to) in cuts {
        tab.add(*from, *to);
    }
    tab
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes::SCENES;
    use crate::tests::test_runtime;
    use rune::{Key, KeyEvent, Mods, Runtime};

    fn at(name: &str) -> Runtime<AppState> {
        let scene = SCENES.iter().find(|(n, _)| *n == name).unwrap().1;
        let mut rt = test_runtime(scene);
        rt.frame(0.016);
        rt
    }

    fn press(rt: &mut Runtime<AppState>, key: Key) {
        rt.key(KeyEvent { key, mods: Mods::NONE });
        rt.frame(0.016);
    }

    fn parts(rt: &Runtime<AppState>) -> Vec<(f64, f64)> {
        rt.state.youtube.tab().unwrap().cuts.iter().map(|c| (c.from, c.to)).collect()
    }

    #[test]
    fn links_to_one_video_are_told_from_words_and_other_links() {
        for link in [
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://youtube.com/watch?list=PL1&v=aqz-KE-bpKQ&t=10s",
            "https://youtu.be/aqz-KE-bpKQ?si=abc",
            "youtube.com/shorts/aqz-KE-bpKQ",
            "https://m.youtube.com/live/aqz-KE-bpKQ?feature=share",
            "https://music.youtube.com/watch?v=aqz-KE-bpKQ",
        ] {
            assert_eq!(linked(link), Ok(Some("aqz-KE-bpKQ".into())), "{link}");
        }
        for words in ["big buck bunny", "lo-fi 24/7", "how to / why", "--exec rm"] {
            assert_eq!(linked(words), Ok(None), "{words}");
        }
        for other in ["https://example.com/watch?v=aqz-KE-bpKQ", "https://www.youtube.com/@blender", "https://youtu.be/../../etc", "https://evil.com/youtube.com/watch?v=aqz-KE-bpKQ"] {
            assert!(linked(other).is_err(), "{other}");
        }
    }

    #[test]
    fn what_the_helper_says_is_understood() {
        let line = r#"{"id":"aqz-KE-bpKQ","title":" Big  Buck ","channel":"Blender","duration":635}"#;
        assert_eq!(read_found(line), Some(Found { id: "aqz-KE-bpKQ".into(), title: "Big Buck".into(), channel: "Blender".into(), seconds: 635.0 }));
        // A channel, and a broadcast that is still on.
        assert_eq!(read_found(r#"{"id":"UCSMOQeBJ2RAnuFungnQOxLg","title":"Blender","duration":null}"#), None);
        assert_eq!(read_found(r#"{"id":"aqz-KE-bpKQ","title":"Live","duration":null}"#), None);
        assert_eq!(read_progress("512 1024 NA"), Some(0.5));
        assert_eq!(read_progress("512 NA 2048.0"), Some(0.25));
        assert_eq!(read_progress("NA NA NA"), None);
        assert_eq!(in_plain_words("WARNING: x\nERROR: [youtube] aaaaaaaaaaa: This video is unavailable"), "This video isn't available.");
        assert!(in_plain_words("ERROR: [youtube] aqz-KE-bpKQ: Something new").ends_with("Something new"));
        let sums = format!("{}  yt-dlp.exe\n{}  yt-dlp_macos\n", "A".repeat(64), "b".repeat(64));
        assert_eq!(published_sum(&sums, "yt-dlp_macos"), Some("b".repeat(64)));
        assert_eq!(published_sum(&sums, "yt-dlp"), None);
    }

    #[test]
    fn import_shows_the_window_and_escape_closes_it() {
        let mut rt = at("editing");
        rt.click("media-import-btn");
        assert!(rt.state.youtube.dialog);
        press(&mut rt, Key::Escape);
        assert!(!rt.state.youtube.dialog);
        // Not searched before the program for it is here, which takes a press of its own.
        let mut rt = at("import-first");
        rt.state.search_youtube();
        assert!(!rt.state.youtube.searching && rt.state.youtube.helper == Helper::Missing);
    }

    #[test]
    fn keys_mark_parts_and_leave_the_project_alone() {
        let mut rt = at("cutting");
        let before = rt.state.history.project().clone();
        // The picked part, 190 to 226, now starts where the playhead is.
        press(&mut rt, Key::Text("i".into()));
        assert_eq!(parts(&rt)[1], (205.0, 226.0));
        rt.state.seek_cutter(300.0);
        press(&mut rt, Key::Text("o".into()));
        assert_eq!(parts(&rt)[1], (205.0, 300.0));
        press(&mut rt, Key::Backspace);
        assert_eq!(parts(&rt), [(42.0, 78.5), (402.0, 440.0)]);
        // With none picked, the end is marked first as well as the start.
        press(&mut rt, Key::Text("o".into()));
        assert_eq!(parts(&rt)[1], (290.0, 300.0));
        for key in ["b", "q", "w"] {
            press(&mut rt, Key::Text(key.into()));
        }
        press(&mut rt, Key::Command('z'));
        assert_eq!(*rt.state.history.project(), before);
    }

    #[test]
    fn a_part_never_turns_inside_out_or_leaves_the_video() {
        let mut rt = at("cutting");
        let tab = rt.state.youtube.tab_mut().unwrap();
        let id = tab.picked.unwrap();
        tab.pull(id, true, 900.0);
        tab.pull(id, false, -5.0);
        tab.pull(id, false, 9000.0);
        let cut = tab.cuts.iter().find(|c| c.id == id).unwrap().clone();
        assert!(cut.from < cut.to && cut.to == 614.0, "{cut:?}");
        // Marking a start past the end takes the part along.
        tab.playhead = 614.0;
        tab.mark(true);
        assert!(tab.cuts.iter().all(|c| c.from >= 0.0 && c.to <= 614.0 && c.to - c.from >= SHORTEST - 1e-9));
        for factor in [8.0, 8.0, 8.0, 8.0, 0.01, 0.01] {
            tab.zoom(factor, 0.9);
            assert!(tab.view.0 >= 0.0 && tab.view.0 + tab.view.1 <= 614.0 + 1e-6 && tab.view.1 >= 2.0, "{:?}", tab.view);
        }
        assert_eq!(tab.view, (0.0, 614.0));
    }

    #[test]
    fn dragging_an_edge_changes_the_part() {
        let mut rt = at("cutting");
        rt.frame(0.016);
        let id = rt.state.youtube.tab().unwrap().picked.unwrap();
        let (x, y) = crate::tests::centre(crate::tests::rect_of(&rt, &format!("cut-to-{id}")));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(x + 50.0, y);
        rt.pointer_up(x + 50.0, y);
        rt.frame(0.016);
        let tab = rt.state.youtube.tab().unwrap();
        let moved = tab.cuts[1].to - 226.0;
        let wanted = 50.0 / f64::from(tab.strip_w) * 614.0;
        assert!((moved - wanted).abs() < 1.5, "{moved} instead of {wanted}");
        assert!((tab.playhead - tab.cuts[1].to).abs() < 0.1, "the picture is the one at the edge");
    }

    #[test]
    fn tabs_lead_back_to_the_project_and_close() {
        let mut rt = at("cutting");
        rt.click("tab-project");
        assert!(rt.state.youtube.active.is_none());
        rt.click("tab-1");
        assert_eq!(rt.state.youtube.active, Some(1));
        rt.click("tab-close-1");
        assert!(rt.state.youtube.tabs.is_empty() && rt.state.youtube.active.is_none());
        // Another project has nothing to do with these.
        let mut rt = at("cutting");
        rt.state.new_project();
        assert!(rt.state.youtube.tabs.is_empty());
    }

    #[test]
    fn what_no_part_covers_is_dimmed() {
        use crate::views::cutter::{clock, gaps};
        let cut = |from, to| Cut { id: 0, from, to };
        assert_eq!(gaps(&[], 0.0, 10.0), [(0.0, 10.0)]);
        assert_eq!(gaps(&[cut(6.0, 8.0), cut(1.0, 3.0), cut(2.0, 4.0)], 0.0, 10.0), [(0.0, 1.0), (4.0, 6.0), (8.0, 10.0)]);
        assert_eq!(gaps(&[cut(0.0, 20.0)], 5.0, 10.0), []);
        assert_eq!((clock(62.46), clock(3725.0)), ("1:02.5".into(), "1:02:05.0".into()));
    }

    /// All the way: the helper, a search, a film anyone may use, two parts of it, and the files.
    #[test]
    #[ignore = "goes to YouTube"]
    fn live_parts_of_a_video_become_files_in_the_project() {
        fn wait(rt: &mut Runtime<AppState>, what: &str, done: impl Fn(&AppState) -> bool) {
            let began = std::time::Instant::now();
            while !done(&rt.state) {
                assert!(began.elapsed() < Duration::from_secs(100), "{what}: {:?}", rt.state.youtube.problem);
                if let Some(Stage::Failed(why)) = rt.state.youtube.tab().map(|t| &t.stage) {
                    panic!("{what}: {why}");
                }
                std::thread::sleep(Duration::from_millis(30));
                rt.frame(began.elapsed().as_secs_f64());
            }
            println!("{what}: {:.1} s", began.elapsed().as_secs_f64());
        }
        for sound_only in [false, true] {
            let mut rt = test_runtime(|s| s.open_empty_window = true);
            rt.frame(0.016);
            rt.state.youtube.dialog = true;
            rt.state.youtube.sound_only = sound_only;
            rt.state.get_youtube_helper();
            wait(&mut rt, "helper", |s| s.youtube.helper == Helper::Ready);
            rt.state.youtube.search = TextEdit::new("blender open movie spring");
            rt.state.search_youtube();
            wait(&mut rt, "search", |s| !s.youtube.searching && !s.youtube.found.is_empty());
            wait(&mut rt, "pictures", |s| !s.youtube.pictures.is_empty());
            rt.state.youtube.search = TextEdit::new("https://youtu.be/YE7VzlLtp-4");
            rt.state.search_youtube();
            wait(&mut rt, "download", |s| matches!(s.youtube.tab().unwrap().stage, Stage::Ready(_)));
            let tab = rt.state.youtube.tab_mut().unwrap();
            assert!((tab.seconds() - 596.5).abs() < 1.0, "{} s long", tab.seconds());
            assert_eq!(tab.video.title, "Big Buck Bunny");
            tab.cuts.clear();
            tab.add(60.0, 63.0);
            tab.add(300.0, 302.5);
            wait(&mut rt, "waveform", |s| !s.youtube.tab().unwrap().wave.is_empty());
            rt.state.seek_cutter(120.0);
            rt.state.play_cutter();
            wait(&mut rt, "playing", |s| s.youtube.tab().unwrap().playhead > 121.0);
            rt.state.pause_cutter();
            rt.state.import_cuts();
            wait(&mut rt, "cutting", |s| s.history.project().assets.len() == 2);
            let p = rt.state.history.project();
            for (asset, seconds) in p.assets.iter().zip([3.0, 2.5]) {
                assert!((asset.duration - seconds).abs() < 0.1, "{asset:?}");
                assert!(asset.has_audio && asset.path.is_file());
                assert_eq!(asset.kind, if sound_only { AssetKind::Audio } else { AssetKind::Video });
                assert!(asset.credit.as_deref().is_some_and(|c| c.contains("Blender") && c.contains("YE7VzlLtp-4")), "{:?}", asset.credit);
                println!("{} {}x{} {}", asset.path.display(), asset.width, asset.height, asset.fps);
            }
            rt.state.close_tabs();
        }
    }
}
