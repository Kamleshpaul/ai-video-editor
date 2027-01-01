//! Every change that can be made to a project. The JSON form is what agents send, so it is
//! forgiving: optional fields default sensibly and errors say how to fix the call.
mod cuts;
mod follow;
mod place;
mod patch;
mod repair;
mod validate;

pub use cuts::{MIN_CUT_SECONDS, RemovedCut, removed_cut_between, removed_cuts, skipped_frames};
pub(crate) use repair::repair;
pub(crate) use validate::check_style_pack;

use crate::layout::Layout;
use crate::model::*;
use crate::style::{ColorAdjust, StylePack, TextStyle};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use validate::*;

/// More than this is mud, and slow to draw.
const MAX_EFFECTS: usize = 4;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum EditCommand {
    /// Adds a probed file to the library. `asset.id` may be empty: a fresh one is assigned and
    /// returned. Adding the same path twice returns the existing asset.
    AddAsset { asset: Asset },
    /// Removes the asset and every clip that uses it, closing the gaps on v1 like DeleteClips.
    RemoveAsset { asset: Id },
    /// The asset's file is now somewhere else.
    RelinkAsset { asset: Id, path: PathBuf },
    SetTranscript { asset: Id, transcript: Transcript },
    /// Fix a misheard word. Empty text hides it from captions: it is still said, and keeps its
    /// index, so its text can be put back.
    EditWord { asset: Id, index: usize, text: String },

    /// Places media. `track` defaults to v1 for video/images and a1 for audio. `at` defaults to
    /// the end of that track. On v1, inserting at a point inside or between clips pushes later
    /// clips right (splitting a clip under `at`), and the text and overlays over them along; on
    /// other tracks it must not collide, else a free track of that kind is used or created.
    /// `source_out` defaults to the end of the source (3 s for images).
    AddClip {
        asset: Id,
        #[serde(default)]
        track: Option<Id>,
        #[serde(default)]
        at: Option<Frame>,
        #[serde(default)]
        source_in: f64,
        #[serde(default)]
        source_out: Option<f64>,
        #[serde(default)]
        fit: Option<Fit>,
    },
    /// A title. `style` defaults to the pack's title style.
    AddText {
        text: String,
        at: Frame,
        duration: Frame,
        #[serde(default)]
        track: Option<Id>,
        #[serde(default)]
        style: Option<TextStyle>,
    },
    /// Split clips under `at` (one clip, or every unlocked track's when `clip` is None).
    Split {
        at: Frame,
        #[serde(default)]
        clip: Option<Id>,
    },
    /// `ripple` closes the gap on v1 and shifts text/overlay clips after it by the same amount,
    /// so titles stay on their moments; music (audio tracks) never shifts. Deleting from any
    /// other track leaves the rest of that track where it is.
    DeleteClips {
        clips: Vec<Id>,
        #[serde(default = "yes")]
        ripple: bool,
    },
    /// Cut timeline range [start, end) out of every non-audio track and close the gap.
    CutRange { start: Frame, end: Frame },
    /// Cut these transcript words out of the video (text-based editing): the source ranges go
    /// from every clip using the asset, and the gaps close. Ranges are inclusive word indices.
    CutWords { asset: Id, ranges: Vec<(usize, usize)> },
    /// Cut pauses longer than `min_seconds` between words out of v1 clips whose asset has a
    /// transcript, leaving `keep_seconds` of air on each side of speech.
    RemoveSilences {
        #[serde(default = "half")]
        min_seconds: f64,
        #[serde(default = "tenth")]
        keep_seconds: f64,
    },
    /// Bring back footage skipped at the join between two touching clips from the same asset at
    /// the same speed (the reverse of cutting). On v1, unlocked non-audio tracks ripple later;
    /// audio tracks stay put.
    RestoreCut {
        left_clip: Id,
        right_clip: Id,
    },
    /// New edges on the timeline. Moving the head changes `source_in`. Clamped to the source and
    /// to neighbours; with `ripple`, later clips on the track move with the tail (v1 rules as in
    /// DeleteClips).
    Trim {
        clip: Id,
        #[serde(default)]
        start: Option<Frame>,
        #[serde(default)]
        end: Option<Frame>,
        #[serde(default)]
        ripple: bool,
    },
    /// Move to `start` (and optionally another track of the same kind). On v1 this reorders: the
    /// clip is taken out (gap closed) and inserted at `start`, so the storyline stays gapless.
    /// Text and overlays go along with the v1 clip they begin over.
    MoveClip {
        clip: Id,
        start: Frame,
        #[serde(default)]
        track: Option<Id>,
    },
    /// Another of the same clip, look and sound included, at `at` (right after the original unless
    /// given). On v1 later clips make room; elsewhere it goes to a free track if it doesn't fit.
    DuplicateClip {
        clip: Id,
        #[serde(default)]
        at: Option<Frame>,
    },
    /// Moves a video clip's own sound to an audio track, where it can be cut and moved by itself.
    DetachAudio { clip: Id },
    /// Keeps the source span, so duration changes; later clips on v1 ripple, and text and overlays
    /// stay on their moments. 0.1..=8.
    SetSpeed { clip: Id, speed: f32 },
    /// Any subset of a clip's look and sound. Omitted fields are unchanged.
    UpdateClip {
        clip: Id,
        #[serde(default)]
        volume: Option<f32>,
        #[serde(default)]
        fade_in: Option<Frame>,
        #[serde(default)]
        fade_out: Option<Frame>,
        #[serde(default)]
        transform: Option<Transform>,
        #[serde(default)]
        fit: Option<Fit>,
        #[serde(default)]
        motion: Option<Motion>,
        #[serde(default)]
        color: Option<ColorAdjust>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        style: Option<TextStyle>,
        #[serde(default)]
        behind: Option<bool>,
        #[serde(default)]
        duck: Option<f32>,
        #[serde(default)]
        glide: Option<Frame>,
    },
    /// Puts what `track` (v1 unless given) shows in `[from, to)` in one place on the canvas,
    /// splitting clips at the ends, and moves it there and back over `glide` frames (a third of a
    /// second unless given). Camera moves stop while it isn't the whole canvas.
    SetLayout {
        layout: Layout,
        #[serde(default)]
        from: Option<Frame>,
        #[serde(default)]
        to: Option<Frame>,
        #[serde(default)]
        track: Option<Id>,
        #[serde(default)]
        size: Option<f32>,
        #[serde(default)]
        focus_x: Option<f32>,
        #[serde(default)]
        focus_y: Option<f32>,
        #[serde(default)]
        glide: Option<Frame>,
    },
    /// Replaces a video or picture clip's effects; an empty list clears them.
    SetEffects { clip: Id, effects: Vec<Effect> },
    /// `None` removes it. On a clip with no clip right before it, only DipToBlack/Flash/Zoom
    /// make sense; others are an error.
    SetTransition {
        clip: Id,
        #[serde(default)]
        transition: Option<Transition>,
    },
    /// Puts the same transition on every v1 cut (None clears all).
    SetAllTransitions {
        #[serde(default)]
        transition: Option<Transition>,
    },

    AddTrack {
        kind: TrackKind,
        #[serde(default)]
        name: Option<String>,
        /// Under the main video, for backdrops. Only for video tracks.
        #[serde(default)]
        below: bool,
    },
    /// Only when empty, and never the last track of its kind.
    RemoveTrack { track: Id },
    UpdateTrack {
        track: Id,
        #[serde(default)]
        muted: Option<bool>,
        #[serde(default)]
        hidden: Option<bool>,
        #[serde(default)]
        locked: Option<bool>,
        #[serde(default)]
        name: Option<String>,
    },

    /// Changing fps rescales every timeline position.
    SetCanvas {
        #[serde(default)]
        width: Option<u32>,
        #[serde(default)]
        height: Option<u32>,
        #[serde(default)]
        fps: Option<u32>,
        #[serde(default)]
        background: Option<Rgba>,
    },
    SetStyle { style: Box<StylePack> },
    /// JSON merge-patch onto the current pack, e.g. {"caption":{"font":"Futura"}}.
    PatchStyle { patch: serde_json::Value },
    AddFont { path: PathBuf },
    SetCaptions { enabled: bool },
    AddReference {
        #[serde(default)]
        path: Option<PathBuf>,
        #[serde(default)]
        note: String,
    },
    RemoveReference { reference: Id },
    AddComment {
        at: Frame,
        text: String,
        /// The part of the picture it is about.
        #[serde(default)]
        area: Option<Area>,
    },
    UpdateComment {
        comment: Id,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        done: Option<bool>,
        #[serde(default)]
        area: Option<Area>,
    },
    RemoveComment { comment: Id },
    Rename { name: String },
}

