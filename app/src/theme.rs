//! Visual theme: calm, dense, near-monochrome surfaces, 1 px hairlines,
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
        body: r##"<path d="M10.6 4.2H7.8A3.6 3.6 0 0 0 4.2 7.8V17.8A3.6 3.6 0 0 0 7.8 21.4H12.6A3.6 3.6 0 0 0 16.2 17.8V14" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"/><path d="M8.7 10.9V15.3L12.4 13.1Z" fill="currentColor" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path d="M17 1.6Q17.8 6 22.2 6.8Q17.8 7.6 17 12Q16.2 7.6 11.8 6.8Q16.2 6 17 1.6Z" fill="currentColor"/>"##,
    };

    pub static HOME: Icon = Icon {
        name: "genshorts-home",
        view: 16.0,
        body: r#"<rect x="2.5" y="2.5" width="4.5" height="4.5" rx="1" fill="none" stroke="currentColor" stroke-width="1.2"/><rect x="9" y="2.5" width="4.5" height="4.5" rx="1" fill="none" stroke="currentColor" stroke-width="1.2"/><rect x="2.5" y="9" width="4.5" height="4.5" rx="1" fill="none" stroke="currentColor" stroke-width="1.2"/><rect x="9" y="9" width="4.5" height="4.5" rx="1" fill="none" stroke="currentColor" stroke-width="1.2"/>"#,
    };
}

/// Each agent's mark, so it can be told apart at a glance. Claude, OpenAI, Cursor, GitHub
/// and Meta are as drawn in Simple Icons (CC0); the marks belong to their owners.
pub mod brands {
    use super::Icon;

    pub static CLAUDE: Icon = Icon::svg(
        "genshorts-brand-claude",
        r#"<svg viewBox="0 0 24 24"><path d="m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z" fill="currentColor"/></svg>"#,
    );

    pub static OPENAI: Icon = Icon::svg(
        "genshorts-brand-openai",
        r#"<svg viewBox="0 0 24 24"><path d="M22.2819 9.8211a5.9847 5.9847 0 0 0-.5157-4.9108 6.0462 6.0462 0 0 0-6.5098-2.9A6.0651 6.0651 0 0 0 4.9807 4.1818a5.9847 5.9847 0 0 0-3.9977 2.9 6.0462 6.0462 0 0 0 .7427 7.0966 5.98 5.98 0 0 0 .511 4.9107 6.051 6.051 0 0 0 6.5146 2.9001A5.9847 5.9847 0 0 0 13.2599 24a6.0557 6.0557 0 0 0 5.7718-4.2058 5.9894 5.9894 0 0 0 3.9977-2.9001 6.0557 6.0557 0 0 0-.7475-7.0729zm-9.022 12.6081a4.4755 4.4755 0 0 1-2.8764-1.0408l.1419-.0804 4.7783-2.7582a.7948.7948 0 0 0 .3927-.6813v-6.7369l2.02 1.1686a.071.071 0 0 1 .038.052v5.5826a4.504 4.504 0 0 1-4.4945 4.4944zm-9.6607-4.1254a4.4708 4.4708 0 0 1-.5346-3.0137l.142.0852 4.783 2.7582a.7712.7712 0 0 0 .7806 0l5.8428-3.3685v2.3324a.0804.0804 0 0 1-.0332.0615L9.74 19.9502a4.4992 4.4992 0 0 1-6.1408-1.6464zM2.3408 7.8956a4.485 4.485 0 0 1 2.3655-1.9728V11.6a.7664.7664 0 0 0 .3879.6765l5.8144 3.3543-2.0201 1.1685a.0757.0757 0 0 1-.071 0l-4.8303-2.7865A4.504 4.504 0 0 1 2.3408 7.872zm16.5963 3.8558L13.1038 8.364 15.1192 7.2a.0757.0757 0 0 1 .071 0l4.8303 2.7913a4.4944 4.4944 0 0 1-.6765 8.1042v-5.6772a.79.79 0 0 0-.407-.667zm2.0107-3.0231l-.142-.0852-4.7735-2.7818a.7759.7759 0 0 0-.7854 0L9.409 9.2297V6.8974a.0662.0662 0 0 1 .0284-.0615l4.8303-2.7866a4.4992 4.4992 0 0 1 6.6802 4.66zM8.3065 12.863l-2.02-1.1638a.0804.0804 0 0 1-.038-.0567V6.0742a4.4992 4.4992 0 0 1 7.3757-3.4537l-.142.0805L8.704 5.459a.7948.7948 0 0 0-.3927.6813zm1.0976-2.3654l2.602-1.4998 2.6069 1.4998v2.9994l-2.5974 1.4997-2.6067-1.4997Z" fill="currentColor"/></svg>"#,
    );

