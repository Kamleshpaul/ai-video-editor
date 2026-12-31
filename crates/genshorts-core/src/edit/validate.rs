//! Validation, lookup helpers with agent-friendly error messages, and track cleanup routines.
use crate::edit::EditError;
use crate::model::*;
use crate::style::{ColorAdjust, StylePack, TextStyle};

/// Tiny tolerance for floating-point frame/second conversions.
pub(crate) const EPS: f64 = 1e-6;
/// Sanity cap on timeline frame values (avoids overflow and absurd allocations).
pub(crate) const MAX_FRAMES: Frame = 100_000_000;
/// Sanity cap on source duration in seconds (7 days).
pub(crate) const MAX_SECONDS: f64 = 604_800.0;
/// Sanity cap on transition duration in frames.
pub(crate) const MAX_TRANSITION_FRAMES: Frame = 600;

pub(crate) fn join_ids(ids: impl Iterator<Item = impl AsRef<str>>) -> String {
    let list: Vec<String> = ids.map(|s| s.as_ref().to_string()).collect();
    if list.is_empty() {
        "(none)".into()
    } else if list.len() > 20 {
        format!("{} (+{} more)", list[..20].join(", "), list.len() - 20)
    } else {
        list.join(", ")
    }
}

pub(crate) fn asset_not_found(project: &Project, id: &str) -> EditError {
    EditError::new(format!(
        "unknown asset {id:?}; existing assets: {}",
        join_ids(project.assets.iter().map(|a| &a.id))
    ))
}

pub(crate) fn track_not_found(project: &Project, id: &str) -> EditError {
    EditError::new(format!(
        "unknown track {id:?}; existing tracks: {}",
        join_ids(project.tracks.iter().map(|t| &t.id))
    ))
}

pub(crate) fn clip_not_found(project: &Project, id: &str) -> EditError {
    EditError::new(format!(
        "unknown clip {id:?}; existing clips: {}",
        join_ids(project.tracks.iter().flat_map(|t| t.clips.iter().map(|c| &c.id)))
    ))
}

pub(crate) fn reference_not_found(project: &Project, id: &str) -> EditError {
    EditError::new(format!(
        "unknown reference {id:?}; existing references: {}",
        join_ids(project.references.iter().map(|r| &r.id))
    ))
}

pub(crate) fn locked_track_err(track: &Track) -> EditError {
    EditError::new(format!(
        "track {:?} ({}) is locked; unlock it with update_track(track={:?}, locked=false) first",
        track.id, track.name, track.id
    ))
}

pub(crate) fn find_clip_pos(project: &Project, clip_id: &str) -> Result<(usize, usize), EditError> {
    for (ti, track) in project.tracks.iter().enumerate() {
        if let Some(ci) = track.clips.iter().position(|c| c.id == clip_id) {
            return Ok((ti, ci));
        }
    }
    Err(clip_not_found(project, clip_id))
}

pub(crate) fn find_track_pos(project: &Project, track_id: &str) -> Result<usize, EditError> {
    project
        .tracks
        .iter()
        .position(|t| t.id == track_id)
        .ok_or_else(|| track_not_found(project, track_id))
}

pub(crate) fn check_f32(name: &str, v: f32, min: f32, max: f32) -> Result<(), EditError> {
    if !v.is_finite() || v < min || v > max {
        return Err(EditError::new(format!("{name} must be finite in {min}..={max}, got {v}")));
    }
    Ok(())
}

pub(crate) fn check_f64(name: &str, v: f64, min: f64, max: f64) -> Result<(), EditError> {
    if !v.is_finite() || v < min || v > max {
        return Err(EditError::new(format!("{name} must be finite in {min}..={max}, got {v}")));
    }
    Ok(())
}

pub(crate) fn check_frame(name: &str, f: Frame) -> Result<(), EditError> {
    if !(0..=MAX_FRAMES).contains(&f) {
        return Err(EditError::new(format!("{name} frame must be in 0..={MAX_FRAMES}, got {f}")));
    }
    Ok(())
}

pub(crate) fn check_rgba(name: &str, c: Rgba) -> Result<(), EditError> {
    check_f32(&format!("{name}.r"), c.r, 0.0, 1.0)?;
    check_f32(&format!("{name}.g"), c.g, 0.0, 1.0)?;
    check_f32(&format!("{name}.b"), c.b, 0.0, 1.0)?;
    check_f32(&format!("{name}.a"), c.a, 0.0, 1.0)?;
    Ok(())
}

