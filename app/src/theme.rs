//! Visual theme ("T3 Code for video"): calm, dense, near-monochrome surfaces, 1 px hairlines,
//! one restrained accent, 13 pt UI typography, 8 pt spacing rhythm, crisp stroke vector icons.

use crate::state::AppState;
use rune::{Color, ColorScheme, Icon, TextStyle, Tx};
use rune_kit::{
    ControlSize, Kit, KitTheme, PaletteFocus, PaletteSeed, Radius,
};
use serde::{Deserialize, Serialize};

/// Light or dark, or whichever the computer is set to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [(Self, &str); 3] = [(Self::System, "Same as computer"), (Self::Light, "Light"), (Self::Dark, "Dark")];

    /// `system` is whether the computer is set to dark.
    pub fn is_dark(self, system: bool) -> bool {
        match self {
            Self::System => system,
            Self::Light => false,
            Self::Dark => true,
        }
    }

    /// For what the system draws: the window's buttons, its menus and dialogs.
    pub fn scheme(self) -> ColorScheme {
        match self {
            Self::System => ColorScheme::System,
            Self::Light => ColorScheme::Light,
            Self::Dark => ColorScheme::Dark,
        }
    }
}

impl AppState {
    pub fn choose_theme(&mut self, theme: Theme, tx: &mut Tx) {
        self.theme_menu_open = false;
        self.settings.theme = theme;
        self.theme = genshorts_theme(theme);
        tx.set_color_scheme(theme.scheme());
        self.save_settings();
    }
}

/// Semantic tokens for timeline lanes and subtle chrome not covered by `Kit`.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub struct GenshortsTokens {
    pub dark: bool,
    pub surface_chrome: Color,
    pub surface_panel: Color,
    pub surface_canvas: Color,
    pub surface_stage: Color,
    pub surface_clip_video: Color,
    pub surface_clip_audio: Color,
    pub surface_clip_text: Color,
    pub surface_clip_caption: Color,
    pub border_hairline: Color,
    pub border_strong: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub accent_text: Color,
    pub playhead: Color,
    pub snap_line: Color,
    pub danger: Color,
    pub success: Color,
    pub warning: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub waveform_bar: Color,
    pub safe_guide: Color,
    pub selection_ring: Color,
    pub user_bubble: Color,
}

impl GenshortsTokens {
    pub fn for_scheme(dark: bool) -> Self {
        if dark {
            Self {
                dark: true,
                surface_chrome: Color::srgb(0x111113),
                surface_panel: Color::srgb(0x141417),
                surface_canvas: Color::srgb(0x0b0b0d),
                surface_stage: Color::srgb(0x0e0e11),
                surface_clip_video: Color::srgb(0x23252c),
                surface_clip_audio: Color::srgb(0x1a2621),
                surface_clip_text: Color::srgb(0x282332),
                surface_clip_caption: Color::srgb(0x1e2028),
                border_hairline: Color::srgba(0xffffff14),
                border_strong: Color::srgba(0xffffff29),
                accent: Color::srgb(0x4f8cff),
                accent_soft: Color::srgba(0x4f8cff26),
                accent_text: Color::srgb(0x7aa7ff),
                playhead: Color::srgb(0x4f8cff),
                snap_line: Color::srgba(0x4f8cffcc),
                danger: Color::srgb(0xef5b5b),
                success: Color::srgb(0x45b37f),
                warning: Color::srgb(0xd99b42),
                text_primary: Color::srgb(0xededf0),
                text_secondary: Color::srgb(0xa3a3ad),
                text_muted: Color::srgb(0x71717b),
                waveform_bar: Color::srgba(0x6bd4a2b8),
                safe_guide: Color::srgba(0xffffff40),
                selection_ring: Color::srgb(0x4f8cff),
                user_bubble: Color::srgb(0x1f1f24),
            }
        } else {
            Self {
                dark: false,
                surface_chrome: Color::srgb(0xf7f7f8),
                surface_panel: Color::srgb(0xfafafb),
                surface_canvas: Color::srgb(0xebebee),
                surface_stage: Color::srgb(0xf0f0f2),
                surface_clip_video: Color::srgb(0xdce0e8),
                surface_clip_audio: Color::srgb(0xd3e8dc),
                surface_clip_text: Color::srgb(0xe5dff0),
                surface_clip_caption: Color::srgb(0xe8e9ee),
                border_hairline: Color::srgba(0x00000014),
                border_strong: Color::srgba(0x0000002b),
                accent: Color::srgb(0x2864dc),
                accent_soft: Color::srgba(0x2864dc1a),
                accent_text: Color::srgb(0x1f52ba),
                playhead: Color::srgb(0x2864dc),
                snap_line: Color::srgba(0x2864dccc),
                danger: Color::srgb(0xc93a3a),
                success: Color::srgb(0x237a52),
                warning: Color::srgb(0x9e6a19),
                text_primary: Color::srgb(0x18181b),
                text_secondary: Color::srgb(0x52525b),
                text_muted: Color::srgb(0x71717a),
                waveform_bar: Color::srgba(0x257c52b0),
                safe_guide: Color::srgba(0xffffff66),
                selection_ring: Color::srgb(0x2864dc),
                user_bubble: Color::srgb(0xededf0),
            }
        }
    }
}

