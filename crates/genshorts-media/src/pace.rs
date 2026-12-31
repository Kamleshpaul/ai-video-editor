//! How a finished video is cut: where its shots change, and one picture that shows them all.
use crate::{MediaError, Result, ThumbImage, engine::small_frames, probe, thumbnails};
use std::path::Path;

/// Frames are compared this small: enough to tell shots apart, blind to grain and small motion.
const SIDE: u32 = 32;
/// Mean change per channel (0..=255) below which two frames are never different shots.
const LEAST_CHANGE: f32 = 18.0;
/// A cut also stands out this much from the movement around it.
const STANDS_OUT: f32 = 3.0;
const SHORTEST_SHOT: f64 = 0.2;

#[derive(Clone, Debug, PartialEq)]
pub struct Pace {
    /// How much of the video was looked at.
    pub seconds: f64,
    /// When each new shot starts, not counting the first.
    pub cuts: Vec<f64>,
}

impl Pace {
    pub fn average_shot(&self) -> f64 {
        self.seconds / (self.cuts.len() + 1) as f64
    }

    /// The middle of each shot, thinned out evenly to at most `most`.
    pub fn shot_middles(&self, most: usize) -> Vec<f64> {
        let mut edges = vec![0.0];
        edges.extend(&self.cuts);
        edges.push(self.seconds);
        let mut middles: Vec<f64> = edges.windows(2).map(|e| (e[0] + e[1]) / 2.0).collect();
        if middles.len() < most.min(4) {
            // Few cuts: look along the video instead.
            middles = (0..4).map(|i| self.seconds * (f64::from(i) + 0.5) / 4.0).collect();
        }
        let n = middles.len();
        if n > most { (0..most).map(|i| middles[i * n / most]).collect() } else { middles }
    }
}

/// *Blocking.* Finds the hard cuts in the first `limit` seconds. Fades and dissolves don't count.
pub fn pace(path: &Path, limit: f64) -> Result<Pace> {
    let info = probe(path)?;
    let seconds = info.duration.min(limit);
    let changes = frame_changes(path, seconds)?;
    Ok(Pace { seconds, cuts: find_cuts(&changes) })
}

/// Time of each frame and how much it differs from the one before.
fn frame_changes(path: &Path, seconds: f64) -> Result<Vec<(f64, f32)>> {
    let mut changes = Vec::new();
    let mut before: Option<ThumbImage> = None;
    small_frames(path, SIDE, seconds, &mut |time, frame| {
        if let Some(before) = &before {
            changes.push((time, difference(before, &frame)));
        }
        before = Some(frame);
    })?;
    Ok(changes)
}

fn difference(a: &ThumbImage, b: &ThumbImage) -> f32 {
    let total: u32 = a.rgba.iter().zip(&b.rgba).map(|(a, b)| u32::from(a.abs_diff(*b))).sum();
    // Alpha never changes, so three of every four bytes count.
    total as f32 / (a.rgba.len().max(4) as f32 * 0.75)
}

fn find_cuts(changes: &[(f64, f32)]) -> Vec<f64> {
    let mut cuts: Vec<f64> = Vec::new();
    for (i, &(time, change)) in changes.iter().enumerate() {
        let around = changes[i.saturating_sub(4)..(i + 5).min(changes.len())].iter().map(|c| c.1);
        // The change itself is among them.
        let others = (around.clone().sum::<f32>() - change) / (around.count().max(2) - 1) as f32;
        let far_enough = time - cuts.last().copied().unwrap_or(0.0) >= SHORTEST_SHOT;
        if change >= LEAST_CHANGE && change >= others * STANDS_OUT && far_enough {
            cuts.push(time);
        }
    }
    cuts
}

/// *Blocking.* Frames at `times` side by side in reading order, each cell about 480 on its longer
/// side: one picture an agent can take in at a glance.
pub fn contact_sheet(path: &Path, times: &[f64]) -> Result<ThumbImage> {
    let info = probe(path)?;
    let (columns, height) = if info.height > info.width { (4, 480) } else { (3, 270) };
    let mut cells: Vec<ThumbImage> = Vec::new();
    thumbnails(path, times, height, &mut |_, image| {
        cells.push(image);
        true
    })?;
    let first = cells.first().ok_or_else(|| MediaError::Message(format!("No pictures in {}", path.display())))?;
    let (w, h) = (first.width as usize, first.height as usize);
    let columns = cells.len().min(columns);
    let (width, height) = (w * columns, h * cells.len().div_ceil(columns));
    let mut rgba = [0, 0, 0, 255].repeat(width * height);
    for (i, cell) in cells.iter().enumerate() {
        let (left, top) = (i % columns * w, i / columns * h);
        let row = cell.width as usize * 4;
        for (y, line) in cell.rgba.chunks_exact(row).take(h).enumerate() {
            let at = ((top + y) * width + left) * 4;
            let n = row.min(w * 4);
            rgba[at..at + n].copy_from_slice(&line[..n]);
        }
    }
    Ok(ThumbImage { width: width as u32, height: height as u32, rgba })
}
