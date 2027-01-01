//! Shared timeline range-cutting routine used by `CutRange`, `CutWords`, `RemoveSilences`,
//! and v1 ripple deletes.
use crate::edit::validate::{
    asset_not_found, check_f64, check_frame, clip_not_found, drop_dangling_transitions,
    find_clip_pos, locked_track_err, max_frames_for_media, MAX_FRAMES, MAX_SECONDS,
};
use crate::edit::{EditError, EditOutcome};
use crate::model::*;
use serde::{Deserialize, Serialize};

/// Skips shorter than this (in timeline seconds) are ignored when listing removed cuts.
pub const MIN_CUT_SECONDS: f64 = 0.1;

/// A place on a track where two touching clips skip part of the same source file at the same speed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemovedCut {
    pub track: Id,
    pub left_clip: Id,
    pub right_clip: Id,
    /// Timeline frame where the two clips meet.
    pub at: Frame,
    /// First skipped second in the source file.
    pub source_from: f64,
    /// End of the skipped span in the source file.
    pub source_to: f64,
    /// Timeline seconds that bringing this cut back restores.
    pub seconds: f64,
    /// Timeline frames that bringing this cut back restores.
    pub frames: Frame,
    /// Spoken words skipped between the two clips.
    pub words: Vec<String>,
}

impl RemovedCut {
    /// Joins the skipped words into a short preview, ending with `…` when longer than `max_chars`.
    pub fn words_preview(&self, max_chars: usize) -> String {
        let joined = self.words.join(" ");
        if joined.chars().count() <= max_chars {
            return joined;
        }
        let take = max_chars.saturating_sub(1);
        let cut: String = joined.chars().take(take).collect();
        let trimmed = cut.rfind(' ').filter(|&i| i >= take / 2).map_or(cut.as_str(), |i| &cut[..i]);
        format!("{}…", trimmed.trim_end_matches([',', '.', ';', ':']))
    }
}

/// Checks whether the join between `track.clips[left_idx]` and `track.clips[left_idx + 1]` skips
/// at least [`MIN_CUT_SECONDS`] of the same non-image asset at the same speed.
pub fn removed_cut_between(project: &Project, track: &Track, left_idx: usize) -> Option<RemovedCut> {
    let left = track.clips.get(left_idx)?;
    let right = track.clips.get(left_idx + 1)?;
    let (asset_id, src_from, src_to, _speed, frames) =
        skip_between(project, left, right, true)?;
    let fps = f64::from(project.canvas.fps.max(1));
    let seconds = frames as f64 / fps;
    let words = project
        .asset(asset_id)
        .and_then(|a| a.transcript.as_ref())
        .map(|t| {
            t.words
                .iter()
                .filter(|w| {
                    let mid = 0.5 * (w.start + w.end);
                    mid >= src_from && mid < src_to && !w.text.trim().is_empty()
                })
                .map(|w| w.text.trim().to_string())
                .collect()
        })
        .unwrap_or_default();
    Some(RemovedCut {
        track: track.id.clone(),
        left_clip: left.id.clone(),
        right_clip: right.id.clone(),
        at: right.start,
        source_from: src_from,
        source_to: src_to,
        seconds,
        frames,
        words,
    })
}

/// How many frames the cut after `track.clips[left_idx]` skips, without looking up its words:
/// cheap enough to ask for every clip on every frame drawn.
pub fn skipped_frames(project: &Project, track: &Track, left_idx: usize) -> Option<Frame> {
    let (left, right) = (track.clips.get(left_idx)?, track.clips.get(left_idx + 1)?);
    skip_between(project, left, right, true).map(|(.., frames)| frames)
}

/// Lists every join on every non-text track where at least [`MIN_CUT_SECONDS`] of source was skipped.
pub fn removed_cuts(project: &Project) -> Vec<RemovedCut> {
    let mut out = Vec::new();
    for track in &project.tracks {
        if track.kind == TrackKind::Text || track.clips.len() < 2 {
            continue;
        }
        for i in 0..track.clips.len() - 1 {
            if let Some(cut) = removed_cut_between(project, track, i) {
                out.push(cut);
            }
        }
    }
    out
}

