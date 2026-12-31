//! What every platform's media engine shares: the public types, and the rules for sizes,
//! transitions and wrapping.

use genshorts_core::{Asset, AssetKind, CaptionCue, Clip, ClipContent, Frame, Highlight, Project, Rgba, TextAnimation, TextStyle, TrackKind, TransitionKind};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug, PartialEq)]
pub struct MediaInfo {
    pub kind: AssetKind,
    pub duration: f64,
    /// Upright (preferredTransform / EXIF orientation applied).
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub has_audio: bool,
}

impl MediaInfo {
    /// An asset with an empty id, ready for `EditCommand::AddAsset`.
    pub fn into_asset(self, path: &Path) -> Asset {
        Asset {
            id: String::new(),
            path: path.to_path_buf(),
            name: path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            kind: self.kind,
            duration: self.duration,
            width: self.width,
            height: self.height,
            fps: self.fps,
            has_audio: self.has_audio,
            transcript: None, credit: None,
        }
    }
}

/// Upright RGBA8, premultiplied, sRGB, tightly packed.
#[derive(Clone, Debug, PartialEq)]
pub struct ThumbImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FontInfo {
    pub family: String,
    /// Available weights, 100..=900, sorted.
    pub weights: Vec<u16>,
}

#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportCodec {
    H264,
    Hevc,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExportSettings {
    /// Shorter side in pixels: 720, 1080 or 2160. The aspect comes from the canvas.
    pub short_side: u32,
    pub fps: u32,
    pub codec: ExportCodec,
    /// Video bits per second; None picks a high-quality rate for the size and fps.
    pub bitrate: Option<u32>,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self { short_side: 1080, fps: 30, codec: ExportCodec::H264, bitrate: None }
    }
}

pub(crate) fn default_bitrate(w: u32, h: u32, fps: u32, codec: ExportCodec) -> u32 {
    // Anchor: 1080x1920 @ 30fps ≈ 12 Mbps H.264, ~8 Mbps HEVC.
    let pixels = (w as f64) * (h as f64);
    let ref_pixels = 1080.0 * 1920.0;
    let base_bps = match codec {
        ExportCodec::H264 => 12_000_000.0,
        ExportCodec::Hevc => 8_000_000.0,
    };
    let fps_scale = (fps.max(1) as f64 / 30.0).powf(0.75);
    let bps = base_bps * (pixels / ref_pixels) * fps_scale;
    bps.clamp(1_500_000.0, 80_000_000.0).round() as u32
}

/// Computes even output dimensions whose longest side is at most `max_side`.
pub(crate) fn output_dimensions_from_max_side(canvas_w: u32, canvas_h: u32, max_side: u32) -> (u32, u32) {
    let cw = canvas_w.max(2) as f64;
    let ch = canvas_h.max(2) as f64;
    let max_s = max_side.max(2) as f64;
    let longest = cw.max(ch);
    let scale = if longest > max_s { max_s / longest } else { 1.0 };
    let w = round_even((cw * scale).round() as u32);
    let h = round_even((ch * scale).round() as u32);
    (w, h)
}

/// Computes even output dimensions from `short_side` and the canvas aspect ratio.
pub(crate) fn output_dimensions_from_short_side(canvas_w: u32, canvas_h: u32, short_side: u32) -> (u32, u32) {
    let cw = canvas_w.max(2) as f64;
    let ch = canvas_h.max(2) as f64;
    let s = short_side.max(2) as f64;
    let (w, h) = if cw <= ch {
        (s, s * ch / cw)
    } else {
        (s * cw / ch, s)
    };
    (round_even(w.round() as u32), round_even(h.round() as u32))
}

pub(crate) fn round_even(v: u32) -> u32 {
    let v = v.max(2);
    if v.is_multiple_of(2) { v } else { v + 1 }
}

