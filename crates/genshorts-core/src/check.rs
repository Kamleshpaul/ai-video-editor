//! Quick, pure checks on a [`Project`]: holes, flash frames, clips past their file, text under
//! phone app buttons, jump cuts, silence, and sound running past the last picture.
use crate::captions::timeline_words;
use crate::model::{AssetKind, Clip, ClipContent, Frame, Id, Motion, Project, TrackKind, TransitionKind};
use serde::{Deserialize, Serialize};

/// How strongly a finding should be looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingSeverity {
    MustFix,
    WorthALook,
}

/// What kind of issue was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    Hole,
    FlashFrame,
    PastEnd,
    SafeArea,
    JumpCut,
    NoSound,
    AudioPastEnd,
    BlackFrame,
    Loudness,
    TruePeak,
}

/// One issue found by checking a project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub kind: FindingKind,
    pub severity: FindingSeverity,
    /// Where in the timeline, in seconds.
    pub time: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<Id>,
    /// One short, plain sentence for a person.
    pub message: String,
}

/// Format seconds for messages (`0:04`, `1:12`).
pub fn format_time(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as i64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Checks a project without touching files, pixels, or sound.
pub fn check_project(project: &Project) -> Vec<Finding> {
    let picture_ranges = visible_picture_ranges(project);
    let Some(last_picture_end) = picture_ranges.last().map(|r| r.1) else {
        return Vec::new();
    };
    if last_picture_end <= 0 {
        return Vec::new();
    }

    let mut findings = Vec::new();
    check_holes(project, &picture_ranges, &mut findings);
    check_flash_frames(project, &mut findings);
    check_past_end(project, &mut findings);
    check_safe_area(project, &mut findings);
    check_jump_cuts(project, &mut findings);
    check_sound(project, last_picture_end, &mut findings);

    findings.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.time.total_cmp(&b.time))
    });
    findings
}

/// Merged timeline ranges where a visible video clip (not audio-only) or text clip draws something.
fn visible_picture_ranges(project: &Project) -> Vec<(Frame, Frame)> {
    let mut ranges: Vec<(Frame, Frame)> = Vec::new();
    for track in &project.tracks {
        if track.hidden || !matches!(track.kind, TrackKind::Video | TrackKind::Text) {
            continue;
        }
        for clip in &track.clips {
            if clip.duration <= 0 {
                continue;
            }
            let is_picture = match &clip.content {
                ClipContent::Text { text, .. } => !text.trim().is_empty(),
                ClipContent::Media { asset, .. } => project
                    .asset(asset)
                    .is_some_and(|a| a.kind != AssetKind::Audio),
            };
            if is_picture {
                ranges.push((clip.start, clip.end()));
            }
        }
    }
    merge_ranges(ranges)
}

fn merge_ranges(mut ranges: Vec<(Frame, Frame)>) -> Vec<(Frame, Frame)> {
    ranges.sort_by_key(|r| (r.0, r.1));
    let mut merged: Vec<(Frame, Frame)> = Vec::with_capacity(ranges.len());
    for (s, e) in ranges {
        if e <= s {
            continue;
        }
        if let Some(last) = merged.last_mut()
            && s <= last.1
        {
            last.1 = last.1.max(e);
            continue;
        }
        merged.push((s, e));
    }
    merged
}

/// Subtract merged `cover` ranges from `[start, end)`.
fn uncovered_parts(start: Frame, end: Frame, cover: &[(Frame, Frame)]) -> Vec<(Frame, Frame)> {
    let mut out = Vec::new();
    let mut cur = start;
    for &(cs, ce) in cover {
        if ce <= cur {
            continue;
        }
        if cs >= end {
            break;
        }
        if cs > cur {
            out.push((cur, cs));
        }
        cur = cur.max(ce);
        if cur >= end {
            return out;
        }
    }
    if cur < end {
        out.push((cur, end));
    }
    out
}