/// Returns `(asset_id, src_from, src_to, speed, timeline_frames)` if `left` and `right` touch and
/// skip source footage from the same non-image asset at the same speed.
fn skip_between<'a>(
    project: &Project,
    left: &'a Clip,
    right: &'a Clip,
    ignore_tiny: bool,
) -> Option<(&'a str, f64, f64, f64, Frame)> {
    if left.end() != right.start {
        return None;
    }
    let (
        ClipContent::Media { asset: la, source_in: lin, speed: ls, .. },
        ClipContent::Media { asset: ra, source_in: rin, speed: rs, .. },
    ) = (&left.content, &right.content)
    else {
        return None;
    };
    if la != ra {
        return None;
    }
    let speed = f64::from(*ls);
    if !speed.is_finite() || speed <= 0.0 || (speed - f64::from(*rs)).abs() > 1e-4 {
        return None;
    }
    let asset = project.asset(la)?;
    if asset.kind == AssetKind::Image {
        return None;
    }
    let fps = f64::from(project.canvas.fps.max(1));
    let left_src_out = lin + (left.duration as f64 / fps) * speed;
    let skip_source = rin - left_src_out;
    if !skip_source.is_finite() || skip_source <= 0.0 {
        return None;
    }
    let frames = ((skip_source / speed) * fps).round() as Frame;
    if frames <= 0 {
        return None;
    }
    if ignore_tiny && (frames as f64 / fps) < MIN_CUT_SECONDS - 1e-6 {
        return None;
    }
    Some((la.as_str(), left_src_out, *rin, speed, frames))
}

fn clips_can_merge(left: &Clip, right: &Clip) -> bool {
    let same_fit = matches!(
        (&left.content, &right.content),
        (ClipContent::Media { fit: lf, .. }, ClipContent::Media { fit: rf, .. }) if lf == rf
    );
    same_fit
        && left.transform == right.transform
        && left.volume == right.volume
        && left.motion == right.motion
        && left.color == right.color
        && left.effects == right.effects
        && left.behind == right.behind
        && left.duck == right.duck
        && right.transition.is_none()
        && right.glide == 0
        && left.fade_out == 0
        && right.fade_in == 0
}

/// Restores `frames` at the join between `track.clips[li]` and `track.clips[li + 1]`, merging them
/// when their looks match and there is no transition or inner fade at the join, otherwise growing
/// `left` and shifting `right` (keeping both clips' looks and any transition). Always shifts clips
/// after `right` later by `frames`.
fn restore_pair_on_track(track: &mut Track, li: usize, frames: Frame) {
    let ri = li + 1;
    let merge = clips_can_merge(&track.clips[li], &track.clips[ri]);
    if merge {
        let right = track.clips.remove(ri);
        let left = &mut track.clips[li];
        left.duration += frames + right.duration;
        left.fade_out = right.fade_out;
        for c in &mut track.clips[li + 1..] {
            c.start = c.start.saturating_add(frames);
        }
    } else {
        track.clips[li].duration += frames;
        for c in &mut track.clips[ri..] {
            c.start = c.start.saturating_add(frames);
        }
    }
    drop_dangling_transitions(track);
}

/// Reverses a cut of `frames` at `at` on a follower (non-audio) track.
/// - If two clips meet at `at` with a matching source skip, restores that join too.
/// - Clips starting at or after `at` move later by `frames`.
/// - A clip spanning `at` stays whole (no hole): titles and images grow by `frames`; videos grow
///   by `frames` when their source has room, otherwise keep their length.
fn restore_follower_track(
    project: &mut Project,
    ti: usize,
    at: Frame,
    frames: Frame,
    images: &[Id],
) {
    let fps = f64::from(project.canvas.fps.max(1));
    let matching_join = (0..project.tracks[ti].clips.len().saturating_sub(1)).find(|&i| {
        let left = &project.tracks[ti].clips[i];
        let right = &project.tracks[ti].clips[i + 1];
        right.start == at
            && skip_between(project, left, right, false)
                .is_some_and(|(_, _, _, _, skip_f)| (skip_f - frames).abs() <= 1)
    });
    if let Some(li) = matching_join {
        restore_pair_on_track(&mut project.tracks[ti], li, frames);
        return;
    }

    // Check which spanning media clips can extend without running past the end of their source.
    let can_grow: Vec<bool> = project.tracks[ti]
        .clips
        .iter()
        .map(|c| {
            if !(c.start < at && c.end() > at) {
                return false;
            }
            let whole = c.asset_id().is_none_or(|a| images.iter().any(|p| p == a));
            if whole {
                return true;
            }
            if let ClipContent::Media { asset, source_in, speed, .. } = &c.content
                && let Some(a) = project.asset(asset)
                && let Ok(max_f) = max_frames_for_media(a, *source_in, *speed, fps)
            {
                return c.duration.saturating_add(frames) <= max_f;
            }
            false
        })
        .collect();

    for (c, grow) in project.tracks[ti].clips.iter_mut().zip(can_grow) {
        if c.start >= at {
            c.start = c.start.saturating_add(frames);
        } else if grow {
            c.duration = c.duration.saturating_add(frames);
        }
    }
    drop_dangling_transitions(&mut project.tracks[ti]);
}