pub fn genshorts_theme(chosen: Theme) -> KitTheme {
    KitTheme::new(move |env| build_kit(chosen.is_dark(env.dark)))
}

pub fn build_kit(dark: bool) -> Kit {
    let t = GenshortsTokens::for_scheme(dark);
    let seed = PaletteSeed {
        bg: t.surface_panel,
        fg: t.text_primary,
        accent: t.accent,
    };
    let mut k = Kit::from_palette_focus(seed, PaletteFocus::Accent);
    k.c.page = t.surface_canvas;
    k.c.bg_base = t.surface_panel;
    k.c.bg_deep = t.surface_canvas;
    k.c.layer_01 = t.surface_chrome;
    k.c.layer_02 = if dark { Color::srgb(0x1b1b1f) } else { Color::srgb(0xf1f1f3) };
    k.c.layer_03 = if dark { Color::srgb(0x232328) } else { Color::srgb(0xe8e8ec) };
    k.c.layer_04 = if dark { Color::srgb(0x2c2c33) } else { Color::srgb(0xdfdfe5) };
    k.c.bg_button_neutral = if dark { Color::srgb(0x1e1e23) } else { Color::srgb(0xeeeeef) };
    k.c.bg_contrast = t.accent;
    k.c.text_contrast = Color::WHITE;
    k.c.icon_contrast = Color::WHITE;
    k.c.border_weak = t.border_hairline;
    k.c.border_base = t.border_hairline;
    k.c.border_strong = t.border_strong;
    k.c.text_base = t.text_primary;
    k.c.text_muted = t.text_secondary;
    k.c.text_faint = t.text_muted;
    k.c.icon_base = t.text_secondary;
    k.c.icon_muted = t.text_muted;
    k.c.text_accent = t.accent_text;
    k.c.bg_accent = t.accent;
    k.c.icon_accent = t.accent_text;
    k.c.hover = if dark { Color::srgba(0xffffff0f) } else { Color::srgba(0x0000000b) };
    k.c.pressed = if dark { Color::srgba(0xffffff1a) } else { Color::srgba(0x00000014) };

    k.radius = Radius {
        xs: 4.0,
        sm: 6.0,
        md: 8.0,
        lg: 10.0,
        xl: 12.0,
    };

    k.ty.ui = TextStyle::new(13.0, 400.0).lh(18.0);
    k.ty.ui_medium = TextStyle::new(13.0, 500.0).lh(18.0);
    k.ty.ui_compact = TextStyle::new(12.0, 500.0).lh(16.0);
    k.ty.small = TextStyle::new(11.0, 400.0).lh(15.0);

    k.elevation = k.elevation.with_input(vec![]);

    k.legible_text();
    k
}

#[allow(dead_code)]
pub fn control_sm() -> ControlSize {
    ControlSize::Small
}

pub fn section_label_style() -> TextStyle {
    TextStyle::new(11.0, 500.0).lh(14.0).tracking(0.3)
}

pub fn mono_style(size: f32) -> TextStyle {
    
    TextStyle::new(size, 400.0).lh(size * 1.35).mono().features("'tnum' 1")
}

pub fn mono_medium(size: f32) -> TextStyle {
    TextStyle::new(size, 500.0).lh(size * 1.35).mono().features("'tnum' 1")
}

/// Crisp 16×16 stroke vector icons for Genshorts (no emojis anywhere).
#[allow(dead_code)]
pub mod icons {
    use super::Icon;

    pub static PLAY: Icon = Icon {
        name: "genshorts-play",
        view: 16.0,
        body: r#"<path d="M5 3.5L12.5 8L5 12.5V3.5Z" fill="currentColor"/>"#,
    };

