//! A small picture for every choice in the editor: camera moves, transitions, effects, framing and
//! the sliders. They sit beside the words, so a choice can be found by eye.

use crate::state::AspectPreset;
use crate::theme::Theme;
use genshorts_core::{EffectKind, Layout, Motion, TransitionKind};
use rune::Icon;

macro_rules! glyphs {
    ($($name:ident $id:literal $body:literal)*) => {
        $(pub static $name: Icon = Icon {
            name: concat!("genshorts-glyph-", $id),
            view: 16.0,
            body: concat!(
                r#"<g fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</g>"
            ),
        };)*
        #[cfg(test)]
        const ALL: &[&Icon] = &[$(&$name),*];
    };
}

glyphs! {
    YOUTUBE "youtube" r#"<rect x="1.6" y="3.4" width="12.8" height="9.2" rx="2.6"/><path d="M6.7 6L10 8L6.7 10Z" fill="currentColor"/>"#
    CUT_START "cut-start" r#"<path d="M7 2.8H4.2V13.2H7M7.6 8H13.4M10.9 5.5L13.4 8L10.9 10.5"/>"#
    CUT_END "cut-end" r#"<path d="M9 2.8H11.8V13.2H9M8.4 8H2.6M5.1 5.5L2.6 8L5.1 10.5"/>"#
    NONE "none" r#"<circle cx="8" cy="8" r="5.3"/><path d="M4.3 11.7L11.7 4.3"/>"#
    ZOOM_IN "zoom-in" r#"<circle cx="7" cy="7" r="4.5"/><path d="M10.4 10.4L13.8 13.8M7 5.1V8.9M5.1 7H8.9"/>"#
    ZOOM_OUT "zoom-out" r#"<circle cx="7" cy="7" r="4.5"/><path d="M10.4 10.4L13.8 13.8M5.1 7H8.9"/>"#
    PAN_LEFT "pan-left" r#"<rect x="6.2" y="3.5" width="7.8" height="9" rx="1.4"/><path d="M4 5.6L1.7 8L4 10.4"/>"#
    PAN_RIGHT "pan-right" r#"<rect x="2" y="3.5" width="7.8" height="9" rx="1.4"/><path d="M12 5.6L14.3 8L12 10.4"/>"#
    TARGET "target" r#"<circle cx="8" cy="8" r="5.5"/><circle cx="8" cy="8" r="2.1" fill="currentColor" stroke="none"/>"#
    WAVES "waves" r#"<path d="M2 6.2C4 4.2 6 4.2 8 6.2S12 8.2 14 6.2M2 10.4C4 8.4 6 8.4 8 10.4S12 12.4 14 10.4"/>"#
    POP "pop" r#"<rect x="5.3" y="5.3" width="5.4" height="5.4" rx="1.2"/><path d="M3.4 3.4L2 2M12.6 3.4L14 2M3.4 12.6L2 14M12.6 12.6L14 14"/>"#
    FROM_LEFT "from-left" r#"<path d="M2 8H9.8M6.8 5L9.8 8L6.8 11M13.2 3V13"/>"#
    FROM_RIGHT "from-right" r#"<path d="M14 8H6.2M9.2 5L6.2 8L9.2 11M2.8 3V13"/>"#
    FROM_BELOW "from-below" r#"<path d="M8 14V6.2M5 9.2L8 6.2L11 9.2M3 2.8H13"/>"#

    FADE "fade" r#"<circle cx="5.9" cy="8" r="3.9"/><circle cx="10.1" cy="8" r="3.9"/>"#
    BLACK "black" r#"<rect x="2.2" y="3.4" width="11.6" height="9.2" rx="1.6" fill="currentColor"/>"#
    BOLT "bolt" r#"<path d="M9 1.9L3.6 9.1H7.6L7 14.1L12.4 6.9H8.4Z"/>"#
    LEFT "left" r#"<path d="M13.2 8H2.8M6.8 4L2.8 8L6.8 12"/>"#
    RIGHT "right" r#"<path d="M2.8 8H13.2M9.2 4L13.2 8L9.2 12"/>"#
    UP "up" r#"<path d="M8 13.2V2.8M4 6.8L8 2.8L12 6.8"/>"#
    DOWN "down" r#"<path d="M8 2.8V13.2M4 9.2L8 13.2L12 9.2"/>"#
    EXPAND "expand" r#"<path d="M9.6 6.4L13.4 2.6M10 2.6H13.4V6M6.4 9.6L2.6 13.4M6 13.4H2.6V10"/>"#
    WHIP "whip" r#"<path d="M2 4.6H7.6M4 8H13.8M2 11.4H7.6M10.6 4.8L13.8 8L10.6 11.2"/>"#
    SPIN "spin" r#"<path d="M13.2 8.4A5.2 5.2 0 1 1 11.4 4.1M11.8 1.7V4.5H9"/>"#
    DROP "drop" r#"<path d="M8 2C8 2 3.7 6.6 3.7 9.6A4.3 4.3 0 0 0 12.3 9.6C12.3 6.6 8 2 8 2Z"/><path d="M6 9.9A2.1 2.1 0 0 0 7.8 11.8"/>"#
    GLITCH "glitch" r#"<path d="M2.6 3H10.4V6.3H2.6ZM5.6 6.3H13.4V9.7H5.6ZM2.6 9.7H10.4V13H2.6Z"/>"#
    IRIS "iris" r#"<rect x="2" y="3" width="12" height="10" rx="1.6"/><circle cx="8" cy="8" r="2.8"/>"#

    SHAKE "shake" r#"<rect x="5.2" y="2.8" width="5.6" height="10.4" rx="1.3"/><path d="M2.6 5.6V10.4M13.4 5.6V10.4"/>"#
    PULSE "pulse" r#"<path d="M1.6 8.4H4.6L6.4 3.8L9.3 12.4L11 8.4H14.4"/>"#
    GLOW "glow" r#"<circle cx="8" cy="8" r="2.6" fill="currentColor"/><circle cx="8" cy="8" r="5.7" stroke-dasharray="1.2 2.38"/>"#
    FOCUS "focus" r#"<path d="M2.4 5.6V3.6A1.2 1.2 0 0 1 3.6 2.4H5.6M10.4 2.4H12.4A1.2 1.2 0 0 1 13.6 3.6V5.6M13.6 10.4V12.4A1.2 1.2 0 0 1 12.4 13.6H10.4M5.6 13.6H3.6A1.2 1.2 0 0 1 2.4 12.4V10.4"/><circle cx="8" cy="8" r="2.2"/>"#
    SPLIT "split" r#"<circle cx="8" cy="5.7" r="3.3"/><circle cx="5.7" cy="9.8" r="3.3"/><circle cx="10.3" cy="9.8" r="3.3"/>"#
    LEAK "leak" r#"<path d="M2.4 6.6A4.2 4.2 0 0 0 6.6 2.4M9.4 3.4L11.4 2.6M8 6.2L10.2 7.4M6.2 8L7.4 10.2M3.4 9.4L2.6 11.4M9.2 9.2L13.4 13.4"/>"#
    BULB "bulb" r#"<path d="M5.8 10.2A4.3 4.3 0 1 1 10.2 10.2V11.4H5.8ZM6.6 13.8H9.4"/>"#
    MIRROR "mirror" r#"<path d="M8 2V14" stroke-dasharray="1.6 2.2"/><path d="M5.8 4.2V11.8H1.8ZM10.2 4.2V11.8H14.2Z"/>"#
    PIXELS "pixels" r#"<path d="M2.5 2.5H6.2V6.2H2.5ZM9.8 2.5H13.5V6.2H9.8ZM6.2 6.2H9.8V9.8H6.2ZM2.5 9.8H6.2V13.5H2.5ZM9.8 9.8H13.5V13.5H9.8Z" fill="currentColor" stroke="none"/>"#

    FILL "fill" r#"<rect x="3.6" y="1.8" width="8.8" height="12.4" rx="1.6"/><rect x="5.5" y="3.7" width="5" height="8.6" rx="0.4" fill="currentColor" stroke="none"/>"#
    WHOLE "whole" r#"<rect x="3.6" y="1.8" width="8.8" height="12.4" rx="1.6"/><rect x="5.5" y="6.2" width="5" height="3.6" rx="0.4" fill="currentColor" stroke="none"/>"#
    SQUARE "square" r#"<rect x="3" y="3" width="10" height="10" rx="1.5"/>"#
    PORTRAIT "portrait" r#"<rect x="3.6" y="2.5" width="8.8" height="11" rx="1.5"/>"#
    WIDE "wide" r#"<rect x="1.6" y="4.4" width="12.8" height="7.2" rx="1.4"/>"#
    BOXED "boxed" r#"<rect x="1.8" y="4.2" width="12.4" height="7.6" rx="1.6"/><path d="M5 8H11"/>"#

    AT_TOP "at-top" r#"<rect x="3.6" y="1.8" width="8.8" height="12.4" rx="1.6"/><rect x="5.2" y="3.4" width="5.6" height="4.2" rx="0.5" fill="currentColor" stroke="none"/>"#
    AT_BOTTOM "at-bottom" r#"<rect x="3.6" y="1.8" width="8.8" height="12.4" rx="1.6"/><rect x="5.2" y="8.4" width="5.6" height="4.2" rx="0.5" fill="currentColor" stroke="none"/>"#
    AT_LEFT "at-left" r#"<rect x="3.6" y="1.8" width="8.8" height="12.4" rx="1.6"/><rect x="5.2" y="3.4" width="2.5" height="9.2" rx="0.5" fill="currentColor" stroke="none"/>"#
    AT_RIGHT "at-right" r#"<rect x="3.6" y="1.8" width="8.8" height="12.4" rx="1.6"/><rect x="8.3" y="3.4" width="2.5" height="9.2" rx="0.5" fill="currentColor" stroke="none"/>"#
    AT_TOP_LEFT "at-top-left" r#"<rect x="3.6" y="1.8" width="8.8" height="12.4" rx="1.6"/><rect x="5.2" y="3.4" width="2.8" height="3.2" rx="0.7" fill="currentColor" stroke="none"/>"#
    AT_TOP_RIGHT "at-top-right" r#"<rect x="3.6" y="1.8" width="8.8" height="12.4" rx="1.6"/><rect x="8" y="3.4" width="2.8" height="3.2" rx="0.7" fill="currentColor" stroke="none"/>"#
    AT_BOTTOM_LEFT "at-bottom-left" r#"<rect x="3.6" y="1.8" width="8.8" height="12.4" rx="1.6"/><rect x="5.2" y="9.4" width="2.8" height="3.2" rx="0.7" fill="currentColor" stroke="none"/>"#
    AT_BOTTOM_RIGHT "at-bottom-right" r#"<rect x="3.6" y="1.8" width="8.8" height="12.4" rx="1.6"/><rect x="8" y="9.4" width="2.8" height="3.2" rx="0.7" fill="currentColor" stroke="none"/>"#
    FRAMED "framed" r#"<rect x="3.6" y="1.8" width="8.8" height="12.4" rx="1.6"/><rect x="5.7" y="5" width="4.6" height="6" rx="1" fill="currentColor" stroke="none"/>"#
    LOOK_ACROSS "look-across" r#"<path d="M4.6 5.4L2 8L4.6 10.6M11.4 5.4L14 8L11.4 10.6"/><circle cx="8" cy="8" r="1.7" fill="currentColor" stroke="none"/>"#
    LOOK_UP "look-up" r#"<path d="M5.4 4.6L8 2L10.6 4.6M5.4 11.4L8 14L10.6 11.4"/><circle cx="8" cy="8" r="1.7" fill="currentColor" stroke="none"/>"#
    SIZE "size" r#"<rect x="2.4" y="7.4" width="6.2" height="6.2" rx="1.2"/><path d="M8.6 2.4H13.6V7.4M13.4 2.6L10.2 5.8"/>"#
    GLIDE "glide" r#"<path d="M2 12.4C6.4 12.4 6 4.4 11 4.4H14M11.6 2L14 4.4L11.6 6.8"/>"#

    TILT "tilt" r#"<path d="M2.3 6.7L11.8 3.6L13.7 9.3L4.2 12.4Z"/>"#
    BEHIND "behind" r#"<circle cx="8" cy="6.4" r="2.5" fill="currentColor" stroke="none"/><path d="M3.6 14.2A4.5 4.5 0 0 1 12.4 14.2Z" fill="currentColor" stroke="none"/><path d="M1.6 3V9M1.6 3H3.6M1.6 6H3M14.4 3V9M14.4 3H12.4M14.4 9H12.6"/>"#
    DUCK "duck" r#"<path d="M1.6 4.4C4.4 4.4 4 11 6.4 11H9.6C12 11 11.6 4.4 14.4 4.4"/><path d="M6.6 7.2H9.4" stroke-dasharray="0.8 1.6"/>"#
    BALANCE "balance" r#"<path d="M3.6 2.4V13.6M8 2.4V13.6M12.4 2.4V13.6"/><g fill="currentColor" stroke="none"><circle cx="3.6" cy="6" r="1.7"/><circle cx="8" cy="10" r="1.7"/><circle cx="12.4" cy="7.4" r="1.7"/></g>"#
    SPEED "speed" r#"<path d="M3.6 12.2A5.8 5.8 0 1 1 12.4 12.2M8 8.8L10.8 5.8"/><circle cx="8" cy="8.9" r="1.2" fill="currentColor" stroke="none"/>"#
    OPACITY "opacity" r#"<path d="M8 2.6A5.4 5.4 0 0 0 8 13.4"/><path d="M8 2.6A5.4 5.4 0 0 1 8 13.4" stroke-dasharray="1.2 2.2"/>"#
    TEXT_SIZE "text-size" r#"<path d="M1.6 12.6L5.2 3.4L8.8 12.6M2.8 9.6H7.6M9.9 12.6L12.1 7.2L14.3 12.6M10.7 10.8H13.5"/>"#
    HEIGHT "height" r#"<path d="M8 2.4V13.6M5.4 5L8 2.4L10.6 5M5.4 11L8 13.6L10.6 11"/>"#
    SUN "sun" r#"<circle cx="8" cy="8" r="2.7"/><path d="M8 1.6V2.8M8 13.2V14.4M1.6 8H2.8M13.2 8H14.4M3.5 3.5L4.3 4.3M11.7 11.7L12.5 12.5M3.5 12.5L4.3 11.7M11.7 4.3L12.5 3.5"/>"#
    CONTRAST "contrast" r#"<circle cx="8" cy="8" r="5.4"/><path d="M8 2.6A5.4 5.4 0 0 1 8 13.4Z" fill="currentColor"/>"#
    PALETTE "palette" r#"<path d="M8 2.3A5.7 5.7 0 0 0 8 13.7C9.4 13.7 9.4 12.5 9 11.7C8.5 10.6 9.1 9.9 10.1 9.9H11.6C12.9 9.9 13.7 9.1 13.7 7.8C13.7 4.7 11.1 2.3 8 2.3Z"/><circle cx="5.2" cy="8.4" r="0.9" fill="currentColor" stroke="none"/><circle cx="6.8" cy="5.4" r="0.9" fill="currentColor" stroke="none"/><circle cx="10.1" cy="5.6" r="0.9" fill="currentColor" stroke="none"/>"#
    WARMTH "warmth" r#"<path d="M6.3 9V3.7A1.7 1.7 0 0 1 9.7 3.7V9A3.1 3.1 0 1 1 6.3 9Z"/><circle cx="8" cy="11.4" r="1.3" fill="currentColor" stroke="none"/>"#
    VIGNETTE "vignette" r#"<rect x="2" y="3" width="12" height="10" rx="1.6"/><ellipse cx="8" cy="8" rx="4.2" ry="3.1" stroke-dasharray="1.4 1.9"/>"#
    GRAIN "grain" r#"<g fill="currentColor" stroke="none"><circle cx="3.4" cy="3.8" r="0.9"/><circle cx="8.2" cy="2.8" r="0.9"/><circle cx="12.6" cy="4.6" r="0.9"/><circle cx="5.8" cy="6.8" r="0.9"/><circle cx="10.2" cy="7.8" r="0.9"/><circle cx="3" cy="10" r="0.9"/><circle cx="7.2" cy="11" r="0.9"/><circle cx="12.8" cy="10.8" r="0.9"/><circle cx="9.8" cy="13.4" r="0.9"/><circle cx="4.6" cy="13.4" r="0.9"/></g>"#

    MY_STYLE "my-style" r#"<path d="M3.6 2.4H12.4V13.8L8 10.6L3.6 13.8Z"/><path d="M8 8.4L6.2 6.7A1.1 1.1 0 0 1 8 5.5A1.1 1.1 0 0 1 9.8 6.7Z" fill="currentColor" stroke-width="0.8"/>"#
    CLOCK "clock" r#"<circle cx="8" cy="8" r="5.6"/><path d="M8 4.8V8L10.2 9.4"/>"#
    CAMERA "camera" r#"<rect x="1.6" y="4.2" width="8.6" height="7.6" rx="1.6"/><path d="M10.2 7.2L14.2 5V11L10.2 8.8"/>"#
    PHOTO_CAMERA "photo-camera" r#"<path d="M2 5.4A1.4 1.4 0 0 1 3.4 4H5.1L6.2 2.6H9.8L10.9 4H12.6A1.4 1.4 0 0 1 14 5.4V11.6A1.4 1.4 0 0 1 12.6 13H3.4A1.4 1.4 0 0 1 2 11.6Z"/><circle cx="8" cy="8.4" r="2.4"/>"#
    AREA "area" r#"<rect x="1.8" y="2.4" width="12.4" height="9.4" rx="1.4" stroke-dasharray="2 1.9"/><path d="M8 7L9.7 14L11 11.3L13.8 10.4Z" fill="currentColor"/>"#
    CROP "crop" r#"<path d="M4.4 1.6V11.6H14.4M1.6 4.4H11.6V14.4"/>"#
    GLOBE "globe" r#"<circle cx="8" cy="8" r="5.6"/><ellipse cx="8" cy="8" rx="2.5" ry="5.6"/><path d="M2.4 8H13.6"/>"#
    MOON "moon" r#"<path d="M13.2 9.7A5.6 5.6 0 1 1 6.3 2.8A4.6 4.6 0 0 0 13.2 9.7Z"/>"#
    COMPUTER "computer" r#"<rect x="3" y="3.4" width="10" height="6.8" rx="1.2"/><path d="M1.6 12.6H14.4"/>"#
    MIC "mic" r#"<rect x="5.9" y="1.8" width="4.2" height="7.4" rx="2.1"/><path d="M3.4 7.6A4.6 4.6 0 0 0 12.6 7.6M8 12.2V14.2"/>"#
    NEW_CHAT "new-chat" r#"<path d="M8.6 2.8H5A2.2 2.2 0 0 0 2.8 5V11A2.2 2.2 0 0 0 5 13.2H11A2.2 2.2 0 0 0 13.2 11V7.4M6.6 9.4L7 7.6L11.9 2.7A1 1 0 0 1 13.3 4.1L8.4 9Z"/>"#
    PENCIL "pencil" r#"<path d="M2.8 13.2L3.6 10.2L10.7 3.1A1.55 1.55 0 0 1 12.9 5.3L5.8 12.4ZM9.4 4.4L11.6 6.6"/>"#
    SIGN_IN "sign-in" r#"<path d="M9.4 2.6H12.2A1.2 1.2 0 0 1 13.4 3.8V12.2A1.2 1.2 0 0 1 12.2 13.4H9.4M2.4 8H9.4M6.6 5.2L9.4 8L6.6 10.8"/>"#
    DOWNLOAD "download" r#"<path d="M8 2.4V10M4.8 6.9L8 10.1L11.2 6.9M2.8 13.4H13.2"/>"#
    KEY "key" r#"<circle cx="5.2" cy="10.8" r="2.9"/><path d="M7.3 8.7L13.4 2.6M10.4 5.6L12.6 7.8"/>"#
    TERMINAL "terminal" r#"<rect x="1.8" y="2.8" width="12.4" height="10.4" rx="1.8"/><path d="M4.6 6L6.8 8L4.6 10M8.4 10.2H11.2"/>"#
    SOUND "sound" r#"<path d="M2.4 6.8V9.2M5.2 4.4V11.6M8 2.6V13.4M10.8 5V11M13.6 6.8V9.2"/>"#
    PAUSES "pauses" r#"<path d="M1.8 6.4V9.6M4.4 3.6V12.4M11.6 3.6V12.4M14.2 6.4V9.6M7.2 8H8.8"/>"#
    PLAYHEAD "playhead" r#"<path d="M4.8 2.2H11.2V5.2L8 8L4.8 5.2ZM8 8V14"/>"#
    PASTE "paste" r#"<path d="M5.6 3.4H4.4A1.2 1.2 0 0 0 3.2 4.6V12.6A1.2 1.2 0 0 0 4.4 13.8H11.6A1.2 1.2 0 0 0 12.8 12.6V4.6A1.2 1.2 0 0 0 11.6 3.4H10.4"/><rect x="5.6" y="2" width="4.8" height="2.8" rx="0.9"/>"#
    KEEP_AFTER "keep-after" r#"<path d="M8 2.4V13.6M8 4.4H13.8V11.6H8"/><path d="M5.6 4.4H2.2V11.6H5.6" stroke-dasharray="1.4 2"/>"#
    KEEP_BEFORE "keep-before" r#"<path d="M8 2.4V13.6M8 4.4H2.2V11.6H8"/><path d="M10.4 4.4H13.8V11.6H10.4" stroke-dasharray="1.4 2"/>"#
    ALERT "alert" r#"<path d="M8 2.2L14.2 13.2H1.8Z"/><path d="M8 6.4V9.4M8 11.4V11.5"/>"#
    LIBRARY "library" r#"<rect x="2" y="5.6" width="12" height="8" rx="1.6"/><path d="M3.8 3.6H12.2M5.6 1.8H10.4M6.9 7.9L10 9.6L6.9 11.3Z"/>"#
    PLUG "plug" r#"<path d="M5.5 2.2V5.8M10.5 2.2V5.8M3.8 5.8H12.2V8.2A4.2 4.2 0 0 1 8 12.4A4.2 4.2 0 0 1 3.8 8.2ZM8 12.4V14.4"/>"#
}