fn is_deliberate_fade(prev: Option<&Clip>, next: Option<&Clip>) -> bool {
    match (prev, next) {
        (Some(p), Some(n)) => {
            p.fade_out > 0
                || n.fade_in > 0
                || n.transition.is_some_and(|t| {
                    matches!(
                        t.kind,
                        TransitionKind::DipToBlack | TransitionKind::Crossfade | TransitionKind::Flash
                    )
                })
        }
        (None, Some(n)) => {
            n.fade_in > 0 || n.transition.is_some_and(|t| t.kind.stands_alone())
        }
        (Some(p), None) => p.fade_out > 0,
        (None, None) => false,
    }
}

fn check_holes(project: &Project, picture_ranges: &[(Frame, Frame)], out: &mut Vec<Finding>) {
    let main = project.main_track().and_then(|idx| project.tracks.get(idx));
    let mut gaps: Vec<(Frame, Frame)> = Vec::new();

    if let Some(track) = main.filter(|t| !t.hidden && !t.clips.is_empty()) {
        let clips = &track.clips;
        if let Some(first) = clips.first()
            && first.start > 0
            && !is_deliberate_fade(None, Some(first))
        {
            gaps.push((0, first.start));
        }
        for pair in clips.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            if b.start > a.end() && !is_deliberate_fade(Some(a), Some(b)) {
                gaps.push((a.end(), b.start));
            }
        }
    } else if let Some(first) = picture_ranges.first() {
        // No clips on the main track: check uncovered spans between other picture clips.
        if first.0 > 0 {
            gaps.push((0, first.0));
        }
        for pair in picture_ranges.windows(2) {
            if pair[1].0 > pair[0].1 {
                gaps.push((pair[0].1, pair[1].0));
            }
        }
    }

    for (gs, ge) in gaps {
        for (us, ue) in uncovered_parts(gs, ge, picture_ranges) {
            let secs = project.seconds(ue - us);
            let at = project.seconds(us);
            let message = if secs >= 0.4 {
                format!("Nothing is on screen for {secs:.1} s at {}.", format_time(at))
            } else {
                format!("Nothing is on screen at {}.", format_time(at))
            };
            out.push(Finding {
                kind: FindingKind::Hole,
                severity: FindingSeverity::MustFix,
                time: at,
                clip: None,
                message,
            });
        }
    }
}

fn check_flash_frames(project: &Project, out: &mut Vec<Finding>) {
    for track in &project.tracks {
        if track.hidden || track.kind != TrackKind::Video || track.clips.len() < 3 {
            continue;
        }
        for triple in track.clips.windows(3) {
            let (prev, clip, next) = (&triple[0], &triple[1], &triple[2]);
            let touching_prev = (clip.start - prev.end()).abs() <= 1;
            let touching_next = (next.start - clip.end()).abs() <= 1;
            if touching_prev && touching_next && clip.duration > 0 && clip.duration <= 3 {
                let at = project.seconds(clip.start);
                let frames = clip.duration;
                let word = if frames == 1 { "frame" } else { "frames" };
                out.push(Finding {
                    kind: FindingKind::FlashFrame,
                    severity: FindingSeverity::WorthALook,
                    time: at,
                    clip: Some(clip.id.clone()),
                    message: format!("Very short clip ({frames} {word}) between cuts at {}.", format_time(at)),
                });
            }
        }
    }
}

