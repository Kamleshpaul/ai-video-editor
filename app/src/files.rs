//! Finding moved files, keeping earlier versions, and copying a project for another computer.

use crate::jobs::{self, JobEvent};
use crate::state::{AppState, ExportPhase};
use genshorts_core::{Asset, AssetKind, ClipContent, EditCommand, History, Id, Project, TrackKind};
use genshorts_media::{CancelToken, MediaInfo};
use rune::Tx;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Wait this long before keeping another automatic copy.
pub const VERSION_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// Most copies kept for one project.
pub const MAX_VERSIONS: usize = 20;
/// Most disk space used by one project's copies (50 MB).
pub const MAX_VERSIONS_BYTES: u64 = 50 * 1024 * 1024;
/// Limits for looking around when one moved file is found.
const MAX_SEARCH_DEPTH: usize = 4;
const MAX_SEARCH_DIRS: usize = 500;
const MAX_SEARCH_FILES: usize = 5000;
/// Small headroom left when checking free space before copying.
const COPY_SPACE_MARGIN: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeepPrevious {
    Skip,
    IfDue,
    Force,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VersionEntry {
    pub path: PathBuf,
    pub millis: u128,
    pub when: String,
    pub seconds: f64,
    pub clips: usize,
    pub bytes: u64,
}

#[derive(Default)]
pub struct FileTools {
    // Feature A: moved files
    pub missing_open: bool,
    pub missing_error: Option<String>,
    pub missing_note: Option<String>,
    pub missing_finding: Option<Id>,

    // Feature B: earlier versions
    pub versions_open: bool,
    pub versions_loading: bool,
    pub versions_restoring: bool,
    pub versions: Vec<VersionEntry>,
    pub versions_error: Option<String>,
    /// True after opening a saved project, so its first save keeps the previous content.
    pub version_on_open: bool,

    // Feature C: copy for another computer
    pub copy_open: bool,
    pub copy_dest: Option<PathBuf>,
    pub copy_running: bool,
    pub copy_progress: f32,
    pub copy_status: String,
    pub copy_cancel: Option<CancelToken>,
    /// Counts the copies, so one that was cancelled can't speak for the next.
    copy_run: u64,
    pub copy_error: Option<String>,
}

impl FileTools {
    pub fn reset_for_project(&mut self, has_path: bool) {
        self.missing_open = false;
        self.missing_error = None;
        self.missing_note = None;
        self.missing_finding = None;
        self.versions_open = false;
        self.versions_loading = false;
        self.versions_restoring = false;
        self.versions.clear();
        self.versions_error = None;
        self.version_on_open = has_path;
        if let Some(cancel) = self.copy_cancel.take() {
            cancel.cancel();
        }
        self.copy_open = false;
        self.copy_running = false;
        self.copy_progress = 0.0;
        self.copy_status.clear();
        self.copy_error = None;
    }
}

pub enum Event {
    FoundMissing {
        asset: Id,
        picked: Result<(PathBuf, MediaInfo), String>,
        siblings: Vec<(Id, PathBuf, MediaInfo)>,
    },
    MissingForExport(Vec<Id>),
    MissingForCopy(u64, Vec<Id>),
    VersionsListed {
        path: PathBuf,
        result: Result<Vec<VersionEntry>, String>,
    },
    VersionRestored {
        /// The project it is for, and how it was when this was asked.
        path: PathBuf,
        revision: u64,
        result: Result<(Box<Project>, Vec<Id>, String), String>,
    },
    CopyProgress {
        run: u64,
        fraction: f32,
        status: String,
    },
    CopyDone(u64, Result<PathBuf, String>),
}

// ---------------------------------------------------------------------------
// Safe relative path resolution (shared with cli.rs)
// ---------------------------------------------------------------------------

/// Resolves a relative path from a project file safely inside `base_dir`.
/// Returns `None` for parent-directory escapes (`../../x`), Windows drive/root prefixes,
/// or symlinks pointing outside `base_dir`.
pub fn safe_resolve_relative(base_dir: &Path, raw: &Path) -> Option<PathBuf> {
    let text = raw.to_string_lossy();
    if text.is_empty() || text.contains('\0') {
        return None;
    }
    // Reject drive-letter or root-prefixed paths even on Unix where `is_absolute` is false for them.
    if text.starts_with('/') || text.starts_with('\\') {
        return None;
    }
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return None;
    }
    // Normalize Windows separators so projects copied on Windows open cleanly on Mac.
    let mut parts: Vec<&str> = Vec::new();
    for seg in text.split(['/', '\\']) {
        match seg {
            "" | "." => continue,
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return None;
    }
    let mut joined = base_dir.to_path_buf();
    for part in &parts {
        joined.push(part);
    }
    if joined.symlink_metadata().is_ok() {
        let canon_base = crate::os::full_path(base_dir).ok()?;
        let canon_joined = crate::os::full_path(&joined).ok()?;
        if !canon_joined.starts_with(&canon_base) {
            return None;
        }
        return Some(canon_joined);
    }
    Some(joined)
}

// ---------------------------------------------------------------------------
// Feature A: Find moved files
// ---------------------------------------------------------------------------

pub fn kind_word(kind: AssetKind) -> &'static str {
    match kind {
        AssetKind::Video => "video",
        AssetKind::Image => "picture",
        AssetKind::Audio => "sound",
    }
}

