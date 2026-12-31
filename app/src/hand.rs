//! Editing by hand on the timeline: looking closer, transitions and effects dropped on clips,
//! trims that show as they're made, copies, and getting from cut to cut.

use crate::state::AppState;
use genshorts_core::captions::{CaptionCue, caption_cues};
use genshorts_core::{Clip, ClipContent, EditCommand, Effect, EffectKind, Frame, Id, Project, TrackKind, Transition, TransitionKind};
use rune::{Live, LiveText, Tx};
use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

pub const LANES: &str = "timeline-lanes-viewport";
/// Points a frame: an hour on one screen, up to every frame its own picture.
const CLOSEST: f64 = 60.0;
const FURTHEST: f64 = 0.01;
/// The view is built again each time it has been scrolled by this much.
const STRIDE: f64 = 400.0;

/// Something to drop on a clip or a cut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    Transition(TransitionKind),
    Effect(EffectKind),
}

/// What the strip above the timeline shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Strip {
    #[default]
    Media,
    Transitions,
    Effects,
}

/// The playhead and the clock as drawn. They move by themselves: building the whole window again
/// for each frame of video would be most of the work of playing it.
pub struct Needle {
    pub offset: Live<[f32; 2]>,
    pub clock: LiveText,
    at: Frame,
    /// What the clips under it were, for what else depends on where it is.
    over: u64,
    /// The clip currently being trimmed or having its transition dragged, if any.
    active: Option<Id>,
}

impl Default for Needle {
    fn default() -> Self {
        Self { offset: Live::new([0.0, 0.0]), clock: LiveText::new(""), at: -1, over: 0, active: None }
    }
}

type CuesOf = (Arc<Project>, Rc<Vec<CaptionCue>>);

/// The captions of the project last asked about: finding them reads every spoken word.
#[derive(Default)]
pub struct CueCache(RefCell<Option<CuesOf>>);

/// Whether two clips meet at the start of `clips[i]`.
pub fn is_cut(clips: &[Clip], i: usize) -> bool {
    i > 0 && i < clips.len() && (clips[i].start - clips[i - 1].end()).abs() <= 1
}

impl AppState {
    // Zoom

    /// Zooms by `factor` keeping what is `at` points into the view where it is, or the playhead
    /// (the middle, if that is out of view).
    pub fn zoom_at(&mut self, factor: f64, at: Option<f32>, tx: &mut Tx) {
        self.zoom_to(self.zoom_ppf * factor, at, tx);
    }

    pub fn zoom_to(&mut self, ppf: f64, at: Option<f32>, tx: &mut Tx) {
        let width = f64::from(self.timeline_viewport_w);
        let playhead = self.playhead as f64 * self.zoom_ppf - self.timeline_x;
        let at = match at {
            Some(at) => f64::from(at),
            None if (0.0..=width).contains(&playhead) => playhead,
            None => width / 2.0,
        };
        let frame = (self.timeline_x + at) / self.zoom_ppf;
        if !ppf.is_finite() {
            return;
        }
        self.zoom_ppf = ppf.clamp(FURTHEST, CLOSEST);
        self.scroll_timeline(frame * self.zoom_ppf - at, tx);
        tx.instant();
    }

    pub fn zoom_fit(&mut self, tx: &mut Tx) {
        let length = self.history.project().duration().max(90) as f64;
        let width = f64::from(self.timeline_viewport_w - 48.0).max(200.0);
        self.zoom_ppf = (width / length).clamp(FURTHEST, 16.0);
        self.scroll_timeline(0.0, tx);
    }

    /// The zoom slider's place, 0 to 1: each step multiplies.
    pub fn zoom_place(&self) -> f32 {
        ((self.zoom_ppf / FURTHEST).ln() / (CLOSEST / FURTHEST).ln()) as f32
    }

    pub fn zoom_to_place(&mut self, place: f32, tx: &mut Tx) {
        self.zoom_to(FURTHEST * (CLOSEST / FURTHEST).powf(f64::from(place)), None, tx);
    }

