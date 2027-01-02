//! The media library: one place with every file the person's projects use and everything
//! Genshorts downloaded or made.
//!
//! **Folders are labels.** Sorting files into folders and renaming files or folders only updates
//! `library.json` in the app's support folder; it never moves or renames any file on disk, because
//! projects point to files by path.

use crate::jobs::{self, JobEvent, JobSender, ToolRequest, Zone, panic_message};
use crate::state::AppState;
use crate::toolhost;
use genshorts_agent::{ToolContent, ToolReply};
use genshorts_core::AssetKind;
use genshorts_media::ThumbImage;
use rune::{Pixels, TextEdit};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::SystemTime;

const MAX_UNDO: usize = 50;
const MAX_PICTURES: usize = 200;
const MAX_IN_FLIGHT_PICTURES: usize = 3;
const THUMB_PX: u32 = 240;
const MAX_LIST_REPLY: usize = 150;
const MAX_VIEW_IDS: usize = 8;

/// Card grid geometry, shared between view layout and lazy thumbnail windowing.
pub const CARD_W: f32 = 188.0;
pub const CARD_GAP: f32 = 14.0;
pub const CARD_IMG_H: f32 = 122.0;
pub const CARD_BODY_H: f32 = 52.0;
pub const CARD_ROW_H: f32 = CARD_IMG_H + CARD_BODY_H + CARD_GAP;
pub const GRID_VIRTUAL_THRESHOLD: usize = 120;

/// Where a file came from, decided by the folder it lives in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    YouTube,
    Sound,
    Graphic,
    Footage,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::YouTube => "youtube",
            Self::Sound => "sound",
            Self::Graphic => "graphic",
            Self::Footage => "footage",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube",
            Self::Sound => "Sound",
            Self::Graphic => "Graphic",
            Self::Footage => "Footage",
        }
    }
}

/// One media file shown in the library.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Stable id: first 10 lowercase hex characters of SHA-256 of the full path.
    pub id: String,
    pub path: PathBuf,
    /// Custom name given in the library, or the file's stem.
    pub name: String,
    pub kind: AssetKind,
    pub origin: Origin,
    pub folder: Option<String>,
    pub size: u64,
    pub modified: SystemTime,
    pub seconds: Option<f64>,
    /// Names of projects referencing this file.
    pub used_in: Vec<String>,
    pub credit: Option<String>,
}

impl Item {
    /// True when Genshorts downloaded or made this file rather than the person bringing it in.
    pub fn ours(&self) -> bool {
        self.origin != Origin::Footage
    }
}

/// Per-file label overrides stored in `library.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    pub folder: Option<String>,
    pub name: Option<String>,
}

/// Saved library organization. Sorting and renaming never touch files on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Marks {
    pub folders: Vec<String>,
    pub items: BTreeMap<PathBuf, Mark>,
    pub added: Vec<PathBuf>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Show {
    #[default]
    All,
    Videos,
    Pictures,
    Sounds,
    Unused,
}

impl Show {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Videos => "Videos",
            Self::Pictures => "Pictures",
            Self::Sounds => "Sounds",
            Self::Unused => "Not used",
        }
    }
}

/// What the small naming dialog is currently creating or renaming.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Naming {
    NewFolder,
    /// A new one that these files go into at once.
    NewFolderFor(Vec<String>),
    RenameFolder(String),
    RenameItem(String),
}

/// Pending delete confirmation. Dropping it while `reply` is still set answers the AI so it
/// never waits forever.
pub struct Deleting {
    pub ids: Vec<String>,
    pub reply: Option<Sender<ToolReply>>,
}

impl Drop for Deleting {
    fn drop(&mut self) {
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(ToolReply::text("Cancelled — nothing was moved to the Trash."));
        }
    }
}

/// Summary shown inside the delete confirmation dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeleteSummary {
    pub count: usize,
    pub names: Vec<String>,
    pub extra: usize,
    pub used_count: usize,
    pub used_projects: Vec<String>,
    pub originals_count: usize,
}

/// Messages delivered from library background threads.
pub enum Event {
    MarksLoaded(Marks),
    /// The media in what was dropped or picked.
    Found(Vec<PathBuf>),
    Scanned {
        run: u64,
        items: Vec<Item>,
    },
    Picture {
        id: String,
        modified: SystemTime,
        image: Option<ThumbImage>,
    },
    Trashed {
        trashed: Vec<String>,
        failed: Vec<String>,
        reply: Option<Sender<ToolReply>>,
    },
}

pub struct Library {
    pub items: Vec<Item>,
    pub marks: Marks,
    /// Previous `Marks` states for undo (newest at the end, capped at 50).
    pub before: Vec<Marks>,
    pub loaded: bool,
    pub marks_loaded: bool,
    pub scanning: bool,
    pub search: TextEdit,
    pub shown: Show,
    /// Selected folder label; `None` shows all folders.
    pub folder: Option<String>,
    pub chosen: BTreeSet<String>,
    /// Thumbnail cache keyed by item id, paired with the file's modified time.
    pub pictures: HashMap<String, (SystemTime, Pixels)>,
    picture_order: VecDeque<String>,
    pending_pictures: HashSet<String>,
    pub deleting: Option<Deleting>,
    pub naming: Option<(Naming, TextEdit)>,
    pub move_menu_open: bool,
    /// Choosing which open project the chosen files go into.
    pub use_menu_open: bool,
    pub scroll_y: f32,
    pub viewport_h: f32,
    pub grid_w: f32,
    pub scan_run: u64,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            marks: Marks::default(),
            before: Vec::new(),
            loaded: false,
            marks_loaded: false,
            scanning: false,
            search: TextEdit::new(""),
            shown: Show::All,
            folder: None,
            chosen: BTreeSet::new(),
            pictures: HashMap::new(),
            picture_order: VecDeque::new(),
            pending_pictures: HashSet::new(),
            deleting: None,
            naming: None,
            move_menu_open: false,
            use_menu_open: false,
            scroll_y: 0.0,
            viewport_h: 640.0,
            grid_w: 840.0,
            scan_run: 0,
        }
    }
}