/// Info about a transition window active on a video track at `frame`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ActiveTransition {
    pub outgoing_idx: usize,
    pub incoming_idx: usize,
    pub kind: TransitionKind,
    /// Progress `0.0..=1.0` across the transition window.
    pub progress: f64,
}

/// Computes the exact half-window `(before_cut, after_cut)` for a transition of length `frames`.
pub(crate) fn transition_halves(frames: Frame) -> (Frame, Frame) {
    let f = frames.max(0);
    let before = f / 2;
    let after = f - before;
    (before, after)
}

/// What goes behind the people in the main video at `frame`: the main track's index, and the
/// clips. None when there is nothing to put there.
pub(crate) fn behind_people(project: &Project, frame: Frame) -> Option<(usize, Vec<&Clip>)> {
    let main = project.tracks.iter().position(|t| t.kind == TrackKind::Video)?;
    if project.tracks[main].hidden {
        return None;
    }
    let clips: Vec<&Clip> = project
        .tracks
        .iter()
        .enumerate()
        .filter(|(i, t)| *i != main && !t.hidden && t.kind != TrackKind::Audio)
        .flat_map(|(_, t)| &t.clips)
        .filter(|c| c.behind && c.contains(frame))
        .collect();
    (!clips.is_empty()).then_some((main, clips))
}

/// Finds whether a video track is inside a transition window at `frame`.
/// Transitions live on the incoming clip and are centered on `incoming.start`.
pub(crate) fn find_active_transition(clips: &[Clip], frame: Frame) -> Option<ActiveTransition> {
    for i in 1..clips.len() {
        let prev = &clips[i - 1];
        let curr = &clips[i];
        let Some(tr) = curr.transition else {
            continue;
        };
        if tr.frames <= 0 || curr.duration <= 0 || prev.duration <= 0 {
            continue;
        }
        // Only treat adjacent clips (or tiny 1-frame rounding) as a transition cut.
        if (curr.start - prev.end()).abs() > 1 {
            continue;
        }
        let max_len = (prev.duration * 2).min(curr.duration * 2).min(tr.frames);
        if max_len <= 0 {
            continue;
        }
        let (before, after) = transition_halves(max_len);
        let cut = curr.start;
        let win_start = cut - before;
        let win_end = cut + after;
        if frame >= win_start && frame < win_end {
            let progress = ((frame - win_start) as f64 + 0.5) / (max_len as f64);
            return Some(ActiveTransition {
                outgoing_idx: i - 1,
                incoming_idx: i,
                kind: tr.kind,
                progress: progress.clamp(0.0, 1.0),
            });
        }
    }
    None
}

/// `preferred` if it reads on `background` (WCAG contrast of 3 or more), else near-black or white.
pub(crate) fn readable_on(background: Rgba, preferred: Rgba) -> Rgba {
    let luminance = |c: Rgba| {
        let lin = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    };
    let contrast = |a: Rgba| {
        let (x, y) = (luminance(a), luminance(background));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    };
    let ink = Rgba { r: 0.07, g: 0.07, b: 0.07, a: 1.0 };
    if contrast(preferred) >= 3.0 {
        preferred
    } else if contrast(ink) > contrast(Rgba::WHITE) {
        ink
    } else {
        Rgba::WHITE
    }
}

/// Breaks words into the fewest lines that fit, then evens them out so no word is left alone.
pub(crate) fn balanced_lines(
    words: &[(usize, String)],
    max_width: f64,
    measure: &dyn Fn(&str) -> f64,
) -> Vec<Vec<(usize, String)>> {
    let fill = |limit: f64| {
        let mut lines: Vec<Vec<(usize, String)>> = Vec::new();
        let mut text = String::new();
        for word in words {
            let longer = if text.is_empty() { word.1.clone() } else { format!("{text} {}", word.1) };
            match lines.last_mut() {
                Some(line) if measure(&longer) <= limit => {
                    line.push(word.clone());
                    text = longer;
                }
                _ => {
                    lines.push(vec![word.clone()]);
                    text = word.1.clone();
                }
            }
        }
        lines
    };
    let mut best = fill(max_width);
    if best.len() < 2 || words.len() > 40 {
        return best;
    }
    let (mut low, mut high) = (0.0, max_width);
    for _ in 0..8 {
        let mid = (low + high) / 2.0;
        let lines = fill(mid);
        // A single word wider than `mid` would stick out past the others.
        let fits = lines.len() == best.len()
            && lines.iter().all(|l| {
                l.len() > 1 || measure(&l[0].1) <= mid
            });
        if fits {
            best = lines;
            high = mid;
        } else {
            low = mid;
        }
    }
    best
}