    pub static PAUSE: Icon = Icon {
        name: "genshorts-pause",
        view: 16.0,
        body: r#"<rect x="4" y="3" width="2.8" height="10" rx="0.8" fill="currentColor"/><rect x="9.2" y="3" width="2.8" height="10" rx="0.8" fill="currentColor"/>"#,
    };

    pub static SKIP_START: Icon = Icon {
        name: "genshorts-skip-start",
        view: 16.0,
        body: r#"<rect x="3.5" y="3.5" width="1.5" height="9" rx="0.6" fill="currentColor"/><path d="M12 3.8L6.2 8L12 12.2V3.8Z" fill="currentColor"/>"#,
    };

    pub static STEP_BACK: Icon = Icon {
        name: "genshorts-step-back",
        view: 16.0,
        body: r#"<path d="M10.2 3.8L5.2 8L10.2 12.2" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static STEP_FWD: Icon = Icon {
        name: "genshorts-step-fwd",
        view: 16.0,
        body: r#"<path d="M5.8 3.8L10.8 8L5.8 12.2" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static UNDO: Icon = Icon {
        name: "genshorts-undo",
        view: 16.0,
        body: r#"<path d="M3.2 6.8H9.8A3.2 3.2 0 0 1 13 10A3.2 3.2 0 0 1 9.8 13.2H7" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/><path d="M5.8 4L2.8 6.8L5.8 9.6" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static REDO: Icon = Icon {
        name: "genshorts-redo",
        view: 16.0,
        body: r#"<path d="M12.8 6.8H6.2A3.2 3.2 0 0 0 3 10A3.2 3.2 0 0 0 6.2 13.2H9" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/><path d="M10.2 4L13.2 6.8L10.2 9.6" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static EXPORT: Icon = Icon {
        name: "genshorts-export",
        view: 16.0,
        body: r#"<path d="M8 2.8V10.2M5 5.6L8 2.6L11 5.6" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/><path d="M3 10.2V12.5A1.2 1.2 0 0 0 4.2 13.7H11.8A1.2 1.2 0 0 0 13 12.5V10.2" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#,
    };

    pub static PANEL_RIGHT: Icon = Icon {
        name: "genshorts-panel-right",
        view: 16.0,
        body: r#"<rect x="2" y="2.5" width="12" height="11" rx="2" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M10 2.5V13.5" stroke="currentColor" stroke-width="1.3"/>"#,
    };

    pub static SAFE_AREA: Icon = Icon {
        name: "genshorts-safe-area",
        view: 16.0,
        body: r#"<rect x="2" y="2" width="12" height="12" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.2"/><rect x="4.5" y="4.5" width="7" height="7" rx="0.8" fill="none" stroke="currentColor" stroke-width="1.1" stroke-dasharray="1.6 1.4"/>"#,
    };

    pub static SCISSORS: Icon = Icon {
        name: "genshorts-scissors",
        view: 16.0,
        body: r#"<circle cx="4.5" cy="4.5" r="2" fill="none" stroke="currentColor" stroke-width="1.3"/><circle cx="4.5" cy="11.5" r="2" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M6.1 5.6L13 11.2M6.1 10.4L13 4.8" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
    };

    pub static TRASH: Icon = Icon {
        name: "genshorts-trash",
        view: 16.0,
        body: r#"<path d="M2.8 4.2H13.2M6 4.2V2.8A.6.6 0 0 1 6.6 2.2H9.4A.6.6 0 0 1 10 2.8V4.2M4.3 4.2L4.9 12.8A1 1 0 0 0 5.9 13.7H10.1A1 1 0 0 0 11.1 12.8L11.7 4.2" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static PAPERCLIP: Icon = Icon {
        name: "genshorts-paperclip",
        view: 16.0,
        body: r#"<path d="M12.5 7.2L7.4 12.3A3 3 0 0 1 3.1 8.1L8.5 2.7A2 2 0 0 1 11.3 5.5L6.1 10.7A1 1 0 0 1 4.7 9.3L9.4 4.6" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static ARROW_UP: Icon = Icon {
        name: "genshorts-arrow-up",
        view: 16.0,
        body: r#"<path d="M8 12.8V3.5M4.2 7.2L8 3.2L11.8 7.2" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static STOP: Icon = Icon {
        name: "genshorts-stop",
        view: 16.0,
        body: r#"<rect x="4" y="4" width="8" height="8" rx="1.6" fill="currentColor"/>"#,
    };

    pub static PLUS: Icon = Icon {
        name: "genshorts-plus",
        view: 16.0,
        body: r#"<path d="M8 3.2V12.8M3.2 8H12.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#,
    };

