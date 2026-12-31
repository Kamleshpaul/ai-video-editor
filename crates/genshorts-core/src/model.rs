//! The project document. Timeline positions are integer frames at `canvas.fps`; positions inside
//! source files are seconds.
use crate::style::{ColorAdjust, StylePack, TextStyle};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

pub type Frame = i64;
pub type Id = String;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub version: u32,
    pub name: String,
    pub canvas: Canvas,
    pub assets: Vec<Asset>,
    /// Bottom to top: later tracks draw over earlier ones. There is always at least one video
    /// track (id "v1", the main storyline), one text track ("t1") and one audio track ("a1").
    pub tracks: Vec<Track>,
    pub style: StylePack,
    /// Captions are derived from asset transcripts through the timeline (see `captions`), so they
    /// follow every cut. This only holds whether and how they show.
    pub captions: CaptionSettings,
    /// Style reference images/videos and notes the user gave the agent.
    pub references: Vec<StyleReference>,
    /// Notes the user left at moments of the video, for the agent to act on.
    pub comments: Vec<Comment>,
    /// Monotonic counter behind [`Project::fresh_id`].
    pub next_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Letterbox colour, straight sRGB.
    pub background: Rgba,
}

/// Straight (unpremultiplied) sRGB, 0..=1. Serialized as "#RRGGBB" or "#RRGGBBAA".
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Video,
    Image,
    Audio,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub id: Id,
    pub path: PathBuf,
    pub name: String,
    pub kind: AssetKind,
    /// Seconds. Images have 0.
    pub duration: f64,
    /// Upright pixel size (rotation applied). Audio has 0.
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub has_audio: bool,
    #[serde(default)]
    pub transcript: Option<Transcript>,
    /// Whom to name in the post's description, for downloads whose licence asks for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credit: Option<String>,
}

/// Words with times in source seconds, sorted by start.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub locale: String,
    pub words: Vec<Word>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    Video,
    Text,
    Audio,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: Id,
    pub name: String,
    pub kind: TrackKind,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub locked: bool,
    /// Sorted by start, never overlapping. A transition is described on the incoming clip and
    /// needs no overlap in the document: the renderer uses source handles, or holds the edge
    /// frame when there are none.
    #[serde(default)]
    pub clips: Vec<Clip>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: Id,
    pub start: Frame,
    pub duration: Frame,
    pub content: ClipContent,
    #[serde(default)]
    pub transform: Transform,
    /// Linear gain, 0..=4.
    #[serde(default = "one")]
    pub volume: f32,
    /// Audio (and for text/overlay clips, opacity) fades.
    #[serde(default)]
    pub fade_in: Frame,
    #[serde(default)]
    pub fade_out: Frame,
    /// From the previous clip on this track into this one.
    #[serde(default)]
    pub transition: Option<Transition>,
    #[serde(default)]
    pub motion: Motion,
    #[serde(default)]
    pub color: ColorAdjust,
    /// Applied in order, on top of the colours. Not for text or audio.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
    /// Drawn right after the main video, with the people in it cut out and put back on top.
    /// For text, and for pictures and videos above the main track.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub behind: bool,
    /// How many decibels quieter it plays while someone speaks, 0..=60. For sound.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub duck: f32,
    /// Over how many frames it moves here from where the clip right before it was. 0 is at once.
    #[serde(default, skip_serializing_if = "is_still")]
    pub glide: Frame,
}

