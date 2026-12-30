//! Visual theme ("T3 Code for video"): calm, dense, near-monochrome surfaces, 1 px hairlines,
//! one restrained accent, 13 pt UI typography, 8 pt spacing rhythm, crisp stroke vector icons.

use rune::{Color, Icon, TextStyle};
use rune_kit::{
    ControlSize, Kit, KitEnv, KitTheme, PaletteFocus, PaletteSeed, Radius,
};

/// Semantic tokens for timeline lanes and subtle chrome not covered by `Kit`.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub struct T3VideoTokens {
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

impl T3VideoTokens {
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

pub fn t3video_theme() -> KitTheme {
    KitTheme::new(build_kit)
}

pub fn build_kit(env: &KitEnv) -> Kit {
    let t = T3VideoTokens::for_scheme(env.dark);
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
    k.c.layer_02 = if env.dark { Color::srgb(0x1b1b1f) } else { Color::srgb(0xf1f1f3) };
    k.c.layer_03 = if env.dark { Color::srgb(0x232328) } else { Color::srgb(0xe8e8ec) };
    k.c.layer_04 = if env.dark { Color::srgb(0x2c2c33) } else { Color::srgb(0xdfdfe5) };
    k.c.bg_button_neutral = if env.dark { Color::srgb(0x1e1e23) } else { Color::srgb(0xeeeeef) };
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
    k.c.hover = if env.dark { Color::srgba(0xffffff0f) } else { Color::srgba(0x0000000b) };
    k.c.pressed = if env.dark { Color::srgba(0xffffff1a) } else { Color::srgba(0x00000014) };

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

/// Crisp 16×16 stroke vector icons for T3 Video Editor (no emojis anywhere).
#[allow(dead_code)]
pub mod icons {
    use super::Icon;

    pub static PLAY: Icon = Icon {
        name: "t3video-play",
        view: 16.0,
        body: r#"<path d="M5 3.5L12.5 8L5 12.5V3.5Z" fill="currentColor"/>"#,
    };

    pub static PAUSE: Icon = Icon {
        name: "t3video-pause",
        view: 16.0,
        body: r#"<rect x="4" y="3" width="2.8" height="10" rx="0.8" fill="currentColor"/><rect x="9.2" y="3" width="2.8" height="10" rx="0.8" fill="currentColor"/>"#,
    };

    pub static SKIP_START: Icon = Icon {
        name: "t3video-skip-start",
        view: 16.0,
        body: r#"<rect x="3.5" y="3.5" width="1.5" height="9" rx="0.6" fill="currentColor"/><path d="M12 3.8L6.2 8L12 12.2V3.8Z" fill="currentColor"/>"#,
    };

    pub static STEP_BACK: Icon = Icon {
        name: "t3video-step-back",
        view: 16.0,
        body: r#"<path d="M10.2 3.8L5.2 8L10.2 12.2" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static STEP_FWD: Icon = Icon {
        name: "t3video-step-fwd",
        view: 16.0,
        body: r#"<path d="M5.8 3.8L10.8 8L5.8 12.2" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static UNDO: Icon = Icon {
        name: "t3video-undo",
        view: 16.0,
        body: r#"<path d="M3.2 6.8H9.8A3.2 3.2 0 0 1 13 10A3.2 3.2 0 0 1 9.8 13.2H7" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/><path d="M5.8 4L2.8 6.8L5.8 9.6" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static REDO: Icon = Icon {
        name: "t3video-redo",
        view: 16.0,
        body: r#"<path d="M12.8 6.8H6.2A3.2 3.2 0 0 0 3 10A3.2 3.2 0 0 0 6.2 13.2H9" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/><path d="M10.2 4L13.2 6.8L10.2 9.6" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static EXPORT: Icon = Icon {
        name: "t3video-export",
        view: 16.0,
        body: r#"<path d="M8 2.8V10.2M5 5.6L8 2.6L11 5.6" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/><path d="M3 10.2V12.5A1.2 1.2 0 0 0 4.2 13.7H11.8A1.2 1.2 0 0 0 13 12.5V10.2" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#,
    };

    pub static PANEL_RIGHT: Icon = Icon {
        name: "t3video-panel-right",
        view: 16.0,
        body: r#"<rect x="2" y="2.5" width="12" height="11" rx="2" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M10 2.5V13.5" stroke="currentColor" stroke-width="1.3"/>"#,
    };

    pub static SAFE_AREA: Icon = Icon {
        name: "t3video-safe-area",
        view: 16.0,
        body: r#"<rect x="2" y="2" width="12" height="12" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.2"/><rect x="4.5" y="4.5" width="7" height="7" rx="0.8" fill="none" stroke="currentColor" stroke-width="1.1" stroke-dasharray="1.6 1.4"/>"#,
    };

    pub static SCISSORS: Icon = Icon {
        name: "t3video-scissors",
        view: 16.0,
        body: r#"<circle cx="4.5" cy="4.5" r="2" fill="none" stroke="currentColor" stroke-width="1.3"/><circle cx="4.5" cy="11.5" r="2" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M6.1 5.6L13 11.2M6.1 10.4L13 4.8" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
    };

    pub static TRASH: Icon = Icon {
        name: "t3video-trash",
        view: 16.0,
        body: r#"<path d="M2.8 4.2H13.2M6 4.2V2.8A.6.6 0 0 1 6.6 2.2H9.4A.6.6 0 0 1 10 2.8V4.2M4.3 4.2L4.9 12.8A1 1 0 0 0 5.9 13.7H10.1A1 1 0 0 0 11.1 12.8L11.7 4.2" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static PAPERCLIP: Icon = Icon {
        name: "t3video-paperclip",
        view: 16.0,
        body: r#"<path d="M12.5 7.2L7.4 12.3A3 3 0 0 1 3.1 8.1L8.5 2.7A2 2 0 0 1 11.3 5.5L6.1 10.7A1 1 0 0 1 4.7 9.3L9.4 4.6" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static ARROW_UP: Icon = Icon {
        name: "t3video-arrow-up",
        view: 16.0,
        body: r#"<path d="M8 12.8V3.5M4.2 7.2L8 3.2L11.8 7.2" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static STOP: Icon = Icon {
        name: "t3video-stop",
        view: 16.0,
        body: r#"<rect x="4" y="4" width="8" height="8" rx="1.6" fill="currentColor"/>"#,
    };

    pub static PLUS: Icon = Icon {
        name: "t3video-plus",
        view: 16.0,
        body: r#"<path d="M8 3.2V12.8M3.2 8H12.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#,
    };

    pub static MINUS: Icon = Icon {
        name: "t3video-minus",
        view: 16.0,
        body: r#"<path d="M3.2 8H12.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#,
    };

    pub static FILM: Icon = Icon {
        name: "t3video-film",
        view: 16.0,
        body: r#"<rect x="2" y="3" width="12" height="10" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M5 3V13M11 3V13M2 8H14M2 5.5H5M2 10.5H5M11 5.5H14M11 10.5H14" stroke="currentColor" stroke-width="1.1"/>"#,
    };

    pub static MUSIC: Icon = Icon {
        name: "t3video-music",
        view: 16.0,
        body: r#"<path d="M6.5 11.8V4.2L12.5 3V10.5" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/><circle cx="4.8" cy="11.8" r="1.7" fill="none" stroke="currentColor" stroke-width="1.3"/><circle cx="10.8" cy="10.5" r="1.7" fill="none" stroke="currentColor" stroke-width="1.3"/>"#,
    };

    pub static TYPE_T: Icon = Icon {
        name: "t3video-type",
        view: 16.0,
        body: r#"<path d="M3 4V3H13V4M8 3V13M6 13H10" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static CAPTIONS: Icon = Icon {
        name: "t3video-captions",
        view: 16.0,
        body: r#"<rect x="1.8" y="3" width="12.4" height="10" rx="1.8" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M4.5 9.8H7.5M9.2 9.8H11.5M4.5 7.2H9.2M10.8 7.2H11.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
    };

    pub static VOLUME: Icon = Icon {
        name: "t3video-volume",
        view: 16.0,
        body: r#"<path d="M3 6.2H5.5L8.8 3.5V12.5L5.5 9.8H3Z" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path d="M11 5.8A3.2 3.2 0 0 1 11 10.2M12.6 4A5.5 5.5 0 0 1 12.6 12" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#,
    };

    pub static VOLUME_OFF: Icon = Icon {
        name: "t3video-volume-off",
        view: 16.0,
        body: r#"<path d="M3 6.2H5.5L8.8 3.5V12.5L5.5 9.8H3Z" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path d="M10.8 6.2L13.8 9.8M13.8 6.2L10.8 9.8" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
    };

    pub static EYE: Icon = Icon {
        name: "t3video-eye",
        view: 16.0,
        body: r#"<path d="M1.5 8S4 3.8 8 3.8S14.5 8 14.5 8S12 12.2 8 12.2S1.5 8 1.5 8Z" fill="none" stroke="currentColor" stroke-width="1.2"/><circle cx="8" cy="8" r="1.8" fill="none" stroke="currentColor" stroke-width="1.2"/>"#,
    };

    pub static EYE_OFF: Icon = Icon {
        name: "t3video-eye-off",
        view: 16.0,
        body: r#"<path d="M2.2 2.2L13.8 13.8M6.2 4.1A6.8 6.8 0 0 1 8 3.8C12 3.8 14.5 8 14.5 8A10 10 0 0 1 12.2 10.6M9.8 11.9A6 6 0 0 1 8 12.2C4 12.2 1.5 8 1.5 8A10 10 0 0 1 3.8 5.4" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#,
    };

    pub static LOCK: Icon = Icon {
        name: "t3video-lock",
        view: 16.0,
        body: r#"<rect x="3.5" y="7" width="9" height="6.5" rx="1.2" fill="none" stroke="currentColor" stroke-width="1.2"/><path d="M5.5 7V4.8A2.5 2.5 0 0 1 10.5 4.8V7" fill="none" stroke="currentColor" stroke-width="1.2"/>"#,
    };

    pub static MAGNET: Icon = Icon {
        name: "t3video-magnet",
        view: 16.0,
        body: r#"<path d="M4 3V8.2A4 4 0 0 0 12 8.2V3" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/><path d="M2.8 5.5H5.2M10.8 5.5H13.2" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#,
    };

    pub static CHEVRON_DOWN: Icon = Icon {
        name: "t3video-chevron-down",
        view: 16.0,
        body: r#"<path d="M4.2 6.2L8 10L11.8 6.2" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static CLOSE: Icon = Icon {
        name: "t3video-close",
        view: 16.0,
        body: r#"<path d="M4.2 4.2L11.8 11.8M11.8 4.2L4.2 11.8" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#,
    };

    pub static FOLDER: Icon = Icon {
        name: "t3video-folder",
        view: 16.0,
        body: r#"<path d="M2 4.5A1.2 1.2 0 0 1 3.2 3.3H6.2L7.6 4.8H12.8A1.2 1.2 0 0 1 14 6V11.8A1.2 1.2 0 0 1 12.8 13H3.2A1.2 1.2 0 0 1 2 11.8Z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"/>"#,
    };

    pub static COPY: Icon = Icon {
        name: "t3video-copy",
        view: 16.0,
        body: r#"<rect x="5.5" y="5.5" width="7.8" height="7.8" rx="1.2" fill="none" stroke="currentColor" stroke-width="1.2"/><path d="M3.5 10.5H2.8A.8.8 0 0 1 2 9.7V2.8A.8.8 0 0 1 2.8 2H9.7A.8.8 0 0 1 10.5 2.8V3.5" fill="none" stroke="currentColor" stroke-width="1.2"/>"#,
    };

    pub static SPARKLE: Icon = Icon {
        name: "t3video-sparkle",
        view: 16.0,
        body: r#"<path d="M8 1.8Q9.4 6.6 14.2 8Q9.4 9.4 8 14.2Q6.6 9.4 1.8 8Q6.6 6.6 8 1.8Z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"/>"#,
    };

    pub static CHECK: Icon = Icon {
        name: "t3video-check",
        view: 16.0,
        body: r#"<path d="M3.5 8.4L6.6 11.5L12.6 4.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static UPLOAD: Icon = Icon {
        name: "t3video-upload",
        view: 16.0,
        body: r#"<path d="M8 10.8V3.2M4.8 6.4L8 3.2L11.2 6.4" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/><path d="M2.8 11.2V12.5A1 1 0 0 0 3.8 13.5H12.2A1 1 0 0 0 13.2 12.5V11.2" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#,
    };

    pub static SEARCH: Icon = Icon {
        name: "t3video-search",
        view: 16.0,
        body: r#"<circle cx="7.2" cy="7.2" r="4.4" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M10.5 10.5L13.6 13.6" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
    };

    pub static ASPECT: Icon = Icon {
        name: "t3video-aspect",
        view: 16.0,
        body: r#"<rect x="4.5" y="2" width="7" height="12" rx="1.4" fill="none" stroke="currentColor" stroke-width="1.3"/>"#,
    };

    pub static FIT: Icon = Icon {
        name: "t3video-fit",
        view: 16.0,
        body: r#"<path d="M2.5 5.8V2.8H5.5M10.5 2.8H13.5V5.8M13.5 10.2V13.2H10.5M5.5 13.2H2.5V10.2" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static MARK: Icon = Icon {
        name: "t3video-mark",
        view: 24.0,
        body: r#"<rect x="3" y="3" width="18" height="18" rx="4.5" fill="none" stroke="currentColor" stroke-width="2"/><path d="M9.5 8V16M14.5 8V16M9.5 12H14.5" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/>"#,
    };

    pub static BRAND_REEL: Icon = Icon {
        name: "t3video-brand-reel",
        view: 24.0,
        body: r#"<rect x="3" y="3" width="18" height="18" rx="5" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M10 8.5L16 12L10 15.5V8.5Z" fill="currentColor"/>"#,
    };

    pub static FONT: Icon = Icon {
        name: "t3video-font",
        view: 16.0,
        body: r#"<path d="M3 13L6.8 3H8.2L12 13M4.4 9.5H10.6" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static SLIDERS: Icon = Icon {
        name: "t3video-sliders",
        view: 16.0,
        body: r#"<path d="M2.5 4.5H13.5M2.5 8H13.5M2.5 11.5H13.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/><circle cx="5.5" cy="4.5" r="1.4" fill="currentColor"/><circle cx="10.5" cy="8" r="1.4" fill="currentColor"/><circle cx="6.5" cy="11.5" r="1.4" fill="currentColor"/>"#,
    };

    pub static IMAGE: Icon = Icon {
        name: "t3video-image",
        view: 16.0,
        body: r#"<rect x="2" y="2.8" width="12" height="10.4" rx="1.6" fill="none" stroke="currentColor" stroke-width="1.3"/><circle cx="5.5" cy="6.2" r="1.1" fill="currentColor"/><path d="M2.5 11.2L6 8L9 10.6L11.2 8.8L13.5 11.2" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };

    pub static WAND: Icon = Icon {
        name: "t3video-wand",
        view: 16.0,
        body: r#"<path d="M3 13L10.8 5.2M9.2 3.6L12.4 6.8M4.5 3V5M3.5 4H5.5M12.5 10V12M11.5 11H13.5" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
    };
}