fn check_past_end(project: &Project, out: &mut Vec<Finding>) {
    let tolerance = (1.0 / f64::from(project.canvas.fps.max(1))).max(0.05);
    for track in &project.tracks {
        if track.hidden && track.muted {
            continue;
        }
        if track.kind == TrackKind::Audio && track.muted {
            continue;
        }
        for clip in &track.clips {
            if clip.duration <= 0 {
                continue;
            }
            let ClipContent::Media { asset: asset_id, source_in, speed, .. } = &clip.content else {
                continue;
            };
            let Some(asset) = project.asset(asset_id) else {
                continue;
            };
            // Pictures (and drawn graphics/scenes/maps probed as images) have no length.
            if asset.kind == AssetKind::Image || asset.duration <= 0.0 {
                continue;
            }
            if *source_in < -0.05 {
                out.push(Finding {
                    kind: FindingKind::PastEnd,
                    severity: FindingSeverity::MustFix,
                    time: project.seconds(clip.start),
                    clip: Some(clip.id.clone()),
                    message: format!("\"{}\" starts before the beginning of its file.", asset.name),
                });
                continue;
            }
            let speed_f = f64::from(*speed).max(0.0);
            let used_end = source_in + project.seconds(clip.duration) * speed_f;
            if used_end > asset.duration + tolerance {
                let over = used_end - asset.duration;
                out.push(Finding {
                    kind: FindingKind::PastEnd,
                    severity: FindingSeverity::MustFix,
                    time: project.seconds(clip.start),
                    clip: Some(clip.id.clone()),
                    message: format!("\"{}\" runs {over:.1} s past the end of its file.", asset.name),
                });
            }
        }
    }
}

const SAFE_TOP: f32 = 0.12;
const SAFE_BOTTOM: f32 = 0.80;

fn check_safe_area(project: &Project, out: &mut Vec<Finding>) {
    // Only upright videos have phone apps' buttons over the top and bottom.
    if project.canvas.height <= project.canvas.width {
        return;
    }

    if project.captions.enabled {
        let words = timeline_words(project);
        if let Some(first) = words.first() {
            let y = project.style.caption.y;
            if y > SAFE_BOTTOM {
                out.push(Finding {
                    kind: FindingKind::SafeArea,
                    severity: FindingSeverity::WorthALook,
                    time: project.seconds(first.start),
                    clip: None,
                    message: "Captions sit low, under phone app buttons. Move them up.".into(),
                });
            } else if y < SAFE_TOP {
                out.push(Finding {
                    kind: FindingKind::SafeArea,
                    severity: FindingSeverity::WorthALook,
                    time: project.seconds(first.start),
                    clip: None,
                    message: "Captions sit high, near the top of the phone screen. Move them down.".into(),
                });
            }
        }
    }

    for track in &project.tracks {
        if track.hidden || track.kind != TrackKind::Text {
            continue;
        }
        for clip in &track.clips {
            if clip.duration <= 0 {
                continue;
            }
            let ClipContent::Text { text, style } = &clip.content else {
                continue;
            };
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            if style.y > SAFE_BOTTOM || style.y < SAFE_TOP {
                let preview: String = trimmed.chars().take(24).collect();
                let dots = if trimmed.chars().count() > 24 { "…" } else { "" };
                let where_msg = if style.y > SAFE_BOTTOM {
                    "under phone app buttons"
                } else {
                    "at the very top edge"
                };
                out.push(Finding {
                    kind: FindingKind::SafeArea,
                    severity: FindingSeverity::WorthALook,
                    time: project.seconds(clip.start),
                    clip: Some(clip.id.clone()),
                    message: format!("Title \"{preview}{dots}\" sits {where_msg}."),
                });
            }
        }
    }
}

fn same_framing(a: &Clip, b: &Clip) -> bool {
    (a.transform.scale - b.transform.scale).abs() < 0.06
        && (a.transform.x - b.transform.x).abs() < 0.04
        && (a.transform.y - b.transform.y).abs() < 0.04
        && (a.transform.width - b.transform.width).abs() < 0.04
        && (a.transform.height - b.transform.height).abs() < 0.04
}

fn seam_covered(project: &Project, track_idx: usize, seam: Frame) -> bool {
    project.tracks.iter().skip(track_idx + 1).any(|track| {
        if track.hidden || track.kind != TrackKind::Video {
            return false;
        }
        track.clips.iter().any(|c| {
            if !(c.start <= seam && c.end() > seam) {
                return false;
            }
            let is_video_or_img = matches!(&c.content, ClipContent::Media { asset, .. }
                if project.asset(asset).is_some_and(|a| a.kind != AssetKind::Audio));
            is_video_or_img
                && c.transform.scale >= 0.7
                && c.transform.width >= 0.7
                && c.transform.height >= 0.7
                && c.transform.opacity >= 0.9
        })
    })
}