/// Inside the canvas, and large enough to point at something.
pub(crate) fn check_area(a: &Area) -> Result<(), EditError> {
    check_f32("area.x", a.x, 0.0, 1.0)?;
    check_f32("area.y", a.y, 0.0, 1.0)?;
    check_f32("area.w", a.w, Area::LEAST, 1.0)?;
    check_f32("area.h", a.h, Area::LEAST, 1.0)?;
    // Fractions written by hand don't always add up to exactly 1.
    if a.x + a.w > 1.001 || a.y + a.h > 1.001 {
        return Err(EditError::new(format!(
            "area must stay inside the canvas: x + w and y + h can be at most 1, got {} and {}",
            a.x + a.w,
            a.y + a.h
        )));
    }
    Ok(())
}

pub(crate) fn check_transform(t: &Transform) -> Result<(), EditError> {
    check_f32("transform.x", t.x, -10.0, 10.0)?;
    check_f32("transform.y", t.y, -10.0, 10.0)?;
    check_f32("transform.scale", t.scale, 0.01, 20.0)?;
    check_f32("transform.rotation", t.rotation, -3600.0, 3600.0)?;
    check_f32("transform.opacity", t.opacity, 0.0, 1.0)?;
    check_f32("transform.corner_radius", t.corner_radius, 0.0, 1.0)?;
    check_f32("transform.width", t.width, 0.02, 1.0)?;
    check_f32("transform.height", t.height, 0.02, 1.0)?;
    check_f32("transform.focus_x", t.focus_x, 0.0, 1.0)?;
    check_f32("transform.focus_y", t.focus_y, 0.0, 1.0)?;
    Ok(())
}

pub(crate) fn check_color_adjust(c: &ColorAdjust) -> Result<(), EditError> {
    check_f32("color.exposure", c.exposure, -1.0, 1.0)?;
    check_f32("color.contrast", c.contrast, -1.0, 1.0)?;
    check_f32("color.saturation", c.saturation, -1.0, 1.0)?;
    check_f32("color.temperature", c.temperature, -1.0, 1.0)?;
    check_f32("color.tint", c.tint, -1.0, 1.0)?;
    check_f32("color.highlights", c.highlights, -1.0, 1.0)?;
    check_f32("color.shadows", c.shadows, -1.0, 1.0)?;
    check_f32("color.vignette", c.vignette, 0.0, 1.0)?;
    check_f32("color.grain", c.grain, 0.0, 1.0)?;
    Ok(())
}

pub(crate) fn check_text_style(name: &str, s: &TextStyle) -> Result<(), EditError> {
    if !(100..=900).contains(&s.weight) {
        return Err(EditError::new(format!("{name}.weight must be in 100..=900, got {}", s.weight)));
    }
    check_f32(&format!("{name}.size"), s.size, 1.0, 1000.0)?;
    check_rgba(&format!("{name}.color"), s.color)?;
    check_f32(&format!("{name}.letter_spacing"), s.letter_spacing, -200.0, 500.0)?;
    check_f32(&format!("{name}.line_height"), s.line_height, 0.1, 10.0)?;
    check_rgba(&format!("{name}.stroke_color"), s.stroke_color)?;
    check_f32(&format!("{name}.stroke_width"), s.stroke_width, 0.0, 200.0)?;
    check_rgba(&format!("{name}.shadow_color"), s.shadow_color)?;
    check_f32(&format!("{name}.shadow_blur"), s.shadow_blur, 0.0, 500.0)?;
    check_f32(&format!("{name}.shadow_y"), s.shadow_y, -500.0, 500.0)?;
    if let Some(bg) = s.background {
        check_rgba(&format!("{name}.background"), bg)?;
    }
    check_f32(&format!("{name}.background_padding"), s.background_padding, 0.0, 500.0)?;
    check_f32(&format!("{name}.background_radius"), s.background_radius, 0.0, 500.0)?;
    check_f32(&format!("{name}.x"), s.x, -5.0, 5.0)?;
    check_f32(&format!("{name}.y"), s.y, -5.0, 5.0)?;
    check_f32(&format!("{name}.max_width"), s.max_width, 0.05, 5.0)?;
    if !(1..=50).contains(&s.max_words) {
        return Err(EditError::new(format!(
            "{name}.max_words must be in 1..=50, got {}",
            s.max_words
        )));
    }
    check_rgba(&format!("{name}.highlight_color"), s.highlight_color)?;
    Ok(())
}