impl Library {
    /// Items matching the current rail filter, folder filter, and search box.
    pub fn filtered_indices(&self) -> Vec<usize> {
        let query = self.search.text.trim().to_lowercase();
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                let kind_ok = match self.shown {
                    Show::All => true,
                    Show::Videos => item.kind == AssetKind::Video,
                    Show::Pictures => item.kind == AssetKind::Image,
                    Show::Sounds => item.kind == AssetKind::Audio,
                    Show::Unused => item.used_in.is_empty(),
                };
                if !kind_ok {
                    return false;
                }
                if let Some(folder) = &self.folder
                    && item.folder.as_deref() != Some(folder.as_str())
                {
                    return false;
                }
                if !query.is_empty() {
                    let file_name = item.path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
                    let folder_name = item.folder.as_deref().unwrap_or("").to_lowercase();
                    let hit = item.name.to_lowercase().contains(&query)
                        || file_name.contains(&query)
                        || folder_name.contains(&query)
                        || item.origin.label().to_lowercase().contains(&query)
                        || item.used_in.iter().any(|p| p.to_lowercase().contains(&query));
                    if !hit {
                        return false;
                    }
                }
                true
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn count_for(&self, show: Show) -> usize {
        self.items
            .iter()
            .filter(|item| match show {
                Show::All => true,
                Show::Videos => item.kind == AssetKind::Video,
                Show::Pictures => item.kind == AssetKind::Image,
                Show::Sounds => item.kind == AssetKind::Audio,
                Show::Unused => item.used_in.is_empty(),
            })
            .count()
    }

    pub fn folder_count(&self, folder: &str) -> usize {
        self.items.iter().filter(|i| i.folder.as_deref() == Some(folder)).count()
    }

    pub fn item_by_id(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    pub fn delete_summary(&self) -> Option<DeleteSummary> {
        let deleting = self.deleting.as_ref()?;
        let items: Vec<&Item> = deleting.ids.iter().filter_map(|id| self.item_by_id(id)).collect();
        let count = items.len();
        if count == 0 {
            return None;
        }
        let names: Vec<String> = items.iter().take(6).map(|i| i.name.clone()).collect();
        let extra = count.saturating_sub(names.len());
        let mut used_count = 0usize;
        let mut projects = BTreeSet::new();
        let mut originals_count = 0usize;
        for item in items {
            if !item.used_in.is_empty() {
                used_count += 1;
                for name in &item.used_in {
                    projects.insert(name.clone());
                }
            }
            if !item.ours() {
                originals_count += 1;
            }
        }
        Some(DeleteSummary {
            count,
            names,
            extra,
            used_count,
            used_projects: projects.into_iter().collect(),
            originals_count,
        })
    }

    fn push_undo(&mut self) {
        self.before.push(self.marks.clone());
        if self.before.len() > MAX_UNDO {
            let overflow = self.before.len() - MAX_UNDO;
            self.before.drain(0..overflow);
        }
    }

    fn store_picture(&mut self, id: String, modified: SystemTime, px: Pixels) {
        if self.pictures.contains_key(&id) {
            self.picture_order.retain(|old| old != &id);
        }
        self.pictures.insert(id.clone(), (modified, px));
        self.picture_order.push_back(id);
        while self.picture_order.len() > MAX_PICTURES {
            if let Some(evicted) = self.picture_order.pop_front() {
                self.pictures.remove(&evicted);
            }
        }
    }

    fn apply_marks_to_items(&mut self) {
        for item in &mut self.items {
            let mark = self.marks.items.get(&item.path);
            item.folder = mark
                .and_then(|m| m.folder.as_deref())
                .map(str::trim)
                .filter(|f| !f.is_empty())
                .map(str::to_string);
            item.name = mark
                .and_then(|m| m.name.as_deref())
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| file_stem(&item.path));
        }
    }

    /// The visible row range and column count when virtualizing a large grid.
    pub fn visible_window(&self, total: usize) -> (usize, usize, usize, f32) {
        let cols = (((self.grid_w + CARD_GAP) / (CARD_W + CARD_GAP)).floor() as usize).max(1);
        let rows = total.div_ceil(cols);
        let total_h = if rows == 0 { 0.0 } else { rows as f32 * CARD_ROW_H };
        if total <= GRID_VIRTUAL_THRESHOLD {
            return (0, total, cols, total_h);
        }
        let overscan = 2.0 * CARD_ROW_H;
        let top = (self.scroll_y - overscan).max(0.0);
        let bottom = self.scroll_y + self.viewport_h.max(400.0) + overscan;
        let first_row = (top / CARD_ROW_H).floor() as usize;
        let last_row = ((bottom / CARD_ROW_H).ceil() as usize).min(rows);
        let start = (first_row * cols).min(total);
        let end = (last_row * cols).min(total);
        (start, end, cols, total_h)
    }
}

/// Stable 10-hex id derived from the normalized full path.
pub fn item_id(path: &Path) -> String {
    let normalized = normalize_path(path);
    let text = normalized.to_string_lossy();
    let key = if cfg!(windows) { text.to_lowercase() } else { text.into_owned() };
    let hex = rune_sha::hex_lower(&rune_sha::sha256(key.as_bytes()));
    hex[..10].to_string()
}

pub fn marks_path() -> PathBuf {
    crate::os::support_dir().join("library.json")
}

pub fn load_marks_from(path: &Path) -> Marks {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Marks>(&bytes).ok())
        .unwrap_or_default()
}

/// *Blocking.* The media files among `paths` and directly inside the folders there.
fn media_in(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for path in paths {
        if path.is_dir() {
            let mut inside: Vec<PathBuf> = std::fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path()).collect();
            inside.sort();
            inside.retain(|p| {
                let hidden = p.file_name().unwrap_or_default().to_string_lossy().starts_with('.');
                !hidden && !p.is_symlink() && p.is_file() && kind_from_ext(p).is_some()
            });
            found.extend(inside.iter().map(|p| normalize_path(p)));
        } else if path.is_file() && kind_from_ext(path).is_some() {
            found.push(normalize_path(path));
        }
    }
    let mut seen = HashSet::new();
    found.retain(|p| seen.insert(p.clone()));
    found
}

fn find_mark<'a>(marks: &'a Marks, path: &Path) -> Option<&'a Mark> {
    marks.items.get(path).or_else(|| {
        let norm = normalize_path(path);
        marks.items.get(&norm)
    })
}

fn normalize_path(path: &Path) -> PathBuf {
    crate::os::full_path(path).unwrap_or_else(|_| path.to_path_buf())
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .or_else(|| path.file_name())
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn kind_from_ext(path: &Path) -> Option<AssetKind> {
    let ext = jobs::ending(path);
    if jobs::is_sound(&ext) {
        Some(AssetKind::Audio)
    } else if matches!(ext.as_str(), "mp4" | "mov" | "m4v") {
        Some(AssetKind::Video)
    } else if jobs::is_picture(&ext) {
        Some(AssetKind::Image)
    } else {
        None
    }
}

fn origin_for(path: &Path, roots: &[PathBuf]) -> Origin {
    for root in roots {
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        let Some(first) = rel.components().next() else {
            continue;
        };
        let name = first.as_os_str().to_string_lossy().to_ascii_lowercase();
        match name.as_str() {
            "youtube" => return Origin::YouTube,
            "sounds" => return Origin::Sound,
            "graphics" => return Origin::Graphic,
            _ => {}
        }
    }
    Origin::Footage
}

fn collect_scene_parts(value: &Value, scene_dir: &Path, out: &mut HashSet<PathBuf>) {
    match value {
        Value::Array(items) => {
            for item in items {
                collect_scene_parts(item, scene_dir, out);
            }
        }
        Value::Object(map) => {
            if let Some(pic) = map.get("picture").and_then(Value::as_str)
                && !pic.trim().is_empty()
            {
                let p = Path::new(pic);
                let joined = if p.is_absolute() { p.to_path_buf() } else { scene_dir.join(p) };
                out.insert(normalize_path(&joined));
            }
            if let Some(pics) = map.get("pictures").and_then(Value::as_array) {
                for entry in pics {
                    if let Some(file) = entry.get("file").and_then(Value::as_str)
                        && !file.trim().is_empty()
                    {
                        let p = Path::new(file);
                        let joined = if p.is_absolute() { p.to_path_buf() } else { scene_dir.join(p) };
                        out.insert(normalize_path(&joined));
                    }
                }
            }
            for v in map.values() {
                collect_scene_parts(v, scene_dir, out);
            }
        }
        _ => {}
    }
}

fn walk_media_dir(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 2 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with('.') || path.is_symlink() {
            continue;
        }
        if path.is_dir() {
            if depth < 2 {
                walk_media_dir(&path, depth + 1, out);
            }
        } else if kind_from_ext(&path).is_some() {
            out.push(path);
        }
    }
}

#[derive(Default)]
struct ScannedEntry {
    kind: Option<AssetKind>,
    seconds: Option<f64>,
    credit: Option<String>,
    used_in: BTreeSet<String>,
}