fn comment_text(text: &str) -> Result<String, EditError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(EditError::new("a comment needs some text"));
    }
    Ok(text.to_string())
}

fn comment_mut<'a>(project: &'a mut Project, id: &str) -> Result<&'a mut Comment, EditError> {
    let known: Vec<&str> = project.comments.iter().map(|c| c.id.as_str()).collect();
    let missing = EditError::new(format!("no comment '{id}'; there are: {}", known.join(", ")));
    project.comments.iter_mut().find(|c| c.id == id).ok_or(missing)
}

fn yes() -> bool {
    true
}
fn half() -> f64 {
    0.5
}
fn tenth() -> f64 {
    0.1
}

/// Ids an edit created, for chaining, plus a short sentence for the activity log
/// ("Cut 12 pauses, 8.4 s shorter").
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct EditOutcome {
    pub created: Vec<Id>,
    pub summary: String,
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("{}{message}", index.map(|i| format!("edit {i}: ")).unwrap_or_default())]
pub struct EditError {
    /// Position in the batch.
    pub index: Option<usize>,
    pub message: String,
}

impl EditError {
    pub fn new(message: impl Into<String>) -> Self {
        Self { index: None, message: message.into() }
    }

    pub(crate) fn at(mut self, i: usize) -> Self {
        self.index = Some(i);
        self
    }
}

/// Applies one command. On error the project may be half changed: go through [`crate::History`],
/// which applies to a copy.
pub fn apply(project: &mut Project, command: &EditCommand) -> Result<EditOutcome, EditError> {
    match command {
        EditCommand::AddAsset { asset } => apply_add_asset(project, asset),
        EditCommand::RemoveAsset { asset } => apply_remove_asset(project, asset),
        EditCommand::RelinkAsset { asset, path } => apply_relink_asset(project, asset, path),
        EditCommand::SetTranscript { asset, transcript } => {
            apply_set_transcript(project, asset, transcript)
        }
        EditCommand::EditWord { asset, index, text } => apply_edit_word(project, asset, *index, text),
        EditCommand::AddClip { asset, track, at, source_in, source_out, fit } => {
            apply_add_clip(project, asset, track.as_deref(), *at, *source_in, *source_out, *fit)
        }
        EditCommand::AddText { text, at, duration, track, style } => {
            apply_add_text(project, text, *at, *duration, track.as_deref(), style.as_ref())
        }
        EditCommand::Split { at, clip } => apply_split(project, *at, clip.as_deref()),
        EditCommand::DeleteClips { clips, ripple } => apply_delete_clips(project, clips, *ripple),
        EditCommand::CutRange { start, end } => cuts::apply_cut_range(project, *start, *end),
        EditCommand::CutWords { asset, ranges } => cuts::apply_cut_words(project, asset, ranges),
        EditCommand::RemoveSilences { min_seconds, keep_seconds } => {
            cuts::apply_remove_silences(project, *min_seconds, *keep_seconds)
        }
        EditCommand::RestoreCut { left_clip, right_clip } => {
            cuts::apply_restore_cut(project, left_clip, right_clip)
        }
        EditCommand::Trim { clip, start, end, ripple } => {
            apply_trim(project, clip, *start, *end, *ripple)
        }
        EditCommand::MoveClip { clip, start, track } => {
            apply_move_clip(project, clip, *start, track.as_deref())
        }
        EditCommand::SetSpeed { clip, speed } => apply_set_speed(project, clip, *speed),
        EditCommand::UpdateClip {
            clip,
            volume,
            fade_in,
            fade_out,
            transform,
            fit,
            motion,
            color,
            text,
            style,
            behind,
            duck,
            glide,
        } => apply_update_clip(
            project,
            clip,
            *volume,
            *fade_in,
            *fade_out,
            *transform,
            *fit,
            *motion,
            *color,
            text.as_deref(),
            style.as_ref(),
            *behind,
            *duck,
            *glide,
        ),
        EditCommand::DuplicateClip { clip, at } => apply_duplicate_clip(project, clip, *at),
        EditCommand::DetachAudio { clip } => apply_detach_audio(project, clip),
        EditCommand::SetEffects { clip, effects } => apply_set_effects(project, clip, effects),
        EditCommand::SetTransition { clip, transition } => {
            apply_set_transition(project, clip, *transition)
        }
        EditCommand::SetAllTransitions { transition } => {
            apply_set_all_transitions(project, *transition)
        }
        EditCommand::SetLayout { layout, from, to, track, size, focus_x, focus_y, glide } => {
            let track = track.as_deref().unwrap_or("v1");
            place::apply_set_layout(project, track, *layout, (*from, *to), *size, (*focus_x, *focus_y), *glide)
        }
        EditCommand::AddTrack { below: true, kind, .. } if *kind != TrackKind::Video => {
            Err(EditError::new("only a video track can go below the main video"))
        }
        EditCommand::AddTrack { kind, name, below } => {
            let mut ti = insert_new_track(project, *kind, name.clone());
            if *below {
                ti = put_below(project, ti);
            }
            let id = project.tracks[ti].id.clone();
            let tname = project.tracks[ti].name.clone();
            Ok(EditOutcome { created: vec![id], summary: format!("Added track {tname}") })
        }
        EditCommand::RemoveTrack { track } => apply_remove_track(project, track),
        EditCommand::UpdateTrack { track, muted, hidden, locked, name } => {
            apply_update_track(project, track, *muted, *hidden, *locked, name.as_deref())
        }
        EditCommand::SetCanvas { width, height, fps, background } => {
            apply_set_canvas(project, *width, *height, *fps, *background)
        }
        EditCommand::SetStyle { style } => {
            check_style_pack(style)?;
            let name = style.name.clone();
            project.style = (**style).clone();
            Ok(EditOutcome { created: Vec::new(), summary: format!("Applied style {name}") })
        }
        EditCommand::PatchStyle { patch } => patch::apply_patch_style(project, patch),
        EditCommand::AddFont { path } => {
            if path.as_os_str().is_empty() {
                return Err(EditError::new("font path must not be empty"));
            }
            if project.style.font_files.contains(path) {
                return Ok(EditOutcome {
                    created: Vec::new(),
                    summary: format!("Font {} already added", path.display()),
                });
            }
            project.style.font_files.push(path.clone());
            Ok(EditOutcome {
                created: Vec::new(),
                summary: format!("Added font {}", path.display()),
            })
        }
        EditCommand::SetCaptions { enabled } => {
            project.captions.enabled = *enabled;
            Ok(EditOutcome {
                created: Vec::new(),
                summary: if *enabled { "Turned captions on" } else { "Turned captions off" }.into(),
            })
        }
        EditCommand::AddReference { path, note } => {
            if path.is_none() && note.trim().is_empty() {
                return Err(EditError::new("add_reference requires a path or a non-empty note"));
            }
            let id = project.fresh_id("r");
            project.references.push(StyleReference {
                id: id.clone(),
                path: path.clone(),
                note: note.clone(),
            });
            Ok(EditOutcome { created: vec![id], summary: "Added style reference".into() })
        }
        EditCommand::RemoveReference { reference } => {
            let idx = project
                .references
                .iter()
                .position(|r| r.id == *reference)
                .ok_or_else(|| reference_not_found(project, reference))?;
            project.references.remove(idx);
            Ok(EditOutcome {
                created: Vec::new(),
                summary: format!("Removed reference {reference}"),
            })
        }
        EditCommand::AddComment { at, text, area } => {
            let text = comment_text(text)?;
            area.as_ref().map(check_area).transpose()?;
            let at = (*at).clamp(0, (project.duration() - 1).max(0));
            let shown = project.clip_at(at);
            let asset = shown.and_then(Clip::asset_id).map(str::to_string);
            let source = shown.and_then(|c| project.source_time(c, at)).unwrap_or(0.0);
            let id = project.fresh_id("n");
            project.comments.push(Comment { id: id.clone(), at, asset, source, text, done: false, area: *area });
            Ok(EditOutcome { created: vec![id], summary: "Added comment".into() })
        }
        EditCommand::UpdateComment { comment, text, done, area } => {
            let text = text.as_deref().map(comment_text).transpose()?;
            area.as_ref().map(check_area).transpose()?;
            let found = comment_mut(project, comment)?;
            if let Some(text) = text {
                found.text = text;
            }
            if let Some(done) = done {
                found.done = *done;
            }
            if area.is_some() {
                found.area = *area;
            }
            let summary = if *done == Some(true) { "Marked comment done" } else { "Changed comment" };
            Ok(EditOutcome { created: Vec::new(), summary: summary.into() })
        }
        EditCommand::RemoveComment { comment } => {
            comment_mut(project, comment)?;
            project.comments.retain(|c| c.id != *comment);
            Ok(EditOutcome { created: Vec::new(), summary: "Removed comment".into() })
        }
        EditCommand::Rename { name } => {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err(EditError::new("project name must not be empty"));
            }
            project.name = trimmed.to_string();
            Ok(EditOutcome {
                created: Vec::new(),
                summary: format!("Renamed project to {trimmed}"),
            })
        }
    }
}