pub(crate) fn check_style_pack(style: &StylePack) -> Result<(), EditError> {
    check_text_style("style.caption", &style.caption)?;
    check_text_style("style.title", &style.title)?;
    check_color_adjust(&style.grade)?;
    check_rgba("style.accent", style.accent)?;
    check_f32("style.music_volume", style.music_volume, 0.0, 4.0)?;
    Ok(())
}

pub(crate) fn check_transition(tr: Transition) -> Result<(), EditError> {
    if !(1..=MAX_TRANSITION_FRAMES).contains(&tr.frames) {
        return Err(EditError::new(format!(
            "transition.frames must be in 1..={MAX_TRANSITION_FRAMES}, got {}",
            tr.frames
        )));
    }
    Ok(())
}

pub(crate) fn check_transcript(t: &Transcript) -> Result<(), EditError> {
    for (i, w) in t.words.iter().enumerate() {
        check_f64(&format!("transcript.words[{i}].start"), w.start, 0.0, MAX_SECONDS)?;
        check_f64(&format!("transcript.words[{i}].end"), w.end, 0.0, MAX_SECONDS)?;
        if w.end < w.start {
            return Err(EditError::new(format!(
                "transcript.words[{i}] ({:?}) has end ({}) before start ({})",
                w.text, w.end, w.start
            )));
        }
    }
    Ok(())
}

pub(crate) fn check_asset(a: &Asset) -> Result<(), EditError> {
    if a.path.as_os_str().is_empty() {
        return Err(EditError::new("asset.path must not be empty"));
    }
    check_f64("asset.duration", a.duration, 0.0, MAX_SECONDS)?;
    check_f64("asset.fps", a.fps, 0.0, 1000.0)?;
    if a.kind != AssetKind::Image && a.duration <= 0.0 {
        return Err(EditError::new(format!(
            "{:?} asset {:?} must have duration > 0 (got {})",
            a.kind, a.name, a.duration
        )));
    }
    if let Some(t) = &a.transcript {
        check_transcript(t)?;
    }
    Ok(())
}

pub(crate) fn is_solo_transition(kind: TransitionKind) -> bool {
    kind.stands_alone()
}

/// Drops transitions that require an immediately preceding adjacent clip whenever that cut no
/// longer exists. Keeps solo transitions (`DipToBlack`, `Flash`, `Zoom`).
pub(crate) fn drop_dangling_transitions(track: &mut Track) {
    for i in 0..track.clips.len() {
        let has_prev = i > 0 && track.clips[i - 1].end() == track.clips[i].start;
        if !has_prev
            && let Some(tr) = track.clips[i].transition
            && !is_solo_transition(tr.kind)
        {
            track.clips[i].transition = None;
        }
    }
}

/// Ensures fades stay within a clip's duration.
pub(crate) fn clamp_fades(clip: &mut Clip) {
    clip.fade_in = clip.fade_in.clamp(0, clip.duration);
    clip.fade_out = clip.fade_out.clamp(0, clip.duration);
}

/// Returns true if `[start, start + duration)` overlaps any clip on `track` (optionally
/// ignoring one clip id).
pub(crate) fn has_collision<'a>(
    track: &'a Track,
    start: Frame,
    duration: Frame,
    ignore_id: Option<&str>,
) -> Option<&'a Clip> {
    let end = start.saturating_add(duration);
    track.clips.iter().find(|c| {
        if ignore_id == Some(c.id.as_str()) {
            return false;
        }
        start < c.end() && c.start < end
    })
}

/// Packs clips on a track tightly starting from frame 0 in their current order.
pub(crate) fn pack_gapless(track: &mut Track) {
    let mut cursor = 0;
    for clip in &mut track.clips {
        clip.start = cursor;
        cursor += clip.duration;
    }
}