/// Scans `project_paths`, Genshorts' `roots` (with their `Graphics`, `Sounds`, `YouTube`
/// subfolders), and `marks.added`. Deduplicates by full path, skips missing files and embedded
/// scene/map pictures, and returns items newest first.
pub(crate) fn scan_in(marks: &Marks, roots: &[PathBuf], project_paths: &[PathBuf]) -> Vec<Item> {
    let mut entries: BTreeMap<PathBuf, ScannedEntry> = BTreeMap::new();
    let mut origin_roots: Vec<PathBuf> = roots.iter().map(|r| normalize_path(r)).collect();

    // 1. Project assets
    for project_path in project_paths {
        let Ok(project) = crate::cli::load_project_resolved(project_path) else {
            continue;
        };
        if let Some(parent) = project_path.parent() {
            let norm_parent = normalize_path(parent);
            if !origin_roots.contains(&norm_parent) {
                origin_roots.push(norm_parent);
            }
        }
        for asset in &project.assets {
            let norm = normalize_path(&asset.path);
            let entry = entries.entry(norm).or_default();
            entry.kind = Some(asset.kind);
            if asset.kind != AssetKind::Image && asset.duration > 0.0 {
                entry.seconds = Some(asset.duration);
            }
            if entry.credit.is_none() && asset.credit.is_some() {
                entry.credit = asset.credit.clone();
            }
            if !project.name.trim().is_empty() {
                entry.used_in.insert(project.name.clone());
            }
        }
    }

    // 2. Genshorts' own folders and their Graphics / Sounds / YouTube subfolders
    let mut found_files = Vec::new();
    for root in roots {
        if let Ok(read) = std::fs::read_dir(root) {
            for ent in read.flatten() {
                let p = ent.path();
                let name = p.file_name().unwrap_or_default().to_string_lossy();
                if name.starts_with('.') || p.is_symlink() {
                    continue;
                }
                if p.is_file() && kind_from_ext(&p).is_some() {
                    found_files.push(p);
                }
            }
        }
        for sub in ["Graphics", "Sounds", "YouTube"] {
            walk_media_dir(&root.join(sub), 0, &mut found_files);
        }
    }
    for path in &marks.added {
        if kind_from_ext(path).is_some() {
            found_files.push(path.clone());
        }
    }
    for raw in found_files {
        let norm = normalize_path(&raw);
        let ext_kind = kind_from_ext(&norm);
        let entry = entries.entry(norm).or_insert_with(|| ScannedEntry {
            kind: ext_kind,
            ..Default::default()
        });
        if entry.kind.is_none() {
            entry.kind = ext_kind;
        }
    }

    // 3. Identify pictures that belong to a .scene3d or .geomap beside them.
    let mut hidden_parts: HashSet<PathBuf> = HashSet::new();
    for path in entries.keys() {
        let ext = jobs::ending(path);
        if matches!(ext.as_str(), "scene3d" | "geomap")
            && let Some(dir) = path.parent()
            && let Ok(bytes) = std::fs::read(path)
            && let Ok(json) = serde_json::from_slice::<Value>(&bytes)
        {
            collect_scene_parts(&json, dir, &mut hidden_parts);
        }
    }

    // 4. Build items for existing, non-part files.
    let mut items = Vec::with_capacity(entries.len());
    for (norm_path, entry) in entries {
        if hidden_parts.contains(&norm_path) {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&norm_path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Some(kind) = entry.kind.or_else(|| kind_from_ext(&norm_path)) else {
            continue;
        };
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let mark = find_mark(marks, &norm_path);
        let folder = mark
            .and_then(|m| m.folder.as_deref())
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .map(str::to_string);
        let name = mark
            .and_then(|m| m.name.as_deref())
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| file_stem(&norm_path));
        items.push(Item {
            id: item_id(&norm_path),
            origin: origin_for(&norm_path, &origin_roots),
            path: norm_path,
            name,
            kind,
            folder,
            size: meta.len(),
            modified,
            seconds: entry.seconds,
            used_in: entry.used_in.into_iter().collect(),
            credit: entry.credit,
        });
    }

    // 5. Newest first.
    items.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    items
}

fn default_roots() -> Vec<PathBuf> {
    vec![
        jobs::projects_dir(),
        crate::os::videos_dir().join(crate::os::OLD_APP),
        crate::os::support_dir(),
    ]
}

fn trash_paths_impl(paths: &[PathBuf]) -> (Vec<PathBuf>, Vec<(PathBuf, String)>) {
    let mut trashed = Vec::new();
    let mut failed = Vec::new();
    for path in paths {
        #[cfg(test)]
        let res: Result<(), String> = (|| {
            let trash_dir = crate::os::support_dir().join("test-trash");
            std::fs::create_dir_all(&trash_dir).map_err(|e| e.to_string())?;
            let fname = path.file_name().unwrap_or_default().to_string_lossy();
            let mut dest = trash_dir.join(fname.as_ref());
            let mut n = 2usize;
            while dest.exists() {
                dest = trash_dir.join(format!("{n}-{fname}"));
                n += 1;
            }
            if std::fs::rename(path, &dest).is_err() {
                std::fs::copy(path, &dest).map_err(|e| e.to_string())?;
                std::fs::remove_file(path).map_err(|e| e.to_string())?;
            }
            Ok(())
        })();
        #[cfg(not(test))]
        let res: Result<(), String> = rune::trash_paths([path]).map_err(|e| e.to_string());
        match res {
            Ok(()) => trashed.push(path.clone()),
            Err(why) => failed.push((path.clone(), why)),
        }
    }
    (trashed, failed)
}

fn spawn_load_marks(sender: JobSender) {
    jobs::spawn_guarded(sender, "Loading media library", |s| {
        let marks = load_marks_from(&marks_path());
        s.send(JobEvent::Library(Event::MarksLoaded(marks)));
    });
}

fn spawn_scan(sender: JobSender, run: u64, marks: Marks) {
    jobs::spawn_guarded(sender, "Scanning media library", move |s| {
        let roots = default_roots();
        let project_paths = jobs::list_project_paths();
        let items = scan_in(&marks, &roots, &project_paths);
        s.send(JobEvent::Library(Event::Scanned { run, items }));
    });
}

fn spawn_save_marks(sender: JobSender, marks: Marks) {
    jobs::spawn_write(sender, "Saving media library", marks_path(), move |s, path| {
        let saved = serde_json::to_vec_pretty(&marks)
            .map_err(std::io::Error::other)
            .and_then(|json| jobs::write_whole(path, &json));
        if let Err(e) = saved {
            s.send(JobEvent::Toast {
                message: format!("Couldn't save media library labels: {e}"),
                error: true,
            });
        }
    });
}

fn ensure_folder_listed(marks: &mut Marks, name: &str) {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return;
    }
    if !marks.folders.iter().any(|f| f.eq_ignore_ascii_case(trimmed)) {
        marks.folders.push(trimmed.to_string());
    }
}

fn find_folder_exact<'a>(marks: &'a Marks, name: &str) -> Option<&'a str> {
    marks.folders.iter().find(|f| f.eq_ignore_ascii_case(name.trim())).map(String::as_str)
}

/// `path` is an item's, which is always the full one.
fn set_item_folder(marks: &mut Marks, path: &Path, folder: Option<&str>) {
    let key = path.to_path_buf();
    let clean = folder.map(str::trim).filter(|f| !f.is_empty()).map(str::to_string);
    let resolved = clean.map(|f| {
        ensure_folder_listed(marks, &f);
        find_folder_exact(marks, &f).map(str::to_string).unwrap_or(f)
    });
    let entry = marks.items.entry(key.clone()).or_default();
    entry.folder = resolved;
    if entry.folder.is_none() && entry.name.is_none() {
        marks.items.remove(&key);
    }
}

fn set_item_name(marks: &mut Marks, path: &Path, name: &str) {
    let key = path.to_path_buf();
    let clean = name.trim();
    let stem = file_stem(path);
    let entry = marks.items.entry(key.clone()).or_default();
    entry.name = if clean.is_empty() || clean == stem { None } else { Some(clean.to_string()) };
    if entry.folder.is_none() && entry.name.is_none() {
        marks.items.remove(&key);
    }
}

fn rename_folder_in(marks: &mut Marks, old: &str, new: &str) -> Option<String> {
    let old_t = old.trim();
    let new_t = new.trim();
    if old_t.is_empty() || new_t.is_empty() || old_t == new_t {
        return None;
    }
    let mut changed = false;
    for f in &mut marks.folders {
        if f.eq_ignore_ascii_case(old_t) {
            *f = new_t.to_string();
            changed = true;
        }
    }
    // Dedupe folders case-insensitively while preserving order.
    let mut seen = HashSet::new();
    marks.folders.retain(|f| seen.insert(f.to_lowercase()));
    for mark in marks.items.values_mut() {
        if let Some(f) = mark.folder.as_deref()
            && f.eq_ignore_ascii_case(old_t)
        {
            mark.folder = Some(new_t.to_string());
            changed = true;
        }
    }
    changed.then(|| new_t.to_string())
}