pub fn format_len(secs: f64) -> String {
    let total = secs.max(0.0);
    if total >= 60.0 {
        crate::state::format_secs(total)
    } else if (total - total.round()).abs() < 0.05 {
        format!("{:.0} s", total.round())
    } else {
        format!("{total:.1} s")
    }
}

/// The furthest point in `asset_id` used by any clip in the project (in seconds).
pub fn required_seconds(project: &Project, asset_id: &str) -> f64 {
    let mut max_end = 0.0f64;
    for track in &project.tracks {
        for clip in &track.clips {
            if let ClipContent::Media { asset, source_in, speed, .. } = &clip.content
                && asset == asset_id
            {
                let end = source_in + project.seconds(clip.duration) * f64::from(*speed);
                if end > max_end {
                    max_end = end;
                }
            }
        }
    }
    max_end
}

/// Checks whether `info` can replace `asset` without breaking clips.
pub fn check_replacement(asset: &Asset, required: f64, info: &MediaInfo) -> Result<(), String> {
    if info.kind != asset.kind {
        let got = kind_word(info.kind);
        let want = kind_word(asset.kind);
        return Err(format!("That's a {got}, not a {want}."));
    }
    if asset.kind != AssetKind::Image && required > 0.0 && info.duration + 0.05 < required {
        return Err(format!(
            "That file is {}, but this project uses up to {} of it.",
            format_len(info.duration),
            format_len(required)
        ));
    }
    Ok(())
}

/// Assets used by active tracks whose file does not exist (same track rules as export).
pub fn missing_used_for_export(project: &Project) -> Vec<Id> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for track in &project.tracks {
        if track.kind == TrackKind::Text || (track.hidden && track.muted) {
            continue;
        }
        for clip in &track.clips {
            if let ClipContent::Media { asset: asset_id, .. } = &clip.content
                && seen.insert(asset_id.clone())
                && let Some(asset) = project.asset(asset_id)
                && !asset.path.exists()
            {
                out.push(asset.id.clone());
            }
        }
    }
    out
}

/// All project assets whose file does not exist on disk.
pub fn missing_all(project: &Project) -> Vec<Id> {
    project.assets.iter().filter(|a| !a.path.exists()).map(|a| a.id.clone()).collect()
}