fn apply_add_asset(project: &mut Project, asset: &Asset) -> Result<EditOutcome, EditError> {
    check_asset(asset)?;
    if let Some(existing) = project.assets.iter().find(|a| a.path == asset.path) {
        let id = existing.id.clone();
        let name = existing.name.clone();
        return Ok(EditOutcome {
            created: vec![id],
            summary: format!("Asset {name} already in library"),
        });
    }
    let id = if asset.id.trim().is_empty() {
        project.fresh_id("m")
    } else if id_taken(project, &asset.id) {
        return Err(EditError::new(format!(
            "asset id {:?} is already in use; leave id empty to auto-assign",
            asset.id
        )));
    } else {
        asset.id.clone()
    };
    let mut stored = asset.clone();
    stored.id = id.clone();
    if let Some(t) = &mut stored.transcript {
        t.words.sort_by(|a, b| a.start.total_cmp(&b.start));
    }
    let name = stored.name.clone();
    project.assets.push(stored);
    Ok(EditOutcome { created: vec![id], summary: format!("Added asset {name}") })
}

fn apply_relink_asset(project: &mut Project, asset_id: &str, path: &Path) -> Result<EditOutcome, EditError> {
    if project.assets.iter().any(|a| a.path == path && a.id != asset_id) {
        return Err(EditError::new(format!("{} is already in the project", path.display())));
    }
    let Some(asset) = project.assets.iter_mut().find(|a| a.id == asset_id) else {
        return Err(EditError::new(format!("unknown asset {asset_id:?}")));
    };
    asset.path = path.to_path_buf();
    Ok(EditOutcome { created: Vec::new(), summary: format!("Found {}", asset.name) })
}

fn apply_remove_asset(project: &mut Project, asset_id: &str) -> Result<EditOutcome, EditError> {
    let idx = project
        .assets
        .iter()
        .position(|a| a.id == asset_id)
        .ok_or_else(|| asset_not_found(project, asset_id))?;
    for track in &project.tracks {
        if track.locked && track.clips.iter().any(|c| c.asset_id() == Some(asset_id)) {
            return Err(locked_track_err(track));
        }
    }
    let name = project.assets[idx].name.clone();
    project.assets.remove(idx);
    let gone: BTreeSet<Id> =
        project.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.asset_id() == Some(asset_id)).map(|c| c.id.clone()).collect();
    let removed_clips = gone.len();
    let created = take_out(project, &gone, true);
    let summary = if removed_clips == 0 {
        format!("Removed asset {name}")
    } else if removed_clips == 1 {
        format!("Removed asset {name} and 1 clip")
    } else {
        format!("Removed asset {name} and {removed_clips} clips")
    };
    Ok(EditOutcome { created, summary })
}

fn apply_set_transcript(
    project: &mut Project,
    asset_id: &str,
    transcript: &Transcript,
) -> Result<EditOutcome, EditError> {
    check_transcript(transcript)?;
    let idx = project
        .assets
        .iter()
        .position(|a| a.id == asset_id)
        .ok_or_else(|| asset_not_found(project, asset_id))?;
    let asset = &mut project.assets[idx];
    let mut t = transcript.clone();
    t.words.sort_by(|a, b| a.start.total_cmp(&b.start));
    let count = t.words.len();
    asset.transcript = Some(t);
    Ok(EditOutcome {
        created: Vec::new(),
        summary: format!("Set transcript for {asset_id} ({count} words)"),
    })
}

fn apply_edit_word(
    project: &mut Project,
    asset_id: &str,
    index: usize,
    text: &str,
) -> Result<EditOutcome, EditError> {
    let idx = project
        .assets
        .iter()
        .position(|a| a.id == asset_id)
        .ok_or_else(|| asset_not_found(project, asset_id))?;
    let asset = &mut project.assets[idx];
    let transcript = asset.transcript.as_mut().ok_or_else(|| {
        EditError::new(format!(
            "asset {asset_id:?} has no transcript; run set_transcript or transcribe it first"
        ))
    })?;
    if index >= transcript.words.len() {
        return Err(EditError::new(format!(
            "word index {index} out of range for asset {asset_id:?} (valid indices: 0..{})",
            transcript.words.len()
        )));
    }
    let old = std::mem::replace(&mut transcript.words[index].text, text.trim().to_string());
    let summary = match text.trim() {
        "" => format!("Hid word {old:?} from captions"),
        new => format!("Updated word {index} to {new:?}"),
    };
    Ok(EditOutcome { created: Vec::new(), summary })
}