pub(crate) fn apply_restore_cut(
    project: &mut Project,
    left_id: &str,
    right_id: &str,
) -> Result<EditOutcome, EditError> {
    let (lti, lci) = find_clip_pos(project, left_id).map_err(|_| clip_not_found(project, left_id))?;
    let (rti, rci) = find_clip_pos(project, right_id).map_err(|_| clip_not_found(project, right_id))?;
    if lti != rti {
        return Err(EditError::new(format!(
            "clips {left_id:?} and {right_id:?} are on different tracks ({:?} and {:?})",
            project.tracks[lti].id, project.tracks[rti].id
        )));
    }
    if project.tracks[lti].locked {
        return Err(locked_track_err(&project.tracks[lti]));
    }
    if rci != lci + 1 {
        return Err(EditError::new(format!(
            "clips {left_id:?} and {right_id:?} are not neighbouring clips in order"
        )));
    }
    let left = &project.tracks[lti].clips[lci];
    let right = &project.tracks[lti].clips[rci];
    if left.end() != right.start {
        return Err(EditError::new(format!(
            "clips {left_id:?} and {right_id:?} do not touch (gap from {} to {})",
            left.end(),
            right.start
        )));
    }
    let (
        ClipContent::Media { asset: la, source_in: lin, speed: ls, .. },
        ClipContent::Media { asset: ra, source_in: rin, speed: rs, .. },
    ) = (&left.content, &right.content)
    else {
        return Err(EditError::new("only neighbouring media clips can have a cut brought back"));
    };
    if la != ra {
        return Err(EditError::new(format!(
            "clips {left_id:?} and {right_id:?} use different assets ({la:?} and {ra:?})"
        )));
    }
    let speed = f64::from(*ls);
    if !speed.is_finite() || speed <= 0.0 || (speed - f64::from(*rs)).abs() > 1e-4 {
        return Err(EditError::new(format!(
            "clips {left_id:?} and {right_id:?} have different speeds ({ls}x and {rs}x)"
        )));
    }
    let asset = project.asset(la).ok_or_else(|| asset_not_found(project, la))?;
    if asset.kind == AssetKind::Image {
        return Err(EditError::new("image clips have no skipped footage to bring back"));
    }
    let fps = f64::from(project.canvas.fps.max(1));
    let left_src_out = lin + (left.duration as f64 / fps) * speed;
    let skip_source = rin - left_src_out;
    let frames = ((skip_source / speed) * fps).round() as Frame;
    if !skip_source.is_finite() || skip_source <= 0.0 || frames <= 0 {
        return Err(EditError::new(format!(
            "no footage was skipped between {left_id:?} and {right_id:?}"
        )));
    }
    if project.duration().checked_add(frames).is_none_or(|e| e > MAX_FRAMES) {
        return Err(EditError::new("bringing this cut back would exceed maximum timeline length"));
    }

    let at = right.start;
    let is_v1 = project.tracks[lti].id == "v1";
    let follower_tracks = if is_v1 {
        let mut tracks = Vec::new();
        for (i, t) in project.tracks.iter().enumerate() {
            if i == lti || t.kind == TrackKind::Audio {
                continue;
            }
            if t.locked && t.clips.iter().any(|c| c.end() > at) {
                return Err(locked_track_err(t));
            }
            tracks.push(i);
        }
        tracks
    } else {
        Vec::new()
    };

    let images: Vec<Id> = project
        .assets
        .iter()
        .filter(|a| a.kind == AssetKind::Image)
        .map(|a| a.id.clone())
        .collect();

    restore_pair_on_track(&mut project.tracks[lti], lci, frames);
    for ti in follower_tracks {
        restore_follower_track(project, ti, at, frames, &images);
    }

    let secs = project.seconds(frames);
    Ok(EditOutcome {
        created: Vec::new(),
        summary: format!("Brought back {secs:.1} s"),
    })
}