    pub static MINUS: Icon = Icon {
        name: "genshorts-minus",
        view: 16.0,
        body: r#"<path d="M3.2 8H12.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#,
    };

    pub static FILM: Icon = Icon {
        name: "genshorts-film",
        view: 16.0,
        body: r#"<rect x="2" y="3" width="12" height="10" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M5 3V13M11 3V13M2 8H14M2 5.5H5M2 10.5H5M11 5.5H14M11 10.5H14" stroke="currentColor" stroke-width="1.1"/>"#,
    };

    pub static MUSIC: Icon = Icon {
        name: "genshorts-music",
        view: 16.0,
        body: r#"<path d="M6.5 11.8V4.2L12.5 3V10.5" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/><circle cx="4.8" cy="11.8" r="1.7" fill="none" stroke="currentColor" stroke-width="1.3"/><circle cx="10.8" cy="10.5" r="1.7" fill="none" stroke="currentColor" stroke-width="1.3"/>"#,
    };

    pub static TYPE_T: Icon = Icon {
        name: "genshorts-type",
        view: 16.0,
        body: r#"<path d="M3 4V3H13V4M8 3V13M6 13H10" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static CAPTIONS: Icon = Icon {
        name: "genshorts-captions",
        view: 16.0,
        body: r#"<rect x="1.8" y="3" width="12.4" height="10" rx="1.8" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M4.5 9.8H7.5M9.2 9.8H11.5M4.5 7.2H9.2M10.8 7.2H11.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
    };

    pub static VOLUME: Icon = Icon {
        name: "genshorts-volume",
        view: 16.0,
        body: r#"<path d="M3 6.2H5.5L8.8 3.5V12.5L5.5 9.8H3Z" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path d="M11 5.8A3.2 3.2 0 0 1 11 10.2M12.6 4A5.5 5.5 0 0 1 12.6 12" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#,
    };

    pub static VOLUME_OFF: Icon = Icon {
        name: "genshorts-volume-off",
        view: 16.0,
        body: r#"<path d="M3 6.2H5.5L8.8 3.5V12.5L5.5 9.8H3Z" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path d="M10.8 6.2L13.8 9.8M13.8 6.2L10.8 9.8" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
    };

    pub static EYE: Icon = Icon {
        name: "genshorts-eye",
        view: 16.0,
        body: r#"<path d="M1.5 8S4 3.8 8 3.8S14.5 8 14.5 8S12 12.2 8 12.2S1.5 8 1.5 8Z" fill="none" stroke="currentColor" stroke-width="1.2"/><circle cx="8" cy="8" r="1.8" fill="none" stroke="currentColor" stroke-width="1.2"/>"#,
    };

    pub static EYE_OFF: Icon = Icon {
        name: "genshorts-eye-off",
        view: 16.0,
        body: r#"<path d="M2.2 2.2L13.8 13.8M6.2 4.1A6.8 6.8 0 0 1 8 3.8C12 3.8 14.5 8 14.5 8A10 10 0 0 1 12.2 10.6M9.8 11.9A6 6 0 0 1 8 12.2C4 12.2 1.5 8 1.5 8A10 10 0 0 1 3.8 5.4" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#,
    };

    pub static LOCK: Icon = Icon {
        name: "genshorts-lock",
        view: 16.0,
        body: r#"<rect x="3.5" y="7" width="9" height="6.5" rx="1.2" fill="none" stroke="currentColor" stroke-width="1.2"/><path d="M5.5 7V4.8A2.5 2.5 0 0 1 10.5 4.8V7" fill="none" stroke="currentColor" stroke-width="1.2"/>"#,
    };

    /// Two shots meeting.
    pub static TRANSITION: Icon = Icon {
        name: "genshorts-transition",
        view: 16.0,
        body: r#"<path d="M2.5 3.5L8 8L2.5 12.5V3.5ZM13.5 3.5L8 8L13.5 12.5V3.5Z" fill="currentColor"/>"#,
    };

    pub static MAGNET: Icon = Icon {
        name: "genshorts-magnet",
        view: 16.0,
        body: r#"<path d="M4 3V8.2A4 4 0 0 0 12 8.2V3" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/><path d="M2.8 5.5H5.2M10.8 5.5H13.2" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#,
    };

    pub static STAR: Icon = Icon {
        name: "genshorts-star",
        view: 16.0,
        body: r#"<path d="M8 1.9L9.85 5.75L14.1 6.3L11 9.25L11.75 13.45L8 11.4L4.25 13.45L5 9.25L1.9 6.3L6.15 5.75Z" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/>"#,
    };

