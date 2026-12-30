//! RFC 7396 JSON merge patch for `StylePack` with strict unknown-key rejection.
use crate::edit::{EditError, EditOutcome};
use crate::edit::validate::check_style_pack;
use crate::model::{Project, Rgba, TransitionKind};
use crate::style::{Align, ColorAdjust, Highlight, StylePack, TextAnimation, TextStyle};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::path::PathBuf;

/// Strict mirror of [`StylePack`] used only to validate `PatchStyle` so unknown keys at any
/// nesting level produce an error naming the bad key, and patching non-optional fields to `null`
/// is rejected instead of silently resetting to defaults.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StrictStylePack {
    name: String,
    caption: StrictTextStyle,
    title: StrictTextStyle,
    grade: StrictColorAdjust,
    #[serde(default)]
    transition: Option<TransitionKind>,
    accent: Rgba,
    font_files: Vec<PathBuf>,
    music_volume: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StrictTextStyle {
    font: String,
    weight: u16,
    italic: bool,
    size: f32,
    color: Rgba,
    uppercase: bool,
    letter_spacing: f32,
    line_height: f32,
    align: Align,
    stroke_color: Rgba,
    stroke_width: f32,
    shadow_color: Rgba,
    shadow_blur: f32,
    shadow_y: f32,
    #[serde(default)]
    background: Option<Rgba>,
    background_padding: f32,
    background_radius: f32,
    x: f32,
    y: f32,
    max_width: f32,
    animation: TextAnimation,
    highlight: Highlight,
    highlight_color: Rgba,
    max_words: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StrictColorAdjust {
    exposure: f32,
    contrast: f32,
    saturation: f32,
    temperature: f32,
    tint: f32,
    highlights: f32,
    shadows: f32,
    vignette: f32,
    grain: f32,
}

const STYLE_KEYS: &[&str] =
    &["name", "caption", "title", "grade", "transition", "accent", "font_files", "music_volume"];
const TEXT_KEYS: &[&str] = &[
    "font",
    "weight",
    "italic",
    "size",
    "color",
    "uppercase",
    "letter_spacing",
    "line_height",
    "align",
    "stroke_color",
    "stroke_width",
    "shadow_color",
    "shadow_blur",
    "shadow_y",
    "background",
    "background_padding",
    "background_radius",
    "x",
    "y",
    "max_width",
    "animation",
    "highlight",
    "highlight_color",
    "max_words",
];
const GRADE_KEYS: &[&str] = &[
    "exposure",
    "contrast",
    "saturation",
    "temperature",
    "tint",
    "highlights",
    "shadows",
    "vignette",
    "grain",
];

fn check_object_keys(
    path: &str,
    map: &Map<String, Value>,
    allowed: &[&str],
) -> Result<(), EditError> {
    for (k, v) in map {
        if !allowed.contains(&k.as_str()) {
            return Err(EditError::new(format!(
                "unknown style key '{path}{k}'; valid keys: {}",
                allowed.join(", ")
            )));
        }
        if path.is_empty() && matches!(k.as_str(), "caption" | "title") && !v.is_null() {
            let sub = v.as_object().ok_or_else(|| {
                EditError::new(format!("style.{k} must be a JSON object, got {v}"))
            })?;
            check_object_keys(&format!("{k}."), sub, TEXT_KEYS)?;
        } else if path.is_empty() && k == "grade" && !v.is_null() {
            let sub = v.as_object().ok_or_else(|| {
                EditError::new(format!("style.grade must be a JSON object, got {v}"))
            })?;
            check_object_keys("grade.", sub, GRADE_KEYS)?;
        }
    }
    Ok(())
}

/// RFC 7396 merge patch: objects merge recursively, `null` removes keys, anything else replaces.
fn merge_patch(target: &mut Value, patch: &Value) {
    if let Value::Object(patch_map) = patch {
        if !target.is_object() {
            *target = Value::Object(Map::new());
        }
        if let Value::Object(target_map) = target {
            for (k, v) in patch_map {
                if v.is_null() {
                    target_map.remove(k);
                } else {
                    merge_patch(target_map.entry(k.clone()).or_insert(Value::Null), v);
                }
            }
        }
    } else {
        *target = patch.clone();
    }
}

impl From<StrictColorAdjust> for ColorAdjust {
    fn from(c: StrictColorAdjust) -> Self {
        Self {
            exposure: c.exposure,
            contrast: c.contrast,
            saturation: c.saturation,
            temperature: c.temperature,
            tint: c.tint,
            highlights: c.highlights,
            shadows: c.shadows,
            vignette: c.vignette,
            grain: c.grain,
        }
    }
}

impl From<StrictTextStyle> for TextStyle {
    fn from(s: StrictTextStyle) -> Self {
        Self {
            font: s.font,
            weight: s.weight,
            italic: s.italic,
            size: s.size,
            color: s.color,
            uppercase: s.uppercase,
            letter_spacing: s.letter_spacing,
            line_height: s.line_height,
            align: s.align,
            stroke_color: s.stroke_color,
            stroke_width: s.stroke_width,
            shadow_color: s.shadow_color,
            shadow_blur: s.shadow_blur,
            shadow_y: s.shadow_y,
            background: s.background,
            background_padding: s.background_padding,
            background_radius: s.background_radius,
            x: s.x,
            y: s.y,
            max_width: s.max_width,
            animation: s.animation,
            highlight: s.highlight,
            highlight_color: s.highlight_color,
            max_words: s.max_words,
        }
    }
}

impl From<StrictStylePack> for StylePack {
    fn from(s: StrictStylePack) -> Self {
        Self {
            name: s.name,
            caption: s.caption.into(),
            title: s.title.into(),
            grade: s.grade.into(),
            transition: s.transition,
            accent: s.accent,
            font_files: s.font_files,
            music_volume: s.music_volume,
        }
    }
}

pub(crate) fn apply_patch_style(project: &mut Project, patch: &Value) -> Result<EditOutcome, EditError> {
    let patch_map = patch.as_object().ok_or_else(|| {
        EditError::new("patch_style expects a JSON object, e.g. {\"caption\":{\"font\":\"Futura\"}}")
    })?;
    // Check keys on the patch itself so unknown keys with `null` values are still caught.
    check_object_keys("", patch_map, STYLE_KEYS)?;

    let mut base = serde_json::to_value(&project.style)
        .map_err(|e| EditError::new(format!("failed to serialize current style: {e}")))?;
    merge_patch(&mut base, patch);

    // Deserialize strictly to reject bad types, bad colours, missing required fields (e.g.
    // nulled non-Option fields), and any unknown keys.
    let strict: StrictStylePack = serde_json::from_value(base)
        .map_err(|e| EditError::new(format!("invalid style patch: {e}")))?;
    let next: StylePack = strict.into();
    check_style_pack(&next)?;

    project.style = next;
    let keys: Vec<&str> = patch_map.keys().map(String::as_str).collect();
    Ok(EditOutcome {
        created: Vec::new(),
        summary: if keys.is_empty() {
            "Style unchanged (empty patch)".into()
        } else {
            format!("Updated style ({})", keys.join(", "))
        },
    })
}