fn remove_folder_in(marks: &mut Marks, name: &str) -> bool {
    let target = name.trim();
    if target.is_empty() {
        return false;
    }
    let before = marks.folders.len();
    marks.folders.retain(|f| !f.eq_ignore_ascii_case(target));
    let mut changed = marks.folders.len() != before;
    for mark in marks.items.values_mut() {
        if let Some(f) = mark.folder.as_deref()
            && f.eq_ignore_ascii_case(target)
        {
            mark.folder = None;
            changed = true;
        }
    }
    marks.items.retain(|_, m| m.folder.is_some() || m.name.is_some());
    changed
}

impl AppState {
    pub fn open_library(&mut self) {
        self.show_library_desk();
        self.refresh_library();
    }

    pub fn refresh_library(&mut self) {
        let Some(sender) = self.jobs_sender() else {
            return;
        };
        if !self.library.marks_loaded {
            spawn_load_marks(sender);
            self.library.scanning = true;
            return;
        }
        self.library.scan_run += 1;
        self.library.scanning = true;
        spawn_scan(sender, self.library.scan_run, self.library.marks.clone());
    }

    pub fn library_event(&mut self, event: Event) {
        match event {
            Event::MarksLoaded(marks) => {
                self.library.marks = marks;
                self.library.marks_loaded = true;
                self.refresh_library();
            }
            Event::Found(paths) => self.library_found(paths),
            Event::Scanned { run, items } => {
                if run != self.library.scan_run {
                    return;
                }
                self.library.items = items;
                self.library.loaded = true;
                self.library.scanning = false;
                let live_ids: HashSet<&str> = self.library.items.iter().map(|i| i.id.as_str()).collect();
                self.library.chosen.retain(|id| live_ids.contains(id.as_str()));
                self.library.pictures.retain(|id, _| live_ids.contains(id.as_str()));
                self.library.picture_order.retain(|id| live_ids.contains(id.as_str()));
                self.library_request_visible_pictures();
            }
            Event::Picture { id, modified, image } => {
                self.library.pending_pictures.remove(&id);
                if let Some(img) = image
                    && let Some(px) = jobs::thumb_to_pixels(&img)
                {
                    self.library.store_picture(id, modified, px);
                }
                self.library_request_visible_pictures();
            }
            Event::Trashed { trashed, failed, reply } => {
                let ok_count = trashed.len();
                let fail_count = failed.len();
                if ok_count > 0 && fail_count == 0 {
                    let word = if ok_count == 1 { "file" } else { "files" };
                    self.push_toast(format!("Moved {ok_count} {word} to the {}", crate::os::TRASH), false);
                } else if ok_count > 0 {
                    self.push_toast(
                        format!("Moved {ok_count} to the {}; couldn't move {fail_count}", crate::os::TRASH),
                        true,
                    );
                } else if fail_count > 0 {
                    let word = if fail_count == 1 { "file" } else { "files" };
                    self.push_toast(format!("Couldn't move {fail_count} {word} to the {}", crate::os::TRASH), true);
                }
                if let Some(tx) = reply {
                    let mut parts = Vec::new();
                    if ok_count > 0 {
                        parts.push(format!("Moved to the {}: {}.", crate::os::TRASH, trashed.join(", ")));
                    }
                    if fail_count > 0 {
                        parts.push(format!("Couldn't move: {}.", failed.join(", ")));
                    }
                    if parts.is_empty() {
                        parts.push("Nothing was deleted.".into());
                    }
                    let _ = tx.send(ToolReply {
                        content: vec![ToolContent::Text(parts.join(" "))],
                        is_error: ok_count == 0 && fail_count > 0,
                    });
                }
                self.refresh_library();
            }
        }
    }

    /// Starts lazy thumbnail loads for visible (and nearby) items, capped at 3 at once.
    pub fn library_request_visible_pictures(&mut self) {
        if self.scene_mode {
            return;
        }
        let Some(sender) = self.jobs_sender() else {
            return;
        };
        let filtered = self.library.filtered_indices();
        let (start, end, _, _) = self.library.visible_window(filtered.len());
        let mut to_load = Vec::new();
        let room = MAX_IN_FLIGHT_PICTURES.saturating_sub(self.library.pending_pictures.len());
        if room == 0 {
            return;
        }
        for idx in &filtered[start..end] {
            if to_load.len() >= room {
                break;
            }
            let item = &self.library.items[*idx];
            if item.kind == AssetKind::Audio {
                continue;
            }
            if self.library.pending_pictures.contains(&item.id) {
                continue;
            }
            if self.library.pictures.get(&item.id).is_some_and(|(at, _)| *at == item.modified) {
                continue;
            }
            to_load.push((item.id.clone(), item.path.clone(), item.kind, item.modified, item.seconds));
        }
        for (id, path, kind, modified, seconds) in to_load {
            self.library.pending_pictures.insert(id.clone());
            let s = sender.clone();
            jobs::spawn_guarded(s, "Loading library thumbnail", move |tx| {
                let image = if kind == AssetKind::Image {
                    genshorts_media::load_image(&path, THUMB_PX).ok()
                } else {
                    let at = seconds.map_or(0.5, |sec| (sec * 0.25).clamp(0.0, 2.0));
                    let mut got = None;
                    let _ = genshorts_media::thumbnails(&path, &[at], THUMB_PX, &mut |_, img| {
                        got = Some(img);
                        false
                    });
                    got
                };
                tx.send(JobEvent::Library(Event::Picture { id, modified, image }));
            });
        }
    }

    fn save_library_marks(&self) {
        // Before the saved ones are read, this would write over them.
        if self.keep_settings
            && self.library.marks_loaded
            && let Some(sender) = self.jobs_sender()
        {
            spawn_save_marks(sender, self.library.marks.clone());
        }
    }

    pub fn library_new_folder(&mut self, name: &str) {
        let trimmed = name.trim();
        if trimmed.is_empty() || self.library.marks.folders.iter().any(|f| f.eq_ignore_ascii_case(trimmed)) {
            return;
        }
        self.library.push_undo();
        self.library.marks.folders.push(trimmed.to_string());
        self.library.folder = Some(trimmed.to_string());
        self.save_library_marks();
    }

    pub fn library_sort(&mut self, ids: &[String], folder: Option<&str>) {
        let targets: Vec<PathBuf> = ids
            .iter()
            .filter_map(|id| self.library.item_by_id(id).map(|i| i.path.clone()))
            .collect();
        if targets.is_empty() {
            return;
        }
        self.library.push_undo();
        for path in targets {
            set_item_folder(&mut self.library.marks, &path, folder);
        }
        self.library.apply_marks_to_items();
        self.library.move_menu_open = false;
        self.save_library_marks();
    }

    pub fn library_rename(&mut self, id: &str, name: &str) {
        let Some(path) = self.library.item_by_id(id).map(|i| i.path.clone()) else {
            return;
        };
        self.library.push_undo();
        set_item_name(&mut self.library.marks, &path, name);
        self.library.apply_marks_to_items();
        self.save_library_marks();
    }

    pub fn library_rename_folder(&mut self, old: &str, new: &str) {
        let prev = self.library.marks.clone();
        if let Some(actual) = rename_folder_in(&mut self.library.marks, old, new) {
            self.library.before.push(prev);
            if self.library.before.len() > MAX_UNDO {
                let overflow = self.library.before.len() - MAX_UNDO;
                self.library.before.drain(0..overflow);
            }
            if self.library.folder.as_deref().is_some_and(|f| f.eq_ignore_ascii_case(old.trim())) {
                self.library.folder = Some(actual);
            }
            self.library.apply_marks_to_items();
            self.save_library_marks();
        }
    }

    pub fn library_remove_folder(&mut self, name: &str) {
        let prev = self.library.marks.clone();
        if remove_folder_in(&mut self.library.marks, name) {
            self.library.before.push(prev);
            if self.library.before.len() > MAX_UNDO {
                let overflow = self.library.before.len() - MAX_UNDO;
                self.library.before.drain(0..overflow);
            }
            if self.library.folder.as_deref().is_some_and(|f| f.eq_ignore_ascii_case(name.trim())) {
                self.library.folder = None;
            }
            self.library.apply_marks_to_items();
            self.save_library_marks();
        }
    }

