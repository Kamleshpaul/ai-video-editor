//! Notes left at moments of the video, collected and then fixed by the AI in one go.

use crate::state::{AppState, format_tc};
use crate::views::preview::{extent, placement};
use genshorts_core::{Area, AssetKind, Clip, ClipContent, Comment, EditCommand, Frame, Id, Project, TrackKind};
use rune::{Drag, Phase, TextEdit, Tx};
use serde_json::{Value, json};

pub const INPUT_KEY: &str = "comment-input";

/// A comment being written.
#[derive(Default)]
pub struct CommentDraft {
    pub at: Frame,
    pub text: TextEdit,
    /// The part of the picture it is about.
    pub area: Option<Area>,
    /// While the pointer is held on the picture: what the area was before.
    pub pointing: Option<Option<Area>>,
}

/// How far the pointer goes, in points, before a click is a drag.
const DRAGGED: f32 = 4.0;
/// For how many seconds around it a comment's area is shown.
const NEAR: f64 = 0.3;

/// What is seen at `frame`, the topmost first, as the renderer stacks it.
fn seen(p: &Project, frame: Frame) -> Vec<&Clip> {
    let main = p.main_track();
    let main_shown = main.is_some_and(|m| !p.tracks[m].hidden);
    let mut clips: Vec<(usize, u8, usize, &Clip)> = Vec::new();
    for (i, track) in p.tracks.iter().enumerate().filter(|(_, t)| !t.hidden && t.kind != TrackKind::Audio) {
        for clip in track.clips.iter().filter(|c| c.contains(frame) && c.transform.opacity > 0.01) {
            // One behind the people is drawn right after the main video.
            let layer = match main {
                Some(m) if clip.behind && main_shown && i != m => (m, 1),
                _ => (i, 0),
            };
            clips.push((layer.0, layer.1, i, clip));
        }
    }
    clips.sort_by_key(|(track, after, i, _)| std::cmp::Reverse((*track, *after, *i)));
    clips.into_iter().map(|(.., clip)| clip).collect()
}

/// Half the size of a clip's box, its middle, and how far it is turned, on a canvas of its real size.
fn box_of(p: &Project, clip: &Clip, frame: Frame) -> Option<([f32; 2], [f32; 2], f32)> {
    let (cw, ch) = (p.canvas.width.max(1) as f32, p.canvas.height.max(1) as f32);
    let mut now = clip.clone();
    now.transform = p.transform_at(clip, frame);
    let at = placement(p, &now)?;
    let (w, h) = extent(p, &now, at.scale);
    Some(([w * cw * 0.5, h * ch * 0.5], [at.x * cw, at.y * ch], now.transform.rotation.to_radians()))
}

/// The part of the canvas a clip covers.
fn covers(p: &Project, clip: &Clip, frame: Frame) -> Option<Area> {
    let (cw, ch) = (p.canvas.width.max(1) as f32, p.canvas.height.max(1) as f32);
    let ([hw, hh], [x, y], turn) = box_of(p, clip, frame)?;
    let (sin, cos) = (turn.sin().abs(), turn.cos().abs());
    let (hw, hh) = (hw * cos + hh * sin, hw * sin + hh * cos);
    Some(Area::between(((x - hw) / cw, (y - hh) / ch), ((x + hw) / cw, (y + hh) / ch)))
}

/// The box of the topmost thing at a point of the picture. None for a video that fills it.
pub fn thing_at(p: &Project, frame: Frame, (x, y): (f32, f32)) -> Option<Area> {
    let (cw, ch) = (p.canvas.width.max(1) as f32, p.canvas.height.max(1) as f32);
    for clip in seen(p, frame) {
        let Some(([hw, hh], [mx, my], turn)) = box_of(p, clip, frame) else { continue };
        let (dx, dy) = (x * cw - mx, y * ch - my);
        let (sin, cos) = turn.sin_cos();
        if (dx * cos + dy * sin).abs() > hw || (dy * cos - dx * sin).abs() > hh {
            continue;
        }
        let area = covers(p, clip, frame)?;
        if area.w < 0.98 || area.h < 0.98 {
            return Some(area);
        }
        // A graphic may be see-through where nothing is drawn; a video hides what is under it.
        let picture = matches!(&clip.content, ClipContent::Media { asset, .. } if p.asset(asset).is_some_and(|a| a.kind == AssetKind::Image));
        if !picture {
            return None;
        }
    }
    None
}

/// The clips an area is about, the topmost first: those it covers a good part of, or lies in.
pub fn clips_under(p: &Project, frame: Frame, area: &Area) -> Vec<Id> {
    let about = |clip: &&Clip| {
        covers(p, clip, frame).is_some_and(|c| area.shared(&c) >= 0.25 * (area.w * area.h).min(c.w * c.h))
    };
    seen(p, frame).into_iter().filter(about).map(|c| c.id.clone()).collect()
}

/// An area in numbers short enough to read.
pub fn plain(a: &Area) -> Value {
    let short = |v: f32| (f64::from(v) * 1000.0).round() / 1000.0;
    json!({ "x": short(a.x), "y": short(a.y), "w": short(a.w), "h": short(a.h) })
}