fn apply_add_clip(
    project: &mut Project,
    asset_id: &str,
    track_id: Option<&str>,
    at: Option<Frame>,
    source_in: f64,
    source_out: Option<f64>,
    fit: Option<Fit>,
) -> Result<EditOutcome, EditError> {
    let asset = project
        .asset(asset_id)
        .ok_or_else(|| asset_not_found(project, asset_id))?
        .clone();
    check_f64("source_in", source_in, 0.0, MAX_SECONDS)?;
    let fps = f64::from(project.canvas.fps);

    let duration = if asset.kind == AssetKind::Image {
        let out = source_out.unwrap_or(source_in + 3.0);
        check_f64("source_out", out, 0.0, MAX_SECONDS)?;
        if out <= source_in {
            return Err(EditError::new(format!(
                "source_out ({out}) must be greater than source_in ({source_in})"
            )));
        }
        ((out - source_in) * fps).round().max(1.0) as Frame
    } else {
        let max_f = max_frames_for_media(&asset, source_in, 1.0, fps)?;
        let out = source_out.unwrap_or(asset.duration);
        check_f64("source_out", out, 0.0, MAX_SECONDS)?;
        if out <= source_in {
            return Err(EditError::new(format!(
                "source_out ({out}) must be greater than source_in ({source_in})"
            )));
        }
        // Lengths get rounded on their way here.
        if out > asset.duration + 0.1 {
            return Err(EditError::new(format!(
                "source_out ({out:.3}s) exceeds asset {:?} duration ({:.3}s)",
                asset.id, asset.duration
            )));
        }
        let clamped_out = out.min(asset.duration);
        let desired = ((clamped_out - source_in) * fps).round() as Frame;
        desired.clamp(1, max_f)
    };
    check_frame("duration", duration)?;

    let want_kind = match asset.kind {
        AssetKind::Audio => TrackKind::Audio,
        AssetKind::Video | AssetKind::Image => TrackKind::Video,
    };
    let mut target_ti = match track_id {
        Some(tid) => find_track_pos(project, tid)?,
        None if want_kind == TrackKind::Video => find_track_pos(project, "v1")?,
        None => usual_track(project, want_kind, "a1"),
    };
    if project.tracks[target_ti].kind != want_kind {
        return Err(EditError::new(format!(
            "cannot place {:?} asset {:?} on {:?} track {:?}",
            asset.kind, asset.id, project.tracks[target_ti].kind, project.tracks[target_ti].id
        )));
    }
    if project.tracks[target_ti].locked {
        return Err(locked_track_err(&project.tracks[target_ti]));
    }

    let track_end = project.tracks[target_ti].clips.last().map_or(0, Clip::end);
    let mut insert_at = at.unwrap_or(track_end);
    check_frame("at", insert_at)?;
    if insert_at.checked_add(duration).is_none_or(|e| e > MAX_FRAMES) {
        return Err(EditError::new("clip would exceed maximum timeline length"));
    }

    let is_v1 = project.tracks[target_ti].id == "v1";
    let clip_id = project.fresh_id("c");
    if is_v1 {
        insert_at = make_room(project, target_ti, insert_at, duration)?;
    } else if has_collision(&project.tracks[target_ti], insert_at, duration, None).is_some() {
        target_ti = free_track(project, want_kind, target_ti, insert_at, duration);
    }

    let clip = Clip {
        id: clip_id.clone(),
        start: insert_at,
        duration,
        content: ClipContent::Media {
            asset: asset.id.clone(),
            source_in,
            speed: 1.0,
            fit: fit.unwrap_or_default(),
        },
        transform: Transform::default(),
        volume: 1.0,
        fade_in: 0,
        fade_out: 0,
        transition: None,
        motion: Motion::default(),
        color: ColorAdjust::default(),
        effects: Vec::new(),
        behind: false,
        duck: 0.0,
        glide: 0,
    };
    project.tracks[target_ti].clips.push(clip);
    project.tracks[target_ti].clips.sort_by_key(|c| c.start);
    let track_name = project.tracks[target_ti].id.clone();
    Ok(EditOutcome {
        created: vec![clip_id],
        summary: format!("Added {} to {track_name}", asset.name),
    })
}

/// Where something new goes unless told otherwise: the track called `id`, else an unlocked one of
/// that kind, else a new one.
fn usual_track(project: &mut Project, kind: TrackKind, id: &str) -> usize {
    let open = |t: &Track| t.kind == kind && !t.locked;
    let found = project.tracks.iter().position(|t| t.id == id && open(t)).or_else(|| project.tracks.iter().position(open));
    found.unwrap_or_else(|| insert_new_track(project, kind, None))
}

/// Opens a gap of `duration` on v1 at `at`, splitting the clip there. Returns where it opened:
/// never past the end, so the story stays gapless.
fn make_room(project: &mut Project, ti: usize, at: Frame, duration: Frame) -> Result<Frame, EditError> {
    let end = project.tracks[ti].clips.last().map_or(0, Clip::end);
    let at = at.min(end);
    if at < end {
        follow::make_way(project, ti, at, duration);
    }
    if let Some(ci) = project.tracks[ti].clips.iter().position(|c| c.start < at && at < c.end()) {
        split_clip_at(project, ti, ci, at)?;
    }
    for c in &mut project.tracks[ti].clips {
        if c.start >= at {
            c.start = c.start.checked_add(duration).ok_or_else(|| EditError::new("timeline overflow"))?;
        }
    }
    Ok(at)
}

fn apply_duplicate_clip(project: &mut Project, clip_id: &str, at: Option<Frame>) -> Result<EditOutcome, EditError> {
    let (mut ti, ci) = find_clip_pos(project, clip_id)?;
    if project.tracks[ti].locked {
        return Err(locked_track_err(&project.tracks[ti]));
    }
    let mut copy = project.tracks[ti].clips[ci].clone();
    let mut at = at.unwrap_or(copy.end());
    check_frame("at", at)?;
    let length = project.duration().max(at);
    if length.checked_add(copy.duration).is_none_or(|e| e > MAX_FRAMES) {
        return Err(EditError::new("clip would exceed maximum timeline length"));
    }
    let kind = project.tracks[ti].kind;
    copy.id = project.fresh_id("c");
    if project.tracks[ti].id == "v1" {
        at = make_room(project, ti, at, copy.duration)?;
    } else if has_collision(&project.tracks[ti], at, copy.duration, None).is_some() {
        ti = free_track(project, kind, ti, at, copy.duration);
    }
    copy.start = at;
    copy.transition = None;
    let created = vec![copy.id.clone()];
    project.tracks[ti].clips.push(copy);
    project.tracks[ti].clips.sort_by_key(|c| c.start);
    drop_dangling_transitions(&mut project.tracks[ti]);
    Ok(EditOutcome { created, summary: format!("Duplicated clip {clip_id} to {} at frame {at}", project.tracks[ti].id) })
}

fn apply_detach_audio(project: &mut Project, clip_id: &str) -> Result<EditOutcome, EditError> {
    let (ti, ci) = find_clip_pos(project, clip_id)?;
    if project.tracks[ti].locked {
        return Err(locked_track_err(&project.tracks[ti]));
    }
    let clip = &project.tracks[ti].clips[ci];
    let heard = clip.asset_id().and_then(|id| project.asset(id)).is_some_and(|a| a.kind == AssetKind::Video && a.has_audio);
    if project.tracks[ti].kind != TrackKind::Video || !heard {
        return Err(EditError::new(format!("clip {clip_id:?} is not a video with sound")));
    }
    if clip.volume <= 0.0 {
        return Err(EditError::new(format!("clip {clip_id:?} is silent; its sound may already be on an audio track")));
    }
    let mut sound = clip.clone();
    sound.id = project.fresh_id("c");
    sound.transform = Transform::default();
    sound.transition = None;
    sound.motion = Motion::default();
    sound.color = ColorAdjust::default();
    sound.effects.clear();
    sound.behind = false;
    // Audio tracks play at the music's level; this should sound as it did.
    let level = project.style.music_volume;
    if level > 0.01 {
        sound.volume = (sound.volume / level).min(4.0);
    }
    let free = project.tracks.iter().position(|t| {
        t.kind == TrackKind::Audio && !t.locked && !t.muted && has_collision(t, sound.start, sound.duration, None).is_none()
    });
    let to = match free {
        Some(i) => i,
        None => insert_new_track(project, TrackKind::Audio, None),
    };
    let created = vec![sound.id.clone()];
    project.tracks[to].clips.push(sound);
    project.tracks[to].clips.sort_by_key(|c| c.start);
    let track = project.tracks[to].id.clone();
    let (ti, ci) = find_clip_pos(project, clip_id)?;
    project.tracks[ti].clips[ci].volume = 0.0;
    Ok(EditOutcome { created, summary: format!("Moved the sound of {clip_id} to {track}") })
}