/// Padding before a cut word / next kept word so speech attacks are preserved without clipping.
const WORD_LEAD_IN: f64 = 0.03;
/// Small tail pad when cutting the very last word of a transcript.
const WORD_TRAIL_OUT: f64 = 0.03;

/// Sorts and merges `[start, end)` ranges, discarding empty ones.
pub(crate) fn normalize_ranges(raw: &[(Frame, Frame)]) -> Vec<(Frame, Frame)> {
    let mut r: Vec<(Frame, Frame)> = raw.iter().copied().filter(|(s, e)| *e > *s).collect();
    if r.is_empty() {
        return r;
    }
    r.sort_unstable();
    let mut merged: Vec<(Frame, Frame)> = Vec::with_capacity(r.len());
    for (s, e) in r {
        if let Some(last) = merged.last_mut()
            && s <= last.1
        {
            if e > last.1 {
                last.1 = e;
            }
        } else {
            merged.push((s, e));
        }
    }
    merged
}

/// Total frames removed strictly before `pos` by normalized disjoint `cuts`.
fn cut_len_before(cuts: &[(Frame, Frame)], pos: Frame) -> Frame {
    let mut total = 0;
    for &(s, e) in cuts {
        if s >= pos {
            break;
        }
        total += e.min(pos) - s;
    }
    total
}

/// Subtracts normalized disjoint `cuts` from `[start, end)`, returning kept sub-intervals.
fn subtract_cuts(start: Frame, end: Frame, cuts: &[(Frame, Frame)]) -> Vec<(Frame, Frame)> {
    let mut kept = Vec::new();
    let mut cursor = start;
    for &(cs, ce) in cuts {
        if ce <= cursor {
            continue;
        }
        if cs >= end {
            break;
        }
        if cs > cursor {
            kept.push((cursor, cs));
        }
        cursor = ce.max(cursor);
        if cursor >= end {
            break;
        }
    }
    if cursor < end {
        kept.push((cursor, end));
    }
    kept
}

#[derive(Default)]
pub(crate) struct CutStats {
    pub removed_frames: Frame,
    pub removed_clips: usize,
    pub created: Vec<Id>,
}

/// Cuts normalized `[start, end)` ranges from the given non-audio track indices, leaving audio
/// tracks untouched and closing every gap. Preserves clip IDs on the first kept piece, assigns
/// fresh IDs to additional pieces of videos cut in the middle, drops clips fully inside a cut,
/// and cleans up dangling transitions.
pub(crate) fn cut_timeline_ranges(
    project: &mut Project,
    raw_ranges: &[(Frame, Frame)],
    track_indices: &[usize],
) -> CutStats {
    let cuts = normalize_ranges(raw_ranges);
    if cuts.is_empty() {
        return CutStats::default();
    }
    let fps = f64::from(project.canvas.fps);
    let mut stats = CutStats {
        removed_frames: cuts.iter().map(|(s, e)| e - s).sum(),
        ..CutStats::default()
    };

    let pictures: Vec<Id> =
        project.assets.iter().filter(|a| a.kind == AssetKind::Image).map(|a| a.id.clone()).collect();

    for &ti in track_indices {
        let orig_clips = std::mem::take(&mut project.tracks[ti].clips);
        let mut new_clips = Vec::with_capacity(orig_clips.len());
        for orig in orig_clips {
            let c_start = orig.start;
            let c_end = orig.end();
            let kept = subtract_cuts(c_start, c_end, &cuts);
            if kept.is_empty() {
                stats.removed_clips += 1;
                continue;
            }
            // A title or a picture is the same all along: a cut in the middle makes it shorter. In
            // pieces, it would come in anew at every cut.
            let whole = orig.asset_id().is_none_or(|a| pictures.iter().any(|p| p == a));
            let pieces: Vec<(Frame, Frame, Frame)> = if whole {
                let left = kept.iter().map(|(s, e)| e - s).sum();
                vec![(kept[0].0, kept[kept.len() - 1].1, left)]
            } else {
                kept.iter().map(|&(s, e)| (s, e, e - s)).collect()
            };
            for (piece_idx, (ks, ke, dur)) in pieces.into_iter().enumerate() {
                let shift = cut_len_before(&cuts, ks);
                let new_start = ks - shift;
                let id = if piece_idx == 0 {
                    orig.id.clone()
                } else {
                    let fresh = project.fresh_id("c");
                    stats.created.push(fresh.clone());
                    fresh
                };
                let content = match &orig.content {
                    ClipContent::Media { asset, source_in, speed, fit } => ClipContent::Media {
                        asset: asset.clone(),
                        source_in: *source_in + ((ks - c_start) as f64 / fps) * f64::from(*speed),
                        speed: *speed,
                        fit: *fit,
                    },
                    ClipContent::Text { text, style } => {
                        ClipContent::Text { text: text.clone(), style: style.clone() }
                    }
                };
                let fade_in = if ks == c_start { orig.fade_in.clamp(0, dur) } else { 0 };
                let fade_out = if ke == c_end { orig.fade_out.clamp(0, dur) } else { 0 };
                let transition = if ks == c_start { orig.transition } else { None };
                new_clips.push(Clip {
                    id,
                    start: new_start,
                    duration: dur,
                    content,
                    transform: orig.transform,
                    volume: orig.volume,
                    fade_in,
                    fade_out,
                    transition,
                    motion: orig.motion,
                    color: orig.color,
                    effects: orig.effects.clone(),
                    behind: orig.behind,
                    duck: orig.duck,
                    glide: if piece_idx == 0 { orig.glide } else { 0 },
                });
            }
        }
        project.tracks[ti].clips = new_clips;
        drop_dangling_transitions(&mut project.tracks[ti]);
    }
    stats
}