fn check_jump_cuts(project: &Project, out: &mut Vec<Finding>) {
    let mut jumps: Vec<(f64, Id)> = Vec::new();
    for (track_idx, track) in project.tracks.iter().enumerate() {
        if track.hidden || track.kind != TrackKind::Video {
            continue;
        }
        for pair in track.clips.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            if (b.start - a.end()).abs() > 1 {
                continue;
            }
            if b.transition.is_some() || b.motion == Motion::PunchIn {
                continue;
            }
            let (
                ClipContent::Media { asset: a_asset, source_in: a_in, speed: a_speed, .. },
                ClipContent::Media { asset: b_asset, source_in: b_in, .. },
            ) = (&a.content, &b.content)
            else {
                continue;
            };
            if a_asset != b_asset {
                continue;
            }
            if !project.asset(a_asset).is_some_and(|asset| asset.kind == AssetKind::Video) {
                continue;
            }
            let a_out = a_in + project.seconds(a.duration) * f64::from(*a_speed);
            let skip = (b_in - a_out).abs();
            // Continuous split (<= 0.08 s) or a whole different part of the file (>= 4 s) isn't a jump cut.
            if skip <= 0.08 || skip >= 4.0 {
                continue;
            }
            if !same_framing(a, b) || seam_covered(project, track_idx, b.start) {
                continue;
            }
            jumps.push((project.seconds(b.start), b.id.clone()));
        }
    }

    if let Some((first_time, first_clip)) = jumps.first().cloned() {
        let message = if jumps.len() == 1 {
            format!("Jump cut at {}. Cover it with b-roll or a slight zoom.", format_time(first_time))
        } else {
            format!(
                "{} jump cuts, starting at {}. Cover them with b-roll or a slight zoom.",
                jumps.len(),
                format_time(first_time)
            )
        };
        out.push(Finding {
            kind: FindingKind::JumpCut,
            severity: FindingSeverity::WorthALook,
            time: first_time,
            clip: Some(first_clip),
            message,
        });
    }
}

fn check_sound(project: &Project, last_picture_end: Frame, out: &mut Vec<Finding>) {
    let mut has_sound = false;
    let mut last_audio_tail: Option<(Frame, Id)> = None;

    for track in &project.tracks {
        if track.muted || !matches!(track.kind, TrackKind::Video | TrackKind::Audio) {
            continue;
        }
        for clip in &track.clips {
            if clip.duration <= 0 || clip.volume <= 0.0 {
                continue;
            }
            let ClipContent::Media { asset: asset_id, .. } = &clip.content else {
                continue;
            };
            let Some(asset) = project.asset(asset_id) else {
                continue;
            };
            if !asset.has_audio || asset.kind == AssetKind::Image {
                continue;
            }
            has_sound = true;
            if track.kind == TrackKind::Audio {
                let end = clip.end();
                if last_audio_tail.as_ref().is_none_or(|(prev, _)| end > *prev) {
                    last_audio_tail = Some((end, clip.id.clone()));
                }
            }
        }
    }

    if !has_sound {
        out.push(Finding {
            kind: FindingKind::NoSound,
            severity: FindingSeverity::WorthALook,
            time: 0.0,
            clip: None,
            message: "This video has no sound.".into(),
        });
    }

    let grace = project.frames(1.5);
    if let Some((audio_end, clip_id)) = last_audio_tail
        && audio_end > last_picture_end + grace
    {
        let over = project.seconds(audio_end - last_picture_end);
        out.push(Finding {
            kind: FindingKind::AudioPastEnd,
            severity: FindingSeverity::MustFix,
            time: project.seconds(last_picture_end),
            clip: Some(clip_id),
            message: format!("Sound runs {over:.1} s past the last picture."),
        });
    }
}