    pub static CURSOR: Icon = Icon::svg(
        "genshorts-brand-cursor",
        r#"<svg viewBox="0 0 24 24"><path d="M11.503.131 1.891 5.678a.84.84 0 0 0-.42.726v11.188c0 .3.162.575.42.724l9.609 5.55a1 1 0 0 0 .998 0l9.61-5.55a.84.84 0 0 0 .42-.724V6.404a.84.84 0 0 0-.42-.726L12.497.131a1.01 1.01 0 0 0-.996 0M2.657 6.338h18.55c.263 0 .43.287.297.515L12.23 22.918c-.062.107-.229.064-.229-.06V12.335a.59.59 0 0 0-.295-.51l-9.11-5.257c-.109-.063-.064-.23.061-.23" fill="currentColor"/></svg>"#,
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

    pub static META: Icon = Icon::svg(
        "genshorts-brand-meta",
        r#"<svg viewBox="0 0 24 24"><path d="M6.915 4.03c-1.968 0-3.683 1.28-4.871 3.113C.704 9.208 0 11.883 0 14.449c0 .706.07 1.369.21 1.973a6.624 6.624 0 0 0 .265.86 5.297 5.297 0 0 0 .371.761c.696 1.159 1.818 1.927 3.593 1.927 1.497 0 2.633-.671 3.965-2.444.76-1.012 1.144-1.626 2.663-4.32l.756-1.339.186-.325c.061.1.121.196.183.3l2.152 3.595c.724 1.21 1.665 2.556 2.47 3.314 1.046.987 1.992 1.22 3.06 1.22 1.075 0 1.876-.355 2.455-.843a3.743 3.743 0 0 0 .81-.973c.542-.939.861-2.127.861-3.745 0-2.72-.681-5.357-2.084-7.45-1.282-1.912-2.957-2.93-4.716-2.93-1.047 0-2.088.467-3.053 1.308-.652.57-1.257 1.29-1.82 2.05-.69-.875-1.335-1.547-1.958-2.056-1.182-.966-2.315-1.303-3.454-1.303zm10.16 2.053c1.147 0 2.188.758 2.992 1.999 1.132 1.748 1.647 4.195 1.647 6.4 0 1.548-.368 2.9-1.839 2.9-.58 0-1.027-.23-1.664-1.004-.496-.601-1.343-1.878-2.832-4.358l-.617-1.028a44.908 44.908 0 0 0-1.255-1.98c.07-.109.141-.224.211-.327 1.12-1.667 2.118-2.602 3.358-2.602zm-10.201.553c1.265 0 2.058.791 2.675 1.446.307.327.737.871 1.234 1.579l-1.02 1.566c-.757 1.163-1.882 3.017-2.837 4.338-1.191 1.649-1.81 1.817-2.486 1.817-.524 0-1.038-.237-1.383-.794-.263-.426-.464-1.13-.464-2.046 0-2.221.63-4.535 1.66-6.088.454-.687.964-1.226 1.533-1.533a2.264 2.264 0 0 1 1.088-.285z" fill="currentColor"/></svg>"#,
    );

    pub static GEMINI: Icon = Icon::svg(
        "genshorts-brand-gemini",
        r#"<svg viewBox="0 0 24 24"><path d="M12 1C12.6 7.4 16.6 11.4 23 12C16.6 12.6 12.6 16.6 12 23C11.4 16.6 7.4 12.6 1 12C7.4 11.4 11.4 7.4 12 1Z" fill="currentColor"/></svg>"#,
    );
}
