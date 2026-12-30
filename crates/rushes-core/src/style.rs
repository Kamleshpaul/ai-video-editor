//! Looks: text styles, colour grade, and the packs that bundle them.
use crate::model::{Rgba, TransitionKind, one};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// All lengths are in points on a canvas whose SHORTER side is 1080, so a style looks the same at
/// any export size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    pub font: String,
    /// 100..=900.
    pub weight: u16,
    pub italic: bool,
    pub size: f32,
    pub color: Rgba,
    pub uppercase: bool,
    pub letter_spacing: f32,
    /// Multiple of the size.
    pub line_height: f32,
    pub align: Align,
    pub stroke_color: Rgba,
    pub stroke_width: f32,
    pub shadow_color: Rgba,
    pub shadow_blur: f32,
    pub shadow_y: f32,
    /// Rounded box behind the text; None for no box.
    pub background: Option<Rgba>,
    pub background_padding: f32,
    pub background_radius: f32,
    /// Text block centre as a fraction of canvas width/height, from the top left.
    pub x: f32,
    pub y: f32,
    /// Wrap width as a fraction of canvas width.
    pub max_width: f32,
    pub animation: TextAnimation,
    /// How the spoken word stands out (captions only).
    pub highlight: Highlight,
    pub highlight_color: Rgba,
    /// Captions only: most words shown at once.
    pub max_words: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAnimation {
    None,
    Fade,
    #[default]
    Pop,
    SlideUp,
    Typewriter,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Highlight {
    None,
    /// The spoken word changes colour.
    #[default]
    Color,
    /// A rounded box in the highlight colour sits behind the spoken word.
    Box,
    /// The spoken word changes colour and grows.
    Pop,
    /// Words not yet spoken are dimmed.
    Karaoke,
}

/// Neutral is all zeros. Each value is -1..=1 except vignette and grain (0..=1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorAdjust {
    pub exposure: f32,
    pub contrast: f32,
    pub saturation: f32,
    /// Positive is warmer.
    pub temperature: f32,
    pub tint: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub vignette: f32,
    pub grain: f32,
}

/// Everything that gives a reel one look. The agent writes one from the user's reference.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StylePack {
    pub name: String,
    pub caption: TextStyle,
    pub title: TextStyle,
    /// Added to every clip's own adjustment.
    pub grade: ColorAdjust,
    #[serde(default)]
    pub transition: Option<TransitionKind>,
    pub accent: Rgba,
    /// Font files the user added; the media crate registers them before rendering.
    pub font_files: Vec<PathBuf>,
    #[serde(default = "one")]
    pub music_volume: f32,
}

impl ColorAdjust {
    pub fn is_neutral(&self) -> bool {
        *self == Self::default()
    }

    pub fn plus(self, o: Self) -> Self {
        let s = |a: f32, b: f32| (a + b).clamp(-1.0, 1.0);
        Self {
            exposure: s(self.exposure, o.exposure),
            contrast: s(self.contrast, o.contrast),
            saturation: s(self.saturation, o.saturation),
            temperature: s(self.temperature, o.temperature),
            tint: s(self.tint, o.tint),
            highlights: s(self.highlights, o.highlights),
            shadows: s(self.shadows, o.shadows),
            vignette: s(self.vignette, o.vignette).max(0.0),
            grain: s(self.grain, o.grain).max(0.0),
        }
    }
}

impl Default for TextStyle {
    fn default() -> Self {
        let clear = Rgba { a: 0.0, ..Rgba::BLACK };
        Self {
            font: "Helvetica Neue".into(),
            weight: 800,
            italic: false,
            size: 76.0,
            color: Rgba::WHITE,
            uppercase: false,
            letter_spacing: 0.0,
            line_height: 1.1,
            align: Align::Center,
            stroke_color: Rgba::BLACK,
            stroke_width: 0.0,
            shadow_color: Rgba { a: 0.45, ..clear },
            shadow_blur: 14.0,
            shadow_y: 4.0,
            background: None,
            background_padding: 22.0,
            background_radius: 20.0,
            x: 0.5,
            y: 0.72,
            max_width: 0.84,
            animation: TextAnimation::Pop,
            highlight: Highlight::Color,
            highlight_color: Rgba { r: 1.0, g: 0.84, b: 0.2, a: 1.0 },
            max_words: 4,
        }
    }
}

impl Default for StylePack {
    fn default() -> Self {
        let caption = TextStyle::default();
        let title = TextStyle { size: 112.0, y: 0.22, highlight: Highlight::None, ..caption.clone() };
        Self {
            name: "Clean".into(),
            accent: caption.highlight_color,
            caption,
            title,
            grade: ColorAdjust::default(),
            transition: None,
            font_files: Vec::new(),
            music_volume: 0.25,
        }
    }
}

impl StylePack {
    /// Built-in looks, all on fonts that ship with macOS. The first is the default.
    pub fn presets() -> Vec<StylePack> {
        todo!("core agent: at least 8 distinct, tasteful packs")
    }
}