fn apply_add_text(
    project: &mut Project,
    text: &str,
    at: Frame,
    duration: Frame,
    track_id: Option<&str>,
    style: Option<&TextStyle>,
) -> Result<EditOutcome, EditError> {
    if text.trim().is_empty() {
        return Err(EditError::new("text must not be empty"));
    }
    check_frame("at", at)?;
    check_frame("duration", duration)?;
    if duration < 1 {
        return Err(EditError::new("duration must be at least 1 frame"));
    }
    if at.checked_add(duration).is_none_or(|e| e > MAX_FRAMES) {
        return Err(EditError::new("text clip would exceed maximum timeline length"));
    }
    let resolved_style = match style {
        Some(s) => {
            check_text_style("style", s)?;
            s.clone()
        }
        None => project.style.title.clone(),
    };

    let mut target_ti = match track_id {
        Some(tid) => find_track_pos(project, tid)?,
        None => usual_track(project, TrackKind::Text, "t1"),
    };
    if project.tracks[target_ti].kind != TrackKind::Text {
        return Err(EditError::new(format!(
            "cannot place text on {:?} track {:?}; choose a text track",
            project.tracks[target_ti].kind, project.tracks[target_ti].id
        )));
    }
    if project.tracks[target_ti].locked {
        return Err(locked_track_err(&project.tracks[target_ti]));
    }
    if has_collision(&project.tracks[target_ti], at, duration, None).is_some() {
        target_ti = free_track(project, TrackKind::Text, target_ti, at, duration);
    }

    let clip_id = project.fresh_id("c");
    project.tracks[target_ti].clips.push(Clip {
        id: clip_id.clone(),
        start: at,
        duration,
        content: ClipContent::Text { text: text.to_string(), style: resolved_style },
        transform: Transform::default(),
        volume: 1.0,
        fade_in: 0,
        fade_out: 0,
        transition: None,
        motion: Motion::default(),
        color: ColorAdjust::default(),
        effects: Vec::new(),
        behind: false,
        duck: 0.0,
        glide: 0,
    });
    project.tracks[target_ti].clips.sort_by_key(|c| c.start);
    let tid = project.tracks[target_ti].id.clone();
    Ok(EditOutcome {
        created: vec![clip_id],
        summary: format!("Added title {:?} on {tid}", text.trim()),
    })
}

fn apply_split(
    project: &mut Project,
    at: Frame,
    clip_id: Option<&str>,
) -> Result<EditOutcome, EditError> {
    check_frame("at", at)?;
    if let Some(id) = clip_id {
        let (ti, ci) = find_clip_pos(project, id)?;
        if project.tracks[ti].locked {
            return Err(locked_track_err(&project.tracks[ti]));
        }
        let right_id = split_clip_at(project, ti, ci, at)?;
        return Ok(EditOutcome {
            created: vec![right_id],
            summary: format!("Split clip {id} at frame {at}"),
        });
    }

    let mut targets = Vec::new();
    let mut locked_hit: Option<usize> = None;
    for (ti, track) in project.tracks.iter().enumerate() {
        if let Some(ci) = track.clips.iter().position(|c| c.start < at && at < c.end()) {
            if track.locked {
                if locked_hit.is_none() {
                    locked_hit = Some(ti);
                }
            } else {
                targets.push((ti, ci));
            }
        }
    }
    if targets.is_empty() {
        if let Some(ti) = locked_hit {
            return Err(locked_track_err(&project.tracks[ti]));
        }
        return Err(EditError::new(format!(
            "no clip strictly spans frame {at} to split"
        )));
    }
    let mut created = Vec::with_capacity(targets.len());
    for (ti, ci) in targets {
        created.push(split_clip_at(project, ti, ci, at)?);
    }
    let n = created.len();
    Ok(EditOutcome {
        created,
        summary: if n == 1 {
            format!("Split 1 clip at frame {at}")
        } else {
            format!("Split {n} clips at frame {at}")
        },
    })
}

/// Takes clips off the timeline. With `ripple`, the gaps they leave on v1 close, and text and
/// overlays move up with the story. Returns the ids of clips this made.
fn take_out(project: &mut Project, clips: &BTreeSet<Id>, ripple: bool) -> Vec<Id> {
    let mut gaps = Vec::new();
    for track in &mut project.tracks {
        let story = track.id == "v1";
        let before = track.clips.len();
        track.clips.retain(|c| {
            let goes = clips.contains(&c.id);
            if goes && story {
                gaps.push((c.start, c.end()));
            }
            !goes
        });
        // On v1 only once its gaps are closed: what follows may meet a new neighbour there.
        if track.clips.len() != before && !(story && ripple) {
            drop_dangling_transitions(track);
        }
    }
    let story = project.tracks.iter().position(|t| t.id == "v1").filter(|_| ripple && !gaps.is_empty());
    let Some(story) = story else { return Vec::new() };
    let mut affected = follow::followers(project, story);
    affected.push(story);
    cuts::cut_timeline_ranges(project, &gaps, &affected).created
}

fn apply_delete_clips(
    project: &mut Project,
    clips: &[Id],
    ripple: bool,
) -> Result<EditOutcome, EditError> {
    if clips.is_empty() {
        return Err(EditError::new("delete_clips requires at least one clip id"));
    }
    let mut unique = BTreeSet::new();
    for id in clips {
        let (ti, _) = find_clip_pos(project, id)?;
        if project.tracks[ti].locked {
            return Err(locked_track_err(&project.tracks[ti]));
        }
        unique.insert(id.clone());
    }

    let created = take_out(project, &unique, ripple);
    let n = unique.len();
    Ok(EditOutcome {
        created,
        summary: format!(
            "Deleted {n} {}{}",
            if n == 1 { "clip" } else { "clips" },
            if ripple { " (rippled)" } else { "" }
        ),
    })
}

fn apply_trim(
    project: &mut Project,
    clip_id: &str,
    start: Option<Frame>,
    end: Option<Frame>,
    ripple: bool,
) -> Result<EditOutcome, EditError> {
    if start.is_none() && end.is_none() {
        return Err(EditError::new("trim requires start and/or end frame"));
    }
    if let Some(s) = start {
        // Before the beginning is only meaningful for getting back what was cut off a head.
        check_frame("start", if ripple { s.saturating_abs() } else { s })?;
    }
    if let Some(e) = end {
        check_frame("end", e)?;
    }
    let (ti, ci) = find_clip_pos(project, clip_id)?;
    if project.tracks[ti].locked {
        return Err(locked_track_err(&project.tracks[ti]));
    }
    let is_v1 = project.tracks[ti].id == "v1";
    let fps = f64::from(project.canvas.fps);

    let orig_start = project.tracks[ti].clips[ci].start;
    let orig_end = project.tracks[ti].clips[ci].end();
    let prev_end = if ci > 0 { Some(project.tracks[ti].clips[ci - 1].end()) } else { None };
    let next_start = project.tracks[ti].clips.get(ci + 1).map(|c| c.start);

    let mut new_start = start.unwrap_or(orig_start);
    let mut new_end = end.unwrap_or(orig_end);

    // On v1 a rippling head can go back over footage cut from it: the rest moves right.
    let extends_head = ripple && is_v1 && new_start < orig_start;
    if !extends_head {
        new_start = new_start.max(0);
    }
    // Clamp to neighbours.
    if let Some(pe) = prev_end.filter(|_| !extends_head) {
        new_start = new_start.max(pe);
    }
    if !ripple
        && let Some(ns) = next_start
    {
        new_end = new_end.min(ns);
    }

    // Clamp to media source bounds.
    let new_source_in = match &project.tracks[ti].clips[ci].content {
        ClipContent::Media { asset: asset_id, source_in, speed, .. } => {
            let asset = project
                .asset(asset_id)
                .ok_or_else(|| asset_not_found(project, asset_id))?;
            let speed_f64 = f64::from(*speed);
            if asset.kind == AssetKind::Image {
                // A picture has no beginning to run out of.
                Some((source_in + ((new_start - orig_start) as f64 / fps) * speed_f64).max(0.0))
            } else {
                let max_left = ((source_in / speed_f64) * fps).floor() as Frame;
                new_start = new_start.max(orig_start - max_left);
                if !extends_head {
                    new_start = new_start.max(0);
                }
                let mut adj_in = source_in + ((new_start - orig_start) as f64 / fps) * speed_f64;
                if adj_in < 0.0 && adj_in > -EPS {
                    adj_in = 0.0;
                }
                while adj_in < 0.0 && new_start < new_end {
                    new_start += 1;
                    adj_in = source_in + ((new_start - orig_start) as f64 / fps) * speed_f64;
                }
                let adj_in = adj_in.max(0.0);
                let max_dur =
                    (((asset.duration - adj_in).max(0.0) * fps) / speed_f64 + 1e-9).floor() as Frame;
                if max_dur < 1 {
                    return Err(EditError::new(format!(
                        "cannot trim clip {clip_id:?}: remaining source duration is shorter than 1 frame"
                    )));
                }
                new_end = new_end.min(new_start + max_dur);
                Some(adj_in)
            }
        }
        ClipContent::Text { .. } => None,
    };

    if new_end <= new_start {
        return Err(EditError::new(format!(
            "trim leaves clip {clip_id:?} empty ([{new_start}, {new_end})); duration must be >= 1 frame"
        )));
    }
    let new_dur = new_end - new_start;
    if new_start.checked_add(new_dur).is_none_or(|e| e > MAX_FRAMES) {
        return Err(EditError::new("trimmed clip would exceed maximum timeline length"));
    }

    let clip = &mut project.tracks[ti].clips[ci];
    clip.start = new_start;
    clip.duration = new_dur;
    if let (ClipContent::Media { source_in, .. }, Some(nsi)) = (&mut clip.content, new_source_in) {
        *source_in = nsi;
    }
    clamp_fades(clip);

    let mut created = Vec::new();
    if ripple {
        let tail_delta = new_end - orig_end;
        // Shift later clips on this track by the tail delta.
        if tail_delta != 0 {
            for c in &mut project.tracks[ti].clips[ci + 1..] {
                c.start = (c.start + tail_delta).max(0);
            }
        }
        // If head trimmed on v1 with ripple, close the head gap too so v1 stays gapless.
        let head_delta = new_start - orig_start;
        if is_v1 && head_delta != 0 {
            for c in &mut project.tracks[ti].clips[ci..] {
                c.start = (c.start - head_delta).max(0);
            }
        }
        // Text and overlays go along: first with the head, then with the tail where that leaves it.
        if is_v1 {
            let others = follow::followers(project, ti);
            let still_there = new_start < orig_end && new_end > orig_start;
            let (head, tail) = if still_there { (head_delta, tail_delta) } else { (0, new_dur - (orig_end - orig_start)) };
            let end = orig_end - head;
            for (from, longer) in [(orig_start, -head), (end.min(end + tail), tail)] {
                if longer < 0 {
                    created.extend(cuts::cut_timeline_ranges(project, &[(from, from - longer)], &others).created);
                } else if longer > 0 {
                    follow::make_way(project, ti, from, longer);
                }
            }
        }
    }

    drop_dangling_transitions(&mut project.tracks[ti]);
    Ok(EditOutcome {
        created,
        summary: format!("Trimmed clip {clip_id} to [{}, {})", project.tracks[ti].clips[ci].start, project.tracks[ti].clips[ci].end()),
    })
}

