//! Pictures that are kept as instructions rather than pixels, and drawn afresh for each frame.
//! Both engines and everything that reads files go through here.
use crate::map::{self, Map};
use crate::moving::{Drawing, Moment};
use crate::solid::{self, Scene};
use crate::{MediaError, MediaInfo, Result, ThumbImage};
use genshorts_core::{AssetKind, Clip, ClipContent, Frame, Project};
use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// Whether a file is one of these.
pub fn is_drawn(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| ["svg", solid::KIND, map::KIND].iter().any(|k| e.eq_ignore_ascii_case(k)))
}

/// *Blocking.* The pictures that the 3D scene or map at `path` shows, which are files beside it. To
/// move one elsewhere they have to go along, under the same names.
pub fn pictures_beside(path: &Path) -> Vec<PathBuf> {
    fn names(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::Array(all) => all.iter().for_each(|v| names(v, out)),
            serde_json::Value::Object(all) => {
                let named = [all.get("picture"), all.get("file").filter(|_| all.contains_key("area"))];
                out.extend(named.into_iter().flatten().filter_map(|n| n.as_str()).map(String::from));
                all.values().for_each(|v| names(v, out));
            }
            _ => {}
        }
    }
    let written = path.extension().and_then(|e| e.to_str()).is_some_and(|e| [solid::KIND, map::KIND].iter().any(|k| e.eq_ignore_ascii_case(k)));
    if !written || !std::fs::metadata(path).is_ok_and(|m| m.len() < 4 << 20) {
        return Vec::new();
    }
    let read = std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok());
    let mut all = Vec::new();
    names(&read.unwrap_or_default(), &mut all);
    all.sort();
    all.dedup();
    // Only what lies beside it, as when it is drawn.
    all.retain(|n| Path::new(n).file_name().is_some_and(|f| f == n.as_str()));
    all.into_iter().map(|n| path.with_file_name(n)).filter(|p| p.is_file()).collect()
}

/// Whether a file is a 3D scene.
pub fn is_solid(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(solid::KIND))
}

enum Kept {
    Flat(Drawing),
    Solid(Scene),
    Map(Map),
}

impl Kept {
    fn size(&self) -> (f64, f64) {
        match self {
            Self::Flat(d) => d.size(),
            Self::Solid(s) => s.size(),
            Self::Map(m) => m.size(),
        }
    }

    fn settled(&self) -> f64 {
        match self {
            Self::Flat(d) => d.settled,
            Self::Solid(s) => s.settled,
            Self::Map(m) => m.settled,
        }
    }

    fn moves(&self) -> bool {
        match self {
            Self::Flat(d) => d.moves,
            Self::Solid(s) => s.moves,
            Self::Map(m) => m.settled > 0.0,
        }
    }

    fn draw(&self, moment: Moment, side: u32) -> Result<ThumbImage> {
        match self {
            Self::Flat(d) => d.draw(moment, side),
            Self::Solid(s) => s.draw(moment, side),
            Self::Map(m) => m.draw(moment.at, side),
        }
    }
}

/// The most a drawing measures along its longer side, unless it's asked for larger.
const USUAL: f64 = 1080.0;

fn read(path: &Path, fonts: &[PathBuf]) -> Result<Kept> {
    let size = std::fs::metadata(path).map_err(|_| MediaError::Message(format!("File not found: {}", path.display())))?.len();
    if size > 4 << 20 {
        return Err(MediaError::Message(format!("{} is too large for a drawing.", path.display())));
    }
    let text = std::fs::read_to_string(path).map_err(|e| MediaError::Message(format!("{}: {e}", path.display())))?;
    let folder = path.parent().unwrap_or(Path::new(""));
    if is_solid(path) {
        return Ok(Kept::Solid(Scene::read(&text, folder, fonts)?));
    }
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(map::KIND)) {
        return Ok(Kept::Map(Map::read(&text, folder, fonts)?));
    }
    Ok(Kept::Flat(Drawing::read(&text, fonts)?))
}

#[derive(PartialEq)]
struct Key {
    path: PathBuf,
    changed: Option<SystemTime>,
    fonts: Vec<PathBuf>,
}