    fn scroll_timeline(&mut self, x: f64, tx: &mut Tx) {
        self.timeline_x = x.max(0.0);
        tx.scroll_to_x_f64(LANES, self.timeline_x);
    }

    /// The timeline was scrolled. True if the view has to be built again.
    pub fn timeline_scrolled(&mut self, x: f32, width: f32) -> bool {
        let before = (self.timeline_window(), self.timeline_viewport_w);
        self.timeline_x = f64::from(x.max(0.0));
        self.timeline_viewport_w = width;
        before != (self.timeline_window(), width)
    }

    /// The part of the timeline worth drawing, in points from its start: a little more than shows.
    pub fn timeline_window(&self) -> (f32, f32) {
        let from = ((self.timeline_x / STRIDE).floor() * STRIDE) as f32;
        (from - 200.0, from + self.timeline_viewport_w + STRIDE as f32 + 200.0)
    }

    /// Turns the page when the playhead leaves the view.
    pub fn follow_playhead(&mut self, tx: &mut Tx) -> bool {
        if self.followed == self.playhead {
            return false;
        }
        self.followed = self.playhead;
        let x = self.playhead as f64 * self.zoom_ppf;
        let width = f64::from(self.timeline_viewport_w);
        if (self.timeline_x..=self.timeline_x + width).contains(&x) {
            return false;
        }
        self.scroll_timeline(x - width * 0.1, tx);
        true
    }

    /// Draws the playhead and the clock where they are now.
    pub fn place_needle(&self) {
        self.needle.offset.set([(self.playhead as f64 * self.zoom_ppf).max(0.0) as f32, 0.0]);
        self.needle.clock.set(crate::state::format_tc(self.playhead, self.history.project().canvas.fps));
    }

    /// Follows the playhead. True if the view has to be built again: a clip that can be moved in
    /// the preview has come or gone, or there's more than the playhead to show.
    pub fn move_needle(&mut self) -> bool {
        if self.needle.at == self.playhead {
            return false;
        }
        self.needle.at = self.playhead;
        self.place_needle();
        let mut over = DefaultHasher::new();
        for clip in self.history.project().tracks.iter().flat_map(|t| &t.clips) {
            let movable = matches!(clip.content, ClipContent::Text { .. }) || self.selected_clips.first() == Some(&clip.id);
            if movable && clip.contains(self.playhead) {
                clip.id.hash(&mut over);
            }
        }
        for (_, id) in self.areas_here() {
            id.hash(&mut over);
        }
        self.draft_area().is_some().hash(&mut over);
        let over = over.finish();
        let changed = std::mem::replace(&mut self.needle.over, over) != over;
        changed || self.watching || self.preview_composite.is_some()
    }

    /// The captions on the timeline.
    pub fn shown_cues(&self) -> Rc<Vec<CaptionCue>> {
        let project = self.trial.as_ref().unwrap_or(self.history.project());
        let mut kept = self.cues.0.borrow_mut();
        if let Some((of, cues)) = &*kept
            && Arc::ptr_eq(of, project)
        {
            return Rc::clone(cues);
        }
        let cues = Rc::new(caption_cues(project));
        *kept = Some((Arc::clone(project), Rc::clone(&cues)));
        cues
    }

    // Changes shown as they're made

    /// The project as the timeline shows it: with the trim being dragged, if there is one.
    pub fn shown(&self) -> &Project {
        self.trial.as_deref().unwrap_or(self.history.project())
    }

    /// The clip whose trim or transition handle is currently being dragged.
    pub(crate) fn active_clip(&self) -> Option<&str> {
        self.needle.active.as_deref()
    }

    pub(crate) fn set_active_clip(&mut self, clip: Option<&str>) {
        if self.needle.active.as_deref() != clip {
            self.needle.active = clip.map(Into::into);
        }
    }

