//! Makes a project read from a file safe to work with. The app never writes one that needs it,
//! but files get damaged, and people and agents change them by hand.
use super::validate::*;
use crate::model::*;
use crate::style::ColorAdjust;
use std::collections::BTreeSet;

/// Changes nothing about a project that is in order.
pub(crate) fn repair(p: &mut Project) {
    p.canvas.fps = if p.canvas.fps == 0 { 30 } else { p.canvas.fps.min(240) };
    p.canvas.width = p.canvas.width.clamp(16, 8192);
    p.canvas.height = p.canvas.height.clamp(16, 8192);
    if check_style_pack(&p.style).is_err() {
        p.style = Project::default().style;
    }
    p.assets.retain(|a| check_f64("duration", a.duration, 0.0, MAX_SECONDS).is_ok());
    for words in p.assets.iter_mut().filter_map(|a| a.transcript.as_mut()).map(|t| &mut t.words) {
        words.retain(|w| w.start.is_finite() && w.start >= 0.0 && w.end.is_finite() && w.end >= w.start);
        words.sort_by(|a, b| a.start.total_cmp(&b.start));
    }
    for fresh in Project::default().tracks {
        let there = if fresh.id == "v1" { p.track("v1").is_some() } else { p.tracks.iter().any(|t| t.kind == fresh.kind) };
        if !there {
            let at = if fresh.id == "v1" { 0 } else { p.tracks.len() };
            p.tracks.insert(at, fresh);
        }
    }
    own_ids(p);

    let fps = f64::from(p.canvas.fps);
    for ti in 0..p.tracks.len() {
        let mut clips = std::mem::take(&mut p.tracks[ti].clips);
        clips.retain_mut(|c| repair_clip(p, p.tracks[ti].kind, fps, c));
        clips.sort_by_key(|c| c.start);
        let mut free = 0;
        for c in &mut clips {
            c.start = c.start.max(free);
            free = c.end();
        }
        p.tracks[ti].clips = clips;
        drop_dangling_transitions(&mut p.tracks[ti]);
    }
    for c in &mut p.comments {
        c.at = c.at.clamp(0, MAX_FRAMES);
        c.area = c.area.filter(|a| check_area(a).is_ok());
    }
}

/// Gives everything whose id is missing or already taken one of its own.
fn own_ids(p: &mut Project) {
    let mut seen = BTreeSet::new();
    let mut own = |p: &mut Project, id: &Id, prefix: &str| {
        let id = if id.is_empty() || seen.contains(id) { p.fresh_id(prefix) } else { id.clone() };
        seen.insert(id.clone());
        id
    };
    for i in 0..p.assets.len() {
        let id = p.assets[i].id.clone();
        p.assets[i].id = own(p, &id, "m");
    }
    for ti in 0..p.tracks.len() {
        let id = p.tracks[ti].id.clone();
        p.tracks[ti].id = own(p, &id, "t");
        for ci in 0..p.tracks[ti].clips.len() {
            let id = p.tracks[ti].clips[ci].id.clone();
            p.tracks[ti].clips[ci].id = own(p, &id, "c");
        }
    }
    for i in 0..p.references.len() {
        let id = p.references[i].id.clone();
        p.references[i].id = own(p, &id, "r");
    }
    for i in 0..p.comments.len() {
        let id = p.comments[i].id.clone();
        p.comments[i].id = own(p, &id, "n");
    }
}

/// False for a clip that can't be shown or heard at all.
fn repair_clip(p: &Project, on: TrackKind, fps: f64, c: &mut Clip) -> bool {
    c.start = c.start.clamp(0, MAX_FRAMES);
    c.duration = c.duration.clamp(1, MAX_FRAMES);
    match &mut c.content {
        ClipContent::Text { style, .. } => {
            if on != TrackKind::Text {
                return false;
            }
            if check_text_style("style", style).is_err() {
                *style = p.style.title.clone();
            }
        }
        ClipContent::Media { asset, source_in, speed, .. } => {
            let Some(asset) = p.asset(asset).filter(|a| match on {
                TrackKind::Text => false,
                TrackKind::Video => a.kind != AssetKind::Audio,
                TrackKind::Audio => a.kind != AssetKind::Image,
            }) else {
                return false;
            };
            if check_f32("speed", *speed, 0.1, 8.0).is_err() {
                *speed = 1.0;
            }
            if check_f64("source_in", *source_in, 0.0, MAX_SECONDS).is_err() {
                *source_in = 0.0;
            }
            match max_frames_for_media(asset, *source_in, *speed, fps) {
                Ok(longest) if c.duration > longest + 1 => c.duration = longest,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
    }
    clamp_fades(c);
    c.glide = c.glide.clamp(0, MAX_FRAMES);
    if check_transform(&c.transform).is_err() {
        c.transform = Transform::default();
    }
    if check_color_adjust(&c.color).is_err() {
        c.color = ColorAdjust::default();
    }
    if check_f32("volume", c.volume, 0.0, 4.0).is_err() {
        c.volume = 1.0;
    }
    if check_f32("duck", c.duck, 0.0, 60.0).is_err() {
        c.duck = 0.0;
    }
    c.effects.retain(|e| check_f32("amount", e.amount, 0.0, 1.0).is_ok());
    c.effects.truncate(super::MAX_EFFECTS);
    c.transition = c.transition.filter(|t| check_transition(*t).is_ok());
    true
}
