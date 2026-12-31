//! Putting a stretch of the video in one place on the canvas.
use super::validate::*;
use super::{EditError, EditOutcome};
use crate::layout::Layout;
use crate::model::*;

pub(crate) fn apply_set_layout(
    project: &mut Project,
    track: &str,
    layout: Layout,
    (from, to): (Option<Frame>, Option<Frame>),
    size: Option<f32>,
    focus: (Option<f32>, Option<f32>),
    glide: Option<Frame>,
) -> Result<EditOutcome, EditError> {
    let ti = find_track_pos(project, track)?;
    if project.tracks[ti].kind != TrackKind::Video {
        return Err(EditError::new(format!("a layout is for a video track, and {track:?} is not one")));
    }
    if project.tracks[ti].locked {
        return Err(locked_track_err(&project.tracks[ti]));
    }
    let end = project.tracks[ti].clips.last().map_or(0, Clip::end);
    let (from, to) = (from.unwrap_or(0), to.unwrap_or(end));
    check_frame("from", from)?;
    check_frame("to", to)?;
    if to <= from {
        return Err(EditError::new(format!("\"to\" ({to}) must come after \"from\" ({from})")));
    }
    let size = size.unwrap_or(layout.usual_size(&project.canvas));
    let (least, most) = layout.sizes();
    check_f32("size", size, least, most)?;
    for (name, f) in [("focus_x", focus.0), ("focus_y", focus.1)] {
        check_f32(name, f.unwrap_or(0.5), 0.0, 1.0)?;
    }
    let glide = glide.unwrap_or_else(|| project.frames(0.35));
    check_frame("glide", glide)?;
    if !project.tracks[ti].clips.iter().any(|c| c.start < to && from < c.end()) {
        return Err(EditError::new(format!("{track:?} has nothing between frames {from} and {to}")));
    }

    let mut created = Vec::new();
    for at in [from, to] {
        if let Some(ci) = project.tracks[ti].clips.iter().position(|c| c.start < at && at < c.end()) {
            created.push(split_clip_at(project, ti, ci, at)?);
        }
    }
    let canvas = project.canvas;
    let mut changed = 0;
    for clip in &mut project.tracks[ti].clips {
        if clip.start == from || clip.start == to {
            clip.glide = glide;
        }
        if clip.start >= to || clip.end() <= from {
            continue;
        }
        changed += 1;
        let look = (focus.0.unwrap_or(clip.transform.focus_x), focus.1.unwrap_or(clip.transform.focus_y));
        clip.transform = layout.place(&canvas, size, look, clip.transform);
        if layout != Layout::Full {
            // The camera moves the whole window, which would slide it off its place.
            clip.motion = Motion::None;
        }
    }
    let name = format!("{layout:?}");
    Ok(EditOutcome { created, summary: format!("Layout {name} on {changed} clip{}", if changed == 1 { "" } else { "s" }) })
}
