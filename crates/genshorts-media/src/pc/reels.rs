//! Decoded pictures for the compositor: each clip's video is read on a thread of its own, which
//! works one frame ahead, and stills are kept in memory.
use super::draw::Pictures;
use super::files::load_image;
use super::picture::{Raw, halved};
use super::platform::VideoReader;
use genshorts_core::{Asset, AssetKind, Clip, ClipContent, Fit, Frame, Project};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

type Key = (PathBuf, usize);

struct Reel {
    key: Key,
    ask: Sender<f64>,
    got: Receiver<Option<Raw>>,
    /// Asked for but not taken yet.
    waiting: Option<f64>,
    used: u64,
}

impl Reel {
    fn open(key: Key) -> Self {
        let (ask, asked) = channel::<f64>();
        let (give, got) = channel();
        let (path, shrink) = key.clone();
        std::thread::spawn(move || {
            let mut reader = VideoReader::open(&path, shrink).ok();
            while let Ok(at) = asked.recv() {
                if give.send(reader.as_mut().and_then(|r| r.frame(at).ok())).is_err() {
                    break;
                }
            }
        });
        Self { key, ask, got, waiting: None, used: 0 }
    }

    fn prepare(&mut self, at: f64) {
        if self.waiting.is_none() && self.ask.send(at).is_ok() {
            self.waiting = Some(at);
        }
    }

    fn take(&mut self, at: f64) -> Option<Raw> {
        if let Some(waiting) = self.waiting.take() {
            let ready = self.got.recv().ok()?;
            if (waiting - at).abs() < 1e-4 {
                return ready;
            }
        }
        self.ask.send(at).ok()?;
        self.got.recv().ok()?
    }
}

pub(super) struct Reels {
    reels: HashMap<String, Reel>,
    stills: HashMap<Key, (u64, Option<Raw>)>,
    size: (u32, u32),
    /// Frames are asked for in order, so the next one can be got ready.
    pub running: bool,
    turn: u64,
}

impl Reels {
    pub fn new(size: (u32, u32)) -> Self {
        Self { reels: HashMap::new(), stills: HashMap::new(), size, running: false, turn: 0 }
    }

    pub fn resize(&mut self, size: (u32, u32)) {
        if self.size != size {
            *self = Self { running: self.running, ..Self::new(size) };
        }
    }

    /// How many times smaller than the file the picture may be and still look sharp.
    fn shrink(&self, asset: &Asset, clip: &Clip, fit: Fit) -> usize {
        let (w, h) = (f64::from(asset.width.max(1)), f64::from(asset.height.max(1)));
        let (ww, wh) = crate::look::window(&clip.transform, f64::from(self.size.0), f64::from(self.size.1));
        let (sx, sy) = (ww / w, wh / h);
        let shown = if fit == Fit::Fill { sx.max(sy) } else { sx.min(sy) } * f64::from(clip.transform.scale);
        if shown <= 0.26 { 4 } else if shown <= 0.52 { 2 } else { 1 }
    }

    fn reel(&mut self, asset: &Asset, clip: &Clip, fit: Fit) -> &mut Reel {
        let key = (asset.path.clone(), self.shrink(asset, clip, fit));
        if self.reels.get(&clip.id).is_none_or(|r| r.key != key) {
            self.reels.insert(clip.id.clone(), Reel::open(key.clone()));
        }
        let turn = self.turn;
        let reel = self.reels.entry(clip.id.clone()).or_insert_with(|| Reel::open(key));
        reel.used = turn;
        reel
    }

    /// Opens what is about to be shown and closes what no longer is. Call once a frame.
    pub fn look_ahead(&mut self, project: &Project, frame: Frame) {
        self.turn += 1;
        let soon = frame + i64::from(project.canvas.fps.max(1));
        for track in project.tracks.iter().filter(|t| !t.hidden) {
            for (i, clip) in track.clips.iter().enumerate() {
                if !(clip.start > frame && clip.start <= soon) {
                    continue;
                }
                let prev = i.checked_sub(1).map(|p| &track.clips[p]);
                let early = clip.transition_reach(prev).map_or(0, |(before, _)| before);
                if let ClipContent::Media { asset, fit, .. } = &clip.content
                    && let Some(asset) = project.asset(asset).filter(|a| a.kind == AssetKind::Video)
                    && let Some(at) = shown_at(project, asset, clip, clip.start - early)
                {
                    self.reel(asset, clip, *fit).prepare(at);
                }
            }
        }
        let turn = self.turn;
        self.reels.retain(|_, r| turn - r.used < 30);
        self.stills.retain(|_, (used, _)| turn - *used < 600);
    }

    fn still(&mut self, path: &Path, shrink: usize) -> Option<Raw> {
        let turn = self.turn;
        let most = self.size.0.max(self.size.1) * 2;
        let entry = self.stills.entry((path.to_path_buf(), shrink)).or_insert_with(|| {
            let mut img = load_image(path, most.max(1080)).ok();
            let mut k = shrink;
            while k > 1 {
                img = img.map(|i| if i.width.max(i.height) >= most { halved(&i) } else { i });
                k /= 2;
            }
            (turn, img.map(Arc::new))
        });
        entry.0 = turn;
        entry.1.clone()
    }
}

/// The second of the file that `clip` shows at `frame`, also a little before and after the clip.
fn shown_at(project: &Project, asset: &Asset, clip: &Clip, frame: Frame) -> Option<f64> {
    Some(project.source_time(clip, frame)?.clamp(0.0, (asset.duration - 0.001).max(0.0)))
}

impl Pictures for Reels {
    fn picture(&mut self, project: &Project, clip: &Clip, frame: Frame) -> Option<Raw> {
        let ClipContent::Media { asset, fit, .. } = &clip.content else { return None };
        let asset = project.asset(asset)?;
        if asset.kind == AssetKind::Image {
            if crate::drawn::is_drawn(&asset.path) {
                return crate::drawn::picture(project, clip, frame, (f64::from(self.size.0), f64::from(self.size.1)));
            }
            let shrink = self.shrink(asset, clip, *fit);
            return self.still(&asset.path, shrink);
        }
        let at = shown_at(project, asset, clip, frame)?;
        let next = shown_at(project, asset, clip, frame + 1)?;
        let running = self.running;
        let reel = self.reel(asset, clip, *fit);
        let picture = reel.take(at);
        if running {
            reel.prepare(next);
        }
        picture
    }
}