    pub static STAR_FILLED: Icon = Icon {
        name: "genshorts-star-filled",
        view: 16.0,
        body: r#"<path d="M8 1.9L9.85 5.75L14.1 6.3L11 9.25L11.75 13.45L8 11.4L4.25 13.45L5 9.25L1.9 6.3L6.15 5.75Z" fill="currentColor" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/>"#,
    };

    pub static CHEVRON_RIGHT: Icon = Icon {
        name: "genshorts-chevron-right",
        view: 16.0,
        body: r#"<path d="M6.2 3.8L10.4 8L6.2 12.2" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static CHEVRON_DOWN: Icon = Icon {
        name: "genshorts-chevron-down",
        view: 16.0,
        body: r#"<path d="M4.2 6.2L8 10L11.8 6.2" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static COMMENT: Icon = Icon {
        name: "genshorts-comment",
        view: 16.0,
        body: r#"<path d="M3.5 2.8H12.5A1.3 1.3 0 0 1 13.8 4.1V9.9A1.3 1.3 0 0 1 12.5 11.2H7.6L4.6 13.6V11.2H3.5A1.3 1.3 0 0 1 2.2 9.9V4.1A1.3 1.3 0 0 1 3.5 2.8Z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"/>"#,
    };

    pub static CLOSE: Icon = Icon {
        name: "genshorts-close",
        view: 16.0,
        body: r#"<path d="M4.2 4.2L11.8 11.8M11.8 4.2L4.2 11.8" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#,
    };

    pub static FOLDER: Icon = Icon {
        name: "genshorts-folder",
        view: 16.0,
        body: r#"<path d="M2 4.5A1.2 1.2 0 0 1 3.2 3.3H6.2L7.6 4.8H12.8A1.2 1.2 0 0 1 14 6V11.8A1.2 1.2 0 0 1 12.8 13H3.2A1.2 1.2 0 0 1 2 11.8Z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"/>"#,
    };

    pub static COPY: Icon = Icon {
        name: "genshorts-copy",
        view: 16.0,
        body: r#"<rect x="5.5" y="5.5" width="7.8" height="7.8" rx="1.2" fill="none" stroke="currentColor" stroke-width="1.2"/><path d="M3.5 10.5H2.8A.8.8 0 0 1 2 9.7V2.8A.8.8 0 0 1 2.8 2H9.7A.8.8 0 0 1 10.5 2.8V3.5" fill="none" stroke="currentColor" stroke-width="1.2"/>"#,
    };

    pub static SPARKLE: Icon = Icon {
        name: "genshorts-sparkle",
        view: 16.0,
        body: r#"<path d="M8 1.8Q9.4 6.6 14.2 8Q9.4 9.4 8 14.2Q6.6 9.4 1.8 8Q6.6 6.6 8 1.8Z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"/>"#,
    };

    pub static CHECK: Icon = Icon {
        name: "genshorts-check",
        view: 16.0,
        body: r#"<path d="M3.5 8.4L6.6 11.5L12.6 4.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static UPLOAD: Icon = Icon {
        name: "genshorts-upload",
        view: 16.0,
        body: r#"<path d="M8 10.8V3.2M4.8 6.4L8 3.2L11.2 6.4" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/><path d="M2.8 11.2V12.5A1 1 0 0 0 3.8 13.5H12.2A1 1 0 0 0 13.2 12.5V11.2" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#,
    };

    pub static SEARCH: Icon = Icon {
        name: "genshorts-search",
        view: 16.0,
        body: r#"<circle cx="7.2" cy="7.2" r="4.4" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M10.5 10.5L13.6 13.6" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
    };

    pub static ASPECT: Icon = Icon {
        name: "genshorts-aspect",
        view: 16.0,
        body: r#"<rect x="4.5" y="2" width="7" height="12" rx="1.4" fill="none" stroke="currentColor" stroke-width="1.3"/>"#,
    };

    pub static FIT: Icon = Icon {
        name: "genshorts-fit",
        view: 16.0,
        body: r#"<path d="M2.5 5.8V2.8H5.5M10.5 2.8H13.5V5.8M13.5 10.2V13.2H10.5M5.5 13.2H2.5V10.2" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static MARK: Icon = Icon {
        name: "genshorts-mark",
        view: 24.0,
        body: r#"<rect x="3" y="3" width="18" height="18" rx="4.5" fill="none" stroke="currentColor" stroke-width="2"/><path d="M9.5 8V16M14.5 8V16M9.5 12H14.5" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/>"#,
    };