/// Given an old file path and the new path picked for it, maps other missing assets whose old
/// folder structure shares a matching parent suffix with `old_path` and `picked_path`.
pub fn sibling_candidates(old_path: &Path, picked_path: &Path, others: &[(Id, PathBuf)]) -> Vec<(Id, PathBuf)> {
    let old_parts: Vec<String> = old_path
        .parent()
        .map(|p| p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    let new_parts: Vec<String> = picked_path
        .parent()
        .map(|p| p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();

    let mut matched = 0usize;
    let max_match = old_parts.len().min(new_parts.len());
    while matched < max_match {
        let a = &old_parts[old_parts.len() - 1 - matched];
        let b = &new_parts[new_parts.len() - 1 - matched];
        if a.eq_ignore_ascii_case(b) {
            matched += 1;
        } else {
            break;
        }
    }
    if matched == 0 {
        return Vec::new();
    }

    // Build all valid root mappings from the deepest matching prefix down to the picked folder.
    let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
    for depth in (1..=matched).rev() {
        let old_root: PathBuf = old_parts[..old_parts.len() - depth]
            .iter()
            .fold(PathBuf::new(), |acc, s| acc.join(s));
        let new_root: PathBuf = new_parts[..new_parts.len() - depth]
            .iter()
            .fold(PathBuf::new(), |acc, s| acc.join(s));
        if !old_root.as_os_str().is_empty() && !new_root.as_os_str().is_empty() {
            pairs.push((old_root, new_root));
        }
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (id, other_old) in others {
        for (old_root, new_root) in &pairs {
            if let Ok(rel) = other_old.strip_prefix(old_root) {
                let candidate = new_root.join(rel);
                if seen.insert((id.clone(), candidate.clone())) {
                    out.push((id.clone(), candidate));
                }
            }
        }
    }
    out
}

/// Looks for other missing files in the picked file's folder (and shallowly below it) and by
/// matching the old folder structure. Bounded in depth, directories, and files.
pub fn find_siblings(
    picked_path: &Path,
    picked_old: &Path,
    others: &[Asset],
    used_paths: &HashSet<PathBuf>,
    required_by_id: &HashMap<Id, f64>,
    probe: &dyn Fn(&Path) -> Result<MediaInfo, String>,
) -> Vec<(Id, PathBuf, MediaInfo)> {
    if others.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(Id, PathBuf, MediaInfo)> = Vec::new();
    let mut remaining: HashMap<Id, &Asset> = others.iter().map(|a| (a.id.clone(), a)).collect();
    let mut claimed: HashSet<PathBuf> = used_paths.clone();
    claimed.insert(picked_path.to_path_buf());
    if let Ok(full) = crate::os::full_path(picked_path) {
        claimed.insert(full);
    }

    let try_match = |asset: &Asset, candidate: &Path, claimed: &mut HashSet<PathBuf>| -> Option<MediaInfo> {
        if !candidate.is_file() || claimed.contains(candidate) {
            return None;
        }
        let canon = crate::os::full_path(candidate).ok();
        if let Some(c) = &canon
            && claimed.contains(c)
        {
            return None;
        }
        let info = probe(candidate).ok()?;
        let req = required_by_id.get(&asset.id).copied().unwrap_or(0.0);
        if check_replacement(asset, req, &info).is_err() {
            return None;
        }
        if asset.kind != AssetKind::Image && (asset.duration - info.duration).abs() >= 0.2 {
            return None;
        }
        claimed.insert(candidate.to_path_buf());
        if let Some(c) = canon {
            claimed.insert(c);
        }
        Some(info)
    };

    // 1. Direct matched folder structure candidates.
    let pairs: Vec<(Id, PathBuf)> = others.iter().map(|a| (a.id.clone(), a.path.clone())).collect();
    for (id, candidate) in sibling_candidates(picked_old, picked_path, &pairs) {
        let Some(asset) = remaining.get(&id).copied() else { continue };
        if let Some(info) = try_match(asset, &candidate, &mut claimed) {
            remaining.remove(&id);
            found.push((id, candidate, info));
        }
    }
    if remaining.is_empty() {
        return found;
    }

    // 2. Bounded scan of the picked file's folder and nearby subfolders by name and length.
    let Some(start_dir) = picked_path.parent().filter(|p| p.is_dir()) else {
        return found;
    };
    let mut by_name: HashMap<String, Vec<Id>> = HashMap::new();
    for asset in remaining.values() {
        if let Some(name) = asset.path.file_name() {
            by_name.entry(name.to_string_lossy().to_lowercase()).or_default().push(asset.id.clone());
        }
    }

    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    queue.push_back((start_dir.to_path_buf(), 0));
    let mut dirs_seen = 0usize;
    let mut files_seen = 0usize;
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();

    while let Some((dir, depth)) = queue.pop_front() {
        if remaining.is_empty() || dirs_seen >= MAX_SEARCH_DIRS || files_seen >= MAX_SEARCH_FILES {
            break;
        }
        let canon = crate::os::full_path(&dir).unwrap_or_else(|_| dir.clone());
        if !visited_dirs.insert(canon) {
            continue;
        }
        dirs_seen += 1;
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut sorted: Vec<_> = entries.flatten().collect();
        sorted.sort_by_key(|e| e.file_name());
        for entry in sorted {
            if remaining.is_empty() || files_seen >= MAX_SEARCH_FILES {
                break;
            }
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                if depth < MAX_SEARCH_DEPTH {
                    queue.push_back((path, depth + 1));
                }
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            files_seen += 1;
            let name_key = entry.file_name().to_string_lossy().to_lowercase();
            let Some(ids) = by_name.get(&name_key) else { continue };
            for id in ids {
                let Some(asset) = remaining.get(id).copied() else { continue };
                if let Some(info) = try_match(asset, &path, &mut claimed) {
                    let id = id.clone();
                    remaining.remove(&id);
                    found.push((id, path, info));
                    break;
                }
            }
        }
    }

    found
}

pub fn open_find_dialog(asset_id: Id, kind: AssetKind, name: String, tx: &mut Tx) {
    let mut opts = rune::FileDialogOptions::new();
    opts.title = format!("Find {name}");
    let exts: &[&str] = match kind {
        AssetKind::Video => &["mp4", "mov", "m4v", "webm", "mkv", "avi"],
        AssetKind::Image => &["png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff", "heic", "svg"],
        AssetKind::Audio => &["mp3", "wav", "m4a", "aac", "ogg", "opus", "flac", "aif", "aiff"],
    };
    opts = opts.filter(kind_word(kind), exts);
    tx.open_file(opts, move |st: &mut AppState, res, _| {
        if let Ok(Some(path)) = res {
            st.find_missing_file(asset_id.clone(), path);
        }
    });
}

// ---------------------------------------------------------------------------
// Feature B: Earlier versions
// ---------------------------------------------------------------------------

pub fn versions_root() -> PathBuf {
    crate::os::support_dir().join("Versions")
}

/// Stable folder name derived from a project's path (nothing written in the user's folders).
pub fn project_key(project_path: &Path) -> String {
    let normalized = crate::os::full_path(project_path).unwrap_or_else(|_| project_path.to_path_buf());
    let text = normalized.to_string_lossy();
    let key = if cfg!(windows) { text.to_lowercase() } else { text.into_owned() };
    let hex = rune_sha::hex_lower(&rune_sha::sha256(key.as_bytes()));
    hex[..32].to_string()
}

pub fn versions_dir_in(root: &Path, project_path: &Path) -> PathBuf {
    root.join(project_key(project_path))
}

fn now_millis() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()
}

fn parse_version_millis(path: &Path) -> Option<u128> {
    let stem = path.file_stem()?.to_str()?;
    let digits = stem.split('-').next()?;
    digits.parse::<u128>().ok()
}

fn list_version_files(dir: &Path) -> Vec<(u128, u64, PathBuf)> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items: Vec<(u128, u64, PathBuf)> = read
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension().and_then(|s| s.to_str()) != Some("genshorts") {
                return None;
            }
            let millis = parse_version_millis(&path)?;
            let meta = e.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            Some((millis, meta.len(), path))
        })
        .collect();
    // Newest first; tie-break by filename descending.
    items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.2.cmp(&a.2)));
    items
}

/// Decides whether the previous bytes at `path` should be copied before saving, and reads them.
/// Any error is ignored so saving never fails or slows down.
pub fn read_previous_if_due(path: &Path, mode: KeepPrevious) -> Option<Vec<u8>> {
    read_previous_if_due_in(&versions_root(), path, mode, now_millis(), VERSION_INTERVAL, MAX_VERSIONS_BYTES)
}