/// Where each clip of a track begins, and last where the track ends.
fn starts(track: &Track) -> Vec<(Id, Frame)> {
    let end = track.clips.last().map_or(0, Clip::end);
    track.clips.iter().map(|c| (c.id.clone(), c.start)).chain([(Id::new(), end)]).collect()
}

/// Brings text and overlays along after the story changed from `before`. `gone` is the clip that
/// left it, and where that begins now.
fn follow_story(project: &mut Project, story: usize, before: &[(Id, Frame)], gone: Option<(&str, Frame)>) {
    let now = starts(&project.tracks[story]);
    let mut moves: Vec<(Frame, Frame)> = before
        .iter()
        .filter_map(|(id, from)| {
            let to = match gone {
                Some((left, to)) if left == id => to,
                _ => now.iter().find(|n| n.0 == *id)?.1,
            };
            Some((*from, to))
        })
        .collect();
    follow::reorder(project, story, &mut moves);
}

/// A track of `kind` other than v1 with nothing at `[at, at + duration)`: an unlocked one, or new.
/// It is on the same side of the main video as `meant`, the track that is taken there: that video
/// would hide what goes under it, and a backdrop over it would hide the person.
fn free_track(project: &mut Project, kind: TrackKind, meant: usize, at: Frame, duration: Frame) -> usize {
    let main = project.main_track().filter(|_| kind == TrackKind::Video).unwrap_or(0);
    let below = meant < main;
    let free = project
        .tracks
        .iter()
        .enumerate()
        .position(|(i, t)| (i < main) == below && t.kind == kind && !t.locked && t.id != "v1" && has_collision(t, at, duration, None).is_none());
    free.unwrap_or_else(|| {
        let new = insert_new_track(project, kind, None);
        if below { put_below(project, new) } else { new }
    })
}

/// Moves a video track right under the main video, and says where that is.
fn put_below(project: &mut Project, ti: usize) -> usize {
    let Some(main) = project.main_track() else { return ti };
    let track = project.tracks.remove(ti);
    project.tracks.insert(main, track);
    main
}

fn apply_move_clip(
    project: &mut Project,
    clip_id: &str,
    start: Frame,
    dest_track_id: Option<&str>,
) -> Result<EditOutcome, EditError> {
    check_frame("start", start)?;
    let (src_ti, src_ci) = find_clip_pos(project, clip_id)?;
    if project.tracks[src_ti].locked {
        return Err(locked_track_err(&project.tracks[src_ti]));
    }
    let dst_ti = match dest_track_id {
        Some(tid) => find_track_pos(project, tid)?,
        None => src_ti,
    };
    if project.tracks[dst_ti].kind != project.tracks[src_ti].kind {
        return Err(EditError::new(format!(
            "cannot move clip {clip_id:?} from {:?} track {:?} to {:?} track {:?}",
            project.tracks[src_ti].kind,
            project.tracks[src_ti].id,
            project.tracks[dst_ti].kind,
            project.tracks[dst_ti].id
        )));
    }
    if project.tracks[dst_ti].locked {
        return Err(locked_track_err(&project.tracks[dst_ti]));
    }

    let dur = project.tracks[src_ti].clips[src_ci].duration;
    let src_is_v1 = project.tracks[src_ti].id == "v1";
    let dst_is_v1 = project.tracks[dst_ti].id == "v1";

    if start.checked_add(dur).is_none_or(|e| e > MAX_FRAMES) {
        return Err(EditError::new("moving clip there would exceed maximum timeline length"));
    }

    // Moving onto a non-v1 track: reject collisions before mutating.
    if !dst_is_v1 {
        let ignore = if src_ti == dst_ti { Some(clip_id) } else { None };
        if let Some(hit) = has_collision(&project.tracks[dst_ti], start, dur, ignore) {
            return Err(EditError::new(format!(
                "moving clip {clip_id:?} to [{start}, {}) collides with clip {:?} [{}, {}) on track {:?}",
                start + dur,
                hit.id,
                hit.start,
                hit.end(),
                project.tracks[dst_ti].id
            )));
        }
    }

    let story = project.tracks.iter().position(|t| t.id == "v1").filter(|_| src_is_v1 || dst_is_v1);
    let mut before: Vec<(Id, Frame)> = story.map_or(Vec::new(), |i| starts(&project.tracks[i]));
    let mut moved = project.tracks[src_ti].clips.remove(src_ci);
    if src_is_v1 && !dst_is_v1 {
        pack_gapless(&mut project.tracks[src_ti]);
        drop_dangling_transitions(&mut project.tracks[src_ti]);
    } else if !src_is_v1 && src_ti != dst_ti {
        drop_dangling_transitions(&mut project.tracks[src_ti]);
    }

    let mut dst_ti = dst_ti;
    if dst_is_v1 {
        moved.behind = false;
        // Pack existing v1 clips first so midpoint comparisons reflect the closed gap.
        pack_gapless(&mut project.tracks[dst_ti]);
        let insert_idx = project.tracks[dst_ti]
            .clips
            .iter()
            .position(|c| c.start + c.duration / 2 >= start)
            .unwrap_or(project.tracks[dst_ti].clips.len());
        if !src_is_v1 && insert_idx == project.tracks[dst_ti].clips.len() {
            // Adding to the end moves nothing, not even what is shown after it.
            before.pop();
        }
        project.tracks[dst_ti].clips.insert(insert_idx, moved);
        pack_gapless(&mut project.tracks[dst_ti]);
        drop_dangling_transitions(&mut project.tracks[dst_ti]);
        follow_story(project, dst_ti, &before, None);
    } else {
        moved.start = start;
        if let Some(story) = story {
            // The story closed up behind it, which may have brought something here meanwhile.
            follow_story(project, story, &before, Some((clip_id, start)));
            if has_collision(&project.tracks[dst_ti], start, dur, None).is_some() {
                dst_ti = free_track(project, project.tracks[dst_ti].kind, dst_ti, start, dur);
            }
        }
        project.tracks[dst_ti].clips.push(moved);
        project.tracks[dst_ti].clips.sort_by_key(|c| c.start);
        drop_dangling_transitions(&mut project.tracks[dst_ti]);
    }

    let dst_id = project.tracks[dst_ti].id.clone();
    Ok(EditOutcome {
        created: Vec::new(),
        summary: format!("Moved clip {clip_id} to {dst_id} at frame {start}"),
    })
}