    pub static BRAND_REEL: Icon = Icon {
        name: "genshorts-brand-reel",
        view: 24.0,
        body: r#"<rect x="3" y="3" width="18" height="18" rx="5" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M10 8.5L16 12L10 15.5V8.5Z" fill="currentColor"/>"#,
    };

    pub static FONT: Icon = Icon {
        name: "genshorts-font",
        view: 16.0,
        body: r#"<path d="M3 13L6.8 3H8.2L12 13M4.4 9.5H10.6" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static SLIDERS: Icon = Icon {
        name: "genshorts-sliders",
        view: 16.0,
        body: r#"<path d="M2.5 4.5H13.5M2.5 8H13.5M2.5 11.5H13.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/><circle cx="5.5" cy="4.5" r="1.4" fill="currentColor"/><circle cx="10.5" cy="8" r="1.4" fill="currentColor"/><circle cx="6.5" cy="11.5" r="1.4" fill="currentColor"/>"#,
    };

    pub static IMAGE: Icon = Icon {
        name: "genshorts-image",
        view: 16.0,
        body: r#"<rect x="2" y="2.8" width="12" height="10.4" rx="1.6" fill="none" stroke="currentColor" stroke-width="1.3"/><circle cx="5.5" cy="6.2" r="1.1" fill="currentColor"/><path d="M2.5 11.2L6 8L9 10.6L11.2 8.8L13.5 11.2" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static WAND: Icon = Icon {
        name: "genshorts-wand",
        view: 16.0,
        body: r#"<path d="M3 13L10.8 5.2M9.2 3.6L12.4 6.8M4.5 3V5M3.5 4H5.5M12.5 10V12M11.5 11H13.5" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
    };

    /// The app's own mark, as in `assets/icon.svg`.
    pub static LOGO: Icon = Icon {
        name: "genshorts-logo",
        view: 24.0,
        body: r##"<path d="M17 8V7A3.6 3.6 0 0 0 13.4 3.4H8.6A3.6 3.6 0 0 0 5 7V17A3.6 3.6 0 0 0 8.6 20.6H13.4A3.6 3.6 0 0 0 17 17V15.2" fill="none" stroke="currentColor" stroke-width="2.8" stroke-linecap="round" stroke-linejoin="round"/><path d="M9.6 9.2V14L17.2 11.6Z" fill="currentColor" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/>"##,
    };

    pub static HOME: Icon = Icon {
        name: "genshorts-home",
        view: 16.0,
        body: r#"<rect x="2.5" y="2.5" width="4.5" height="4.5" rx="1" fill="none" stroke="currentColor" stroke-width="1.2"/><rect x="9" y="2.5" width="4.5" height="4.5" rx="1" fill="none" stroke="currentColor" stroke-width="1.2"/><rect x="2.5" y="9" width="4.5" height="4.5" rx="1" fill="none" stroke="currentColor" stroke-width="1.2"/><rect x="9" y="9" width="4.5" height="4.5" rx="1" fill="none" stroke="currentColor" stroke-width="1.2"/>"#,
    };
}

/// Each agent's mark, so it can be told apart at a glance. Claude, OpenAI, Cursor and GitHub are
/// as drawn in T3 Code (MIT); the marks belong to their owners.
pub mod brands {
    use super::Icon;