/// Checks locked non-audio tracks that would be affected by cuts starting at `earliest`,
/// returning the indices of all non-audio tracks to cut.
fn collect_non_audio_tracks_for_cut(
    project: &Project,
    earliest: Frame,
) -> Result<Vec<usize>, EditError> {
    let mut indices = Vec::new();
    for (i, t) in project.tracks.iter().enumerate() {
        if t.kind == TrackKind::Audio {
            continue;
        }
        let affected = t.id == "v1" || t.clips.iter().any(|c| c.end() > earliest);
        if affected && t.locked {
            return Err(locked_track_err(t));
        }
        indices.push(i);
    }
    Ok(indices)
}

pub(crate) fn apply_cut_range(
    project: &mut Project,
    start: Frame,
    end: Frame,
) -> Result<EditOutcome, EditError> {
    check_frame("start", start)?;
    check_frame("end", end)?;
    if end <= start {
        return Err(EditError::new(format!(
            "cut_range end ({end}) must be greater than start ({start})"
        )));
    }
    let track_indices = collect_non_audio_tracks_for_cut(project, start)?;
    let has_any = track_indices
        .iter()
        .any(|&ti| project.tracks[ti].clips.iter().any(|c| c.end() > start));
    if !has_any {
        return Ok(EditOutcome {
            created: Vec::new(),
            summary: format!("Nothing to cut in [{start}, {end})"),
        });
    }
    let stats = cut_timeline_ranges(project, &[(start, end)], &track_indices);
    let secs = project.seconds(stats.removed_frames);
    Ok(EditOutcome {
        created: stats.created,
        summary: format!("Cut {secs:.2} s ([{start}, {end}))"),
    })
}

struct SourceCut {
    start: f64,
    end: f64,
    prev_end_bound: Option<f64>,
    next_start_bound: Option<f64>,
}

/// Maps a source-time cut `[src_cut.start, src_cut.end)` inside `clip` to timeline frames,
/// clamping so frames never extend past `prev_end_bound` (on the left) or `next_start_bound`
/// (on the right) — protecting kept neighbouring words.
fn source_cut_to_clip_frames(
    clip: &Clip,
    src_in: f64,
    speed: f64,
    fps: f64,
    cut: SourceCut,
) -> Option<(Frame, Frame)> {
    let clip_end = clip.end();
    let src_out = src_in + (clip.duration as f64 / fps) * speed;
    let s = cut.start.max(src_in);
    let e = cut.end.min(src_out);
    if e <= s {
        return None;
    }
    let to_f = |t: f64| ((t - src_in) / speed) * fps;
    let mut fs = clip.start + to_f(s).floor() as Frame;
    let mut fe = clip.start + to_f(e).ceil() as Frame;

    if let Some(prev_end) = cut.prev_end_bound
        && prev_end > src_in
    {
        let min_fs = clip.start + to_f(prev_end).ceil() as Frame;
        fs = fs.max(min_fs);
    }
    if let Some(next_start) = cut.next_start_bound
        && next_start < src_out
    {
        let max_fe = clip.start + to_f(next_start).floor() as Frame;
        fe = fe.min(max_fe);
    }
    fs = fs.clamp(clip.start, clip_end);
    fe = fe.clamp(clip.start, clip_end);
    (fe > fs).then_some((fs, fe))
}