fn is_still(v: &Frame) -> bool {
    *v == 0
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

/// Something that keeps happening to a clip's picture while it plays.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    pub kind: EffectKind,
    /// 0..=1.
    #[serde(default = "half")]
    pub amount: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectKind {
    /// Handheld camera shake.
    Shake,
    /// A small zoom bump twice a second, like a heartbeat.
    Pulse,
    /// Bright parts bloom softly.
    Glow,
    Blur,
    /// Starts out of focus and sharpens in half a second.
    FocusIn,
    /// Red and blue drift apart, as on a broken tape.
    RgbSplit,
    /// Warm light drifts across.
    LightLeak,
    /// Brightness trembles like an old projector.
    Flicker,
    /// The left half reflected onto the right.
    Mirror,
    Pixelate,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClipContent {
    /// Video, image or audio. Source span = `duration / fps * speed` from `source_in`.
    Media {
        asset: Id,
        #[serde(default)]
        source_in: f64,
        #[serde(default = "one")]
        speed: f32,
        #[serde(default)]
        fit: Fit,
    },
    Text { text: String, style: TextStyle },
}

/// Applied after fitting the media to the canvas.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transform {
    /// Centre offset as a fraction of canvas width/height; +x right, +y down.
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    /// Degrees clockwise.
    pub rotation: f32,
    pub opacity: f32,
    /// Corner radius as a fraction of the shorter side (picture-in-picture cards).
    pub corner_radius: f32,
    /// The window the media is seen through, as fractions of the canvas; `fit` fills this.
    pub width: f32,
    pub height: f32,
    /// Which part of the media stays in view when the window cuts some off: 0,0 is its top left,
    /// 1,1 its bottom right.
    pub focus_x: f32,
    pub focus_y: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    /// Cover the canvas, cropping.
    #[default]
    Fill,
    /// Show everything on the canvas background.
    Fit,
    /// Show everything over a blurred, zoomed copy of itself (landscape footage in a reel).
    BlurFit,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub kind: TransitionKind,
    /// Total length, centred on the cut.
    pub frames: Frame,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    Crossfade,
    DipToBlack,
    Flash,
    SlideLeft,
    SlideUp,
    Zoom,
    Whip,
    SlideRight,
    SlideDown,
    /// Both pictures turn through the cut.
    Spin,
    /// Out of focus, then sharp again on the next shot.
    Blur,
    /// Torn colours and jumps.
    Glitch,
    /// The next shot opens from the middle in a circle.
    Circle,
}

impl TransitionKind {
    /// Whether it also works on a clip with nothing right before it.
    pub fn stands_alone(self) -> bool {
        matches!(self, Self::DipToBlack | Self::Flash | Self::Zoom)
    }
}

/// Slow camera move across the whole clip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Motion {
    #[default]
    None,
    ZoomIn,
    ZoomOut,
    PanLeft,
    PanRight,
    /// Quick punch-in over the first ~6 frames, then hold.
    PunchIn,
    /// Pops up from nothing with a little overshoot. For overlays, as are the three below.
    PopIn,
    SlideInLeft,
    SlideInRight,
    SlideInUp,
    /// Drifts gently up and down.
    Float,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptionSettings {
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StyleReference {
    pub id: Id,
    pub path: Option<PathBuf>,
    pub note: String,
}

/// "This bit drags", said at one moment. It belongs to the footage shown there, so it stays with
/// it when edits before it move everything along.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub id: Id,
    /// Where it was written.
    pub at: Frame,
    #[serde(default)]
    pub asset: Option<Id>,
    /// Seconds into that asset.
    #[serde(default)]
    pub source: f64,
    pub text: String,
    #[serde(default)]
    pub done: bool,
    /// The part of the picture it is about, when it isn't all of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<Area>,
}

/// A part of the canvas, as fractions of its width and height. `x` and `y` are the top left corner.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    /// The least an area is wide or tall.
    pub const LEAST: f32 = 0.01;

    /// What lies between two opposite corners and on the canvas, never too small to be one.
    pub fn between(a: (f32, f32), b: (f32, f32)) -> Self {
        let span = |a: f32, b: f32| {
            let (from, to) = (a.min(b).clamp(0.0, 1.0), a.max(b).clamp(0.0, 1.0));
            let long = (to - from).max(Self::LEAST);
            (from.min(1.0 - long), long)
        };
        let ((x, w), (y, h)) = (span(a.0, b.0), span(a.1, b.1));
        Self { x, y, w, h }
    }

    /// How much of the canvas both cover.
    pub fn shared(&self, other: &Self) -> f32 {
        let along = |a: f32, long_a: f32, b: f32, long_b: f32| ((a + long_a).min(b + long_b) - a.max(b)).max(0.0);
        along(self.x, self.w, other.x, other.w) * along(self.y, self.h, other.y, other.h)
    }
}

