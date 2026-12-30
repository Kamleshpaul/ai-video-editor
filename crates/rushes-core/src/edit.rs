//! Every change that can be made to a project. The JSON form is what agents send, so it is
//! forgiving: optional fields default sensibly and errors say how to fix the call.
use crate::model::*;
use crate::style::{ColorAdjust, StylePack, TextStyle};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum EditCommand {
    /// Adds a probed file to the library. `asset.id` may be empty: a fresh one is assigned and
    /// returned. Adding the same path twice returns the existing asset.
    AddAsset { asset: Asset },
    /// Removes the asset and every clip that uses it.
    RemoveAsset { asset: Id },
    SetTranscript { asset: Id, transcript: Transcript },
    /// Fix a misheard word. Empty text removes it from captions (the footage stays).
    EditWord { asset: Id, index: usize, text: String },

    /// Places media. `track` defaults to v1 for video/images and a1 for audio. `at` defaults to
    /// the end of that track. On v1, inserting at a point inside or between clips pushes later
    /// clips right (splitting a clip under `at`); on other tracks it must not collide, else a
    /// free track of that kind is used or created. `source_out` defaults to the end of the
    /// source (3 s for images).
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
    /// `ripple` closes the gap. Rippling on v1 also shifts text/overlay clips after the gap by
    /// the same amount, so titles stay on their moments; music (audio tracks) never shifts.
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
    MoveClip {
        clip: Id,
        start: Frame,
        #[serde(default)]
        track: Option<Id>,
    },
    /// Keeps the source span, so duration changes; later clips on v1 ripple. 0.1..=8.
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
    },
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

    AddTrack { kind: TrackKind, #[serde(default)] name: Option<String> },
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
    AddReference { #[serde(default)] path: Option<PathBuf>, #[serde(default)] note: String },
    RemoveReference { reference: Id },
    Rename { name: String },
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
    let _ = (project, command);
    todo!("core agent")
}