pub fn layout(layout: Layout) -> &'static Icon {
    match layout {
        Layout::Full => &FILL,
        Layout::Top => &AT_TOP,
        Layout::Bottom => &AT_BOTTOM,
        Layout::Left => &AT_LEFT,
        Layout::Right => &AT_RIGHT,
        Layout::TopLeft => &AT_TOP_LEFT,
        Layout::TopRight => &AT_TOP_RIGHT,
        Layout::BottomLeft => &AT_BOTTOM_LEFT,
        Layout::BottomRight => &AT_BOTTOM_RIGHT,
        Layout::Framed => &FRAMED,
    }
}

pub fn motion(motion: Motion) -> &'static Icon {
    match motion {
        Motion::None => &NONE,
        Motion::ZoomIn => &ZOOM_IN,
        Motion::ZoomOut => &ZOOM_OUT,
        Motion::PanLeft => &PAN_LEFT,
        Motion::PanRight => &PAN_RIGHT,
        Motion::PunchIn => &TARGET,
        Motion::Float => &WAVES,
        Motion::PopIn => &POP,
        Motion::SlideInLeft => &FROM_LEFT,
        Motion::SlideInRight => &FROM_RIGHT,
        Motion::SlideInUp => &FROM_BELOW,
    }
}

/// None is a plain cut.
pub fn transition(kind: Option<TransitionKind>) -> &'static Icon {
    let Some(kind) = kind else { return &crate::theme::icons::SCISSORS };
    match kind {
        TransitionKind::Crossfade => &FADE,
        TransitionKind::DipToBlack => &BLACK,
        TransitionKind::Flash => &BOLT,
        TransitionKind::SlideLeft => &LEFT,
        TransitionKind::SlideRight => &RIGHT,
        TransitionKind::SlideUp => &UP,
        TransitionKind::SlideDown => &DOWN,
        TransitionKind::Zoom => &EXPAND,
        TransitionKind::Whip => &WHIP,
        TransitionKind::Spin => &SPIN,
        TransitionKind::Blur => &DROP,
        TransitionKind::Glitch => &GLITCH,
        TransitionKind::Circle => &IRIS,
    }
}