fn apply_set_speed(project: &mut Project, clip_id: &str, speed: f32) -> Result<EditOutcome, EditError> {
    check_f32("speed", speed, 0.1, 8.0)?;
    let (ti, ci) = find_clip_pos(project, clip_id)?;
    if project.tracks[ti].locked {
        return Err(locked_track_err(&project.tracks[ti]));
    }
    let fps = f64::from(project.canvas.fps);
    let is_v1 = project.tracks[ti].id == "v1";
    let (asset_id, source_in, old_speed) = match &project.tracks[ti].clips[ci].content {
        ClipContent::Media { asset, source_in, speed, .. } => (asset.clone(), *source_in, *speed),
        ClipContent::Text { .. } => {
            return Err(EditError::new(format!("cannot change speed of text clip {clip_id:?}")));
        }
    };
    let asset = project
        .asset(&asset_id)
        .ok_or_else(|| asset_not_found(project, &asset_id))?
        .clone();

    let old_dur = project.tracks[ti].clips[ci].duration;
    let source_span = (old_dur as f64 / fps) * f64::from(old_speed);
    let max_dur = max_frames_for_media(&asset, source_in, speed, fps)?;
    let new_dur = ((source_span * fps) / f64::from(speed)).round().max(1.0) as Frame;
    let new_dur = new_dur.clamp(1, max_dur);

    let clip_start = project.tracks[ti].clips[ci].start;
    if clip_start.checked_add(new_dur).is_none_or(|e| e > MAX_FRAMES) {
        return Err(EditError::new("new clip duration would exceed maximum timeline length"));
    }
    if !is_v1
        && new_dur > old_dur
        && let Some(next) = project.tracks[ti].clips.get(ci + 1)
        && clip_start + new_dur > next.start
    {
        return Err(EditError::new(format!(
            "slowing clip {clip_id:?} to {speed}x (duration {new_dur}) collides with clip {:?} at frame {}; move or trim it first",
            next.id, next.start
        )));
    }

    let delta = new_dur - old_dur;
    let clip = &mut project.tracks[ti].clips[ci];
    if let ClipContent::Media { speed: s, .. } = &mut clip.content {
        *s = speed;
    }
    clip.duration = new_dur;
    clamp_fades(clip);
    if is_v1 && delta != 0 {
        for c in &mut project.tracks[ti].clips[ci + 1..] {
            c.start = (c.start + delta).max(0);
        }
        follow::stretch(project, ti, clip_start, old_dur, new_dur);
    }
    drop_dangling_transitions(&mut project.tracks[ti]);
    Ok(EditOutcome {
        created: Vec::new(),
        summary: format!("Set clip {clip_id} speed to {speed}x"),
    })
}

#[allow(clippy::too_many_arguments)]
fn apply_update_clip(
    project: &mut Project,
    clip_id: &str,
    volume: Option<f32>,
    fade_in: Option<Frame>,
    fade_out: Option<Frame>,
    transform: Option<Transform>,
    fit: Option<Fit>,
    motion: Option<Motion>,
    color: Option<ColorAdjust>,
    text: Option<&str>,
    style: Option<&TextStyle>,
    behind: Option<bool>,
    duck: Option<f32>,
    glide: Option<Frame>,
) -> Result<EditOutcome, EditError> {
    let (ti, ci) = find_clip_pos(project, clip_id)?;
    if project.tracks[ti].locked {
        return Err(locked_track_err(&project.tracks[ti]));
    }
    if let Some(v) = volume {
        check_f32("volume", v, 0.0, 4.0)?;
    }
    if let Some(fi) = fade_in {
        check_frame("fade_in", fi)?;
    }
    if let Some(fo) = fade_out {
        check_frame("fade_out", fo)?;
    }
    if let Some(t) = &transform {
        check_transform(t)?;
    }
    if let Some(c) = &color {
        check_color_adjust(c)?;
    }
    let is_text = matches!(project.tracks[ti].clips[ci].content, ClipContent::Text { .. });
    if fit.is_some() && is_text {
        return Err(EditError::new(format!("fit does not apply to text clip {clip_id:?}")));
    }
    if text.is_some() && !is_text {
        return Err(EditError::new(format!("text does not apply to media clip {clip_id:?}")));
    }
    if let Some(tx) = text
        && tx.trim().is_empty()
    {
        return Err(EditError::new("text must not be empty"));
    }
    if style.is_some() && !is_text {
        return Err(EditError::new(format!("style does not apply to media clip {clip_id:?}")));
    }
    if let Some(s) = style {
        check_text_style("style", s)?;
    }
    if let Some(d) = duck {
        check_f32("duck", d, 0.0, 60.0)?;
        if is_text && d > 0.0 {
            return Err(EditError::new(format!("duck is for sound, and {clip_id:?} is text")));
        }
    }
    if let Some(g) = glide {
        check_frame("glide", g)?;
    }
    if behind == Some(true) {
        let main = project.main_track();
        if project.tracks[ti].kind == TrackKind::Audio || main == Some(ti) {
            return Err(EditError::new(format!(
                "only text, and pictures or videos above the main video track, can go behind the person; {clip_id:?} is neither"
            )));
        }
    }

    let clip = &mut project.tracks[ti].clips[ci];
    if let Some(b) = behind {
        clip.behind = b;
    }
    if let Some(d) = duck {
        clip.duck = d;
    }
    if let Some(g) = glide {
        clip.glide = g;
    }
    if let Some(v) = volume {
        clip.volume = v;
    }
    if let Some(fi) = fade_in {
        clip.fade_in = fi.clamp(0, clip.duration);
    }
    if let Some(fo) = fade_out {
        clip.fade_out = fo.clamp(0, clip.duration);
    }
    if let Some(t) = transform {
        clip.transform = t;
    }
    if let Some(m) = motion {
        clip.motion = m;
    }
    if let Some(c) = color {
        clip.color = c;
    }
    match &mut clip.content {
        ClipContent::Media { fit: f, .. } => {
            if let Some(new_fit) = fit {
                *f = new_fit;
            }
        }
        ClipContent::Text { text: tx, style: st } => {
            if let Some(new_text) = text {
                *tx = new_text.to_string();
            }
            if let Some(new_style) = style {
                *st = new_style.clone();
            }
        }
    }
    Ok(EditOutcome { created: Vec::new(), summary: format!("Updated clip {clip_id}") })
}

fn apply_set_effects(project: &mut Project, clip_id: &str, effects: &[Effect]) -> Result<EditOutcome, EditError> {
    let (ti, ci) = find_clip_pos(project, clip_id)?;
    if project.tracks[ti].locked {
        return Err(locked_track_err(&project.tracks[ti]));
    }
    if project.tracks[ti].kind != TrackKind::Video {
        return Err(EditError::new(format!("effects need a video or picture clip, and {clip_id:?} isn't one")));
    }
    if effects.len() > MAX_EFFECTS {
        return Err(EditError::new(format!("at most {MAX_EFFECTS} effects per clip, got {}", effects.len())));
    }
    for e in effects {
        check_f32("effect.amount", e.amount, 0.0, 1.0)?;
    }
    project.tracks[ti].clips[ci].effects = effects.to_vec();
    let names: Vec<String> = effects.iter().map(|e| format!("{:?}", e.kind)).collect();
    let summary = if names.is_empty() {
        format!("Removed effects from {clip_id}")
    } else {
        format!("Set {} on {clip_id}", names.join(" + "))
    };
    Ok(EditOutcome { created: Vec::new(), summary })
}