    pub fn library_undo(&mut self) -> bool {
        let Some(prev) = self.library.before.pop() else {
            return false;
        };
        self.library.marks = prev;
        if let Some(folder) = &self.library.folder
            && !self.library.marks.folders.iter().any(|f| f.eq_ignore_ascii_case(folder))
        {
            self.library.folder = None;
        }
        self.library.apply_marks_to_items();
        self.save_library_marks();
        true
    }

    /// Remembers dropped files (and media directly inside dropped folders, one level deep).
    pub fn library_add(&mut self, paths: &[PathBuf]) {
        if !self.library.marks_loaded {
            self.push_toast("Still opening your library. Try again in a second.", false);
            return;
        }
        let Some(sender) = self.jobs_sender() else { return };
        let paths = paths.to_vec();
        jobs::spawn_guarded(sender, "Adding files", move |s| {
            s.send(JobEvent::Library(Event::Found(media_in(&paths))));
        });
    }

    fn library_found(&mut self, found: Vec<PathBuf>) {
        if found.is_empty() {
            self.push_toast("No videos, pictures or sounds in there", true);
            return;
        }
        let known: HashSet<PathBuf> = self.library.marks.added.iter().cloned().collect();
        let new: Vec<PathBuf> = found.into_iter().filter(|p| !known.contains(p)).collect();
        if !new.is_empty() {
            let word = if new.len() == 1 { "file" } else { "files" };
            self.push_toast(format!("Added {} {word} to Media library", new.len()), false);
            self.library.push_undo();
            self.library.marks.added.extend(new);
            self.save_library_marks();
        }
        self.refresh_library();
    }

    pub fn library_select(&mut self, id: &str, add: bool) {
        if add {
            if !self.library.chosen.insert(id.to_string()) {
                self.library.chosen.remove(id);
            }
        } else if self.library.chosen.len() == 1 && self.library.chosen.contains(id) {
            self.library.chosen.clear();
        } else {
            self.library.chosen.clear();
            self.library.chosen.insert(id.to_string());
        }
        self.library.move_menu_open = false;
    }

    /// Opens the delete confirmation dialog. Never deletes without confirmation.
    pub fn library_ask_delete(&mut self, ids: Vec<String>, reply: Option<Sender<ToolReply>>) {
        let mut unique = Vec::new();
        let mut unknown = Vec::new();
        let mut seen = HashSet::new();
        for id in ids {
            if !seen.insert(id.clone()) {
                continue;
            }
            if self.library.item_by_id(&id).is_some() {
                unique.push(id);
            } else {
                unknown.push(id);
            }
        }
        if !unknown.is_empty() {
            if let Some(tx) = reply {
                let _ = tx.send(ToolReply::error(format!("Unknown media id(s): {}", unknown.join(", "))));
            }
            return;
        }
        if unique.is_empty() {
            if let Some(tx) = reply {
                let _ = tx.send(ToolReply::error("No media ids provided."));
            }
            return;
        }
        if let Some(tx) = reply {
            // What the person is being asked now stays as it is: they may be about to press Delete.
            if self.library.deleting.is_some() {
                let _ = tx.send(ToolReply::error("The person is already being asked about deleting other files. Ask again once they have answered."));
                return;
            }
            self.library.deleting = Some(Deleting { ids: unique, reply: Some(tx) });
            self.note_done();
            if self.screen != crate::projects::Screen::Library {
                self.push_toast("The library assistant wants to delete files. Open Media library to answer.", false);
            }
            return;
        }
        self.library.deleting = Some(Deleting { ids: unique, reply: None });
    }

    /// The AI that asked isn't waiting for the answer any more.
    pub fn library_ai_left(&mut self) {
        if self.library.deleting.as_ref().is_some_and(|d| d.reply.is_some()) {
            self.library.deleting = None;
        }
    }

    pub fn library_delete_confirmed(&mut self) {
        let Some(mut deleting) = self.library.deleting.take() else {
            return;
        };
        let reply = deleting.reply.take();
        let targets: Vec<(String, PathBuf)> = deleting
            .ids
            .iter()
            .filter_map(|id| self.library.item_by_id(id).map(|i| (i.name.clone(), i.path.clone())))
            .collect();
        self.library.chosen.clear();
        let Some(sender) = self.jobs_sender() else {
            if let Some(tx) = reply {
                let _ = tx.send(ToolReply::error("Background jobs unavailable."));
            }
            return;
        };
        thread::spawn(move || {
            let paths: Vec<PathBuf> = targets.iter().map(|(_, p)| p.clone()).collect();
            let (trashed_paths, failed_paths) = trash_paths_impl(&paths);
            let name_of = |p: &Path| {
                targets
                    .iter()
                    .find(|(_, tp)| tp == p)
                    .map(|(n, _)| n.clone())
                    .unwrap_or_else(|| file_stem(p))
            };
            let trashed: Vec<String> = trashed_paths.iter().map(|p| name_of(p)).collect();
            let failed: Vec<String> = failed_paths.iter().map(|(p, _)| name_of(p)).collect();
            sender.send(JobEvent::Library(Event::Trashed { trashed, failed, reply }));
        });
    }

    pub fn library_delete_cancelled(&mut self) {
        let Some(mut deleting) = self.library.deleting.take() else {
            return;
        };
        if let Some(tx) = deleting.reply.take() {
            let _ = tx.send(ToolReply::text("The person said no — nothing was moved to the Trash."));
        }
    }

    pub fn library_finish_naming(&mut self) {
        let Some((what, edit)) = self.library.naming.take() else {
            return;
        };
        let value = edit.text.trim().to_string();
        if value.is_empty() && !matches!(what, Naming::RenameItem(_)) {
            return;
        }
        match what {
            Naming::NewFolder => self.library_new_folder(&value),
            Naming::NewFolderFor(ids) => self.library_sort(&ids, Some(&value)),
            Naming::RenameFolder(old) => self.library_rename_folder(&old, &value),
            Naming::RenameItem(id) => self.library_rename(&id, &value),
        }
    }

    /// Asks which open project the files go into, or makes one for them if none is open.
    pub fn use_in_project(&mut self, paths: &[PathBuf]) {
        if self.desk_order.is_empty() {
            self.use_in(None, paths);
        } else {
            self.library.use_menu_open = !self.library.use_menu_open;
            self.library.move_menu_open = false;
        }
    }

    /// Puts the files into that open project, or a new one, and shows it.
    pub fn use_in(&mut self, desk: Option<u64>, paths: &[PathBuf]) {
        self.library.use_menu_open = false;
        self.library.chosen.clear();
        match desk {
            Some(desk) => {
                self.show_desk(desk);
                self.show_tab(None);
            }
            None => self.new_project(),
        }
        self.add_files(paths, Zone::Footage);
    }
}

/// Dispatches the AI tools available on the Media library screen.
pub fn handle_library_tool(state: &mut AppState, req: ToolRequest) {
    let reply_tx = req.reply_tx;
    let args = req.arguments;
    if !state.library.loaded && req.name != "ask_user" {
        let _ = reply_tx.send(ToolReply::error("Still looking for the person's files. Try again in a few seconds."));
        return;
    }
    match req.name.as_str() {
        "list_media" => {
            let reply = tool_list_media(state, &args);
            let _ = reply_tx.send(reply);
        }
        "view_media" => tool_view_media(state, &args, reply_tx),
        "arrange_media" => {
            let reply = tool_arrange_media(state, &args);
            let _ = reply_tx.send(reply);
        }
        "delete_media" => {
            let ids = parse_id_list(&args, "ids");
            state.library_ask_delete(ids, Some(reply_tx));
        }
        "undo" => {
            let reply = if state.library_undo() {
                ToolReply::text("Undid the last media library change.")
            } else {
                ToolReply::error("Nothing to undo in the media library.")
            };
            let _ = reply_tx.send(reply);
        }
        "ask_user" => {
            let reply = toolhost::tool_ask_user(state, &args);
            let _ = reply_tx.send(reply);
        }
        other => {
            let _ = reply_tx.send(ToolReply::error(format!("Unknown library tool '{other}'")));
        }
    }
}