pub fn read_previous_if_due_in(
    root: &Path,
    path: &Path,
    mode: KeepPrevious,
    now_ms: u128,
    interval: Duration,
    max_bytes: u64,
) -> Option<Vec<u8>> {
    if mode == KeepPrevious::Skip {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max_bytes {
        return None;
    }
    if mode == KeepPrevious::IfDue {
        let dir = versions_dir_in(root, path);
        if let Some((newest_ms, _, _)) = list_version_files(&dir).first()
            && now_ms.saturating_sub(*newest_ms) < interval.as_millis()
        {
            return None;
        }
    }
    std::fs::read(path).ok()
}

/// Keeps `prev_bytes` in our support folder under the project's key. Never fails or panics.
pub fn keep_previous_version(project_path: &Path, prev_bytes: &[u8]) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = keep_previous_version_in(
            &versions_root(),
            project_path,
            prev_bytes,
            now_millis(),
            MAX_VERSIONS,
            MAX_VERSIONS_BYTES,
        );
    }));
}

pub fn keep_previous_version_in(
    root: &Path,
    project_path: &Path,
    prev_bytes: &[u8],
    millis: u128,
    max_count: usize,
    max_bytes: u64,
) -> std::io::Result<Option<PathBuf>> {
    if prev_bytes.is_empty() || prev_bytes.len() as u64 > max_bytes {
        return Ok(None);
    }
    let dir = versions_dir_in(root, project_path);
    std::fs::create_dir_all(&dir)?;
    let dest = (0u32..1000)
        .map(|n| {
            if n == 0 {
                dir.join(format!("{millis}.genshorts"))
            } else {
                dir.join(format!("{millis}-{n}.genshorts"))
            }
        })
        .find(|p| !p.exists())
        .ok_or_else(|| std::io::Error::other("too many copies in the same instant"))?;
    jobs::write_whole(&dest, prev_bytes)?;
    prune_versions(&dir, max_count, max_bytes);
    Ok(Some(dest))
}

/// Thins copies in `dir` to at most `max_count` (keeping recent ones closer together and older
/// ones further apart) and caps total bytes at `max_bytes`.
pub fn prune_versions(dir: &Path, max_count: usize, max_bytes: u64) {
    let mut items = list_version_files(dir);
    let mut remove = Vec::new();

    // 1. Thin by count, dropping the most crowded copy relative to its age.
    while items.len() > max_count && items.len() >= 3 {
        let newest = items[0].0;
        let mut drop_idx = items.len() - 2;
        let mut best_score = f64::INFINITY;
        for i in 1..(items.len() - 1) {
            let age = newest.saturating_sub(items[i].0).max(1) as f64;
            let gap = items[i - 1].0.saturating_sub(items[i + 1].0) as f64;
            let score = gap / age;
            if score < best_score {
                best_score = score;
                drop_idx = i;
            }
        }
        remove.push(items.remove(drop_idx).2);
    }
    while items.len() > max_count {
        remove.extend(items.pop().map(|i| i.2));
    }

    // 2. Cap total bytes by dropping oldest remaining copies until within budget.
    let mut total: u64 = items.iter().map(|i| i.1).sum();
    while total > max_bytes
        && let Some((_, len, path)) = items.pop()
    {
        total = total.saturating_sub(len);
        remove.push(path);
    }

    for path in remove {
        let _ = std::fs::remove_file(path);
    }
}

pub fn list_versions_in(root: &Path, project_path: &Path, now_secs: i64, offset_secs: i64) -> Vec<VersionEntry> {
    let dir = versions_dir_in(root, project_path);
    list_version_files(&dir)
        .into_iter()
        .filter_map(|(millis, bytes, path)| {
            let project = Project::load(&path).ok()?;
            let seconds = project.seconds(project.duration());
            let clips = project.tracks.iter().map(|t| t.clips.len()).sum();
            let secs = (millis / 1000) as i64;
            Some(VersionEntry {
                path,
                millis,
                when: format_version_time(secs, now_secs, offset_secs),
                seconds,
                clips,
                bytes,
            })
        })
        .collect()
}

/// Restores `version_path` after unconditionally keeping `current_bytes` in our versions folder so
/// going back can itself be reversed. Relative paths in the version are resolved against the
/// real project file's folder, not the versions folder.
pub fn restore_version_in(
    root: &Path,
    project_path: &Path,
    version_path: &Path,
    current_bytes: &[u8],
    millis: u128,
) -> Result<(Project, Vec<Id>), String> {
    // Keep the current state first so the person can always return to it.
    keep_previous_version_in(root, project_path, current_bytes, millis, MAX_VERSIONS, MAX_VERSIONS_BYTES)
        .map_err(|e| format!("Couldn't save your current version first: {e}"))?;
    let mut project = Project::load(version_path)?;
    if let Some(dir) = project_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        crate::cli::resolve_project_paths(&mut project, dir);
    }
    let missing = missing_all(&project);
    Ok((project, missing))
}