fn half() -> f32 {
    0.5
}

pub(crate) fn one() -> f32 {
    1.0
}

impl Rgba {
    pub const WHITE: Self = Self { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    pub const BLACK: Self = Self { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };

    pub fn parse(s: &str) -> Option<Self> {
        let h = s.trim().strip_prefix('#').unwrap_or(s.trim());
        if !h.is_ascii() {
            return None;
        }
        let h: String = if h.len() == 3 { h.chars().flat_map(|c| [c, c]).collect() } else { h.into() };
        if h.len() != 6 && h.len() != 8 {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok().map(|v| f32::from(v) / 255.0);
        Some(Self { r: byte(0)?, g: byte(2)?, b: byte(4)?, a: if h.len() == 8 { byte(6)? } else { 1.0 } })
    }

    pub fn hex(self) -> String {
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        if b(self.a) == 255 {
            format!("#{:02X}{:02X}{:02X}", b(self.r), b(self.g), b(self.b))
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", b(self.r), b(self.g), b(self.b), b(self.a))
        }
    }
}

impl Serialize for Rgba {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.hex())
    }
}

impl<'de> Deserialize<'de> for Rgba {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("bad colour {s:?}, want #RRGGBB[AA]")))
    }
}

impl Default for Transform {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0, scale: 1.0, rotation: 0.0, opacity: 1.0, corner_radius: 0.0, width: 1.0, height: 1.0, focus_x: 0.5, focus_y: 0.5 }
    }
}

impl Default for CaptionSettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl Default for Canvas {
    fn default() -> Self {
        Self { width: 1080, height: 1920, fps: 30, background: Rgba::BLACK }
    }
}

impl Default for Project {
    fn default() -> Self {
        let track = |id: &str, name: &str, kind| Track {
            id: id.into(),
            name: name.into(),
            kind,
            muted: false,
            hidden: false,
            locked: false,
            clips: Vec::new(),
        };
        Self {
            version: 1,
            name: "Untitled reel".into(),
            canvas: Canvas::default(),
            assets: Vec::new(),
            tracks: vec![
                track("v1", "Video", TrackKind::Video),
                track("v2", "Overlay", TrackKind::Video),
                track("t1", "Text", TrackKind::Text),
                track("a1", "Music", TrackKind::Audio),
            ],
            style: StylePack::default(),
            captions: CaptionSettings::default(),
            references: Vec::new(),
            comments: Vec::new(),
            next_id: 1,
        }
    }
}

impl Clip {
    pub fn end(&self) -> Frame {
        self.start + self.duration
    }

    pub fn contains(&self, frame: Frame) -> bool {
        (self.start..self.end()).contains(&frame)
    }

    /// The most frames a transition into this clip can last; `before` is the clip ahead of it on
    /// the track, if any. No clip gives more than half of itself, so the transitions at its two
    /// ends never meet.
    pub fn longest_transition(&self, before: Option<&Clip>) -> Frame {
        match before.filter(|b| self.follows(b)) {
            Some(before) => before.duration.min(self.duration),
            None => (self.duration + 1) / 2,
        }
    }

    /// How many frames the transition into this clip plays before and after its start. With nothing
    /// right before it, all of it comes after. None when there is no transition to play.
    pub fn transition_reach(&self, before: Option<&Clip>) -> Option<(Frame, Frame)> {
        let transition = self.transition?;
        let frames = transition.frames.min(self.longest_transition(before));
        let reach = match before.filter(|b| self.follows(b)) {
            Some(_) => (frames / 2, frames - frames / 2),
            None if transition.kind.stands_alone() => (0, frames),
            None => return None,
        };
        (frames > 0).then_some(reach)
    }

    fn follows(&self, before: &Clip) -> bool {
        (self.start - before.end()).abs() <= 1
    }

    pub fn asset_id(&self) -> Option<&str> {
        match &self.content {
            ClipContent::Media { asset, .. } => Some(asset),
            ClipContent::Text { .. } => None,
        }
    }
}

