//! What every platform's media engine shares: the public types, and the rules for sizes,
//! transitions and wrapping.

use genshorts_core::{Asset, AssetKind, CaptionCue, Clip, ClipContent, EditCommand, Frame, Highlight, Project, Rgba, TextAnimation, TextStyle, TrackKind, TransitionKind};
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

/// Returns `project` timed at `fps`, using `EditCommand::SetCanvas` so touching clips stay
/// touching. On error, returns the original project so the whole export uses its own fps.
pub(crate) fn project_at_fps(project: &Arc<Project>, fps: u32) -> Arc<Project> {
    let target = fps.max(1);
    if target == project.canvas.fps {
        return project.clone();
    }
    let mut converted = (**project).clone();
    let cmd = EditCommand::SetCanvas { width: None, height: None, fps: Some(target), background: None };
    match genshorts_core::apply(&mut converted, &cmd) {
        Ok(_) => Arc::new(converted),
        Err(_) => project.clone(),
    }
}

/// Info about a transition window active on a video track at `frame`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ActiveTransition {
    /// `None` for solo transitions (`Flash`, `DipToBlack`, `Zoom`) with nothing right before the clip.
    pub outgoing_idx: Option<usize>,
    pub incoming_idx: usize,
    pub kind: TransitionKind,
    /// Progress `0.0..=1.0` across the transition window.
    pub progress: f64,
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
/// Transitions live on the incoming clip and follow [`Clip::transition_reach`].
pub(crate) fn find_active_transition(clips: &[Clip], frame: Frame) -> Option<ActiveTransition> {
    for (i, curr) in clips.iter().enumerate() {
        let Some(tr) = curr.transition else {
            continue;
        };
        let prev = i.checked_sub(1).map(|p| &clips[p]);
        let Some((before, after)) = curr.transition_reach(prev) else {
            continue;
        };
        let total = before + after;
        if total <= 0 {
            continue;
        }
        let cut = curr.start;
        let win_start = cut - before;
        let win_end = cut + after;
        if frame >= win_start && frame < win_end {
            let outgoing_idx = prev
                .filter(|b| (curr.start - b.end()).abs() <= 1)
                .map(|_| i - 1);
            let raw = ((frame - win_start) as f64 + 0.5) / (total as f64);
            let progress = if outgoing_idx.is_none()
                && matches!(tr.kind, TransitionKind::Flash | TransitionKind::DipToBlack)
            {
                0.5 + 0.5 * raw
            } else {
                raw
            };
            return Some(ActiveTransition {
                outgoing_idx,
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
        let t = ((frame - word.start).max(0) as f64 / (fps.max(1.0) / 6.0)).clamp(0.0, 1.0);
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

    fn test_clip(id: &str, start: Frame, duration: Frame, kind: Option<(TransitionKind, Frame)>) -> Clip {
        Clip {
            id: id.into(),
            start,
            duration,
            content: ClipContent::Media { asset: "a".into(), source_in: 0.0, speed: 1.0, fit: genshorts_core::Fit::Fill },
            transform: genshorts_core::Transform::default(),
            volume: 1.0,
            fade_in: 0,
            fade_out: 0,
            transition: kind.map(|(kind, frames)| genshorts_core::Transition { kind, frames }),
            motion: genshorts_core::Motion::None,
            color: genshorts_core::ColorAdjust::default(),
            effects: Vec::new(),
            behind: false,
            duck: 0.0,
        }
    }

    #[test]
    fn short_clip_transitions_never_overlap() {
        let clips = vec![
            test_clip("a", 0, 30, None),
            test_clip("b", 30, 11, Some((TransitionKind::Crossfade, 20))),
            test_clip("c", 41, 30, Some((TransitionKind::Crossfade, 20))),
        ];
        // Cut 1 reaches (5, 6) -> frames 25..36. Cut 2 reaches (5, 6) -> frames 36..47.
        for f in 25..36 {
            let tr = find_active_transition(&clips, f).expect("first cut active");
            assert_eq!((tr.outgoing_idx, tr.incoming_idx), (Some(0), 1), "frame {f}");
        }
        for f in 36..47 {
            let tr = find_active_transition(&clips, f).expect("second cut active");
            assert_eq!((tr.outgoing_idx, tr.incoming_idx), (Some(1), 2), "frame {f}");
        }
        assert!(find_active_transition(&clips, 24).is_none());
        assert!(find_active_transition(&clips, 47).is_none());
    }

    #[test]
    fn solo_transitions_play_on_first_clip_and_after_gap() {
        // First clip: Flash (0.5..=1.0), after gap: DipToBlack (0.5..=1.0) and Zoom (0.0..=1.0).
        let clips = vec![
            test_clip("a", 0, 20, Some((TransitionKind::Flash, 12))),
            test_clip("b", 30, 20, Some((TransitionKind::DipToBlack, 12))),
            test_clip("c", 60, 20, Some((TransitionKind::Zoom, 12))),
            test_clip("d", 90, 20, Some((TransitionKind::Crossfade, 12))),
        ];
        // Flash on clip a: longest_transition(None) = (20+1)/2 = 10, reach = (0, 10).
        assert!(find_active_transition(&clips, 0).is_some());
        let first = find_active_transition(&clips, 0).unwrap();
        let last = find_active_transition(&clips, 9).unwrap();
        assert_eq!((first.outgoing_idx, first.incoming_idx, first.kind), (None, 0, TransitionKind::Flash));
        assert!((first.progress - 0.525).abs() < 1e-9);
        assert!((last.progress - 0.975).abs() < 1e-9);
        assert!(find_active_transition(&clips, 10).is_none());

        // DipToBlack after a gap: 0.5..=1.0.
        let dip = find_active_transition(&clips, 30).unwrap();
        assert_eq!((dip.outgoing_idx, dip.incoming_idx, dip.kind), (None, 1, TransitionKind::DipToBlack));
        assert!(dip.progress > 0.5 && dip.progress < 0.6);

        // Zoom after a gap: 0.0..=1.0.
        let zoom0 = find_active_transition(&clips, 60).unwrap();
        let zoom9 = find_active_transition(&clips, 69).unwrap();
        assert_eq!((zoom0.outgoing_idx, zoom0.incoming_idx, zoom0.kind), (None, 2, TransitionKind::Zoom));
        assert!((zoom0.progress - 0.05).abs() < 1e-9);
        assert!((zoom9.progress - 0.95).abs() < 1e-9);

        // Non-solo transition after a gap does not play.
        assert!(find_active_transition(&clips, 90).is_none());
    }

    #[test]
    fn project_at_fps_keeps_touching_clips_touching_and_falls_back_on_error() {
        let mut p = Project::default();
        p.canvas.fps = 24;
        // 3 clips of 1 frame, 1 frame, 2 frames -> naive rounding at 30 fps can drift; SetCanvas keeps them touching.
        let v1 = p.tracks.iter_mut().find(|t| t.id == "v1").unwrap();
        v1.clips.push(test_clip("c1", 0, 11, None));
        v1.clips.push(test_clip("c2", 11, 11, None));
        v1.clips.push(test_clip("c3", 22, 11, None));
        let p = Arc::new(p);

        let converted = project_at_fps(&p, 30);
        assert_eq!(converted.canvas.fps, 30);
        let clips = &converted.tracks.iter().find(|t| t.id == "v1").unwrap().clips;
        assert_eq!(clips[0].end(), clips[1].start);
        assert_eq!(clips[1].end(), clips[2].start);

        // Out-of-range fps (> 240) triggers an error in SetCanvas and falls back cleanly.
        let fallback = project_at_fps(&p, 999);
        assert_eq!(fallback.canvas.fps, 24);
        assert_eq!(fallback.duration(), p.duration());
    }

    #[test]
    fn spoken_word_pop_is_time_based_and_matches_30fps() {
        use genshorts_core::CaptionWord;
        let word = |start, end| CaptionWord { text: "hi".into(), start, end, asset: String::new(), index: 0, clip: String::new() };
        let cue30 = CaptionCue { start: 0, end: 30, words: vec![word(0, 30)] };
        let cue60 = CaptionCue { start: 0, end: 60, words: vec![word(0, 60)] };

        // Same elapsed time (0.0667s, 0.1s, 0.1667s) yields identical pop scale.
        for f30 in [0, 1, 2, 3, 4, 5, 10] {
            let (_, p30) = spoken_word(&cue30, Highlight::Pop, f30, 30.0);
            let (_, p60) = spoken_word(&cue60, Highlight::Pop, f30 * 2, 60.0);
            assert!((p30 - p60).abs() < 1e-9, "f30={f30}: p30={p30} vs p60={p60}");
        }
        // Check exact 30 fps value at frame 2 (t = 2/5 = 0.4, u = 0.8 -> 1.0 + 0.16 * (1 - 0.04) = 1.1536).
        let (_, p30_2) = spoken_word(&cue30, Highlight::Pop, 2, 30.0);
        assert!((p30_2 - 1.1536).abs() < 1e-9, "got {p30_2}");
    }
}