/// Checks whether a project references any missing media files on disk (for export errors).
pub(crate) fn find_missing_media(project: &Project) -> Option<String> {
    for track in &project.tracks {
        if track.kind == TrackKind::Text || (track.hidden && track.muted) {
            continue;
        }
        for clip in &track.clips {
            if let ClipContent::Media { asset: asset_id, .. } = &clip.content
                && let Some(asset) = project.asset(asset_id)
                && !asset.path.exists()
            {
                return Some(format!(
                    "missing media file: {} (asset {:?})",
                    asset.path.display(),
                    asset.name
                ));
            }
        }
    }
    None
}

/// The word being spoken in a cue at `frame`, and how large it is drawn.
pub(crate) fn spoken_word(cue: &CaptionCue, highlight: Highlight, frame: Frame, fps: f64) -> (Option<usize>, f64) {
    // Karaoke keeps the last word started; the others also hold on briefly between words.
    let active = match highlight {
        Highlight::None => None,
        Highlight::Karaoke => cue.words.iter().rposition(|w| frame >= w.start),
        _ => cue
            .words
            .iter()
            .position(|w| frame >= w.start && frame < w.end)
            .or_else(|| cue.words.iter().rposition(|w| frame >= w.start && (frame - w.end) < (fps * 0.25) as i64)),
    };
    let word = active.filter(|_| highlight == Highlight::Pop).and_then(|i| cue.words.get(i));
    let pop = word.map_or(1.0, |word| {
        let t = ((frame - word.start).max(0) as f64 / 5.0).clamp(0.0, 1.0);
        // Quick overshoot 1.0 -> 1.16 -> 1.09
        if t < 0.5 {
            let u = t / 0.5;
            1.0 + 0.16 * (1.0 - (1.0 - u) * (1.0 - u))
        } else {
            1.16 - 0.07 * (t - 0.5) / 0.5
        }
    });
    (active, pop)
}

/// How many characters a typewriter has typed. None when all of them, or when nothing is typed.
pub(crate) fn typed_chars(style: &TextStyle, total: usize, age: Frame, over: f64) -> Option<usize> {
    if style.animation != TextAnimation::Typewriter {
        return None;
    }
    let t = (age as f64 / over.max(1.0)).clamp(0.0, 1.0);
    let shown = (t * total as f64).ceil() as usize;
    (shown < total).then_some(shown.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapping_leaves_no_word_alone() {
        let words: Vec<(usize, String)> =
            "captions because most people".split(' ').map(String::from).enumerate().collect();
        let lines = balanced_lines(&words, 22.0, &|t| t.len() as f64);
        let text: Vec<String> =
            lines.iter().map(|l| l.iter().map(|w| w.1.as_str()).collect::<Vec<_>>().join(" ")).collect();
        assert_eq!(text, ["captions because", "most people"]);
        assert_eq!(balanced_lines(&words, 100.0, &|t| t.len() as f64).len(), 1);
    }

    #[test]
    fn boxed_word_stays_readable() {
        let yellow = Rgba { r: 1.0, g: 0.84, b: 0.2, a: 1.0 };
        assert!(readable_on(yellow, Rgba::WHITE).r < 0.2);
        assert_eq!(readable_on(Rgba { r: 0.8, g: 0.0, b: 0.1, a: 1.0 }, Rgba::WHITE), Rgba::WHITE);
    }
}