fn parse_id_list(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

pub fn tool_list_media(state: &AppState, args: &Value) -> ToolReply {
    let search = args.get("search").and_then(Value::as_str).map(|s| s.trim().to_lowercase()).unwrap_or_default();
    let kind_filter = args.get("kind").and_then(Value::as_str).map(|s| s.trim().to_lowercase());
    let folder_filter = args.get("folder").and_then(Value::as_str);
    let unused_only = args.get("unused").and_then(Value::as_bool).unwrap_or(false);
    let from = args.get("from").and_then(Value::as_u64).unwrap_or(0) as usize;
    let now = SystemTime::now();

    let folders: Vec<Value> = state
        .library
        .marks
        .folders
        .iter()
        .map(|name| json!({ "name": name, "count": state.library.folder_count(name) }))
        .collect();

    let matched: Vec<&Item> = state
        .library
        .items
        .iter()
        .filter(|item| {
            if let Some(k) = kind_filter.as_deref() {
                let want = match k {
                    "video" => Some(AssetKind::Video),
                    "picture" | "image" => Some(AssetKind::Image),
                    "sound" | "audio" => Some(AssetKind::Audio),
                    _ => None,
                };
                if let Some(w) = want
                    && item.kind != w
                {
                    return false;
                }
            }
            if let Some(f) = folder_filter {
                if f.is_empty() {
                    if item.folder.is_some() {
                        return false;
                    }
                } else if !item.folder.as_deref().is_some_and(|name| name.eq_ignore_ascii_case(f)) {
                    return false;
                }
            }
            if unused_only && !item.used_in.is_empty() {
                return false;
            }
            if !search.is_empty() {
                let file_name = item.path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
                let hit = item.name.to_lowercase().contains(&search)
                    || file_name.contains(&search)
                    || item.folder.as_deref().unwrap_or("").to_lowercase().contains(&search)
                    || item.origin.label().to_lowercase().contains(&search)
                    || item.used_in.iter().any(|p| p.to_lowercase().contains(&search));
                if !hit {
                    return false;
                }
            }
            true
        })
        .collect();

    let total = matched.len();
    let start = from.min(total);
    let end = (start + MAX_LIST_REPLY).min(total);

    let files: Vec<Value> = matched[start..end]
        .iter()
        .map(|item| {
            let file = item.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let kind = match item.kind {
                AssetKind::Video => "video",
                AssetKind::Image => "picture",
                AssetKind::Audio => "sound",
            };
            let mb = ((item.size as f64 / 1_048_576.0) * 100.0).round() / 100.0;
            let days_old = now.duration_since(item.modified).map_or(0, |d| d.as_secs() / 86_400);
            let mut entry = json!({
                "id": item.id,
                "name": item.name,
                "file": file,
                "kind": kind,
                "origin": item.origin.as_str(),
                "mb": mb,
                "days_old": days_old,
            });
            if let Some(folder) = &item.folder {
                entry["folder"] = json!(folder);
            }
            if let Some(seconds) = item.seconds {
                entry["seconds"] = json!((seconds * 10.0).round() / 10.0);
            }
            if !item.used_in.is_empty() {
                entry["used_in"] = json!(item.used_in);
            }
            entry
        })
        .collect();

    let mut out = json!({
        "folders": folders,
        "count": total,
        "files": files,
    });
    if end < total {
        out["next"] = json!(end);
    }
    ToolReply::text(out.to_string())
}

fn tool_view_media(state: &AppState, args: &Value, reply_tx: Sender<ToolReply>) {
    let ids: Vec<String> = parse_id_list(args, "ids").into_iter().take(MAX_VIEW_IDS).collect();
    if ids.is_empty() {
        let _ = reply_tx.send(ToolReply::error("Provide ids: [\"...\"] (up to 8)."));
        return;
    }
    let mut items = Vec::with_capacity(ids.len());
    let mut unknown = Vec::new();
    for id in ids {
        if let Some(item) = state.library.item_by_id(&id) {
            items.push(item.clone());
        } else {
            unknown.push(id);
        }
    }
    if !unknown.is_empty() {
        let _ = reply_tx.send(ToolReply::error(format!("Unknown media id(s): {}", unknown.join(", "))));
        return;
    }
    thread::spawn(move || {
        let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut content = Vec::new();
            for item in items {
                let kind_word = match item.kind {
                    AssetKind::Video => "video",
                    AssetKind::Image => "picture",
                    AssetKind::Audio => "sound",
                };
                if item.kind == AssetKind::Audio {
                    let dur = item.seconds.map(|s| format!(", {s:.1}s")).unwrap_or_default();
                    let used = if item.used_in.is_empty() {
                        "unused".into()
                    } else {
                        format!("used in {}", item.used_in.join(", "))
                    };
                    content.push(ToolContent::Text(format!(
                        "{} ({kind_word}{dur}, {}, {used}) — sound has no picture.",
                        item.name,
                        item.origin.label()
                    )));
                    continue;
                }
                if item.kind == AssetKind::Image {
                    match genshorts_media::load_image(&item.path, 720)
                        .map_err(|e| e.to_string())
                        .and_then(|img| toolhost::encode_thumb_png(&img))
                    {
                        Ok(data) => {
                            content.push(ToolContent::Text(format!("{} ({kind_word}, {})", item.name, item.origin.label())));
                            content.push(ToolContent::Image { mime: "image/png", data });
                        }
                        Err(e) => content.push(ToolContent::Text(format!("{}: couldn't load picture ({e})", item.name))),
                    }
                    continue;
                }
                let mid = item.seconds.map_or(0.5, |s| (s * 0.5).max(0.0));
                let times = if mid > 0.05 { vec![0.0, mid] } else { vec![0.0] };
                let mut got_any = false;
                let err = genshorts_media::thumbnails(&item.path, &times, 480, &mut |i, img| {
                    let t = times.get(i).copied().unwrap_or(0.0);
                    if let Ok(data) = toolhost::encode_thumb_png(&img) {
                        got_any = true;
                        content.push(ToolContent::Text(format!("{} at {t:.2}s ({kind_word}, {})", item.name, item.origin.label())));
                        content.push(ToolContent::Image { mime: "image/png", data });
                    }
                    true
                });
                if let Err(e) = err {
                    content.push(ToolContent::Text(format!("{}: couldn't read video ({e})", item.name)));
                } else if !got_any {
                    content.push(ToolContent::Text(format!("{}: no frames found.", item.name)));
                }
            }
            ToolReply { content, is_error: false }
        }))
        .unwrap_or_else(|e| ToolReply::error(format!("view_media failed: {}", panic_message(e))));
        let _ = reply_tx.send(reply);
    });
}