/// Formats a Unix timestamp in plain words: "Today 14:20", "Yesterday 18:05", "28 Dec 14:20".
pub fn format_version_time(secs: i64, now_secs: i64, offset_secs: i64) -> String {
    let local = secs + offset_secs;
    let now_local = now_secs + offset_secs;
    let day = local.div_euclid(86_400);
    let now_day = now_local.div_euclid(86_400);
    let tod = local.rem_euclid(86_400);
    let hh = tod / 3600;
    let mm = (tod % 3600) / 60;
    if day == now_day {
        format!("Today {hh:02}:{mm:02}")
    } else if day + 1 == now_day {
        format!("Yesterday {hh:02}:{mm:02}")
    } else {
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let (y, m, d) = civil_from_days(day);
        let (now_y, _, _) = civil_from_days(now_day);
        let mon = MONTHS.get(m.saturating_sub(1) as usize).copied().unwrap_or("Jan");
        if y == now_y {
            format!("{d} {mon} {hh:02}:{mm:02}")
        } else {
            format!("{d} {mon} {y} {hh:02}:{mm:02}")
        }
    }
}

/// Howard Hinnant's Gregorian calendar conversion from days since 1970-01-01.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

// ---------------------------------------------------------------------------
// Feature C: Copy project for another computer
// ---------------------------------------------------------------------------

/// Makes a file name safe for both Mac and Windows and avoids case-insensitive clashes using " 2".
pub fn safe_export_name(original: &str, used_lower: &mut HashSet<String>) -> String {
    let (raw_stem, raw_ext) = match original.rfind('.') {
        Some(dot) if dot > 0 && dot + 1 < original.len() => (&original[..dot], &original[dot + 1..]),
        _ => (original, ""),
    };
    let clean_stem = jobs::file_name(raw_stem);
    let stem = if clean_stem.is_empty() { "file".to_string() } else { clean_stem };
    let clean_ext: String = raw_ext
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .take(16)
        .collect();
    let candidate = |n: u32| {
        let s = if n == 1 { stem.clone() } else { format!("{stem} {n}") };
        if clean_ext.is_empty() { s } else { format!("{s}.{clean_ext}") }
    };
    for n in 1u32..10_000 {
        let name = candidate(n);
        if used_lower.insert(name.to_lowercase()) {
            return name;
        }
    }
    let fallback = format!("file {}", used_lower.len() + 1);
    used_lower.insert(fallback.to_lowercase());
    fallback
}

fn format_bytes(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.0} MB", (b / MB).max(1.0))
    } else {
        format!("{:.0} KB", (b / 1024.0).max(1.0))
    }
}

/// Rewrites every asset, reference, and font path in `project` to relative `Files/<safe_name>`
/// (using forward slashes for Mac and Windows). Returns the rewritten project and `(src, rel)` pairs.
pub fn rewrite_for_copy(project: &Project) -> Result<(Project, Vec<(PathBuf, String)>), String> {
    let mut copy = project.clone();
    let mut used_names: HashSet<String> = HashSet::new();
    let mut mapped: HashMap<PathBuf, String> = HashMap::new();
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    let mut beside: Vec<(PathBuf, String)> = Vec::new();

    let mut register = |src: &Path| -> Result<String, String> {
        if !src.exists() {
            let name = src.file_name().unwrap_or_default().to_string_lossy();
            return Err(format!("Can't find {name}. Find it first before copying."));
        }
        let key = crate::os::full_path(src).unwrap_or_else(|_| src.to_path_buf());
        if let Some(rel) = mapped.get(&key) {
            return Ok(rel.clone());
        }
        let orig = src.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        let safe = safe_export_name(&orig, &mut used_names);
        let rel = format!("Files/{safe}");
        mapped.insert(key, rel.clone());
        files.push((src.to_path_buf(), rel.clone()));
        Ok(rel)
    };

    let mut groups = 0;
    for asset in &mut copy.assets {
        let pictures = genshorts_media::pictures_beside(&asset.path);
        if pictures.is_empty() {
            asset.path = PathBuf::from(register(&asset.path)?);
            continue;
        }
        // A map or a 3D scene asks for its pictures by name, so they keep those, in a folder with it.
        groups += 1;
        let own = safe_export_name(&asset.path.file_name().unwrap_or_default().to_string_lossy(), &mut HashSet::new());
        for picture in pictures {
            let name = picture.file_name().unwrap_or_default().to_string_lossy().into_owned();
            beside.push((picture, format!("Files/Graphic {groups}/{name}")));
        }
        let rel = format!("Files/Graphic {groups}/{own}");
        beside.push((std::mem::replace(&mut asset.path, PathBuf::from(&rel)), rel));
    }
    for font in &mut copy.style.font_files {
        let rel = register(font)?;
        *font = PathBuf::from(rel);
    }
    for r in &mut copy.references {
        if let Some(path) = &mut r.path {
            let rel = register(path)?;
            *path = PathBuf::from(rel);
        }
    }

    files.append(&mut beside);
    Ok((copy, files))
}

/// Counts unique files that would be copied (for the dialog summary).
pub fn copy_file_count(project: &Project) -> usize {
    let mut seen: HashSet<&Path> = HashSet::new();
    for a in &project.assets {
        seen.insert(&a.path);
    }
    for f in &project.style.font_files {
        seen.insert(f);
    }
    for r in &project.references {
        if let Some(p) = &r.path {
            seen.insert(p);
        }
    }
    seen.len()
}

