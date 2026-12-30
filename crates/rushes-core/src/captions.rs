//! Captions: transcript words mapped through the timeline into on-screen cues.
use crate::model::{ClipContent, Frame, Id, Project, TrackKind};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CaptionWord {
    pub text: String,
    /// Timeline frames.
    pub start: Frame,
    pub end: Frame,
    /// Where this word lives, for editing: asset id and index in its transcript.
    pub asset: Id,
    pub index: usize,
    pub clip: Id,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CaptionCue {
    pub start: Frame,
    pub end: Frame,
    pub words: Vec<CaptionWord>,
}

/// Every spoken word audible on the timeline, in timeline order: walks unmuted video tracks' and
/// audio tracks' media clips whose asset has a transcript, maps source times through
/// `source_in`/`speed`, keeps a word when its midpoint is inside the clip, clamps to clip edges.
pub fn timeline_words(project: &Project) -> Vec<CaptionWord> {
    let fps = f64::from(project.canvas.fps);
    if fps <= 0.0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for track in &project.tracks {
        if track.muted || !matches!(track.kind, TrackKind::Video | TrackKind::Audio) {
            continue;
        }
        for clip in &track.clips {
            let ClipContent::Media { asset: asset_id, source_in, speed, .. } = &clip.content else {
                continue;
            };
            let speed_f64 = f64::from(*speed);
            if !speed_f64.is_finite() || speed_f64 <= 0.0 || !source_in.is_finite() {
                continue;
            }
            let Some(asset) = project.asset(asset_id) else {
                continue;
            };
            let Some(transcript) = &asset.transcript else {
                continue;
            };
            let clip_end = clip.end();
            let src_start = *source_in;
            let src_end = src_start + (clip.duration as f64 / fps) * speed_f64;

            for (index, word) in transcript.words.iter().enumerate() {
                if word.text.trim().is_empty() || !word.start.is_finite() || !word.end.is_finite() {
                    continue;
                }
                let mid = 0.5 * (word.start + word.end);
                // Half-open interval ensures a word sitting exactly on a split boundary belongs
                // to only one half of the split clip.
                if mid < src_start || mid >= src_end {
                    continue;
                }
                let map = |t: f64| -> Frame {
                    clip.start + (((t - src_start) / speed_f64) * fps).round() as Frame
                };
                let max_start = (clip_end - 1).max(clip.start);
                let start = map(word.start).clamp(clip.start, max_start);
                let mut end = map(word.end).clamp(clip.start, clip_end);
                if end <= start {
                    end = (start + 1).min(clip_end);
                }
                out.push(CaptionWord {
                    text: word.text.clone(),
                    start,
                    end,
                    asset: asset_id.clone(),
                    index,
                    clip: clip.id.clone(),
                });
            }
        }
    }
    out.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then_with(|| a.end.cmp(&b.end))
            .then_with(|| a.asset.cmp(&b.asset))
            .then_with(|| a.index.cmp(&b.index))
            .then_with(|| a.clip.cmp(&b.clip))
    });
    out
}

fn ends_sentence(text: &str) -> bool {
    let trimmed = text.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ']' | '\u{201D}' | '\u{2019}')
    });
    trimmed.ends_with(['.', '!', '?', '…'])
}

/// Groups words into cues by `style.caption.max_words`, breaking on pauses over 0.6 s, after
/// sentence punctuation, and between clips of different assets. A cue lasts until the next cue
/// starts or 0.4 s after its last word, whichever is first; cues never overlap. Empty when
/// captions are off.
pub fn caption_cues(project: &Project) -> Vec<CaptionCue> {
    if !project.captions.enabled {
        return Vec::new();
    }
    let words = timeline_words(project);
    if words.is_empty() {
        return Vec::new();
    }
    let max_words = project.style.caption.max_words.max(1) as usize;
    let tail_frames = project.frames(0.4);

    let mut groups: Vec<Vec<CaptionWord>> = Vec::new();
    let mut current: Vec<CaptionWord> = Vec::new();

    for word in words {
        if let Some(prev) = current.last() {
            let pause = project.seconds(word.start - prev.end);
            let should_break = current.len() >= max_words
                || pause > 0.6
                || ends_sentence(&prev.text)
                || word.asset != prev.asset;
            if should_break {
                groups.push(std::mem::take(&mut current));
            }
        }
        current.push(word);
    }
    if !current.is_empty() {
        groups.push(current);
    }

    let mut cues = Vec::with_capacity(groups.len());
    for i in 0..groups.len() {
        let start = groups[i][0].start;
        let last_end = groups[i].iter().map(|w| w.end).max().unwrap_or(start);
        let natural_end = last_end.saturating_add(tail_frames);
        let end = match groups.get(i + 1) {
            Some(next) => natural_end.min(next[0].start).max(start),
            None => natural_end.max(start),
        };
        cues.push(CaptionCue { start, end, words: std::mem::take(&mut groups[i]) });
    }
    cues
}

fn format_srt_time(seconds: f64) -> String {
    let total_ms = (seconds.max(0.0) * 1000.0).round() as u64;
    let hh = total_ms / 3_600_000;
    let mm = (total_ms % 3_600_000) / 60_000;
    let ss = (total_ms % 60_000) / 1000;
    let ms = total_ms % 1000;
    format!("{hh:02}:{mm:02}:{ss:02},{ms:03}")
}

/// SubRip text of [`caption_cues`].
pub fn to_srt(project: &Project) -> String {
    let cues = caption_cues(project);
    let mut out = String::new();
    for (i, cue) in cues.iter().enumerate() {
        let start = format_srt_time(project.seconds(cue.start));
        let end = format_srt_time(project.seconds(cue.end));
        let text: Vec<&str> = cue.words.iter().map(|w| w.text.as_str()).collect();
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&format!("{}\n{start} --> {end}\n{}\n", i + 1, text.join(" ")));
    }
    out
}
