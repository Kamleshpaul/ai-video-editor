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
    /// Falls in from above and bounces.
    Bounce,
    /// Slams down from very large.
    Zoom,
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
            shadow_color: Rgba { a: 115.0 / 255.0, ..clear },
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
            highlight_color: Rgba { r: 1.0, g: 214.0 / 255.0, b: 51.0 / 255.0, a: 1.0 },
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
        let hex = |s: &str| Rgba::parse(s).unwrap_or(Rgba::WHITE);

        let clean = StylePack::default();

        let punchy_cap = TextStyle {
            font: "Impact".into(),
            weight: 900,
            italic: false,
            size: 86.0,
            color: Rgba::WHITE,
            uppercase: true,
            letter_spacing: 1.5,
            line_height: 1.05,
            align: Align::Center,
            stroke_color: Rgba::BLACK,
            stroke_width: 6.0,
            shadow_color: hex("#000000B3"),
            shadow_blur: 10.0,
            shadow_y: 6.0,
            background: None,
            background_padding: 18.0,
            background_radius: 14.0,
            x: 0.5,
            y: 0.68,
            max_width: 0.88,
            animation: TextAnimation::Pop,
            highlight: Highlight::Box,
            highlight_color: hex("#D92626"),
            max_words: 3,
        };
        let punchy = StylePack {
            name: "Punchy".into(),
            title: TextStyle { size: 124.0, y: 0.24, highlight: Highlight::None, ..punchy_cap.clone() },
            caption: punchy_cap,
            grade: ColorAdjust {
                contrast: 0.22,
                saturation: 0.20,
                highlights: -0.05,
                shadows: 0.08,
                vignette: 0.22,
                ..ColorAdjust::default()
            },
            transition: Some(TransitionKind::Whip),
            accent: hex("#D92626"),
            font_files: Vec::new(),
            music_volume: 0.30,
        };

        let editorial_cap = TextStyle {
            font: "Didot".into(),
            weight: 700,
            italic: false,
            size: 70.0,
            color: hex("#FAF6F0"),
            uppercase: false,
            letter_spacing: 0.8,
            line_height: 1.18,
            align: Align::Center,
            stroke_color: Rgba::BLACK,
            stroke_width: 0.0,
            shadow_color: hex("#000000A6"),
            shadow_blur: 18.0,
            shadow_y: 4.0,
            background: None,
            background_padding: 20.0,
            background_radius: 8.0,
            x: 0.5,
            y: 0.76,
            max_width: 0.82,
            animation: TextAnimation::Fade,
            highlight: Highlight::Karaoke,
            highlight_color: hex("#E8B86D"),
            max_words: 5,
        };
        let editorial = StylePack {
            name: "Editorial".into(),
            title: TextStyle { italic: true, size: 108.0, y: 0.20, highlight: Highlight::None, ..editorial_cap.clone() },
            caption: editorial_cap,
            grade: ColorAdjust {
                contrast: 0.10,
                saturation: -0.10,
                temperature: 0.14,
                highlights: -0.08,
                shadows: 0.06,
                grain: 0.10,
                ..ColorAdjust::default()
            },
            transition: Some(TransitionKind::Crossfade),
            accent: hex("#E8B86D"),
            font_files: Vec::new(),
            music_volume: 0.22,
        };

        let minimal_cap = TextStyle {
            font: "Avenir Next".into(),
            weight: 600,
            italic: false,
            size: 56.0,
            color: hex("#F5F7FA"),
            uppercase: false,
            letter_spacing: 0.4,
            line_height: 1.2,
            align: Align::Center,
            stroke_color: Rgba::BLACK,
            stroke_width: 0.0,
            shadow_color: hex("#00000040"),
            shadow_blur: 8.0,
            shadow_y: 2.0,
            background: Some(hex("#0E1014BF")),
            background_padding: 22.0,
            background_radius: 18.0,
            x: 0.5,
            y: 0.80,
            max_width: 0.80,
            animation: TextAnimation::None,
            highlight: Highlight::None,
            highlight_color: hex("#94A3B8"),
            max_words: 6,
        };
        let minimal = StylePack {
            name: "Minimal".into(),
            title: TextStyle { size: 92.0, y: 0.22, animation: TextAnimation::Fade, ..minimal_cap.clone() },
            caption: minimal_cap,
            grade: ColorAdjust {
                contrast: 0.06,
                saturation: -0.18,
                temperature: -0.06,
                ..ColorAdjust::default()
            },
            transition: Some(TransitionKind::DipToBlack),
            accent: hex("#CBD5E1"),
            font_files: Vec::new(),
            music_volume: 0.18,
        };

        let bold_cap = TextStyle {
            font: "Futura".into(),
            weight: 800,
            italic: false,
            size: 78.0,
            color: Rgba::WHITE,
            uppercase: true,
            letter_spacing: 2.2,
            line_height: 1.08,
            align: Align::Center,
            stroke_color: hex("#0A1624"),
            stroke_width: 4.5,
            shadow_color: hex("#00000099"),
            shadow_blur: 14.0,
            shadow_y: 5.0,
            background: None,
            background_padding: 20.0,
            background_radius: 16.0,
            x: 0.5,
            y: 0.62,
            max_width: 0.86,
            animation: TextAnimation::SlideUp,
            highlight: Highlight::Pop,
            highlight_color: hex("#00E5FF"),
            max_words: 3,
        };
        let bold = StylePack {
            name: "Bold".into(),
            title: TextStyle { size: 118.0, y: 0.21, highlight: Highlight::None, ..bold_cap.clone() },
            caption: bold_cap,
            grade: ColorAdjust {
                contrast: 0.18,
                saturation: 0.12,
                temperature: -0.10,
                vignette: 0.14,
                ..ColorAdjust::default()
            },
            transition: Some(TransitionKind::Zoom),
            accent: hex("#00E5FF"),
            font_files: Vec::new(),
            music_volume: 0.28,
        };

        let mono_cap = TextStyle {
            font: "Menlo".into(),
            weight: 700,
            italic: false,
            size: 48.0,
            color: hex("#E8FFF2"),
            uppercase: false,
            letter_spacing: 0.0,
            line_height: 1.25,
            align: Align::Left,
            stroke_color: Rgba::BLACK,
            stroke_width: 0.0,
            shadow_color: hex("#00000066"),
            shadow_blur: 8.0,
            shadow_y: 2.0,
            background: Some(hex("#0D1712D9")),
            background_padding: 24.0,
            background_radius: 12.0,
            x: 0.5,
            y: 0.75,
            max_width: 0.84,
            animation: TextAnimation::Typewriter,
            highlight: Highlight::Color,
            highlight_color: hex("#4DFF9A"),
            max_words: 5,
        };
        let mono = StylePack {
            name: "Mono".into(),
            title: TextStyle { size: 78.0, y: 0.20, align: Align::Left, highlight: Highlight::None, ..mono_cap.clone() },
            caption: mono_cap,
            grade: ColorAdjust {
                contrast: 0.12,
                saturation: -0.15,
                tint: -0.08,
                vignette: 0.20,
                grain: 0.08,
                ..ColorAdjust::default()
            },
            transition: Some(TransitionKind::SlideLeft),
            accent: hex("#4DFF9A"),
            font_files: Vec::new(),
            music_volume: 0.22,
        };

        let warm_cap = TextStyle {
            font: "Georgia".into(),
            weight: 700,
            italic: false,
            size: 68.0,
            color: hex("#FFF8EC"),
            uppercase: false,
            letter_spacing: 0.2,
            line_height: 1.16,
            align: Align::Center,
            stroke_color: Rgba::BLACK,
            stroke_width: 0.0,
            shadow_color: hex("#2A1400B3"),
            shadow_blur: 18.0,
            shadow_y: 5.0,
            background: None,
            background_padding: 20.0,
            background_radius: 16.0,
            x: 0.5,
            y: 0.74,
            max_width: 0.82,
            animation: TextAnimation::Fade,
            highlight: Highlight::Karaoke,
            highlight_color: hex("#FF9B6A"),
            max_words: 5,
        };
        let warm = StylePack {
            name: "Warm".into(),
            title: TextStyle { italic: true, size: 102.0, y: 0.23, highlight: Highlight::None, ..warm_cap.clone() },
            caption: warm_cap,
            grade: ColorAdjust {
                exposure: 0.08,
                contrast: 0.08,
                saturation: 0.14,
                temperature: 0.24,
                highlights: 0.08,
                vignette: 0.18,
                grain: 0.06,
                ..ColorAdjust::default()
            },
            transition: Some(TransitionKind::Crossfade),
            accent: hex("#FF9B6A"),
            font_files: Vec::new(),
            music_volume: 0.24,
        };

        let retro_cap = TextStyle {
            font: "American Typewriter".into(),
            weight: 700,
            italic: false,
            size: 64.0,
            color: hex("#FFF5DF"),
            uppercase: false,
            letter_spacing: 0.5,
            line_height: 1.18,
            align: Align::Center,
            stroke_color: hex("#2B1E12"),
            stroke_width: 0.0,
            shadow_color: hex("#1F150CCC"),
            shadow_blur: 10.0,
            shadow_y: 3.0,
            background: Some(hex("#231912BF")),
            background_padding: 22.0,
            background_radius: 10.0,
            x: 0.5,
            y: 0.77,
            max_width: 0.84,
            animation: TextAnimation::Typewriter,
            highlight: Highlight::Box,
            highlight_color: hex("#B84A27"),
            max_words: 4,
        };
        let retro = StylePack {
            name: "Retro".into(),
            title: TextStyle { size: 96.0, y: 0.22, highlight: Highlight::None, ..retro_cap.clone() },
            caption: retro_cap,
            grade: ColorAdjust {
                contrast: -0.08,
                saturation: -0.22,
                temperature: 0.22,
                tint: 0.04,
                shadows: 0.12,
                vignette: 0.30,
                grain: 0.22,
                ..ColorAdjust::default()
            },
            transition: Some(TransitionKind::Flash),
            accent: hex("#E09F3E"),
            font_files: Vec::new(),
            music_volume: 0.26,
        };

        let playful_cap = TextStyle {
            font: "Arial Rounded MT Bold".into(),
            weight: 800,
            italic: false,
            size: 74.0,
            color: Rgba::WHITE,
            uppercase: false,
            letter_spacing: 0.4,
            line_height: 1.12,
            align: Align::Center,
            stroke_color: hex("#2A1233"),
            stroke_width: 5.0,
            shadow_color: hex("#2A123380"),
            shadow_blur: 12.0,
            shadow_y: 5.0,
            background: None,
            background_padding: 22.0,
            background_radius: 28.0,
            x: 0.5,
            y: 0.66,
            max_width: 0.84,
            animation: TextAnimation::Pop,
            highlight: Highlight::Pop,
            highlight_color: hex("#FF69B4"),
            max_words: 4,
        };
        let playful = StylePack {
            name: "Playful".into(),
            title: TextStyle { size: 110.0, y: 0.20, highlight: Highlight::None, ..playful_cap.clone() },
            caption: playful_cap,
            grade: ColorAdjust {
                exposure: 0.06,
                contrast: 0.08,
                saturation: 0.22,
                temperature: 0.08,
                ..ColorAdjust::default()
            },
            transition: Some(TransitionKind::SlideUp),
            accent: hex("#FF69B4"),
            font_files: Vec::new(),
            music_volume: 0.28,
        };

        let noir_cap = TextStyle {
            font: "Bodoni 72".into(),
            weight: 700,
            italic: false,
            size: 72.0,
            color: hex("#F2F2F2"),
            uppercase: true,
            letter_spacing: 3.0,
            line_height: 1.14,
            align: Align::Center,
            stroke_color: Rgba::BLACK,
            stroke_width: 0.0,
            shadow_color: hex("#000000D9"),
            shadow_blur: 20.0,
            shadow_y: 4.0,
            background: None,
            background_padding: 20.0,
            background_radius: 4.0,
            x: 0.5,
            y: 0.78,
            max_width: 0.86,
            animation: TextAnimation::Fade,
            highlight: Highlight::Color,
            highlight_color: hex("#D4AF37"),
            max_words: 4,
        };
        let noir = StylePack {
            name: "Noir".into(),
            title: TextStyle { size: 108.0, y: 0.22, highlight: Highlight::None, ..noir_cap.clone() },
            caption: noir_cap,
            grade: ColorAdjust {
                contrast: 0.35,
                saturation: -1.0,
                highlights: 0.10,
                shadows: -0.10,
                vignette: 0.35,
                grain: 0.18,
                ..ColorAdjust::default()
            },
            transition: Some(TransitionKind::DipToBlack),
            accent: hex("#D4AF37"),
            font_files: Vec::new(),
            music_volume: 0.20,
        };

        vec![clean, punchy, editorial, minimal, bold, mono, warm, retro, playful, noir]
    }
}