/// Copies `project` and all files it uses into ONE new folder inside `dest_parent`.
/// On cancel or failure, removes only the folder created by this run.
pub fn copy_project_for_another_computer(
    project: &Project,
    dest_parent: &Path,
    cancel: &CancelToken,
    free_space_check: &dyn Fn(&Path) -> Option<u64>,
    progress: &dyn Fn(f32, String),
) -> Result<PathBuf, String> {
    if cancel.is_cancelled() {
        return Err("Cancelled".into());
    }
    if !dest_parent.is_dir() {
        return Err("Choose a folder that exists.".into());
    }

    let (portable, files) = rewrite_for_copy(project)?;
    let json = serde_json::to_vec_pretty(&portable).map_err(|e| e.to_string())?;

    // Check free space before creating anything.
    let mut needed = json.len() as u64 + COPY_SPACE_MARGIN;
    for (src, _) in &files {
        let len = std::fs::metadata(src).map(|m| m.len()).map_err(|e| format!("{}: {e}", src.display()))?;
        needed = needed.saturating_add(len);
    }
    if let Some(avail) = free_space_check(dest_parent)
        && avail < needed
    {
        return Err(format!(
            "Not enough space there. Need {}, have {}.",
            format_bytes(needed),
            format_bytes(avail)
        ));
    }

    // Create a brand new folder atomically; never overwrite an existing folder.
    let clean_name = jobs::file_name(&project.name);
    let base_name = if clean_name.is_empty() { "Project".to_string() } else { clean_name };
    let mut created_dir: Option<PathBuf> = None;
    for n in 1u32..10_000 {
        let dir_name = if n == 1 { base_name.clone() } else { format!("{base_name} {n}") };
        let candidate = dest_parent.join(&dir_name);
        match std::fs::create_dir(&candidate) {
            Ok(()) => {
                created_dir = Some(candidate);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Couldn't make the folder: {e}")),
        }
    }
    let target_dir = created_dir.ok_or_else(|| "Couldn't pick a free folder name.".to_string())?;

    let cleanup = |dir: &Path| {
        let _ = std::fs::remove_dir_all(dir);
    };

    let result = (|| -> Result<PathBuf, String> {
        let files_dir = target_dir.join("Files");
        if !files.is_empty() {
            std::fs::create_dir(&files_dir).map_err(|e| format!("Couldn't make the Files folder: {e}"))?;
        }
        let total = files.len().max(1);
        for (i, (src, rel)) in files.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err("Cancelled".into());
            }
            let frac = i as f32 / total as f32;
            progress(frac, format!("Copying {} of {}…", i + 1, files.len()));
            let dest = target_dir.join(rel);
            if let Some(folder) = dest.parent() {
                std::fs::create_dir_all(folder).map_err(|e| format!("Couldn't make a folder: {e}"))?;
            }
            std::fs::copy(src, &dest).map_err(|e| {
                let name = src.file_name().unwrap_or_default().to_string_lossy();
                format!("Couldn't copy {name}: {e}")
            })?;
            if cancel.is_cancelled() {
                return Err("Cancelled".into());
            }
        }
        progress(0.98, "Finishing up…".into());
        let project_file = target_dir.join(format!("{base_name}.genshorts"));
        jobs::write_whole(&project_file, &json).map_err(|e| format!("Couldn't save the project file: {e}"))?;
        progress(1.0, "Done".into());
        Ok(target_dir.clone())
    })();

    if result.is_err() {
        cleanup(&target_dir);
    }
    result
}

pub fn open_copy_dest_dialog(tx: &mut Tx) {
    let mut opts = rune::FileDialogOptions::new();
    opts.title = "Choose where to save the copy".into();
    tx.open_folder(opts, |st: &mut AppState, res, _| {
        if let Ok(Some(folder)) = res {
            st.files.copy_dest = Some(folder);
            st.files.copy_error = None;
        }
    });
}

// ---------------------------------------------------------------------------
// AppState integration
// ---------------------------------------------------------------------------

impl AppState {
    pub fn prepare_save_backup(&mut self) -> KeepPrevious {
        if !self.keep_settings || self.scene_mode {
            return KeepPrevious::Skip;
        }
        if std::mem::take(&mut self.files.version_on_open) {
            KeepPrevious::Force
        } else {
            KeepPrevious::IfDue
        }
    }

    pub fn open_missing_dialog(&mut self) {
        self.files.missing_open = true;
        self.files.missing_error = None;
    }

    pub fn close_missing_dialog(&mut self) {
        self.files.missing_open = false;
        self.files.missing_error = None;
        self.files.missing_note = None;
    }

    pub fn find_missing_file(&mut self, asset_id: Id, picked: PathBuf) {
        let Some(sender) = self.jobs_sender() else { return };
        let project = Arc::clone(self.history.project());
        let Some(target) = project.asset(&asset_id).cloned() else { return };
        let others: Vec<Asset> = project
            .assets
            .iter()
            .filter(|a| a.id != asset_id && self.missing.contains(&a.id))
            .cloned()
            .collect();
        let used_paths: HashSet<PathBuf> = project
            .assets
            .iter()
            .filter(|a| a.id != asset_id)
            .map(|a| a.path.clone())
            .collect();
        let mut required_by_id: HashMap<Id, f64> = HashMap::new();
        required_by_id.insert(asset_id.clone(), required_seconds(&project, &asset_id));
        for other in &others {
            required_by_id.insert(other.id.clone(), required_seconds(&project, &other.id));
        }
        self.files.missing_finding = Some(asset_id.clone());
        self.files.missing_error = None;
        self.files.missing_note = None;

        jobs::spawn_guarded(sender, "Finding file", move |s| {
            let picked_res = genshorts_media::probe(&picked)
                .map_err(|e| format!("Couldn't read that file: {e}"))
                .and_then(|info| {
                    let req = required_by_id.get(&asset_id).copied().unwrap_or(0.0);
                    check_replacement(&target, req, &info)?;
                    Ok((picked.clone(), info))
                });
            let siblings = match &picked_res {
                Ok((p, _)) => find_siblings(p, &target.path, &others, &used_paths, &required_by_id, &|cand| {
                    genshorts_media::probe(cand).map_err(|e| e.to_string())
                }),
                Err(_) => Vec::new(),
            };
            s.send(JobEvent::Files(Event::FoundMissing { asset: asset_id, picked: picked_res, siblings }));
        });
    }