    /// Shows `command` without making it; `at` is the frame to look at meanwhile.
    pub fn try_out(&mut self, command: EditCommand, look_at: impl Fn(&Project) -> Option<Frame>) {
        let Ok(project) = self.history.preview(&[command]) else { return };
        if self.trial.as_deref() == Some(&project) {
            return;
        }
        let project = Arc::new(project);
        if let Some(player) = &self.player {
            player.set_project(Arc::clone(&project));
            if let Some(frame) = look_at(&project) {
                player.seek(frame);
            }
        }
        self.trial = Some(project);
    }

    /// Puts back what was only tried.
    pub fn end_trial(&mut self) {
        if self.trial.take().is_none() {
            return;
        }
        if let Some(player) = &self.player {
            player.set_project(Arc::clone(self.history.project()));
            player.seek(self.playhead);
        }
    }

    // Transitions and effects

    /// Sets the transition into `clip`, keeping the length of one that was there.
    pub fn set_transition(&mut self, clip: &str, kind: Option<TransitionKind>) {
        let p = self.history.project();
        let Some((_, now)) = p.clip(clip) else { return };
        let (start, usual) = (now.start, (Frame::from(p.canvas.fps) * 2 / 5).max(2));
        let frames = now.transition.map_or(usual, |t| t.frames);
        if now.transition.map(|t| t.kind) == kind {
            return;
        }
        let transition = kind.map(|kind| Transition { kind, frames });
        if self.apply_edit("Set transition", &[EditCommand::SetTransition { clip: clip.into(), transition }]).is_ok() && !self.playing {
            // Halfway through it, where it shows most.
            self.seek(start);
        }
    }

    pub fn add_effect(&mut self, clip: &str, kind: EffectKind) {
        let Some((_, now)) = self.history.project().clip(clip) else { return };
        let mut effects = now.effects.clone();
        if effects.iter().any(|e| e.kind == kind) {
            self.push_toast("That clip has this effect already", false);
            return;
        }
        effects.push(Effect { kind, amount: 0.5 });
        if self.apply_edit("Add effect", &[EditCommand::SetEffects { clip: clip.into(), effects }]).is_ok() {
            self.select_clip(clip.into(), false);
        }
    }

