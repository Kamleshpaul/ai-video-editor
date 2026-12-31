//! Titles and overlays belong to the moment they were put on: when the story under them gets
//! longer, faster or changes order, they go along. Music never does, nor does a locked track.
use super::validate::{clamp_fades, drop_dangling_transitions, max_frames_for_media};
use crate::model::*;

/// The tracks that go along with the story, which is track `story`.
pub(crate) fn followers(project: &Project, story: usize) -> Vec<usize> {
    let goes_along = |t: &Track| t.kind != TrackKind::Audio && !t.locked;
    (0..project.tracks.len()).filter(|&i| i != story && goes_along(&project.tracks[i])).collect()
}

/// The story got `frames` longer at `at`: what begins there or later makes way.
pub(crate) fn make_way(project: &mut Project, story: usize, at: Frame, frames: Frame) {
    for ti in followers(project, story) {
        for c in project.tracks[ti].clips.iter_mut().filter(|c| c.start >= at) {
            c.start = c.start.saturating_add(frames);
        }
        drop_dangling_transitions(&mut project.tracks[ti]);
    }
}

/// The story clip that took `old` frames from `start` now takes `new`: what was over a part of it
/// is over the same part still.
pub(crate) fn stretch(project: &mut Project, story: usize, start: Frame, old: Frame, new: Frame) {
    let fps = f64::from(project.canvas.fps);
    let moved = |t: Frame| match t - start {
        ..=0 => t,
        into if into < old => start + ((into as f64 * new as f64 / old as f64).round() as Frame).min(new - 1),
        _ => t + new - old,
    };
    for ti in followers(project, story) {
        let mut clips = std::mem::take(&mut project.tracks[ti].clips);
        let mut free = 0;
        for c in &mut clips {
            let to = moved(c.end());
            c.start = moved(c.start).max(free);
            c.duration = (to - c.start).max(1);
            if let ClipContent::Media { asset, source_in, speed, .. } = &c.content
                && let Some(longest) = project.asset(asset).and_then(|a| max_frames_for_media(a, *source_in, *speed, fps).ok())
            {
                c.duration = c.duration.min(longest);
            }
            clamp_fades(c);
            free = c.end();
        }
        project.tracks[ti].clips = clips;
        drop_dangling_transitions(&mut project.tracks[ti]);
    }
}

/// The story changed order. `moves` holds where each of its clips began and begins now, and last
/// where the story ended and ends. What began over a clip goes with it; where two then meet, the
/// first one ends early.
pub(crate) fn reorder(project: &mut Project, story: usize, moves: &mut [(Frame, Frame)]) {
    moves.sort_unstable();
    for ti in followers(project, story) {
        let track = &mut project.tracks[ti];
        for c in &mut track.clips {
            let over = moves.partition_point(|m| m.0 <= c.start);
            if let Some((from, to)) = over.checked_sub(1).and_then(|i| moves.get(i)) {
                c.start += to - from;
            }
        }
        track.clips.sort_by_key(|c| c.start);
        for i in 1..track.clips.len() {
            let at = track.clips[i].start.max(track.clips[i - 1].start + 1);
            track.clips[i].start = at;
            let before = &mut track.clips[i - 1];
            before.duration = before.duration.min(at - before.start);
            clamp_fades(before);
        }
        drop_dangling_transitions(track);
    }
}