    pub static CLAUDE: Icon = Icon::svg(
        "genshorts-brand-claude",
        r#"<svg viewBox="0 0 256 257"><path d="m50.228 170.321 50.357-28.257.843-2.463-.843-1.361h-2.462l-8.426-.518-28.775-.778-24.952-1.037-24.175-1.296-6.092-1.297L0 125.796l.583-3.759 5.12-3.434 7.324.648 16.202 1.101 24.304 1.685 17.629 1.037 26.118 2.722h4.148l.583-1.685-1.426-1.037-1.101-1.037-25.147-17.045-27.22-18.017-14.258-10.37-7.713-5.25-3.888-4.925-1.685-10.758 7-7.713 9.397.649 2.398.648 9.527 7.323 20.35 15.75L94.817 91.9l3.889 3.24 1.555-1.102.195-.777-1.75-2.917-14.453-26.118-15.425-26.572-6.87-11.018-1.814-6.61c-.648-2.723-1.102-4.991-1.102-7.778l7.972-10.823L71.42 0 82.05 1.426l4.472 3.888 6.61 15.101 10.694 23.786 16.591 32.34 4.861 9.592 2.592 8.879.973 2.722h1.685v-1.556l1.36-18.211 2.528-22.36 2.463-28.776.843-8.1 4.018-9.722 7.971-5.25 6.222 2.981 5.12 7.324-.713 4.73-3.046 19.768-5.962 30.98-3.889 20.739h2.268l2.593-2.593 10.499-13.934 17.628-22.036 7.778-8.749 9.073-9.657 5.833-4.601h11.018l8.1 12.055-3.628 12.443-11.342 14.388-9.398 12.184-13.48 18.147-8.426 14.518.778 1.166 2.01-.194 30.46-6.481 16.462-2.982 19.637-3.37 8.88 4.148.971 4.213-3.5 8.62-20.998 5.184-24.628 4.926-36.682 8.685-.454.324.519.648 16.526 1.555 7.065.389h17.304l32.21 2.398 8.426 5.574 5.055 6.805-.843 5.184-12.962 6.611-17.498-4.148-40.83-9.721-14-3.5h-1.944v1.167l11.666 11.406 21.387 19.314 26.767 24.887 1.36 6.157-3.434 4.86-3.63-.518-23.526-17.693-9.073-7.972-20.545-17.304h-1.36v1.814l4.73 6.935 25.017 37.59 1.296 11.536-1.814 3.76-6.481 2.268-7.13-1.297-14.647-20.544-15.1-23.138-12.185-20.739-1.49.843-7.194 77.448-3.37 3.953-7.778 2.981-6.48-4.925-3.436-7.972 3.435-15.749 4.148-20.544 3.37-16.333 3.046-20.285 1.815-6.74-.13-.454-1.49.194-15.295 20.999-23.267 31.433-18.406 19.702-4.407 1.75-7.648-3.954.713-7.064 4.277-6.286 25.47-32.405 15.36-20.092 9.917-11.6-.065-1.686h-.583L44.07 198.125l-12.055 1.555-5.185-4.86.648-7.972 2.463-2.593 20.35-13.999-.064.065Z" fill="currentColor"/></svg>"#,
    );

    pub static OPENAI: Icon = Icon::svg(
        "genshorts-brand-openai",
        r#"<svg viewBox="100 100 411 411"><path d="M252.794 108.802C289.191 99.0484 326.265 110.305 351.148 135.135C385.113 126.072 422.85 134.862 449.492 161.505C476.136 188.149 484.925 225.888 475.862 259.85V259.854C500.696 284.735 511.95 321.81 502.198 358.207C492.447 394.602 464.161 421.084 430.215 430.217C421.083 464.162 394.603 492.448 358.206 502.199C321.812 511.951 284.734 500.693 259.852 475.864C225.887 484.927 188.15 476.137 161.507 449.495C134.864 422.851 126.073 385.111 135.136 351.149C110.304 326.266 99.0496 289.192 108.801 252.795C118.552 216.4 146.84 189.918 180.784 180.785C189.917 146.841 216.396 118.553 252.794 108.802ZM374.292 407.145C374.292 411.271 372.092 415.086 368.517 417.148L283.723 466.102C302.487 480.585 327.555 486.459 352.217 479.852C386.997 470.532 410.068 439.312 410.555 405.006V317.717C410.555 315.08 409.125 312.621 406.843 311.303L374.292 292.509V407.145ZM251.868 415.897C248.296 417.959 243.893 417.959 240.317 415.897L155.526 366.942C152.366 390.436 159.811 415.08 177.866 433.136H177.863C203.325 458.594 241.896 462.962 271.85 446.232L347.449 402.586C349.735 401.268 351.148 398.8 351.148 396.163V358.579L251.868 415.897ZM368.602 220.628C366.319 219.309 363.474 219.318 361.191 220.637L328.641 239.431L427.921 296.749C431.496 298.811 433.697 302.627 433.697 306.752V404.661C455.622 395.654 473.244 376.881 479.851 352.218C489.169 317.442 473.668 281.85 444.201 264.274L368.602 220.628ZM177.303 206.34C155.377 215.348 137.756 234.122 131.148 258.783C121.832 293.561 137.331 329.153 166.799 346.727L242.398 390.373C244.68 391.692 247.525 391.684 249.807 390.366L282.357 371.572L183.078 314.253C179.504 312.189 177.303 308.375 177.303 304.251V206.34ZM259.849 279.145V331.858L305.5 358.213L351.15 331.858V279.145L305.5 252.789L259.849 279.145ZM327.276 144.9C308.512 130.418 283.445 124.543 258.782 131.15C224.002 140.471 200.931 171.691 200.445 205.995V293.286C200.445 295.923 201.875 298.381 204.158 299.7L236.707 318.493V203.856C236.707 199.731 238.909 195.916 242.483 193.853L327.276 144.9ZM433.137 177.867C407.675 152.407 369.103 148.038 339.149 164.769L263.55 208.415C261.265 209.734 259.852 212.202 259.852 214.838V252.423L359.132 195.105C362.703 193.041 367.108 193.041 370.682 195.105L455.473 244.06C458.635 220.567 451.189 195.922 433.135 177.867H433.137Z" fill="currentColor" fill-rule="evenodd"/></svg>"#,
    );