fn apply_set_transition(
    project: &mut Project,
    clip_id: &str,
    transition: Option<Transition>,
) -> Result<EditOutcome, EditError> {
    let (ti, ci) = find_clip_pos(project, clip_id)?;
    if project.tracks[ti].locked {
        return Err(locked_track_err(&project.tracks[ti]));
    }
    if let Some(tr) = transition {
        check_transition(tr)?;
        let has_prev = ci > 0 && project.tracks[ti].clips[ci - 1].end() == project.tracks[ti].clips[ci].start;
        if !has_prev && !is_solo_transition(tr.kind) {
            return Err(EditError::new(format!(
                "transition {:?} needs a clip immediately before {clip_id:?}; use dip_to_black, flash, or zoom instead",
                tr.kind
            )));
        }
    }
    project.tracks[ti].clips[ci].transition = transition;
    let summary = match transition {
        Some(tr) => format!("Set {:?} transition ({}f) on {clip_id}", tr.kind, tr.frames),
        None => format!("Removed transition on {clip_id}"),
    };
    Ok(EditOutcome { created: Vec::new(), summary })
}

fn apply_set_all_transitions(
    project: &mut Project,
    transition: Option<Transition>,
) -> Result<EditOutcome, EditError> {
    if let Some(tr) = transition {
        check_transition(tr)?;
    }
    let v1_idx = project
        .tracks
        .iter()
        .position(|t| t.id == "v1")
        .ok_or_else(|| EditError::new("project has no main video track 'v1'"))?;
    if project.tracks[v1_idx].locked {
        return Err(locked_track_err(&project.tracks[v1_idx]));
    }
    let clips = &mut project.tracks[v1_idx].clips;
    let mut count = 0usize;
    for i in 0..clips.len() {
        let has_prev = i > 0 && clips[i - 1].end() == clips[i].start;
        if let Some(tr) = transition {
            if has_prev {
                clips[i].transition = Some(tr);
                count += 1;
            } else {
                clips[i].transition = None;
            }
        } else {
            clips[i].transition = None;
        }
    }
    let summary = match transition {
        Some(tr) => format!("Set {:?} transition on {count} cuts", tr.kind),
        None => "Cleared all transitions on v1".into(),
    };
    Ok(EditOutcome { created: Vec::new(), summary })
}

fn apply_remove_track(project: &mut Project, track_id: &str) -> Result<EditOutcome, EditError> {
    let ti = find_track_pos(project, track_id)?;
    if project.tracks[ti].locked {
        return Err(locked_track_err(&project.tracks[ti]));
    }
    if track_id == "v1" {
        return Err(EditError::new("cannot remove main storyline track 'v1'"));
    }
    if !project.tracks[ti].clips.is_empty() {
        return Err(EditError::new(format!(
            "track {track_id:?} is not empty ({} clips); delete or move its clips first",
            project.tracks[ti].clips.len()
        )));
    }
    let kind = project.tracks[ti].kind;
    let same_kind = project.tracks.iter().filter(|t| t.kind == kind).count();
    if same_kind <= 1 {
        return Err(EditError::new(format!(
            "cannot remove {track_id:?}: it is the last {:?} track",
            kind
        )));
    }
    project.tracks.remove(ti);
    Ok(EditOutcome { created: Vec::new(), summary: format!("Removed track {track_id}") })
}

fn apply_update_track(
    project: &mut Project,
    track_id: &str,
    muted: Option<bool>,
    hidden: Option<bool>,
    locked: Option<bool>,
    name: Option<&str>,
) -> Result<EditOutcome, EditError> {
    let ti = find_track_pos(project, track_id)?;
    if let Some(n) = name
        && n.trim().is_empty()
    {
        return Err(EditError::new("track name must not be empty"));
    }
    let track = &mut project.tracks[ti];
    if let Some(m) = muted {
        track.muted = m;
    }
    if let Some(h) = hidden {
        track.hidden = h;
    }
    if let Some(l) = locked {
        track.locked = l;
    }
    if let Some(n) = name {
        track.name = n.trim().to_string();
    }
    Ok(EditOutcome { created: Vec::new(), summary: format!("Updated track {track_id}") })
}

fn apply_set_canvas(
    project: &mut Project,
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<u32>,
    background: Option<Rgba>,
) -> Result<EditOutcome, EditError> {
    if let Some(w) = width
        && !(16..=8192).contains(&w)
    {
        return Err(EditError::new(format!("canvas.width must be in 16..=8192, got {w}")));
    }
    if let Some(h) = height
        && !(16..=8192).contains(&h)
    {
        return Err(EditError::new(format!("canvas.height must be in 16..=8192, got {h}")));
    }
    if let Some(f) = fps
        && !(1..=240).contains(&f)
    {
        return Err(EditError::new(format!("canvas.fps must be in 1..=240, got {f}")));
    }
    if let Some(bg) = background {
        check_rgba("canvas.background", bg)?;
    }

    let old_fps = project.canvas.fps;
    let new_fps = fps.unwrap_or(old_fps);
    if new_fps != old_fps {
        let scale = |f: Frame| -> Frame {
            ((f as f64 * f64::from(new_fps)) / f64::from(old_fps)).round() as Frame
        };
        let new_fps_f = f64::from(new_fps);
        // Validate every clip can fit at least 1 frame at the new fps before mutating.
        for track in &project.tracks {
            for clip in &track.clips {
                if let ClipContent::Media { asset: a, source_in, speed, .. } = &clip.content
                    && let Some(asset) = project.asset(a)
                {
                    max_frames_for_media(asset, *source_in, *speed, new_fps_f)?;
                }
            }
        }
        let lengths: Vec<(Id, f64)> =
            project.assets.iter().filter(|a| a.kind != AssetKind::Image).map(|a| (a.id.clone(), a.duration)).collect();
        for comment in &mut project.comments {
            comment.at = scale(comment.at);
        }
        for track in &mut project.tracks {
            let (mut prev_end, mut old_prev_end) = (0, 0);
            for clip in &mut track.clips {
                // What touched still does, however the lengths were rounded.
                let touched = clip.start == old_prev_end;
                let mut new_start = if touched { prev_end } else { scale(clip.start).max(prev_end) };
                let new_end = scale(clip.end());
                old_prev_end = clip.end();
                let mut new_dur = (new_end - new_start).max(1);
                if let ClipContent::Media { asset: a, source_in, speed, .. } = &clip.content
                    && let Some((_, length)) = lengths.iter().find(|x| x.0 == *a)
                {
                    let max_dur =
                        (((length - *source_in).max(0.0) * new_fps_f) / f64::from(*speed) + 1e-9).floor() as Frame;
                    new_dur = new_dur.clamp(1, max_dur.max(1));
                }
                if new_start.checked_add(new_dur).is_none_or(|e| e > MAX_FRAMES) {
                    new_start = MAX_FRAMES - new_dur;
                }
                clip.start = new_start;
                clip.duration = new_dur;
                clip.fade_in = scale(clip.fade_in).clamp(0, new_dur);
                clip.fade_out = scale(clip.fade_out).clamp(0, new_dur);
                clip.glide = scale(clip.glide);
                if let Some(tr) = &mut clip.transition {
                    tr.frames = scale(tr.frames).clamp(1, MAX_TRANSITION_FRAMES);
                }
                prev_end = clip.end();
            }
            drop_dangling_transitions(track);
        }
        project.canvas.fps = new_fps;
    }

    let before = project.canvas;
    project.canvas.width = width.unwrap_or(before.width);
    project.canvas.height = height.unwrap_or(before.height);
    let canvas = project.canvas;
    if (before.width, before.height) != (canvas.width, canvas.height) {
        for clip in project.tracks.iter_mut().flat_map(|t| &mut t.clips) {
            clip.transform = clip.transform.on_canvas(&before, &canvas);
        }
    }
    if let Some(bg) = background {
        project.canvas.background = bg;
    }
    Ok(EditOutcome {
        created: Vec::new(),
        summary: format!(
            "Set canvas to {}x{} @ {} fps",
            project.canvas.width, project.canvas.height, project.canvas.fps
        ),
    })
}