fn tool_arrange_media(state: &mut AppState, args: &Value) -> ToolReply {
    let mut unknown = Vec::new();
    let mut check_id = |id: &str| {
        if state.library.item_by_id(id).is_none() && !unknown.iter().any(|u: &String| u == id) {
            unknown.push(id.to_string());
        }
    };

    let mut moves: Vec<(Vec<PathBuf>, Option<String>)> = Vec::new();
    if let Some(arr) = args.get("moves").and_then(Value::as_array) {
        for entry in arr {
            let folder = entry.get("folder").and_then(Value::as_str).unwrap_or("").trim();
            let folder = (!folder.is_empty()).then(|| folder.to_string());
            let mut paths = Vec::new();
            if let Some(ids) = entry.get("ids").and_then(Value::as_array) {
                for id_val in ids {
                    if let Some(id) = id_val.as_str() {
                        check_id(id);
                        if let Some(item) = state.library.item_by_id(id) {
                            paths.push(item.path.clone());
                        }
                    }
                }
            }
            moves.push((paths, folder));
        }
    }

    let mut renames: Vec<(PathBuf, String)> = Vec::new();
    if let Some(arr) = args.get("renames").and_then(Value::as_array) {
        for entry in arr {
            if let (Some(id), Some(name)) = (entry.get("id").and_then(Value::as_str), entry.get("name").and_then(Value::as_str)) {
                check_id(id);
                if let Some(item) = state.library.item_by_id(id) {
                    renames.push((item.path.clone(), name.to_string()));
                }
            }
        }
    }

    if !unknown.is_empty() {
        return ToolReply::error(format!("Unknown media id(s): {}. Nothing was changed.", unknown.join(", ")));
    }

    let prev = state.library.marks.clone();
    let mut moved_count = 0usize;
    let mut renamed_count = 0usize;
    let mut folder_renames = 0usize;
    let mut folder_removes = 0usize;

    for (paths, folder) in moves {
        for path in paths {
            set_item_folder(&mut state.library.marks, &path, folder.as_deref());
            moved_count += 1;
        }
    }
    for (path, name) in renames {
        set_item_name(&mut state.library.marks, &path, &name);
        renamed_count += 1;
    }
    if let Some(arr) = args.get("rename_folders").and_then(Value::as_array) {
        for entry in arr {
            if let (Some(from), Some(to)) = (entry.get("from").and_then(Value::as_str), entry.get("to").and_then(Value::as_str))
                && let Some(actual) = rename_folder_in(&mut state.library.marks, from, to)
            {
                if state.library.folder.as_deref().is_some_and(|f| f.eq_ignore_ascii_case(from.trim())) {
                    state.library.folder = Some(actual);
                }
                folder_renames += 1;
            }
        }
    }
    if let Some(arr) = args.get("remove_folders").and_then(Value::as_array) {
        for entry in arr {
            if let Some(name) = entry.as_str()
                && remove_folder_in(&mut state.library.marks, name)
            {
                if state.library.folder.as_deref().is_some_and(|f| f.eq_ignore_ascii_case(name.trim())) {
                    state.library.folder = None;
                }
                folder_removes += 1;
            }
        }
    }

    if state.library.marks != prev {
        state.library.before.push(prev);
        if state.library.before.len() > MAX_UNDO {
            let overflow = state.library.before.len() - MAX_UNDO;
            state.library.before.drain(0..overflow);
        }
        state.library.apply_marks_to_items();
        state.save_library_marks();
    }

    ToolReply::text(
        json!({
            "moved": moved_count,
            "renamed": renamed_count,
            "folders_renamed": folder_renames,
            "folders_removed": folder_removes,
        })
        .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use genshorts_core::{Asset, Project};
    use std::sync::mpsc::channel;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("genshorts-library-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_state_with_items(items: Vec<Item>) -> AppState {
        let mut s = AppState::new(Vec::new());
        s.library.items = items;
        s.library.loaded = true;
        s.library.marks_loaded = true;
        s
    }

    fn sample_item(path: &Path, kind: AssetKind, origin: Origin, used_in: &[&str]) -> Item {
        Item {
            id: item_id(path),
            path: path.to_path_buf(),
            name: file_stem(path),
            kind,
            origin,
            folder: None,
            size: 2 * 1_048_576,
            modified: SystemTime::now(),
            seconds: (kind != AssetKind::Image).then_some(12.5),
            used_in: used_in.iter().map(|s| (*s).to_string()).collect(),
            credit: None,
        }
    }

    #[test]
    fn scan_finds_project_footage_and_ours_once_each_and_hides_scene_parts() {
        let dir = temp_dir("scan");
        let root = dir.join("Genshorts");
        let graphics = root.join("Graphics");
        let sounds = root.join("Sounds");
        let yt = root.join("YouTube");
        let footage_dir = dir.join("Footage");
        for d in [&graphics, &sounds, &yt, &footage_dir] {
            std::fs::create_dir_all(d).unwrap();
        }

        let clip = footage_dir.join("intro.mp4");
        let music = sounds.join("beat.wav");
        let scene = graphics.join("card.scene3d");
        let scene_pic = graphics.join("card picture.png");
        let map = graphics.join("world.geomap");
        let map_tile = graphics.join("world 1.jpg");
        let yt_clip = yt.join("broll.mp4");
        let standalone = graphics.join("logo.png");
        for f in [&clip, &music, &scene_pic, &map_tile, &yt_clip, &standalone] {
            std::fs::write(f, b"data").unwrap();
        }
        std::fs::write(&scene, r#"{"things":[{"picture":"card picture.png"}]}"#).unwrap();
        std::fs::write(&map, r#"{"pictures":[{"file":"world 1.jpg","area":[0,0,1,1]}]}"#).unwrap();

        let proj_path = root.join("Reel.genshorts");
        let mut proj = Project { name: "Sunday Market".into(), ..Default::default() };
        proj.assets.push(Asset {
            id: "a1".into(),
            name: "intro".into(),
            path: clip.clone(),
            kind: AssetKind::Video,
            duration: 9.0,
            width: 1080,
            height: 1920,
            fps: 30.0,
            has_audio: true,
            transcript: None,
            credit: None,
        });
        proj.assets.push(Asset {
            id: "a2".into(),
            name: "beat".into(),
            path: music.clone(),
            kind: AssetKind::Audio,
            duration: 30.0,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            transcript: None,
            credit: Some("CC0".into()),
        });
        proj.assets.push(Asset {
            id: "a3".into(),
            name: "gone".into(),
            path: dir.join("missing.mp4"),
            kind: AssetKind::Video,
            duration: 5.0,
            width: 0,
            height: 0,
            fps: 30.0,
            has_audio: false,
            transcript: None,
            credit: None,
        });
        proj.save(&proj_path).unwrap();

        // Broken project file should be ignored without breaking the scan.
        let bad_proj = root.join("Broken.genshorts");
        std::fs::write(&bad_proj, b"{not valid json").unwrap();

        let items = scan_in(&Marks::default(), &[root], &[proj_path, bad_proj]);
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        assert!(names.contains(&"intro"), "{names:?}");
        assert!(names.contains(&"beat"), "{names:?}");
        assert!(names.contains(&"broll"), "{names:?}");
        assert!(names.contains(&"logo"), "{names:?}");
        assert!(names.contains(&"card"), "{names:?}");
        assert!(names.contains(&"world"), "{names:?}");
        // Parts of a scene/map and missing files are hidden.
        assert!(!names.contains(&"card picture"), "{names:?}");
        assert!(!names.contains(&"world 1"), "{names:?}");
        assert!(!names.contains(&"gone"), "{names:?}");
        // Beat appears once even though it is both in Sounds/ and in the project.
        assert_eq!(items.iter().filter(|i| i.name == "beat").count(), 1);
        let beat = items.iter().find(|i| i.name == "beat").unwrap();
        assert_eq!(beat.origin, Origin::Sound);
        assert!(beat.ours());
        assert_eq!(beat.used_in, vec!["Sunday Market"]);
        let intro = items.iter().find(|i| i.name == "intro").unwrap();
        assert_eq!(intro.origin, Origin::Footage);
        assert!(!intro.ours());
        assert_eq!(intro.seconds, Some(9.0));
        let broll = items.iter().find(|i| i.name == "broll").unwrap();
        assert_eq!(broll.origin, Origin::YouTube);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sorting_and_renaming_keep_paths_untouched_and_undo_restores() {
        let dir = temp_dir("sort-rename");
        let a = dir.join("clip_a.mp4");
        let b = dir.join("clip_b.png");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();

        let mut s = make_state_with_items(vec![
            sample_item(&a, AssetKind::Video, Origin::Footage, &[]),
            sample_item(&b, AssetKind::Image, Origin::Graphic, &[]),
        ]);
        let id_a = item_id(&a);
        let id_b = item_id(&b);

        s.library_sort(std::slice::from_ref(&id_a), Some("Hooks"));
        assert!(a.exists());
        assert_eq!(s.library.item_by_id(&id_a).unwrap().folder.as_deref(), Some("Hooks"));
        assert!(s.library.marks.folders.contains(&"Hooks".to_string()));

        s.library_rename(&id_a, "Opening Hook");
        assert!(a.exists());
        assert_eq!(s.library.item_by_id(&id_a).unwrap().name, "Opening Hook");

        s.library_rename_folder("Hooks", "Openers");
        assert_eq!(s.library.item_by_id(&id_a).unwrap().folder.as_deref(), Some("Openers"));

        // arrange_media applies multiple changes as one undo step.
        let reply = tool_arrange_media(
            &mut s,
            &json!({
                "moves": [{ "ids": [id_b.clone()], "folder": "Graphics" }],
                "renames": [{ "id": id_b.clone(), "name": "Badge" }],
            }),
        );
        assert!(!reply.is_error);
        assert_eq!(s.library.item_by_id(&id_b).unwrap().folder.as_deref(), Some("Graphics"));
        assert_eq!(s.library.item_by_id(&id_b).unwrap().name, "Badge");

        // Unknown id leaves everything untouched.
        let bad = tool_arrange_media(
            &mut s,
            &json!({
                "moves": [{ "ids": [id_a.clone(), "deadbeef00"], "folder": "Oops" }],
                "renames": [{ "id": id_a.clone(), "name": "Should Not Change" }],
            }),
        );
        assert!(bad.is_error);
        assert_eq!(s.library.item_by_id(&id_a).unwrap().folder.as_deref(), Some("Openers"));
        assert_eq!(s.library.item_by_id(&id_a).unwrap().name, "Opening Hook");

        // Undo rolls back the entire arrange_media call at once.
        assert!(s.library_undo());
        assert_eq!(s.library.item_by_id(&id_b).unwrap().folder, None);
        assert_eq!(s.library.item_by_id(&id_b).unwrap().name, "clip_b");
        assert!(s.library_undo()); // rename folder
        assert_eq!(s.library.item_by_id(&id_a).unwrap().folder.as_deref(), Some("Hooks"));
        assert!(s.library_undo()); // rename item
        assert_eq!(s.library.item_by_id(&id_a).unwrap().name, "clip_a");
        assert!(s.library_undo()); // sort
        assert_eq!(s.library.item_by_id(&id_a).unwrap().folder, None);
        assert!(a.exists() && b.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_waits_for_confirmation_and_always_replies_to_ai() {
        let dir = temp_dir("delete");
        let file = dir.join("keep_or_trash.mp4");
        std::fs::write(&file, b"video").unwrap();
        let id = item_id(&file);

        let mut s = make_state_with_items(vec![sample_item(&file, AssetKind::Video, Origin::Footage, &["Sunday Market"])]);
        let bridge = jobs::JobBridge::new();
        let sender = bridge.sender.for_epoch(0);
        s.jobs = Some(bridge);

        // Cancel ("no") leaves file untouched and notifies AI.
        let (tx_no, rx_no) = channel();
        s.library_ask_delete(vec![id.clone()], Some(tx_no));
        let summary = s.library.delete_summary().unwrap();
        assert_eq!(summary.count, 1);
        assert_eq!(summary.used_count, 1);
        assert_eq!(summary.used_projects, vec!["Sunday Market"]);
        assert_eq!(summary.originals_count, 1);
        assert!(file.exists());
        s.library_delete_cancelled();
        assert!(file.exists());
        let reply_no = rx_no.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        assert!(!reply_no.is_error);

        // Drop safety: if dialog goes away without confirmed/cancelled, reply is still sent.
        let (tx_drop, rx_drop) = channel();
        s.library_ask_delete(vec![id.clone()], Some(tx_drop));
        s.library.deleting = None;
        let reply_drop = rx_drop.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        assert!(!reply_drop.is_error);

        // Confirm ("yes") moves file to test-trash and replies after background event.
        let (tx_yes, rx_yes) = channel();
        s.library_ask_delete(vec![id.clone()], Some(tx_yes));
        s.library_delete_confirmed();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let reply_yes = loop {
            let drained = s.jobs.as_ref().map(|b| b.drain()).unwrap_or_default();
            for (_, ev) in drained {
                if let JobEvent::Library(lib_ev) = ev {
                    s.library_event(lib_ev);
                }
            }
            if let Ok(reply) = rx_yes.try_recv() {
                break reply;
            }
            assert!(std::time::Instant::now() < deadline, "timed out waiting for delete reply");
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert!(!reply_yes.is_error);
        assert!(!file.exists());
        let _ = sender;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_library_json_falls_back_to_default() {
        let dir = temp_dir("broken-marks");
        let path = dir.join("library.json");
        std::fs::write(&path, b"{definitely broken").unwrap();
        assert_eq!(load_marks_from(&path), Marks::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_media_filters_and_paginates() {
        let dir = temp_dir("list");
        let v = dir.join("a_video.mp4");
        let p = dir.join("b_pic.png");
        let snd = dir.join("c_sound.wav");
        let mut iv = sample_item(&v, AssetKind::Video, Origin::Footage, &["Demo"]);
        iv.folder = Some("Hooks".into());
        let ip = sample_item(&p, AssetKind::Image, Origin::Graphic, &[]);
        let is = sample_item(&snd, AssetKind::Audio, Origin::Sound, &[]);
        let s = make_state_with_items(vec![iv, ip, is]);

        let all = serde_json::from_str::<Value>(&text_of(tool_list_media(&s, &json!({})))).unwrap();
        assert_eq!(all["count"], 3);

        let vids = serde_json::from_str::<Value>(&text_of(tool_list_media(&s, &json!({"kind": "video"})))).unwrap();
        assert_eq!(vids["count"], 1);
        assert_eq!(vids["files"][0]["name"], "a_video");

        let unused = serde_json::from_str::<Value>(&text_of(tool_list_media(&s, &json!({"unused": true})))).unwrap();
        assert_eq!(unused["count"], 2);

        let unsorted = serde_json::from_str::<Value>(&text_of(tool_list_media(&s, &json!({"folder": ""})))).unwrap();
        assert_eq!(unsorted["count"], 2);

        let hooks = serde_json::from_str::<Value>(&text_of(tool_list_media(&s, &json!({"folder": "Hooks"})))).unwrap();
        assert_eq!(hooks["count"], 1);

        let searched = serde_json::from_str::<Value>(&text_of(tool_list_media(&s, &json!({"search": "demo"})))).unwrap();
        assert_eq!(searched["count"], 1);

        // Pagination caps at 150 and sets "next".
        let many: Vec<Item> = (0..165)
            .map(|i| sample_item(&dir.join(format!("item_{i:03}.png")), AssetKind::Image, Origin::Graphic, &[]))
            .collect();
        let big = make_state_with_items(many);
        let page1 = serde_json::from_str::<Value>(&text_of(tool_list_media(&big, &json!({})))).unwrap();
        assert_eq!(page1["count"], 165);
        assert_eq!(page1["files"].as_array().unwrap().len(), 150);
        assert_eq!(page1["next"], 150);
        let page2 = serde_json::from_str::<Value>(&text_of(tool_list_media(&big, &json!({"from": 150})))).unwrap();
        assert_eq!(page2["files"].as_array().unwrap().len(), 15);
        assert!(page2.get("next").is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn handle_library_tool_dispatches_all_tools() {
        let dir = temp_dir("dispatch");
        let snd = dir.join("whoosh.wav");
        std::fs::write(&snd, b"wav").unwrap();
        let id = item_id(&snd);
        let mut s = make_state_with_items(vec![sample_item(&snd, AssetKind::Audio, Origin::Sound, &[])]);
        s.unattended = true;

        let call = |s: &mut AppState, name: &str, args: Value| {
            let (tx, rx) = channel();
            handle_library_tool(s, ToolRequest { name: name.into(), arguments: args, reply_tx: tx });
            rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap()
        };

        let listed = call(&mut s, "list_media", json!({}));
        assert!(!listed.is_error);
        let viewed = call(&mut s, "view_media", json!({ "ids": [id.clone()] }));
        assert!(!viewed.is_error);
        assert!(text_of(viewed).contains("sound has no picture"));

        let arranged = call(&mut s, "arrange_media", json!({ "renames": [{ "id": id, "name": "Fast Whoosh" }] }));
        assert!(!arranged.is_error);
        assert_eq!(s.library.items[0].name, "Fast Whoosh");

        let undone = call(&mut s, "undo", json!({}));
        assert!(!undone.is_error);
        assert_eq!(s.library.items[0].name, "whoosh");

        let asked = call(&mut s, "ask_user", json!({ "questions": [] }));
        assert!(!asked.is_error);

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn text_of(reply: ToolReply) -> String {
        reply
            .content
            .into_iter()
            .find_map(|c| match c {
                ToolContent::Text(t) => Some(t),
                _ => None,
            })
            .unwrap_or_default()
    }
}