impl Project {
    pub fn fresh_id(&mut self, prefix: &str) -> Id {
        loop {
            let id = format!("{prefix}{}", self.next_id);
            self.next_id += 1;
            let taken = self.assets.iter().any(|a| a.id == id)
                || self.tracks.iter().any(|t| t.id == id || t.clips.iter().any(|c| c.id == id))
                || self.references.iter().any(|r| r.id == id)
                || self.comments.iter().any(|c| c.id == id);
            if !taken {
                return id;
            }
        }
    }

    pub fn asset(&self, id: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.id == id)
    }

    pub fn track(&self, id: &str) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }

    pub fn clip(&self, id: &str) -> Option<(&Track, &Clip)> {
        self.tracks.iter().find_map(|t| t.clips.iter().find(|c| c.id == id).map(|c| (t, c)))
    }

    /// End of the last clip on any track.
    pub fn duration(&self) -> Frame {
        self.tracks.iter().flat_map(|t| &t.clips).map(Clip::end).max().unwrap_or(0)
    }

    pub fn seconds(&self, frame: Frame) -> f64 {
        frame as f64 / f64::from(self.canvas.fps)
    }

    pub fn frames(&self, seconds: f64) -> Frame {
        (seconds * f64::from(self.canvas.fps)).round() as Frame
    }

    /// Source seconds shown at timeline `frame` (not clamped to the clip).
    pub fn source_time(&self, clip: &Clip, frame: Frame) -> Option<f64> {
        match &clip.content {
            ClipContent::Media { source_in, speed, .. } => {
                Some(source_in + self.seconds(frame - clip.start) * f64::from(*speed))
            }
            ClipContent::Text { .. } => None,
        }
    }

    /// The timeline frame where `clip` shows second `source` of its file, if it does.
    pub fn frame_showing(&self, clip: &Clip, source: f64) -> Option<Frame> {
        let ClipContent::Media { source_in, speed, .. } = &clip.content else { return None };
        let into = (source - source_in) / f64::from(speed.max(0.01));
        Some(clip.start + self.frames(into)).filter(|frame| clip.contains(*frame))
    }

    /// The clip a comment made at `frame` is about: the topmost footage showing, else what's heard.
    pub fn clip_at(&self, frame: Frame) -> Option<&Clip> {
        let on = |kind| {
            self.tracks
                .iter()
                .rev()
                .filter(move |t| t.kind == kind && !t.hidden)
                .find_map(|t| t.clips.iter().find(|c| c.contains(frame)))
        };
        on(TrackKind::Video).or_else(|| on(TrackKind::Audio))
    }

    /// Where a comment is now. If its footage was cut, the place it was written.
    pub fn comment_frame(&self, comment: &Comment) -> Frame {
        let followed = comment.asset.as_deref().and_then(|asset| {
            self.tracks
                .iter()
                .flat_map(|t| &t.clips)
                .filter(|c| c.asset_id() == Some(asset))
                .filter_map(|c| self.frame_showing(c, comment.source))
                .min_by_key(|f| (f - comment.at).abs())
        });
        followed.unwrap_or(comment.at).clamp(0, (self.duration() - 1).max(0))
    }

    pub fn open_comments(&self) -> impl Iterator<Item = &Comment> {
        self.comments.iter().filter(|c| !c.done)
    }

    /// Reads a project and puts right what a damaged or hand-written file has wrong.
    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut project = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        crate::edit::repair(&mut project);
        Ok(project)
    }

    /// Writes atomically: a crash never leaves half a project behind, nor do two saves at once.
    pub fn save(&self, path: &std::path::Path) -> Result<(), String> {
        static SAVES: AtomicU64 = AtomicU64::new(0);
        let json = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension(format!("{}-{}.tmp", std::process::id(), SAVES.fetch_add(1, Ordering::Relaxed)));
        let written = std::fs::File::create(&tmp)
            .and_then(|mut file| file.write_all(&json).and_then(|()| file.sync_all()))
            .and_then(|()| std::fs::rename(&tmp, path));
        written.map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("{}: {e}", path.display())
        })
    }
}