    pub static CURSOR: Icon = Icon::svg(
        "genshorts-brand-cursor",
        r#"<svg viewBox="0 0 466.73 532.09"><path d="M457.43,125.94L244.42,2.96c-6.84-3.95-15.28-3.95-22.12,0L9.3,125.94c-5.75,3.32-9.3,9.46-9.3,16.11v247.99c0,6.65,3.55,12.79,9.3,16.11l213.01,122.98c6.84,3.95,15.28,3.95,22.12,0l213.01-122.98c5.75-3.32,9.3-9.46,9.3-16.11v-247.99c0-6.65-3.55-12.79-9.3-16.11h-.01ZM444.05,151.99l-205.63,356.16c-1.39,2.4-5.06,1.42-5.06-1.36v-233.21c0-4.66-2.49-8.97-6.53-11.31L24.87,145.67c-2.4-1.39-1.42-5.06,1.36-5.06h411.26c5.84,0,9.49,6.33,6.57,11.39h-.01Z" fill="currentColor"/></svg>"#,
    );

    pub static GITHUB: Icon = Icon::svg(
        "genshorts-brand-github",
        r#"<svg viewBox="0 0 24 24"><path d="M12 .297c-6.63 0-12 5.373-12 12 0 5.303 3.438 9.8 8.205 11.385.6.113.82-.258.82-.577 0-.285-.01-1.04-.015-2.04-3.338.724-4.042-1.61-4.042-1.61C4.422 18.07 3.633 17.7 3.633 17.7c-1.087-.744.084-.729.084-.729 1.205.084 1.838 1.236 1.838 1.236 1.07 1.835 2.809 1.305 3.495.998.108-.776.417-1.305.76-1.605-2.665-.3-5.466-1.332-5.466-5.93 0-1.31.465-2.38 1.235-3.22-.135-.303-.54-1.523.105-3.176 0 0 1.005-.322 3.3 1.23.96-.267 1.98-.399 3-.405 1.02.006 2.04.138 3 .405 2.28-1.552 3.285-1.23 3.285-1.23.645 1.653.24 2.873.12 3.176.765.84 1.23 1.91 1.23 3.22 0 4.61-2.805 5.625-5.475 5.92.42.36.81 1.096.81 2.22 0 1.606-.015 2.896-.015 3.286 0 .315.21.69.825.57C20.565 22.092 24 17.592 24 12.297c0-6.627-5.373-12-12-12" fill="currentColor"/></svg>"#,
    );

    pub static OPENCODE: Icon = Icon::svg(
        "genshorts-brand-opencode",
        r#"<svg viewBox="-4 0 40 40"><path d="M24 8H8V32H24V8ZM32 40H0V0H32V40Z" fill="currentColor" fill-rule="evenodd"/></svg>"#,
    );

    pub static ANTIGRAVITY: Icon = Icon::svg(
        "genshorts-brand-antigravity",
        r#"<svg viewBox="0 0 24 24"><path d="M12 3C8.2 3 7.2 8.4 5.8 12.8C4.7 16.3 3 19.2 2 20.6C3.6 21.4 5.6 20.6 7.2 18.6C8.8 16.6 10 14.6 12 14.6C14 14.6 15.2 16.6 16.8 18.6C18.4 20.6 20.4 21.4 22 20.6C21 19.2 19.3 16.3 18.2 12.8C16.8 8.4 15.8 3 12 3Z" fill="currentColor"/></svg>"#,
    );

    pub static GEMINI: Icon = Icon::svg(
        "genshorts-brand-gemini",
        r#"<svg viewBox="0 0 24 24"><path d="M12 1C12.6 7.4 16.6 11.4 23 12C16.6 12.6 12.6 16.6 12 23C11.4 16.6 7.4 12.6 1 12C7.4 11.4 11.4 7.4 12 1Z" fill="currentColor"/></svg>"#,
    );
}