type Opened = Option<Arc<Kept>>;

static OPEN: Mutex<VecDeque<(Key, Opened)>> = Mutex::new(VecDeque::new());

/// Opened once for as long as it is in use, and when its file was written. One that can't be
/// read is remembered as well.
fn open(path: &Path, fonts: &[PathBuf]) -> Option<(Arc<Kept>, Option<SystemTime>)> {
    let changed = std::fs::metadata(path).ok()?.modified().ok();
    {
        let mut all = OPEN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = all.iter().position(|(k, _)| k.path == path && k.changed == changed && k.fonts == fonts) {
            let found = all.remove(i)?;
            let drawing = found.1.clone();
            all.push_back(found);
            return Some((drawing?, changed));
        }
    }
    let drawing = read(path, fonts).ok().map(Arc::new);
    let mut all = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    all.push_back((Key { path: path.into(), changed, fonts: fonts.into() }, drawing.clone()));
    while all.len() > 24 {
        all.pop_front();
    }
    Some((drawing?, changed))
}

/// Opens the drawing at `path` on another thread, and draws a little of it so that its letters
/// are at hand too, unless it is open or somebody is at it.
pub(crate) fn get_ready(path: &Path, fonts: &[PathBuf]) {
    static AT_IT: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    if OPEN.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(k, _)| k.path == path) || !path.is_file() {
        return;
    }
    let mut at_it = AT_IT.lock().unwrap_or_else(|e| e.into_inner());
    if at_it.iter().any(|p| p == path) {
        return;
    }
    at_it.push(path.into());
    let (path, fonts) = (path.to_path_buf(), fonts.to_vec());
    std::thread::spawn(move || {
        if let Some((drawing, _)) = open(&path, &fonts) {
            let _ = drawing.draw(Moment { at: drawing.settled(), left: None }, 64);
        }
        AT_IT.lock().unwrap_or_else(|e| e.into_inner()).retain(|p| *p != path);
    });
}

/// *Blocking.* What a drawn `clip` shows at `frame` on a canvas of `size` pixels. The same `Arc`
/// again when nothing in it has changed. None when it isn't one, or can't be drawn.
pub(crate) fn picture(project: &Project, clip: &Clip, frame: Frame, size: (f64, f64)) -> Option<Arc<ThumbImage>> {
    static LAST: Mutex<VecDeque<(u64, Arc<ThumbImage>)>> = Mutex::new(VecDeque::new());
    let ClipContent::Media { asset, fit, .. } = &clip.content else { return None };
    let asset = project.asset(asset).filter(|a| a.kind == AssetKind::Image && is_drawn(&a.path))?;
    let (drawing, changed) = open(&asset.path, &project.style.font_files)?;
    let side = crate::look::shown(asset, &clip.transform, *fit, size).ceil().clamp(32.0, 3840.0) as u32;
    let at = project.source_time(clip, frame)?;
    // The last frame is where it is gone, not the one after it.
    let moment = Moment { at, left: Some(project.seconds(clip.end() - 1 - frame).max(0.0)) };
    let mut hash = DefaultHasher::new();
    (side, &project.style.font_files).hash(&mut hash);
    // What tells this moment of it from any other.
    let mut words = String::new();
    match &*drawing {
        Kept::Flat(d) if d.moves => {
            words = d.at(moment);
            words.hash(&mut hash);
        }
        Kept::Flat(_) => (&asset.path, changed).hash(&mut hash),
        Kept::Solid(s) => (&asset.path, changed, s.looks(moment)).hash(&mut hash),
        Kept::Map(m) => (&asset.path, changed, m.looks(moment.at)).hash(&mut hash),
    }
    let key = hash.finish();
    let find = |all: &VecDeque<(u64, Arc<ThumbImage>)>| all.iter().find(|(k, _)| *k == key).map(|(_, p)| p.clone());
    if let Some(there) = find(&LAST.lock().unwrap_or_else(|e| e.into_inner())) {
        return Some(there);
    }
    let made = Arc::new(match &*drawing {
        Kept::Flat(d) if d.moves => d.draw_text(&words, side),
        kept => kept.draw(moment, side),
    }.ok()?);
    let mut all = LAST.lock().unwrap_or_else(|e| e.into_inner());
    all.push_back((key, made.clone()));
    let mut held: usize = all.iter().map(|(_, p)| p.rgba.len()).sum();
    while all.len() > 1 && (held > 48 << 20 || all.len() > 24) {
        held -= all.pop_front().map_or(0, |(_, p)| p.rgba.len());
    }
    Some(made)
}