pub(crate) fn apply_cut_words(
    project: &mut Project,
    asset_id: &str,
    ranges: &[(usize, usize)],
) -> Result<EditOutcome, EditError> {
    if ranges.is_empty() {
        return Err(EditError::new(
            "cut_words requires at least one [first, last] inclusive word index range",
        ));
    }
    let asset = project
        .asset(asset_id)
        .ok_or_else(|| asset_not_found(project, asset_id))?;
    let transcript = asset.transcript.as_ref().ok_or_else(|| {
        EditError::new(format!(
            "asset {asset_id:?} has no transcript; run set_transcript or transcribe it first"
        ))
    })?;
    let words = &transcript.words;
    if words.is_empty() {
        return Err(EditError::new(format!("asset {asset_id:?} transcript has no words")));
    }

    // Validate and merge inclusive word index ranges.
    let mut idx_ranges = Vec::with_capacity(ranges.len());
    for &(first, last) in ranges {
        if first > last {
            return Err(EditError::new(format!(
                "invalid word range ({first}, {last}): first must be <= last"
            )));
        }
        if last >= words.len() {
            return Err(EditError::new(format!(
                "word index {last} out of range for asset {asset_id:?} (valid indices: 0..{})",
                words.len()
            )));
        }
        idx_ranges.push((first, last));
    }
    idx_ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(idx_ranges.len());
    for (f, l) in idx_ranges {
        if let Some(last) = merged.last_mut()
            && f <= last.1.saturating_add(1)
        {
            if l > last.1 {
                last.1 = l;
            }
        } else {
            merged.push((f, l));
        }
    }

    // Build source-time cuts: from just before the first cut word to just before the next kept
    // word (so trailing pauses go too), never clipping kept words.
    let asset_dur = asset.duration;
    let mut src_cuts = Vec::with_capacity(merged.len());
    let mut word_count = 0usize;
    for (first, last) in merged {
        word_count += last - first + 1;
        let prev_end = if first > 0 { Some(words[first - 1].end) } else { None };
        let next_start = if last + 1 < words.len() { Some(words[last + 1].start) } else { None };

        let cut_start = match prev_end {
            Some(pe) => (words[first].start - WORD_LEAD_IN).max(pe),
            None => (words[first].start - WORD_LEAD_IN).max(0.0),
        };
        let cut_end = match next_start {
            Some(ns) => (ns - WORD_LEAD_IN).max(words[last].end).min(ns),
            None => (words[last].end + WORD_TRAIL_OUT).min(asset_dur),
        };
        src_cuts.push((cut_start, cut_end, prev_end, next_start));
    }

    // Map source cuts onto every non-audio clip referencing this asset.
    let fps = f64::from(project.canvas.fps);
    let mut timeline_cuts: Vec<(Frame, Frame)> = Vec::new();
    for track in &project.tracks {
        if track.kind == TrackKind::Audio {
            continue;
        }
        for clip in &track.clips {
            let ClipContent::Media { asset: a, source_in, speed, .. } = &clip.content else {
                continue;
            };
            if a != asset_id {
                continue;
            }
            if track.locked {
                return Err(locked_track_err(track));
            }
            let speed_f64 = f64::from(*speed);
            for &(cs, ce, prev_end, next_start) in &src_cuts {
                let cut = SourceCut {
                    start: cs,
                    end: ce,
                    prev_end_bound: prev_end,
                    next_start_bound: next_start,
                };
                if let Some(fr) = source_cut_to_clip_frames(clip, *source_in, speed_f64, fps, cut) {
                    timeline_cuts.push(fr);
                }
            }
        }
    }

    let normalized = normalize_ranges(&timeline_cuts);
    if normalized.is_empty() {
        return Ok(EditOutcome {
            created: Vec::new(),
            summary: format!("Words in {asset_id:?} are not on the timeline; nothing cut"),
        });
    }
    let track_indices = collect_non_audio_tracks_for_cut(project, normalized[0].0)?;
    let stats = cut_timeline_ranges(project, &normalized, &track_indices);
    let secs = project.seconds(stats.removed_frames);
    let plural = if word_count == 1 { "word" } else { "words" };
    Ok(EditOutcome {
        created: stats.created,
        summary: format!("Cut {word_count} {plural}, {secs:.1} s shorter"),
    })
}

