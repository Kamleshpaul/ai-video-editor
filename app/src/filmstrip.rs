//! Pictures along a clip. A few spread over the file do for most; zoomed in, the timeline asks
//! for the ones in view, closer together the closer you look.

use crate::jobs;
use crate::state::AppState;
use genshorts_core::{AssetKind, ClipContent, Id, TrackKind};
use rune::Pixels;
use std::collections::HashMap;
use std::path::PathBuf;

/// How wide one picture is on the timeline, in points.
pub const TILE: f32 = 54.0;
/// More than fill a large screen twice over.
const MOST: usize = 600;

/// The picture `index` steps into a file, where a step is 2^`level` seconds.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Moment {
    pub asset: Id,
    pub level: i32,
    pub index: i64,
}

impl Moment {
    fn at(asset: &str, seconds: f64, tile_seconds: f64) -> Self {
        // Down to a frame or so.
        let level = tile_seconds.max(1e-6).log2().floor().clamp(-5.0, 6.0) as i32;
        Self { asset: asset.into(), level, index: (seconds.max(0.0) / 2f64.powi(level)).floor() as i64 }
    }

    pub fn step(&self) -> f64 {
        2f64.powi(self.level)
    }

    pub fn seconds(&self) -> f64 {
        self.index as f64 * self.step()
    }
}

#[derive(Default)]
pub struct Filmstrip {
    pictures: HashMap<Moment, Option<Pixels>>,
    /// Goes up with every picture or waveform that arrives, and when they are cleared.
    version: u64,
    loading: bool,
    /// What was in view when it was last looked over.
    seen: Option<(u64, u64, i64, u64)>,
}

impl Filmstrip {
    pub fn got(&mut self, moment: Moment, picture: Option<Pixels>) {
        self.pictures.insert(moment, picture);
        self.changed();
    }

    /// Something else the timeline draws from a file arrived: a thumbnail or a waveform.
    pub fn changed(&mut self) {
        self.version = self.version.wrapping_add(1);
    }

    /// No two projects that are open may have the same version.
    pub fn number_from(&mut self, first: u64) {
        self.version = first;
    }

    /// For another project. The version goes on, so nothing drawn for the last one is reused.
    pub fn clear(&mut self) {
        *self = Self { version: self.version.wrapping_add(1), ..Self::default() };
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn done(&mut self) {
        self.loading = false;
        self.seen = None;
    }
}

impl AppState {
    /// The best picture there is of `asset` at `seconds`, when each covers `tile_seconds`.
    pub fn picture_at(&self, asset: &str, seconds: f64, tile_seconds: f64) -> Option<&Pixels> {
        let close = Moment::at(asset, seconds, tile_seconds);
        if let Some(Some(picture)) = self.filmstrip.pictures.get(&close) {
            return Some(picture);
        }
        let few = self.clip_thumbs.get(asset)?;
        let length = self.history.project().asset(asset)?.duration.max(0.001);
        let at = (seconds / length * few.len() as f64).max(0.0) as usize;
        few.get(at.min(few.len().saturating_sub(1)))?.as_ref()
    }

    /// Asks for the pictures in view that are worth having and aren't there yet.
    pub fn load_details(&mut self) {
        if self.scene_mode || self.filmstrip.loading {
            return;
        }
        let window = self.timeline_window();
        let few = self.clip_thumbs.values().map(Vec::len).sum::<usize>() as u64;
        let seen = (self.zoom_ppf.to_bits(), self.history.revision(), window.0 as i64, few);
        if self.filmstrip.seen == Some(seen) {
            return;
        }
        self.filmstrip.seen = Some(seen);
        let mut wanted = self.moments_in(window);
        wanted.sort();
        wanted.dedup();
        if self.filmstrip.pictures.len() > MOST {
            self.filmstrip.pictures.retain(|moment, _| wanted.binary_search(moment).is_ok());
        }
        wanted.retain(|moment| !self.filmstrip.pictures.contains_key(moment));
        // One file at a time; the rest follow when it's done.
        let Some(first) = wanted.first().map(|m| m.asset.clone()) else { return };
        wanted.retain(|m| m.asset == first);
        let path: Option<PathBuf> = self.history.project().asset(&first).map(|a| a.path.clone());
        if let (Some(path), Some(sender)) = (path, self.jobs_sender()) {
            self.filmstrip.loading = true;
            jobs::spawn_details(sender, path, wanted);
        }
    }

    fn moments_in(&self, (from, to): (f32, f32)) -> Vec<Moment> {
        let p = self.history.project();
        let fps = f64::from(p.canvas.fps.max(1));
        let mut wanted = Vec::new();
        for clip in p.tracks.iter().filter(|t| t.kind == TrackKind::Video).flat_map(|t| &t.clips) {
            let ClipContent::Media { asset, source_in, speed, .. } = &clip.content else { continue };
            let Some(file) = p.asset(asset).filter(|a| a.kind == AssetKind::Video) else { continue };
            let Some(few) = self.clip_thumbs.get(asset).filter(|few| !few.is_empty()) else { continue };
            let per_point = f64::from(*speed) / self.zoom_ppf / fps;
            let tile_seconds = f64::from(TILE) * per_point;
            if file.duration / few.len() as f64 <= tile_seconds {
                continue;
            }
            let (x, w) = (clip.start as f64 * self.zoom_ppf, clip.duration as f64 * self.zoom_ppf);
            for i in tiles(x as f32, w as f32, from, to) {
                let seconds = source_in + f64::from(i as f32 * TILE + TILE / 2.0).min(w) * per_point;
                wanted.push(Moment::at(asset, seconds, tile_seconds));
            }
        }
        wanted
    }
}

/// Which tiles of a clip drawn at `x`, `w` wide, are between `from` and `to`.
pub fn tiles(x: f32, w: f32, from: f32, to: f32) -> std::ops::Range<usize> {
    let count = (w / TILE).ceil().max(0.0) as usize;
    let first = ((from - x) / TILE).floor().max(0.0) as usize;
    let last = ((to - x) / TILE).ceil().max(0.0) as usize;
    first.min(count)..last.min(count)
}