pub fn effect(kind: EffectKind) -> &'static Icon {
    match kind {
        EffectKind::Shake => &SHAKE,
        EffectKind::Pulse => &PULSE,
        EffectKind::Glow => &GLOW,
        EffectKind::Blur => &DROP,
        EffectKind::FocusIn => &FOCUS,
        EffectKind::RgbSplit => &SPLIT,
        EffectKind::LightLeak => &LEAK,
        EffectKind::Flicker => &BULB,
        EffectKind::Mirror => &MIRROR,
        EffectKind::Pixelate => &PIXELS,
    }
}

pub fn shape(aspect: AspectPreset) -> &'static Icon {
    match aspect {
        AspectPreset::Reel9x16 => &crate::theme::icons::ASPECT,
        AspectPreset::Square1x1 => &SQUARE,
        AspectPreset::Portrait4x5 => &PORTRAIT,
        AspectPreset::Landscape16x9 => &WIDE,
    }
}

pub fn theme(theme: Theme) -> &'static Icon {
    match theme {
        Theme::System => &COMPUTER,
        Theme::Light => &SUN,
        Theme::Dark => &MOON,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::inspector::{EFFECTS, MOTIONS, TRANSITIONS};

    fn all_differ(names: Vec<&str>) {
        let mut seen = std::collections::HashSet::new();
        for name in names {
            assert!(seen.insert(name), "{name} is used twice");
        }
    }

    #[test]
    fn choices_side_by_side_look_different() {
        // Pictures are kept by name, so two with one name would show the same.
        all_differ(ALL.iter().map(|i| i.name).collect());
        all_differ(MOTIONS.iter().map(|(_, m)| motion(*m).name).collect());
        all_differ(TRANSITIONS.iter().map(|(_, k)| transition(*k).name).collect());
        all_differ(EFFECTS.iter().map(|(_, k)| effect(*k).name).collect());
        all_differ(AspectPreset::ALL.iter().map(|a| shape(*a).name).collect());
    }
}
