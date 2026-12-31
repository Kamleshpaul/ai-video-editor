//! Captions: transcript words mapped through the timeline into on-screen cues.
use crate::model::{ClipContent, Frame, Id, Project, TrackKind, Word};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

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

/// Every spoken word audible on the timeline and not hidden from captions, in timeline order:
/// walks unmuted video tracks' and audio tracks' media clips whose asset has a transcript, maps
/// source times through `source_in`/`speed`, keeps a word when its midpoint is inside the clip,
/// clamps to clip edges. A word heard from two clips at once is there once.
pub fn timeline_words(project: &Project) -> Vec<CaptionWord> {
    let mut words = said(project);
    words.retain(|w| !w.text.trim().is_empty());
    words
}

#[derive(Clone, Copy)]
enum WordOrder {
    /// Every word is finite with `end >= start` and non-decreasing midpoint.
    SortedByMid,
    /// Every word is finite with `end >= start` and non-decreasing `start`; `max_dur` is the
    /// largest `end - start`.
    SortedByStart { max_dur: f64 },
    /// Unsorted, non-finite, or inverted times (e.g. damaged file): scan all words linearly.
    Unsorted,
}

fn classify_words(words: &[Word]) -> WordOrder {
    let mut by_mid = true;
    let mut by_start = true;
    let mut max_dur = 0.0f64;
    let mut prev_start = f64::NEG_INFINITY;
    let mut prev_mid = f64::NEG_INFINITY;
    for w in words {
        if !w.start.is_finite() || !w.end.is_finite() || w.end < w.start {
            return WordOrder::Unsorted;
        }
        let mid = 0.5 * (w.start + w.end);
        if !mid.is_finite() {
            return WordOrder::Unsorted;
        }
        let dur = w.end - w.start;
        if dur > max_dur {
            max_dur = dur;
        }
        if w.start < prev_start {
            by_start = false;
        }
        if mid < prev_mid {
            by_mid = false;
        }
        if !by_mid && !by_start {
            return WordOrder::Unsorted;
        }
        prev_start = w.start;
        prev_mid = mid;
    }
    if by_mid {
        WordOrder::SortedByMid
    } else if by_start && max_dur.is_finite() {
        WordOrder::SortedByStart { max_dur }
    } else {
        WordOrder::Unsorted
    }
}

/// Range of word indices in `words` that may contain words with midpoint in `[src_start, src_end)`.
fn candidate_word_range(words: &[Word], order: WordOrder, src_start: f64, src_end: f64) -> std::ops::Range<usize> {
    if src_end <= src_start {
        return 0..0;
    }
    match order {
        WordOrder::SortedByMid => {
            let lo = words.partition_point(|w| 0.5 * (w.start + w.end) < src_start);
            let hi = words.partition_point(|w| 0.5 * (w.start + w.end) < src_end);
            lo..hi.max(lo)
        }
        WordOrder::SortedByStart { max_dur } => {
            let lo = if max_dur > 1e6 {
                0
            } else {
                // `mid <= start + 0.5 * max_dur <= start + max_dur`, so words before `lo`
                // cannot reach `src_start`.
                words.partition_point(|w| w.start + max_dur < src_start)
            };
            let hi = words.partition_point(|w| w.start < src_end);
            lo..hi.max(lo)
        }
        WordOrder::Unsorted => 0..words.len(),
    }
}

/// The same with the words hidden from captions.
fn said(project: &Project) -> Vec<CaptionWord> {
    let fps = f64::from(project.canvas.fps);
    if fps <= 0.0 {
        return Vec::new();
    }
    let mut orders: HashMap<&str, (&[Word], WordOrder)> = HashMap::new();
    for asset in &project.assets {
        if let Some(transcript) = &asset.transcript {
            let words = transcript.words.as_slice();
            orders.insert(asset.id.as_str(), (words, classify_words(words)));
        }
    }
    if orders.is_empty() {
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
            if clip.volume <= 0.0 {
                continue;
            }
            let speed_f64 = f64::from(*speed);
            if !speed_f64.is_finite() || speed_f64 <= 0.0 || !source_in.is_finite() {
                continue;
            }
            let Some(&(words, order)) = orders.get(asset_id.as_str()) else {
                continue;
            };
            let clip_end = clip.end();
            let src_start = *source_in;
            let src_end = src_start + (clip.duration as f64 / fps) * speed_f64;
            let range = candidate_word_range(words, order, src_start, src_end);

            for index in range {
                let word = &words[index];
                if !word.start.is_finite() || !word.end.is_finite() {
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
    let mut heard: HashMap<(Id, usize), Frame> = HashMap::new();
    out.retain(|w| {
        let until = heard.entry((w.asset.clone(), w.index)).or_insert(Frame::MIN);
        let again = w.start < *until;
        *until = (*until).max(w.end);
        !again
    });
    out
}

/// How much someone is speaking, as straight lines between `(second, 0..=1)` points in order;
/// empty when nobody does. It rises just before the first word and falls after the last one, and
/// short breaths don't count as silence. What is itself turned down for speech is not speech.
pub fn speech_curve(project: &Project) -> Vec<(f64, f64)> {
    const BREATH: f64 = 0.6;
    const RISE: f64 = 0.15;
    const FALL: f64 = 0.35;
    let fps = f64::from(project.canvas.fps.max(1));
    let ducked: HashSet<&str> = project
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter(|c| c.duck > 0.0)
        .map(|c| c.id.as_str())
        .collect();
    let mut spans: Vec<(f64, f64)> = Vec::new();
    for word in said(project) {
        if ducked.contains(word.clip.as_str()) {
            continue;
        }
        let (from, to) = (word.start as f64 / fps, word.end as f64 / fps);
        match spans.last_mut() {
            Some(last) if from - last.1 < BREATH => last.1 = last.1.max(to),
            _ => spans.push((from, to)),
        }
    }
    spans.iter().flat_map(|&(from, to)| [(from - RISE, 0.0), (from, 1.0), (to, 1.0), (to + FALL, 0.0)]).collect()
}

/// The value of such a curve at a second.
pub fn curve_at(curve: &[(f64, f64)], second: f64) -> f64 {
    let next = curve.partition_point(|p| p.0 <= second);
    match (next.checked_sub(1).and_then(|i| curve.get(i)), curve.get(next)) {
        (Some(a), Some(b)) => a.1 + (b.1 - a.1) * (second - a.0) / (b.0 - a.0).max(1e-9),
        (Some(p), None) | (None, Some(p)) => p.1,
        (None, None) => 0.0,
    }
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
        if let (Some(first), Some(prev)) = (current.first(), current.last()) {
            let pause = project.seconds(word.start - prev.end);
            let should_break = current.len() >= max_words
                || pause > 0.6
                || ends_sentence(&prev.text)
                || word.asset != prev.asset;
            // Words that start together stay together, or the first cue would get no time at all.
            if should_break && word.start > first.start {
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