/// *Blocking.*
pub(crate) fn probe(path: &Path) -> Result<MediaInfo> {
    let (w, h) = read(path, &[])?.size();
    let k = USUAL / w.max(h);
    let px = |v: f64| (v * k).round().max(1.0) as u32;
    Ok(MediaInfo { kind: AssetKind::Image, duration: 0.0, width: px(w), height: px(h), fps: 0.0, has_audio: false })
}

/// *Blocking.* With everything in place, its longer side `side` pixels.
pub(crate) fn still(path: &Path, side: u32) -> Result<ThumbImage> {
    let drawing = read(path, &[])?;
    drawing.draw(Moment { at: drawing.settled(), left: None }, if side == 0 { USUAL as u32 } else { side })
}

/// *Blocking.* At each of `times`, at most `max_height` tall.
pub(crate) fn thumbnails(path: &Path, times: &[f64], max_height: u32, on_image: &mut dyn FnMut(usize, ThumbImage) -> bool) -> Result<()> {
    let drawing = read(path, &[])?;
    let (w, h) = drawing.size();
    let side = (f64::from(max_height) * w.max(h) / h).floor().max(1.0) as u32;
    for (i, at) in times.iter().enumerate() {
        if !on_image(i, drawing.draw(Moment { at: *at, left: None }, side)?) {
            break;
        }
    }
    Ok(())
}

/// A drawing somebody has just made, looked over before it is kept.
pub struct Checked {
    pub width: u32,
    pub height: u32,
    /// Whether anything in it moves; if not, a plain picture does as well.
    pub moves: bool,
    /// Seconds until everything is in place.
    pub settled: f64,
    /// It at a few moments on its way there.
    pub shown: Vec<(f64, ThumbImage)>,
}

/// *Blocking.* Reads an SVG and draws a few moments of it, or says what is wrong with it.
pub fn check_drawing(svg: &str, fonts: &[PathBuf]) -> Result<Checked> {
    looked_over(&Kept::Flat(Drawing::read(svg, fonts)?))
}

/// *Blocking.* The same for a 3D scene whose pictures are in `folder`.
pub fn check_scene(json: &str, folder: &Path, fonts: &[PathBuf]) -> Result<Checked> {
    looked_over(&Kept::Solid(Scene::read(json, folder, fonts)?))
}

/// *Blocking.* The same for a map whose satellite pictures are in `folder`.
pub fn check_map(json: &str, folder: &Path, fonts: &[PathBuf]) -> Result<Checked> {
    looked_over(&Kept::Map(Map::read(json, folder, fonts)?))
}

fn looked_over(drawing: &Kept) -> Result<Checked> {
    let end = drawing.settled().max(if drawing.moves() { 0.5 } else { 0.0 });
    let times = if drawing.moves() { vec![end * 0.25, end * 0.6, end] } else { vec![end] };
    let mut shown = Vec::new();
    for at in times {
        shown.push((at, drawing.draw(Moment { at, left: None }, 512)?));
    }
    if shown.last().is_none_or(|(_, p)| p.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0)) {
        let solid = "Nothing in that scene can be seen. The picture is 10 units on its shorter side, about 0,0.";
        return Err(MediaError::Message(if matches!(drawing, Kept::Solid(_)) { solid } else { crate::graphic::NOTHING }.into()));
    }
    let (w, h) = drawing.size();
    let k = USUAL / w.max(h);
    Ok(Checked { width: (w * k).round().max(1.0) as u32, height: (h * k).round().max(1.0) as u32, moves: drawing.moves(), settled: drawing.settled(), shown })
}