    pub fn version_block_reason(&self) -> Option<&'static str> {
        if self.agent_busy {
            Some("Wait for the AI to finish before going back.")
        } else if self.export.phase == ExportPhase::Running {
            Some("Wait for the export to finish before going back.")
        } else {
            None
        }
    }

    pub fn open_versions_dialog(&mut self) {
        self.files.versions_open = true;
        self.files.versions_error = None;
        self.files.versions.clear();
        let Some(path) = self.project_path.clone() else {
            self.files.versions_loading = false;
            return;
        };
        let Some(sender) = self.jobs_sender() else {
            self.files.versions_loading = false;
            return;
        };
        self.files.versions_loading = true;
        jobs::spawn_guarded(sender, "Listing earlier versions", move |s| {
            let now_secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
            let offset = crate::os::local_utc_offset_secs();
            let list = list_versions_in(&versions_root(), &path, now_secs, offset);
            s.send(JobEvent::Files(Event::VersionsListed { path, result: Ok(list) }));
        });
    }

    pub fn restore_version(&mut self, entry: VersionEntry) {
        if let Some(reason) = self.version_block_reason() {
            self.files.versions_error = Some(reason.into());
            return;
        }
        let Some(project_path) = self.project_path.clone() else { return };
        let Some(sender) = self.jobs_sender() else { return };
        let Ok(current_bytes) = serde_json::to_vec_pretty(self.history.project().as_ref()) else {
            self.files.versions_error = Some("Couldn't save your current version first.".into());
            return;
        };
        self.files.versions_restoring = true;
        self.files.versions_error = None;
        let when = entry.when.clone();
        let revision = self.history.revision();
        jobs::spawn_guarded(sender, "Going back to earlier version", move |s| {
            let result = restore_version_in(&versions_root(), &project_path, &entry.path, &current_bytes, now_millis())
                .map(|(project, missing)| (Box::new(project), missing, when));
            s.send(JobEvent::Files(Event::VersionRestored { path: project_path, revision, result }));
        });
    }

    pub fn open_copy_project_dialog(&mut self) {
        if self.files.copy_dest.is_none() {
            self.files.copy_dest = crate::os::home().map(|h| h.join("Desktop"));
        }
        self.files.copy_open = true;
        self.files.copy_error = None;
        self.files.copy_progress = 0.0;
        self.files.copy_status.clear();
    }

    pub fn start_copy_project(&mut self) {
        if self.files.copy_running {
            return;
        }
        let Some(dest) = self.files.copy_dest.clone() else {
            self.files.copy_error = Some("Choose a folder first.".into());
            return;
        };
        let Some(sender) = self.jobs_sender() else { return };
        let project = Arc::clone(self.history.project());
        let cancel = CancelToken::default();
        self.files.copy_cancel = Some(cancel.clone());
        self.files.copy_run += 1;
        let run = self.files.copy_run;
        self.files.copy_running = true;
        self.files.copy_progress = 0.0;
        self.files.copy_status = "Checking files…".into();
        self.files.copy_error = None;

        jobs::spawn_guarded(sender, "Copying project", move |s| {
            let missing = missing_all(&project);
            if !missing.is_empty() {
                s.send(JobEvent::Files(Event::MissingForCopy(run, missing)));
                return;
            }
            let result = copy_project_for_another_computer(
                &project,
                &dest,
                &cancel,
                &crate::os::free_space,
                &|fraction, status| {
                    if !cancel.is_cancelled() {
                        s.send(JobEvent::Files(Event::CopyProgress { run, fraction, status }));
                    }
                },
            );
            s.send(JobEvent::Files(Event::CopyDone(run, result)));
        });
    }

    pub fn cancel_copy_project(&mut self) {
        if let Some(cancel) = self.files.copy_cancel.take() {
            cancel.cancel();
        }
        self.files.copy_running = false;
        self.files.copy_progress = 0.0;
        self.files.copy_status.clear();
    }

    pub fn files_event(&mut self, ev: Event) {
        match ev {
            Event::FoundMissing { asset, picked, siblings } => {
                if self.files.missing_finding.as_ref() != Some(&asset) {
                    return;
                }
                self.files.missing_finding = None;
                match picked {
                    Ok((path, info)) => {
                        let mut found_count = 0usize;
                        let mut reconnect_one = |id: Id, p: PathBuf, inf: MediaInfo| {
                            let cmd = EditCommand::RelinkAsset { asset: id.clone(), path: p.clone() };
                            if self.learn(&cmd) {
                                self.missing.remove(&id);
                                found_count += 1;
                                if let Some(sender) = self.jobs_sender() {
                                    let image = inf.kind == AssetKind::Image;
                                    let thumbs = if image { 1 } else { (inf.duration.ceil() as usize).clamp(4, 16) };
                                    jobs::spawn_asset_analysis(sender, id, p, image, inf.has_audio, inf.duration, thumbs);
                                }
                            }
                        };
                        reconnect_one(asset, path, info);
                        for (sid, sp, sinfo) in siblings {
                            reconnect_one(sid, sp, sinfo);
                        }
                        if self.missing.is_empty() {
                            self.files.missing_open = false;
                            self.files.missing_error = None;
                            self.files.missing_note = None;
                            let msg = if found_count == 1 {
                                "Found 1 file".to_string()
                            } else {
                                format!("Found {found_count} files")
                            };
                            self.push_toast(msg, false);
                        } else if found_count > 1 {
                            self.files.missing_note = Some(format!("Found {found_count} files."));
                        } else if found_count == 1 {
                            self.files.missing_note = Some("Found 1 file.".into());
                        }
                    }
                    Err(msg) => {
                        self.files.missing_error = Some(msg);
                    }
                }
            }
            Event::MissingForExport(ids) => {
                self.export.cancel = None;
                self.export.phase = ExportPhase::Configure;
                self.export.progress = 0.0;
                self.export.open = false;
                self.missing.extend(ids);
                self.open_missing_dialog();
            }
            Event::MissingForCopy(run, ids) => {
                if run != self.files.copy_run || !self.files.copy_running {
                    return;
                }
                self.files.copy_cancel = None;
                self.files.copy_running = false;
                self.files.copy_open = false;
                self.missing = ids.into_iter().collect();
                self.open_missing_dialog();
            }
            Event::VersionsListed { path, result } => {
                if self.project_path.as_ref() != Some(&path) {
                    return;
                }
                self.files.versions_loading = false;
                match result {
                    Ok(list) => self.files.versions = list,
                    Err(e) => self.files.versions_error = Some(e),
                }
            }
            Event::VersionRestored { path, revision, result } => {
                // Another project may be open by now: this one must not go over it.
                if self.project_path.as_ref() != Some(&path) || !self.files.versions_restoring {
                    return;
                }
                self.files.versions_restoring = false;
                if self.history.revision() != revision || self.version_block_reason().is_some() {
                    self.files.versions_error = Some("The video changed just now, so nothing was done. Try again.".into());
                    return;
                }
                match result {
                    Ok((project, missing, when)) => {
                        if self.playing {
                            self.pause();
                        }
                        let name = project.name.clone();
                        self.history = History::new(*project);
                        // What the AI did last was done to the other version.
                        self.ai_turn = Default::default();
                        self.title_revision = None;
                        self.rename_edit = rune::TextEdit::new(&name);
                        self.cancel_timeline_drag();
                        self.playhead = self.playhead.clamp(0, self.history.project().duration().max(0));
                        self.selected_clips.clear();
                        self.selected_word_range = None;
                        self.word_edit_target = None;
                        self.trial = None;
                        self.asset_posters.clear();
                        self.clip_thumbs.clear();
                        self.filmstrip.clear();
                        self.waveforms.clear();
                        self.after_project_change();
                        self.autosave_dirty = false;
                        self.autosave_due = None;
                        // Write the restored project immediately without adding a redundant backup.
                        if let (Some(sender), Some(path)) = (self.jobs_sender(), self.project_path.clone()) {
                            jobs::spawn_save_project(
                                sender.clone(),
                                Arc::clone(self.history.project()),
                                path,
                                self.keep_settings,
                                KeepPrevious::Skip,
                            );
                            for a in self.history.project().assets.clone() {
                                if !missing.contains(&a.id) {
                                    let image = a.kind == AssetKind::Image;
                                    let thumbs = if image { 1 } else { (a.duration.ceil() as usize).clamp(4, 16) };
                                    jobs::spawn_asset_analysis(
                                        sender.clone(),
                                        a.id,
                                        a.path,
                                        image,
                                        a.has_audio,
                                        a.duration,
                                        thumbs,
                                    );
                                }
                            }
                        }
                        self.missing = missing.into_iter().collect();
                        self.files.versions_open = false;
                        self.push_toast(format!("Went back to {when}"), false);
                        if !self.missing.is_empty() {
                            self.open_missing_dialog();
                        }
                    }
                    Err(e) => self.files.versions_error = Some(e),
                }
            }
            Event::CopyProgress { run, fraction, status } => {
                if self.files.copy_running && run == self.files.copy_run {
                    self.files.copy_progress = fraction.clamp(0.0, 1.0);
                    self.files.copy_status = status;
                }
            }
            Event::CopyDone(run, result) => {
                if run != self.files.copy_run {
                    return;
                }
                self.files.copy_cancel = None;
                self.files.copy_running = false;
                match result {
                    Ok(folder) => {
                        self.files.copy_open = false;
                        self.files.copy_progress = 0.0;
                        self.files.copy_status.clear();
                        let name = folder.file_name().unwrap_or_default().to_string_lossy();
                        self.push_toast_with_show(format!("Saved copy “{name}”"), folder);
                    }
                    Err(e) if e == "Cancelled" => {
                        self.files.copy_progress = 0.0;
                        self.files.copy_status.clear();
                    }
                    Err(e) => {
                        self.files.copy_error = Some(e);
                    }
                }
            }
        }
    }
}