impl AppState {
    /// Pauses and opens a comment at the playhead, or puts an open one away.
    pub fn toggle_comment(&mut self, tx: &mut Tx) {
        if let Some(draft) = self.comment_draft.take() {
            // What was typed is there again the next time.
            self.comment_kept = draft;
            return;
        }
        if self.settings.by_hand || self.history.project().duration() == 0 {
            return;
        }
        self.pause();
        let kept = std::mem::take(&mut self.comment_kept);
        self.comment_draft = Some(CommentDraft {
            at: self.playhead,
            text: TextEdit::new(&kept.text.text),
            // Elsewhere in the video there is something else in that place.
            area: kept.area.filter(|_| self.near(kept.at)),
            pointing: None,
        });
        self.stop_watching(tx);
        tx.focus(INPUT_KEY, false);
    }

    /// Adds the comment. One that points at something and has no words yet stays open for them.
    pub fn finish_comment(&mut self) {
        let Some(draft) = self.comment_draft.take_if(|d| d.area.is_none() || !d.text.text.trim().is_empty()) else { return };
        if !draft.text.text.trim().is_empty() {
            let _ = self.apply_edit("Comment", &[EditCommand::AddComment { at: draft.at, text: draft.text.text.clone(), area: draft.area }]);
        }
    }

    pub fn remove_comment(&mut self, id: &Id) {
        let _ = self.apply_edit("Remove comment", &[EditCommand::RemoveComment { comment: id.clone() }]);
    }

    /// Those still to be fixed, with where they are now, in the order they play.
    pub fn open_comments(&self) -> Vec<(Frame, &Comment)> {
        let p = self.history.project();
        let mut open: Vec<_> = p.open_comments().map(|c| (p.comment_frame(c), c)).collect();
        open.sort_by_key(|(at, _)| *at);
        open
    }

    fn near(&self, at: Frame) -> bool {
        (at - self.playhead).abs() as f64 <= NEAR * f64::from(self.history.project().canvas.fps)
    }

    /// What the comment being written points at, while that is on the screen.
    pub fn draft_area(&self) -> Option<Area> {
        self.comment_draft.as_ref().filter(|d| !self.playing && self.near(d.at))?.area
    }

    /// The open comments about a part of the picture shown now, with their places in the list.
    pub fn areas_here(&self) -> Vec<(usize, Id)> {
        if self.playing {
            return Vec::new();
        }
        let open = self.open_comments().into_iter().enumerate();
        open.filter(|(_, (at, c))| c.area.is_some() && self.near(*at)).map(|(i, (_, c))| (i, c.id.clone())).collect()
    }

    /// A press on the picture while a comment is written: a drag draws an area, a click takes
    /// the box of what is there.
    pub fn point(&mut self, drag: &Drag, tx: &mut Tx) {
        if drag.phase == Phase::Down {
            // It is about the picture being pointed at, even when that was found later.
            self.pause();
        }
        let p = self.history.project();
        let shown = self.playhead.min((p.duration() - 1).max(0));
        let Some(draft) = &mut self.comment_draft else { return };
        let on = |x: f32, y: f32| (x / drag.w.max(1.0), y / drag.h.max(1.0));
        let (from, to) = (on(drag.start_x, drag.start_y), on(drag.start_x + drag.dx, drag.start_y + drag.dy));
        let dragged = drag.dx.hypot(drag.dy) >= DRAGGED;
        match drag.phase {
            Phase::Down => {
                draft.at = shown;
                draft.pointing = Some(draft.area);
            }
            Phase::Move if draft.pointing.is_some() => {
                if dragged {
                    draft.area = Some(Area::between(from, to));
                }
            }
            Phase::Move => {}
            Phase::Up => {
                let Some(before) = draft.pointing.take() else { return };
                draft.area = if drag.cancelled {
                    before
                } else if dragged {
                    Some(Area::between(from, to))
                } else {
                    thing_at(p, shown, from)
                };
            }
        }
        tx.instant();
    }

    /// Hands every open comment to the AI.
    pub fn fix_comments(&mut self) {
        self.finish_comment();
        if self.agent_busy || self.open_comments().is_empty() || !self.agent_ready() {
            return;
        }
        let p = self.history.project();
        let (mut asked, mut details) = (String::from("Fix my comments:"), Vec::new());
        for (at, comment) in self.open_comments() {
            asked.push_str(&format!("\n- **{}** {}", format_tc(at, p.canvas.fps), comment.text));
            let mut detail = format!("{} at frame {at} ({:.2} s)", comment.id, p.seconds(at));
            if let Some(area) = &comment.area {
                detail.push_str(&format!(", about the area {}", plain(area)));
                let under = clips_under(p, at, area);
                if !under.is_empty() {
                    detail.push_str(&format!(" with the clips {}", under.join(", ")));
                }
            }
            details.push(detail);
        }
        let details = format!(
            "These are comments in the project: {}. Each is about what is on screen or heard at that moment; call `view_frame` there first when it is about the picture. A comment with an area is about that part of the frame (fractions of the canvas, from its top left corner; clips under it topmost first): find it in what `view_frame` shows. Edits move later moments, so `get_project` always gives each comment's current place. Fix every one, check the result with `view_frame`, and mark each fixed one with {{\"op\":\"update_comment\",\"comment\":\"ID\",\"done\":true}}. Leave one open only if it can't be done, and say why. Change nothing they don't ask for.",
            details.join("; ")
        );
        self.send_message(&asked, &details);
    }
}
