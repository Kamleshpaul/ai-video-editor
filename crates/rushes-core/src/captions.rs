//! Captions: transcript words mapped through the timeline into on-screen cues.
use crate::model::{Frame, Id, Project};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CaptionWord {
    pub text: String,
    /// Timeline frames.
    pub start: Frame,
    pub end: Frame,
    /// Where this word lives, for editing: asset id and index in its transcript.
    pub asset: Id,
    pub index: usize,
    pub clip: Id,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CaptionCue {
    pub start: Frame,
    pub end: Frame,
    pub words: Vec<CaptionWord>,
}

/// Every spoken word audible on the timeline, in timeline order: walks unmuted video tracks' and
/// audio tracks' media clips whose asset has a transcript, maps source times through
/// `source_in`/`speed`, keeps a word when its midpoint is inside the clip, clamps to clip edges.
pub fn timeline_words(project: &Project) -> Vec<CaptionWord> {
    let _ = project;
    todo!("core agent")
}

/// Groups words into cues by `style.caption.max_words`, breaking on pauses over 0.6 s, after
/// sentence punctuation, and between clips of different assets. A cue lasts until the next cue
/// starts or 0.4 s after its last word, whichever is first; cues never overlap. Empty when
/// captions are off.
pub fn caption_cues(project: &Project) -> Vec<CaptionCue> {
    let _ = project;
    todo!("core agent")
}

/// SubRip text of [`caption_cues`].
pub fn to_srt(project: &Project) -> String {
    let _ = project;
    todo!("core agent")
}