    /// Where `look` lands when dropped at `frame` on `track`: the clip to give it to.
    pub fn look_target(&self, look: Look, track: &str, frame: Frame) -> Result<Id, &'static str> {
        let track = self.history.project().track(track).filter(|t| t.kind == TrackKind::Video).ok_or("Drop it on a video clip")?;
        if track.locked {
            return Err("This track is locked");
        }
        let found = match look {
            Look::Effect(_) => track.clips.iter().find(|c| c.start <= frame && frame < c.end()).ok_or("Drop it on a video clip")?,
            Look::Transition(kind) => track
                .clips
                .iter()
                .enumerate()
                .filter(|&(i, _)| is_cut(&track.clips, i) || kind.stands_alone())
                .map(|(_, c)| c)
                .min_by_key(|c| (c.start - frame).abs())
                .ok_or("Drop it where two clips meet")?,
        };
        Ok(found.id.clone())
    }

    pub fn give_look(&mut self, look: Look, clip: &str) {
        match look {
            Look::Transition(kind) => self.set_transition(clip, Some(kind)),
            Look::Effect(kind) => self.add_effect(clip, kind),
        }
    }

    /// Pressed rather than dragged: the selected clip gets it, or what is under the playhead.
    pub fn use_look(&mut self, look: Look) {
        let selected = self.selected_clips.first().and_then(|id| self.history.project().clip(id)).map(|(t, c)| (t.id.clone(), c.start));
        let (track, frame) = selected.unwrap_or(("v1".into(), self.playhead));
        match self.look_target(look, &track, frame) {
            Ok(clip) => self.give_look(look, &clip),
            Err(why) => self.push_toast(why, false),
        }
    }

    /// A title to type into, on screen for three seconds.
    pub fn add_title(&mut self, at: Frame) {
        let duration = Frame::from(self.history.project().canvas.fps.max(1)) * 3;
        let title = EditCommand::AddText { text: "Title".into(), at, duration, track: None, style: None };
        if let Ok(done) = self.apply_edit("Add title", &[title])
            && let Some(id) = done.into_iter().flat_map(|o| o.created).next()
        {
            self.select_clip(id, false);
        }
    }

    // Copies

    pub fn copy_selected(&mut self) -> bool {
        if self.selected_clips.is_empty() {
            return false;
        }
        self.copied = self.selected_clips.clone();
        true
    }

    /// Puts copies at the playhead, as far apart as the originals are.
    pub fn paste(&mut self) {
        let p = self.history.project();
        let mut clips: Vec<(Frame, Id)> = self.copied.iter().filter_map(|id| p.clip(id)).map(|(_, c)| (c.start, c.id.clone())).collect();
        clips.sort();
        let Some(first) = clips.first().map(|c| c.0) else {
            if !self.copied.is_empty() {
                self.push_toast("The copied clip is gone", false);
            }
            return;
        };
        let at = self.playhead;
        self.make_copies("Paste", clips.into_iter().map(|(start, clip)| EditCommand::DuplicateClip { clip, at: Some(at + start - first) }).collect());
    }

    pub fn duplicate_selected(&mut self) {
        self.make_copies("Duplicate", self.selected_clips.iter().map(|id| EditCommand::DuplicateClip { clip: id.clone(), at: None }).collect());
    }

    fn make_copies(&mut self, label: &str, commands: Vec<EditCommand>) {
        if commands.is_empty() {
            return;
        }
        if let Ok(done) = self.apply_edit(label, &commands) {
            self.selected_clips = done.into_iter().flat_map(|o| o.created).collect();
        }
    }

    pub fn select_all(&mut self) {
        self.selected_clips = self.history.project().tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.clips).map(|c| c.id.clone()).collect();
    }

    pub fn detach_audio(&mut self, clip: &str) {
        if let Ok(done) = self.apply_edit("Separate audio", &[EditCommand::DetachAudio { clip: clip.into() }])
            && let Some(sound) = done.into_iter().flat_map(|o| o.created).next()
        {
            self.select_clip(sound, false);
        }
    }

    // Cuts

    /// Cuts away what is before (or after) the playhead in the selected clip, or the story's.
    pub fn keep_side(&mut self, right: bool) {
        let at = self.playhead;
        let p = self.history.project();
        let inside = |c: &Clip| c.start < at && at < c.end();
        let clip = self.selected_clip().filter(|c| inside(c)).or_else(|| p.track("v1")?.clips.iter().find(|c| inside(c)));
        let Some((id, start)) = clip.map(|c| (c.id.clone(), c.start)) else {
            self.push_toast("Put the playhead inside a clip first", false);
            return;
        };
        let story = p.track("v1").is_some_and(|t| t.clips.iter().any(|c| c.id == id));
        let (from, to) = if right { (Some(at), None) } else { (None, Some(at)) };
        let trimmed = self.apply_edit("Trim clip", &[EditCommand::Trim { clip: id, start: from, end: to, ripple: story }]).is_ok();
        // The story closed up, so the frame at the playhead is now where the clip starts.
        if trimmed && right && story {
            self.seek(start);
        }
    }

    /// To the next place anything starts or ends, or back to the one before.
    pub fn jump_to_cut(&mut self, forward: bool) {
        let edges = self.history.project().tracks.iter().filter(|t| t.kind != TrackKind::Audio).flat_map(|t| &t.clips).flat_map(|c| [c.start, c.end()]);
        let now = self.playhead;
        let to = if forward { edges.filter(|&e| e > now).min() } else { edges.filter(|&e| e < now).max() };
        if let Some(to) = to {
            self.pause();
            self.seek(to);
        }
    }
}