/// Splits the clip at `track_idx`/`clip_idx` strictly at frame `at`. Returns the newly created
/// right-half clip id. Caller must verify track is unlocked and `clip.start < at && at < clip.end()`.
pub(crate) fn split_clip_at(
    project: &mut Project,
    track_idx: usize,
    clip_idx: usize,
    at: Frame,
) -> Result<Id, EditError> {
    let fps = f64::from(project.canvas.fps);
    let left_start = project.tracks[track_idx].clips[clip_idx].start;
    let left_end = project.tracks[track_idx].clips[clip_idx].end();
    if !(left_start < at && at < left_end) {
        return Err(EditError::new(format!(
            "cannot split clip {:?} [{left_start}, {left_end}) at frame {at}; choose a frame strictly inside",
            project.tracks[track_idx].clips[clip_idx].id
        )));
    }
    let right_id = project.fresh_id("c");
    let left_dur = at - left_start;
    let right_dur = left_end - at;

    let left = &mut project.tracks[track_idx].clips[clip_idx];
    let orig_fade_out = left.fade_out;
    let right_content = match &left.content {
        ClipContent::Media { asset, source_in, speed, fit } => ClipContent::Media {
            asset: asset.clone(),
            source_in: *source_in + (left_dur as f64 / fps) * f64::from(*speed),
            speed: *speed,
            fit: *fit,
        },
        ClipContent::Text { text, style } => {
            ClipContent::Text { text: text.clone(), style: style.clone() }
        }
    };
    let right = Clip {
        id: right_id.clone(),
        start: at,
        duration: right_dur,
        content: right_content,
        transform: left.transform,
        volume: left.volume,
        fade_in: 0,
        fade_out: orig_fade_out.clamp(0, right_dur),
        transition: None,
        motion: left.motion,
        color: left.color,
        effects: left.effects.clone(),
        behind: left.behind,
        duck: left.duck,
        glide: 0,
    };
    left.duration = left_dur;
    left.fade_in = left.fade_in.clamp(0, left_dur);
    left.fade_out = 0;

    project.tracks[track_idx].clips.insert(clip_idx + 1, right);
    Ok(right_id)
}

/// Inserts a new track of `kind` at the natural z-order position and returns its index.
pub(crate) fn insert_new_track(project: &mut Project, kind: TrackKind, name: Option<String>) -> usize {
    let (prefix, default_label) = match kind {
        TrackKind::Video => ("v", "Video"),
        TrackKind::Text => ("t", "Text"),
        TrackKind::Audio => ("a", "Audio"),
    };
    let id = project.fresh_id(prefix);
    let count = project.tracks.iter().filter(|t| t.kind == kind).count() + 1;
    let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| format!("{default_label} {count}"));
    let track = Track { id, name, kind, muted: false, hidden: false, locked: false, clips: Vec::new() };
    let insert_at = match kind {
        TrackKind::Video => project
            .tracks
            .iter()
            .rposition(|t| t.kind == TrackKind::Video)
            .map_or(0, |i| i + 1),
        TrackKind::Text => project
            .tracks
            .iter()
            .rposition(|t| matches!(t.kind, TrackKind::Video | TrackKind::Text))
            .map_or(project.tracks.len(), |i| i + 1),
        TrackKind::Audio => project.tracks.len(),
    };
    project.tracks.insert(insert_at, track);
    insert_at
}

pub(crate) fn id_taken(project: &Project, id: &str) -> bool {
    project.assets.iter().any(|a| a.id == id)
        || project.tracks.iter().any(|t| t.id == id || t.clips.iter().any(|c| c.id == id))
        || project.references.iter().any(|r| r.id == id)
        || project.comments.iter().any(|c| c.id == id)
}

pub(crate) fn max_frames_for_media(asset: &Asset, source_in: f64, speed: f32, fps: f64) -> Result<Frame, EditError> {
    if asset.kind == AssetKind::Image {
        return Ok(MAX_FRAMES);
    }
    let remaining = asset.duration - source_in;
    if remaining < -EPS {
        return Err(EditError::new(format!(
            "source_in {source_in:.3}s is past end of asset {:?} ({:.3}s)",
            asset.id, asset.duration
        )));
    }
    let max_f = ((remaining.max(0.0) * fps) / f64::from(speed) + 1e-9).floor() as Frame;
    if max_f < 1 {
        return Err(EditError::new(format!(
            "remaining duration ({:.3}s) in asset {:?} at speed {speed}x is shorter than 1 frame",
            remaining.max(0.0),
            asset.id
        )));
    }
    Ok(max_f)
}