pub(crate) fn apply_remove_silences(
    project: &mut Project,
    min_seconds: f64,
    keep_seconds: f64,
) -> Result<EditOutcome, EditError> {
    check_f64("min_seconds", min_seconds, 1e-3, MAX_SECONDS)?;
    check_f64("keep_seconds", keep_seconds, 0.0, MAX_SECONDS)?;

    let v1_idx = project
        .tracks
        .iter()
        .position(|t| t.id == "v1")
        .ok_or_else(|| EditError::new("project has no main video track 'v1'"))?;
    if project.tracks[v1_idx].locked {
        return Err(locked_track_err(&project.tracks[v1_idx]));
    }

    let fps = f64::from(project.canvas.fps);
    let mut saw_transcript = false;
    let mut raw_cuts: Vec<(Frame, Frame)> = Vec::new();
    let mut pause_count = 0usize;

    for clip in &project.tracks[v1_idx].clips {
        let ClipContent::Media { asset: asset_id, source_in, speed, .. } = &clip.content else {
            continue;
        };
        let Some(transcript) = project.asset(asset_id).and_then(|a| a.transcript.as_ref()) else {
            continue;
        };
        if transcript.words.is_empty() {
            continue;
        }
        saw_transcript = true;

        let speed_f64 = f64::from(*speed);
        let src_in = *source_in;
        let src_out = src_in + (clip.duration as f64 / fps) * speed_f64;

        let words_in_clip: Vec<&Word> = transcript
            .words
            .iter()
            .filter(|w| {
                // A word hidden from captions is still said.
                let mid = 0.5 * (w.start + w.end);
                mid >= src_in && mid < src_out
            })
            .collect();
        if words_in_clip.is_empty() {
            continue;
        }

        let clip_end = clip.end();
        let mut push_src_cut = |cs: f64, ce: f64| {
            let fs = (clip.start + (((cs - src_in) / speed_f64) * fps).ceil() as Frame)
                .clamp(clip.start, clip_end);
            let fe = (clip.start + (((ce - src_in) / speed_f64) * fps).floor() as Frame)
                .clamp(clip.start, clip_end);
            if fe > fs {
                raw_cuts.push((fs, fe));
                pause_count += 1;
            }
        };

        // 1. Leading dead air.
        let first_start = words_in_clip[0].start;
        let lead_gap = first_start - src_in;
        if lead_gap > min_seconds && lead_gap > keep_seconds {
            push_src_cut(src_in, first_start - keep_seconds);
        }

        // 2. Internal pauses between consecutive spoken words.
        let mut running_end = words_in_clip[0].end;
        for w in &words_in_clip[1..] {
            let gap = w.start - running_end;
            if gap > min_seconds && gap > 2.0 * keep_seconds {
                push_src_cut(running_end + keep_seconds, w.start - keep_seconds);
            }
            if w.end > running_end {
                running_end = w.end;
            }
        }

        // 3. Trailing dead air.
        let trail_gap = src_out - running_end;
        if trail_gap > min_seconds && trail_gap > keep_seconds {
            push_src_cut(running_end + keep_seconds, src_out);
        }
    }

    if !saw_transcript {
        return Ok(EditOutcome {
            created: Vec::new(),
            summary: "No transcripts on v1; nothing cut".into(),
        });
    }
    let normalized = normalize_ranges(&raw_cuts);
    if normalized.is_empty() {
        return Ok(EditOutcome {
            created: Vec::new(),
            summary: format!("No silences over {min_seconds:.2} s found"),
        });
    }
    let track_indices = collect_non_audio_tracks_for_cut(project, normalized[0].0)?;
    let stats = cut_timeline_ranges(project, &normalized, &track_indices);
    let secs = project.seconds(stats.removed_frames);
    let plural = if pause_count == 1 { "pause" } else { "pauses" };
    Ok(EditOutcome {
        created: stats.created,
        summary: format!("Cut {pause_count} {plural}, {secs:.1} s shorter"),
    })
}
