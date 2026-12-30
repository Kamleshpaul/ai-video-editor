//! Core Text layout, typography, emoji handling, highlight modes, animation, and LRU raster cache.
use crate::render::ci_util::{SendCIImage, create_cg_color, image_from_cg_image, srgb_color_space};
use objc2::rc::Retained;
use objc2_core_foundation::{
    CFAttributedString, CFArray, CFDictionary, CFNumber, CFRange, CFRetained, CFString,
    CGAffineTransform, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGContext, CGImageAlphaInfo,
    CGImageByteOrderInfo, CGLineCap, CGLineJoin, CGPath, CGTextDrawingMode,
};
use objc2_core_image::CIImage;
use objc2_core_text::{
    CTFont, CTFontDescriptor, CTFontSymbolicTraits, CTLine, CTRun, kCTFontAttributeName,
    kCTFontFamilyNameAttribute, kCTFontSymbolicTrait, kCTFontTraitsAttribute,
    kCTFontVariationAttribute, kCTFontVariationAxisIdentifierKey,
    kCTFontVariationAxisMaximumValueKey, kCTFontVariationAxisMinimumValueKey, kCTFontWeightTrait,
    kCTForegroundColorAttributeName, kCTForegroundColorFromContextAttributeName,
    kCTKernAttributeName,
};
use t3_video_core::{Align, CaptionCue, Frame, Highlight, Rgba, TextAnimation, TextStyle};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};

/// Ensures each font file path is registered at most once per process, tolerating failure.
pub(crate) fn ensure_fonts_registered(paths: &[PathBuf]) {
    if paths.is_empty() {
        return;
    }
    static REGISTERED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    let set = REGISTERED.get_or_init(|| Mutex::new(HashSet::new()));
    let mut to_register = Vec::new();
    if let Ok(mut guard) = set.lock() {
        for p in paths {
            if guard.insert(p.clone()) {
                to_register.push(p.clone());
            }
        }
    }
    for p in to_register {
        let _ = crate::fonts::register_font(&p);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct StyleKey {
    font: String,
    weight: u16,
    italic: bool,
    size_q: i32,
    color: [u8; 4],
    uppercase: bool,
    tracking_q: i32,
    line_height_q: i32,
    align: u8,
    stroke_color: [u8; 4],
    stroke_width_q: i32,
    shadow_color: [u8; 4],
    shadow_blur_q: i32,
    shadow_y_q: i32,
    background: Option<[u8; 4]>,
    bg_pad_q: i32,
    bg_rad_q: i32,
    max_width_q: i32,
    highlight: u8,
    highlight_color: [u8; 4],
}

fn rgba_key(c: Rgba) -> [u8; 4] {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [q(c.r), q(c.g), q(c.b), q(c.a)]
}

fn q10(v: f32) -> i32 {
    (v * 10.0).round() as i32
}

impl StyleKey {
    fn from_style(s: &TextStyle) -> Self {
        Self {
            font: s.font.clone(),
            weight: s.weight,
            italic: s.italic,
            size_q: q10(s.size),
            color: rgba_key(s.color),
            uppercase: s.uppercase,
            tracking_q: q10(s.letter_spacing),
            line_height_q: (s.line_height * 100.0).round() as i32,
            align: match s.align {
                Align::Left => 0,
                Align::Center => 1,
                Align::Right => 2,
            },
            stroke_color: rgba_key(s.stroke_color),
            stroke_width_q: q10(s.stroke_width),
            shadow_color: rgba_key(s.shadow_color),
            shadow_blur_q: q10(s.shadow_blur),
            shadow_y_q: q10(s.shadow_y),
            background: s.background.map(rgba_key),
            bg_pad_q: q10(s.background_padding),
            bg_rad_q: q10(s.background_radius),
            max_width_q: (s.max_width * 1000.0).round() as i32,
            highlight: match s.highlight {
                Highlight::None => 0,
                Highlight::Color => 1,
                Highlight::Box => 2,
                Highlight::Pop => 3,
                Highlight::Karaoke => 4,
            },
            highlight_color: rgba_key(s.highlight_color),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TextCacheKey {
    text_parts: Vec<String>,
    style: StyleKey,
    out_w: u32,
    out_h: u32,
    active_word: Option<usize>,
    /// Pop scale quantized to 0.01 (used only for Highlight::Pop).
    pop_scale_q: i32,
    /// For typewriter animation: visible character count (`None` = all visible).
    visible_chars: Option<usize>,
}

/// A rasterized text image positioned in Core Image coordinates (centered at origin before placement).
#[derive(Clone)]
pub(crate) struct RasterizedText {
    pub image: SendCIImage,
    pub width: f64,
    pub height: f64,
}

pub(crate) struct TextRasterCache {
    max_entries: usize,
    entries: HashMap<TextCacheKey, RasterizedText>,
    order: VecDeque<TextCacheKey>,
}

impl Default for TextRasterCache {
    fn default() -> Self {
        Self::new(64)
    }
}

impl TextRasterCache {
    pub fn new(max_entries: usize) -> Self {
        Self { max_entries, entries: HashMap::new(), order: VecDeque::new() }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_text_clip(
        &mut self,
        text: &str,
        style: &TextStyle,
        out_w: f64,
        out_h: f64,
        clip_frame: Frame,
        clip_duration: Frame,
        fade_in: Frame,
        fade_out: Frame,
        fps: f64,
    ) -> Option<Retained<CIImage>> {
        if text.trim().is_empty() || clip_duration <= 0 {
            return None;
        }
        let visible_chars = if style.animation == TextAnimation::Typewriter {
            let total_chars = text.chars().count();
            let anim_frames = ((clip_duration as f64) * 0.65)
                .min((total_chars as f64 * 1.5).max(8.0))
                .max(1.0);
            let t = ((clip_frame as f64) / anim_frames).clamp(0.0, 1.0);
            let shown = (t * total_chars as f64).ceil() as usize;
            if shown >= total_chars { None } else { Some(shown.max(1)) }
        } else {
            None
        };

        let words: Vec<String> = if style.uppercase {
            vec![text.to_uppercase()]
        } else {
            vec![text.to_string()]
        };

        let key = TextCacheKey {
            text_parts: words,
            style: StyleKey::from_style(style),
            out_w: out_w.round() as u32,
            out_h: out_h.round() as u32,
            active_word: None,
            pop_scale_q: 100,
            visible_chars,
        };

        let raster = self.get_or_rasterize(&key, text, None, style, out_w, out_h, None, 1.0, visible_chars)?;
        let (alpha, anim_scale, anim_dy_px) =
            animation_params(style.animation, clip_frame, clip_duration, fade_in, fade_out, fps, out_w, out_h, true);
        Some(place_raster(&raster, style, out_w, out_h, alpha, anim_scale, anim_dy_px))
    }

    pub fn render_caption_cue(
        &mut self,
        cue: &CaptionCue,
        style: &TextStyle,
        out_w: f64,
        out_h: f64,
        frame: Frame,
        fps: f64,
    ) -> Option<Retained<CIImage>> {
        if cue.words.is_empty() {
            return None;
        }
        let duration = (cue.end - cue.start).max(1);
        let age = (frame - cue.start).max(0);

        // Find active spoken word (for karaoke, keep last word started if between words).
        let active_word = match style.highlight {
            Highlight::None => None,
            Highlight::Karaoke => cue.words.iter().rposition(|w| frame >= w.start),
            _ => cue
                .words
                .iter()
                .position(|w| frame >= w.start && frame < w.end)
                .or_else(|| cue.words.iter().rposition(|w| frame >= w.start && (frame - w.end) < (fps * 0.25) as i64)),
        };

        // Quantize pop scale when Highlight::Pop is active.
        let pop_scale = if style.highlight == Highlight::Pop {
            if let Some(idx) = active_word {
                let word = &cue.words[idx];
                let w_age = (frame - word.start).max(0) as f64;
                let t = (w_age / 5.0).clamp(0.0, 1.0);
                // Quick overshoot 1.0 -> 1.16 -> 1.09
                if t < 0.5 {
                    let u = t / 0.5;
                    1.0 + 0.16 * (1.0 - (1.0 - u) * (1.0 - u))
                } else {
                    let u = (t - 0.5) / 0.5;
                    1.16 - 0.07 * u
                }
            } else {
                1.0
            }
        } else {
            1.0
        };
        let pop_scale_q = ((pop_scale * 20.0).round() as i32) * 5; // 5% buckets keep cache tiny

        let word_texts: Vec<String> = cue
            .words
            .iter()
            .map(|w| {
                let t = w.text.trim();
                if style.uppercase { t.to_uppercase() } else { t.to_string() }
            })
            .collect();

        let visible_chars = if style.animation == TextAnimation::Typewriter {
            let total: usize = word_texts.iter().map(|w| w.chars().count() + 1).sum();
            let anim_frames = (duration as f64 * 0.7).max(6.0);
            let t = (age as f64 / anim_frames).clamp(0.0, 1.0);
            let shown = (t * total as f64).ceil() as usize;
            if shown >= total { None } else { Some(shown.max(1)) }
        } else {
            None
        };

        let key = TextCacheKey {
            text_parts: word_texts.clone(),
            style: StyleKey::from_style(style),
            out_w: out_w.round() as u32,
            out_h: out_h.round() as u32,
            active_word,
            pop_scale_q,
            visible_chars,
        };

        let joined = word_texts.join(" ");
        let raster = self.get_or_rasterize(
            &key,
            &joined,
            Some(&word_texts),
            style,
            out_w,
            out_h,
            active_word,
            pop_scale_q as f64 / 100.0,
            visible_chars,
        )?;

        let (alpha, anim_scale, anim_dy_px) =
            animation_params(style.animation, age, duration, 0, 0, fps, out_w, out_h, false);
        Some(place_raster(&raster, style, out_w, out_h, alpha, anim_scale, anim_dy_px))
    }

    #[allow(clippy::too_many_arguments)]
    fn get_or_rasterize(
        &mut self,
        key: &TextCacheKey,
        plain_text: &str,
        caption_words: Option<&[String]>,
        style: &TextStyle,
        out_w: f64,
        out_h: f64,
        active_word: Option<usize>,
        pop_scale: f64,
        visible_chars: Option<usize>,
    ) -> Option<RasterizedText> {
        if let Some(hit) = self.entries.get(key) {
            return Some(hit.clone());
        }
        let raster = rasterize_text(
            plain_text,
            caption_words,
            style,
            out_w,
            out_h,
            active_word,
            pop_scale,
            visible_chars,
        )?;
        self.insert(key.clone(), raster.clone());
        Some(raster)
    }

    fn insert(&mut self, key: TextCacheKey, val: RasterizedText) {
        if self.entries.contains_key(&key) {
            self.order.retain(|k| k != &key);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, val);
        while self.order.len() > self.max_entries {
            if let Some(old) = self.order.pop_front() {
                self.entries.remove(&old);
            }
        }
    }
}

/// Computes `(alpha, scale, dy_px_ci_up)` for entry/exit animations.
#[allow(clippy::too_many_arguments)]
fn animation_params(
    anim: TextAnimation,
    age: Frame,
    duration: Frame,
    fade_in: Frame,
    fade_out: Frame,
    fps: f64,
    out_w: f64,
    out_h: f64,
    is_title: bool,
) -> (f64, f64, f64) {
    let scale_ref = out_w.min(out_h) / 1080.0;
    let mut alpha = 1.0_f64;
    let mut scale = 1.0_f64;
    let mut dy = 0.0_f64;

    let age_f = age.max(0) as f64;
    match anim {
        TextAnimation::None | TextAnimation::Typewriter => {}
        TextAnimation::Fade => {
            let len = (fps * 0.22).round().max(4.0);
            let t = (age_f / len).clamp(0.0, 1.0);
            alpha *= ease_out_cubic(t);
        }
        TextAnimation::Pop => {
            // Quick spring overshoot completed in ~7 frames (< 8 frames at 30fps).
            let len = (fps * 0.23).round().clamp(5.0, 7.0);
            let t = (age_f / len).clamp(0.0, 1.0);
            alpha *= (age_f / 2.5).clamp(0.0, 1.0);
            // Damped spring overshoot: starts ~0.72, peaks ~1.07 around t=0.55, settles at 1.0.
            if t < 1.0 {
                let s = 1.0 - (-6.5 * t).exp() * (t * 7.2).cos();
                scale = 0.72 + 0.28 * s;
            }
        }
        TextAnimation::SlideUp => {
            let len = (fps * 0.27).round().clamp(6.0, 10.0);
            let t = (age_f / len).clamp(0.0, 1.0);
            let e = ease_out_cubic(t);
            alpha *= (age_f / (len * 0.65)).clamp(0.0, 1.0);
            // Negative dy in CI y-up coordinates moves from lower position up to 0.
            dy = -34.0 * scale_ref * (1.0 - e);
        }
    }

    // Explicit clip fade_in override / multiplication.
    if fade_in > 0 && age < fade_in {
        alpha *= (age_f / fade_in as f64).clamp(0.0, 1.0);
    }

    // Brief end fade for titles (or explicit fade_out on any text).
    let out_len = if fade_out > 0 {
        fade_out as f64
    } else if is_title && duration > 10 {
        (fps * 0.16).round().clamp(4.0, 6.0)
    } else {
        0.0
    };
    if out_len > 0.0 {
        let remaining = (duration - 1 - age).max(0) as f64;
        if remaining < out_len {
            alpha *= (remaining / out_len).clamp(0.0, 1.0);
        }
    }

    (alpha.clamp(0.0, 1.0), scale.max(0.05), dy)
}

fn ease_out_cubic(t: f64) -> f64 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

fn place_raster(
    raster: &RasterizedText,
    style: &TextStyle,
    out_w: f64,
    out_h: f64,
    alpha: f64,
    anim_scale: f64,
    anim_dy_px: f64,
) -> Retained<CIImage> {
    let img = raster.image.0.clone();
    // Anchor center of rasterized block at (style.x * out_w, (1 - style.y) * out_h).
    let cx = style.x as f64 * out_w;
    let cy = (1.0 - style.y as f64) * out_h + anim_dy_px;
    let rw = raster.width;
    let rh = raster.height;

    let tx = crate::render::ci_util::tx_translation(-rw * 0.5, -rh * 0.5);
    let sc = crate::render::ci_util::tx_scale(anim_scale, anim_scale);
    let mv = crate::render::ci_util::tx_translation(cx, cy);
    let mat = concat_transform(concat_transform(tx, sc), mv);
    let placed = unsafe { img.imageByApplyingTransform(mat) };

    if alpha < 0.999 {
        let vec = crate::render::ci_util::ci_vector4(0.0, 0.0, 0.0, alpha);
        crate::render::ci_util::apply_filter(&placed, "CIColorMatrix", &[("inputAVector", &vec)])
            .unwrap_or(placed)
    } else {
        placed
    }
}

fn concat_transform(a: CGAffineTransform, b: CGAffineTransform) -> CGAffineTransform {
    // Applies `a` first, then `b`.
    CGAffineTransform {
        a: a.a * b.a + a.b * b.c,
        b: a.a * b.b + a.b * b.d,
        c: a.c * b.a + a.d * b.c,
        d: a.c * b.b + a.d * b.d,
        tx: a.tx * b.a + a.ty * b.c + b.tx,
        ty: a.tx * b.b + a.ty * b.d + b.ty,
    }
}

/// `preferred` if it reads on `background` (WCAG contrast of 3 or more), else near-black or white.
fn readable_on(background: Rgba, preferred: Rgba) -> Rgba {
    let luminance = |c: Rgba| {
        let lin = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    };
    let contrast = |a: Rgba| {
        let (x, y) = (luminance(a), luminance(background));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    };
    let ink = Rgba { r: 0.07, g: 0.07, b: 0.07, a: 1.0 };
    if contrast(preferred) >= 3.0 {
        preferred
    } else if contrast(ink) > contrast(Rgba::WHITE) {
        ink
    } else {
        Rgba::WHITE
    }
}

/// Breaks words into the fewest lines that fit, then evens them out so no word is left alone.
fn balanced_lines(
    words: &[(usize, String)],
    max_width: f64,
    measure: &dyn Fn(&str) -> f64,
) -> Vec<Vec<(usize, String)>> {
    let fill = |limit: f64| {
        let mut lines: Vec<Vec<(usize, String)>> = Vec::new();
        let mut text = String::new();
        for word in words {
            let longer = if text.is_empty() { word.1.clone() } else { format!("{text} {}", word.1) };
            match lines.last_mut() {
                Some(line) if measure(&longer) <= limit => {
                    line.push(word.clone());
                    text = longer;
                }
                _ => {
                    lines.push(vec![word.clone()]);
                    text = word.1.clone();
                }
            }
        }
        lines
    };
    let mut best = fill(max_width);
    if best.len() < 2 || words.len() > 40 {
        return best;
    }
    let (mut low, mut high) = (0.0, max_width);
    for _ in 0..8 {
        let mid = (low + high) / 2.0;
        let lines = fill(mid);
        // A single word wider than `mid` would stick out past the others.
        let fits = lines.len() == best.len()
            && lines.iter().all(|l| {
                l.len() > 1 || measure(&l[0].1) <= mid
            });
        if fits {
            best = lines;
            high = mid;
        } else {
            low = mid;
        }
    }
    best
}

/// Maps CSS weight 100..=900 to Core Text's `kCTFontWeightTrait` scale (-1..=1).
fn weight_to_ct(weight: u16) -> f64 {
    match weight {
        0..=150 => -0.8,
        151..=250 => -0.6,
        251..=350 => -0.4,
        351..=450 => 0.0,
        451..=550 => 0.23,
        551..=650 => 0.30,
        651..=750 => 0.40,
        751..=850 => 0.56,
        _ => 0.62,
    }
}

fn resolve_font(family: &str, weight: u16, italic: bool, size: f64) -> CFRetained<CTFont> {
    let target_w = weight_to_ct(weight);
    let try_families = [family, "Helvetica Neue", "Helvetica"];
    for fam in try_families {
        if let Some(font) = find_best_font_in_family(fam, weight, target_w, italic, size) {
            return font;
        }
    }
    let name = CFString::from_static_str("HelveticaNeue-Bold");
    // SAFETY: Built-in system font fallback.
    unsafe { CTFont::with_name(&name, size, null()) }
}

fn find_best_font_in_family(
    family: &str,
    weight_css: u16,
    target_w: f64,
    italic: bool,
    size: f64,
) -> Option<CFRetained<CTFont>> {
    let cf_fam = CFString::from_str(family);
    // SAFETY: Core Foundation/Core Text dictionary and descriptor creation with valid keys.
    unsafe {
        let keys: &[*const c_void] = &[kCTFontFamilyNameAttribute as *const CFString as *const c_void];
        let vals: &[*const c_void] = &[CFRetained::as_ptr(&cf_fam).as_ptr() as *const c_void];
        let attrs = CFDictionary::new(None, keys.as_ptr() as *mut _, vals.as_ptr() as *mut _, 1, null(), null())?;
        let base_desc = CTFontDescriptor::with_attributes(attrs.as_ref());
        let matches: Option<CFRetained<CFArray>> = base_desc.matching_font_descriptors(None);

        let mut best_desc: Option<CFRetained<CTFontDescriptor>> = None;
        let mut best_score = f64::MAX;
        let mut best_has_italic = false;

        if let Some(arr) = matches {
            let count = arr.count();
            for i in 0..count {
                let raw = arr.value_at_index(i);
                if raw.is_null() {
                    continue;
                }
                let desc = &*(raw as *const CTFontDescriptor);
                let traits_obj = desc.attribute(kCTFontTraitsAttribute);
                let (w_val, sym) = if let Some(t) = traits_obj {
                    let dict = &*(CFRetained::as_ptr(&t).as_ptr() as *const CFDictionary);
                    let w = cf_dict_get_f64(dict, kCTFontWeightTrait).unwrap_or(0.0);
                    let s = cf_dict_get_u32(dict, kCTFontSymbolicTrait).unwrap_or(0);
                    (w, s)
                } else {
                    (0.0, 0)
                };
                let is_it = (sym & CTFontSymbolicTraits::TraitItalic.0) != 0;
                let italic_penalty = if is_it == italic { 0.0 } else { 1.5 };
                // "Helvetica Neue 800" means Bold, not Condensed Black.
                let unusual_width = CTFontSymbolicTraits::TraitCondensed.0 | CTFontSymbolicTraits::TraitExpanded.0;
                let width_penalty = if sym & unusual_width != 0 { 1.0 } else { 0.0 };
                let score = (w_val - target_w).abs() + italic_penalty + width_penalty;
                if score < best_score {
                    best_score = score;
                    best_has_italic = is_it;
                    best_desc = Some(CFRetained::retain(std::ptr::NonNull::from(desc)));
                }
            }
        }

        let desc = best_desc?;
        let matrix = if italic && !best_has_italic {
            CGAffineTransform { a: 1.0, b: 0.0, c: 0.20, d: 1.0, tx: 0.0, ty: 0.0 }
        } else {
            crate::render::ci_util::tx_identity()
        };
        let mut font = CTFont::with_font_descriptor(&desc, size, &matrix);

        // Apply variable font 'wght' axis when supported.
        if let Some(axes) = font.variation_axes() {
            const WGHT_TAG: i64 = 0x77676874; // 'wght'
            let n = axes.count();
            for i in 0..n {
                let raw = axes.value_at_index(i);
                if raw.is_null() {
                    continue;
                }
                let dict = &*(raw as *const CFDictionary);
                let id = cf_dict_get_i64(dict, kCTFontVariationAxisIdentifierKey).unwrap_or(0);
                if id == WGHT_TAG {
                    let min_v = cf_dict_get_f64(dict, kCTFontVariationAxisMinimumValueKey).unwrap_or(100.0);
                    let max_v = cf_dict_get_f64(dict, kCTFontVariationAxisMaximumValueKey).unwrap_or(900.0);
                    let clamped = (weight_css as f64).clamp(min_v, max_v);
                    let key_num = CFNumber::new_i64(WGHT_TAG);
                    let val_num = CFNumber::new_f64(clamped);
                    let vk: &[*const c_void] = &[CFRetained::as_ptr(&key_num).as_ptr() as *const c_void];
                    let vv: &[*const c_void] = &[CFRetained::as_ptr(&val_num).as_ptr() as *const c_void];
                    if let Some(var_dict) = CFDictionary::new(None, vk.as_ptr() as *mut _, vv.as_ptr() as *mut _, 1, null(), null()) {
                        let ak: &[*const c_void] = &[kCTFontVariationAttribute as *const CFString as *const c_void];
                        let av: &[*const c_void] = &[CFRetained::as_ptr(&var_dict).as_ptr() as *const c_void];
                        if let Some(f_attrs) = CFDictionary::new(None, ak.as_ptr() as *mut _, av.as_ptr() as *mut _, 1, null(), null()) {
                            let var_desc = desc.copy_with_attributes(f_attrs.as_ref());
                            font = CTFont::with_font_descriptor(&var_desc, size, &matrix);
                        }
                    }
                    break;
                }
            }
        }
        Some(font)
    }
}

unsafe fn cf_dict_get_f64(dict: &CFDictionary, key: &CFString) -> Option<f64> {
    let mut val_ptr: *const c_void = null();
    // SAFETY: Caller passes valid CFDictionary and CFString key.
    let found = unsafe {
        dict.value_if_present(key as *const CFString as *const c_void, &mut val_ptr)
    };
    if !found || val_ptr.is_null() {
        return None;
    }
    let num = unsafe { &*(val_ptr as *const CFNumber) };
    num.as_f64()
}

unsafe fn cf_dict_get_u32(dict: &CFDictionary, key: &CFString) -> Option<u32> {
    let mut val_ptr: *const c_void = null();
    let found = unsafe {
        dict.value_if_present(key as *const CFString as *const c_void, &mut val_ptr)
    };
    if !found || val_ptr.is_null() {
        return None;
    }
    let num = unsafe { &*(val_ptr as *const CFNumber) };
    num.as_i64().map(|v| v as u32)
}

unsafe fn cf_dict_get_i64(dict: &CFDictionary, key: &CFString) -> Option<i64> {
    let mut val_ptr: *const c_void = null();
    let found = unsafe {
        dict.value_if_present(key as *const CFString as *const c_void, &mut val_ptr)
    };
    if !found || val_ptr.is_null() {
        return None;
    }
    let num = unsafe { &*(val_ptr as *const CFNumber) };
    num.as_i64()
}

struct WrappedLine {
    /// Words with original caption word index (if caption) and UTF-16 ranges in `text`.
    words: Vec<LineWord>,
    text: String,
    width: f64,
    ascent: f64,
    descent: f64,
    line: CFRetained<CTLine>,
}

struct LineWord {
    word_idx: usize,
    utf16_start: usize,
    utf16_end: usize,
    x_start: f64,
    x_end: f64,
    text: String,
}

fn create_ct_line(text: &str, font: &CTFont, tracking_px: f64, color: Option<Rgba>) -> Option<CFRetained<CTLine>> {
    let cf_str = CFString::from_str(text);
    // SAFETY: Building an attributed string with valid CF keys/values.
    unsafe {
        let mut keys: Vec<*const c_void> = vec![kCTFontAttributeName as *const CFString as *const c_void];
        let font_retained = CFRetained::retain(std::ptr::NonNull::from(font));
        let mut vals: Vec<*const c_void> = vec![CFRetained::as_ptr(&font_retained).as_ptr() as *const c_void];

        let kern_num = if tracking_px.abs() > 0.001 {
            Some(CFNumber::new_f64(tracking_px))
        } else {
            None
        };
        if let Some(ref k) = kern_num {
            keys.push(kCTKernAttributeName as *const CFString as *const c_void);
            vals.push(CFRetained::as_ptr(k).as_ptr() as *const c_void);
        }

        let cg_color = color.map(create_cg_color);
        let from_ctx = if color.is_none() { Some(CFNumber::new_i32(1)) } else { None };
        if let Some(ref c) = cg_color {
            keys.push(kCTForegroundColorAttributeName as *const CFString as *const c_void);
            vals.push(CFRetained::as_ptr(c).as_ptr() as *const c_void);
        } else if let Some(ref f) = from_ctx {
            keys.push(kCTForegroundColorFromContextAttributeName as *const CFString as *const c_void);
            vals.push(CFRetained::as_ptr(f).as_ptr() as *const c_void);
        }

        let dict = CFDictionary::new(None, keys.as_ptr() as *mut _, vals.as_ptr() as *mut _, keys.len() as isize, null(), null())?;
        let attr = CFAttributedString::new(None, Some(&cf_str), Some(dict.as_ref()))?;
        Some(CTLine::with_attributed_string(&attr))
    }
}

fn measure_line_width(text: &str, font: &CTFont, tracking_px: f64) -> f64 {
    create_ct_line(text, font, tracking_px, None)
        .map(|l| unsafe { l.typographic_bounds(null_mut(), null_mut(), null_mut()) }.max(0.0))
        .unwrap_or(0.0)
}

fn wrap_lines(
    plain_text: &str,
    caption_words: Option<&[String]>,
    font: &CTFont,
    tracking_px: f64,
    max_width_px: f64,
    uppercase: bool,
) -> Vec<WrappedLine> {
    let mut paragraphs: Vec<Vec<(usize, String)>> = Vec::new();
    if let Some(words) = caption_words {
        let mut row = Vec::new();
        for (i, w) in words.iter().enumerate() {
            if !w.is_empty() {
                row.push((i, w.clone()));
            }
        }
        paragraphs.push(row);
    } else {
        let mut idx = 0usize;
        let source = if uppercase { plain_text.to_uppercase() } else { plain_text.to_string() };
        for raw_para in source.split('\n') {
            let mut row = Vec::new();
            for w in raw_para.split_whitespace() {
                row.push((idx, w.to_string()));
                idx += 1;
            }
            paragraphs.push(row);
        }
    }

    let mut raw_lines: Vec<Vec<(usize, String)>> = Vec::new();
    for para in paragraphs {
        if para.is_empty() {
            raw_lines.push(Vec::new());
            continue;
        }
        raw_lines.extend(balanced_lines(&para, max_width_px, &|t| measure_line_width(t, font, tracking_px)));
    }

    let mut out = Vec::new();
    for row in raw_lines {
        let text = row.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>().join(" ");
        let Some(line) = create_ct_line(&text, font, tracking_px, None) else {
            continue;
        };
        let mut ascent = 0.0_f64;
        let mut descent = 0.0_f64;
        let mut leading = 0.0_f64;
        let width = unsafe { line.typographic_bounds(&mut ascent, &mut descent, &mut leading) }.max(0.0);

        let mut words = Vec::with_capacity(row.len());
        let mut utf16_cursor = 0usize;
        for (i, (word_idx, w)) in row.iter().enumerate() {
            if i > 0 {
                utf16_cursor += 1; // space
            }
            let len16 = w.encode_utf16().count();
            let u_start = utf16_cursor;
            let u_end = utf16_cursor + len16;
            let x_start = unsafe { line.offset_for_string_index(u_start as isize, null_mut()) };
            let x_end = unsafe { line.offset_for_string_index(u_end as isize, null_mut()) };
            words.push(LineWord {
                word_idx: *word_idx,
                utf16_start: u_start,
                utf16_end: u_end,
                x_start,
                x_end,
                text: w.clone(),
            });
            utf16_cursor = u_end;
        }
        out.push(WrappedLine { words, text, width, ascent, descent, line });
    }
    out
}

fn run_is_color_glyph(run: &CTRun) -> bool {
    // SAFETY: CTRunGetAttributes returns a valid dictionary for the run.
    unsafe {
        let attrs = run.attributes();
        let mut font_ptr: *const c_void = null();
        let found = attrs.value_if_present(
            kCTFontAttributeName as *const CFString as *const c_void,
            &mut font_ptr,
        );
        if !found || font_ptr.is_null() {
            return false;
        }
        let font = &*(font_ptr as *const CTFont);
        let traits = font.symbolic_traits();
        (traits.0 & CTFontSymbolicTraits::TraitColorGlyphs.0) != 0
    }
}

/// Draws a substring range of a `CTLine` at the current text position using `mode`.
/// Skips color glyph runs (emoji) when `skip_color_glyphs` is true (for stroke pass).
#[allow(clippy::too_many_arguments)]
fn draw_line_range(
    ctx: &CGContext,
    line: &CTLine,
    x: f64,
    y: f64,
    utf16_start: usize,
    utf16_end: usize,
    mode: CGTextDrawingMode,
    skip_color_glyphs: bool,
) {
    CGContext::set_text_position(Some(ctx), x, y);
    CGContext::set_text_drawing_mode(Some(ctx), mode);
    // SAFETY: Iterating CTRuns from a live CTLine and drawing intersecting CFRange slices.
    unsafe {
        let runs = line.glyph_runs();
        let count = runs.count();
        for i in 0..count {
            let raw = runs.value_at_index(i);
            if raw.is_null() {
                continue;
            }
            let run = &*(raw as *const CTRun);
            if skip_color_glyphs && run_is_color_glyph(run) {
                continue;
            }
            let run_range = run.string_range();
            let r_start = run_range.location.max(0) as usize;
            let r_end = r_start + run_range.length.max(0) as usize;
            let inter_start = r_start.max(utf16_start);
            let inter_end = r_end.min(utf16_end);
            if inter_start < inter_end {
                // Convert run string indices into glyph indices using the full run range.
                let full_len = (r_end - r_start) as isize;
                if full_len == 0 {
                    continue;
                }
                if inter_start == r_start && inter_end == r_end {
                    run.draw(ctx, CFRange::new(0, 0));
                } else {
                    // Use a clipped sub-range via CGContext clip to the exact word bounds? Actually
                    // for Latin/emoji ligatures we can build a short CTLine or draw glyphs.
                    // Safe & exact: draw only glyphs whose string index is within [inter_start, inter_end).
                    let glyph_count = run.glyph_count();
                    if glyph_count <= 0 {
                        continue;
                    }
                    let mut indices = vec![0isize; glyph_count as usize];
                    run.string_indices(CFRange::new(0, glyph_count), NonNull_from_slice(&mut indices));
                    let mut g_start = None;
                    let mut g_end = 0isize;
                    for (gi, &si) in indices.iter().enumerate() {
                        let siu = si.max(0) as usize;
                        if siu >= inter_start && siu < inter_end {
                            if g_start.is_none() {
                                g_start = Some(gi as isize);
                            }
                            g_end = gi as isize + 1;
                        }
                    }
                    if let Some(gs) = g_start {
                        run.draw(ctx, CFRange::new(gs, g_end - gs));
                    }
                }
            }
        }
    }
}

#[inline]
#[allow(non_snake_case)]
fn NonNull_from_slice(slice: &mut [isize]) -> std::ptr::NonNull<isize> {
    // SAFETY: Mutable slice pointer is always non-null.
    unsafe { std::ptr::NonNull::new_unchecked(slice.as_mut_ptr()) }
}

fn fill_rounded_rect(ctx: &CGContext, rect: CGRect, radius: f64, color: Rgba) {
    let r = radius.clamp(0.0, (rect.size.width * 0.5).min(rect.size.height * 0.5));
    let cg_color = create_cg_color(color);
    CGContext::set_fill_color_with_color(Some(ctx), Some(&cg_color));
    if r <= 0.5 {
        CGContext::fill_rect(Some(ctx), rect);
        return;
    }
    // SAFETY: Core Graphics rounded rect path creation with clamped radius.
    let path = unsafe { CGPath::with_rounded_rect(rect, r, r, null()) };
    CGContext::add_path(Some(ctx), Some(&path));
    CGContext::fill_path(Some(ctx));
}

#[allow(clippy::too_many_arguments)]
fn rasterize_text(
    plain_text: &str,
    caption_words: Option<&[String]>,
    style: &TextStyle,
    out_w: f64,
    out_h: f64,
    active_word: Option<usize>,
    pop_scale: f64,
    visible_chars: Option<usize>,
) -> Option<RasterizedText> {
    let scale = out_w.min(out_h) / 1080.0;
    let font_size = (style.size as f64 * scale).max(6.0);
    let tracking_px = style.letter_spacing as f64 * scale;
    let max_width_px = (style.max_width.clamp(0.1, 1.0) as f64 * out_w).max(font_size);
    let stroke_px = (style.stroke_width.max(0.0) as f64 * scale).max(0.0);
    let shadow_blur_px = (style.shadow_blur.max(0.0) as f64 * scale).max(0.0);
    let shadow_y_px = style.shadow_y as f64 * scale;
    let bg_pad_x = style.background_padding.max(0.0) as f64 * scale;
    let bg_pad_y = (style.background_padding.max(0.0) as f64 * 0.55) * scale;
    let bg_rad = style.background_radius.max(0.0) as f64 * scale;

    let font = resolve_font(&style.font, style.weight, style.italic, font_size);
    let lines = wrap_lines(
        plain_text,
        caption_words,
        &font,
        tracking_px,
        max_width_px,
        style.uppercase,
    );
    if lines.is_empty() {
        return None;
    }

    let line_step = (font_size * style.line_height.max(0.75) as f64).max(font_size * 0.8);
    let max_line_w = lines.iter().map(|l| l.width).fold(0.0_f64, f64::max);
    let total_text_h = if lines.len() == 1 {
        lines[0].ascent + lines[0].descent
    } else {
        (lines.len() - 1) as f64 * line_step + lines[0].ascent + lines.last().map(|l| l.descent).unwrap_or(0.0)
    };

    // Generous margin so stroke, shadow, background box, and Highlight::Pop never clip.
    let pop_margin = if style.highlight == Highlight::Pop { font_size * 0.45 } else { 0.0 };
    let hl_box_pad_x = if style.highlight == Highlight::Box { font_size * 0.18 } else { 0.0 };
    let hl_box_pad_y = if style.highlight == Highlight::Box { font_size * 0.12 } else { 0.0 };
    let pad_x = (bg_pad_x + stroke_px + shadow_blur_px + pop_margin + hl_box_pad_x + 8.0).ceil();
    let pad_y = (bg_pad_y + stroke_px + shadow_blur_px + shadow_y_px.abs() + pop_margin + hl_box_pad_y + 8.0).ceil();

    let bmp_w = (max_line_w + pad_x * 2.0).ceil().max(2.0) as usize;
    let bmp_h = (total_text_h + pad_y * 2.0).ceil().max(2.0) as usize;

    let cs = srgb_color_space();
    let bitmap_info = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::OrderDefault.0;
    // SAFETY: Core Graphics allocates and owns the RGBA bitmap storage.
    let ctx = unsafe { CGBitmapContextCreate(null_mut(), bmp_w, bmp_h, 8, bmp_w * 4, Some(cs), bitmap_info) }?;

    let top_baseline = bmp_h as f64 - pad_y - lines[0].ascent;
    let content_x0 = pad_x;

    let line_x = |line_w: f64| -> f64 {
        match style.align {
            Align::Left => content_x0,
            Align::Center => content_x0 + (max_line_w - line_w) * 0.5,
            Align::Right => content_x0 + (max_line_w - line_w),
        }
    };

    // 1. Per-line rounded background boxes (if configured).
    // Use a transparency layer with opaque fills so overlapping semi-transparent pills merge into
    // a single seamless uniform silhouette without double-alpha seams between lines.
    if let Some(bg) = style.background
        && bg.a > 0.001
    {
        CGContext::save_g_state(Some(&ctx));
        let opaque_bg = Rgba { a: 1.0, ..bg };
        if bg.a < 0.999 {
            CGContext::set_alpha(Some(&ctx), bg.a.clamp(0.0, 1.0) as f64);
            // SAFETY: Valid live CGContext with matching end_transparency_layer below.
            unsafe { CGContext::begin_transparency_layer(Some(&ctx), None) };
        }
        for (i, l) in lines.iter().enumerate() {
            if l.text.is_empty() {
                continue;
            }
            let by = top_baseline - i as f64 * line_step;
            let lx = line_x(l.width);
            let rect = CGRect::new(
                CGPoint::new(lx - bg_pad_x, by - l.descent - bg_pad_y),
                CGSize::new(l.width + bg_pad_x * 2.0, l.ascent + l.descent + bg_pad_y * 2.0),
            );
            fill_rounded_rect(&ctx, rect, bg_rad, opaque_bg);
        }
        if bg.a < 0.999 {
            CGContext::end_transparency_layer(Some(&ctx));
        }
        CGContext::restore_g_state(Some(&ctx));
    }

    // 2. Highlight::Box rounded pill behind the active word.
    if style.highlight == Highlight::Box
        && let Some(active) = active_word
    {
        for (i, l) in lines.iter().enumerate() {
            let by = top_baseline - i as f64 * line_step;
            let lx = line_x(l.width);
            for w in &l.words {
                if w.word_idx == active {
                    let hx = lx + w.x_start - hl_box_pad_x;
                    let hw = (w.x_end - w.x_start).max(1.0) + hl_box_pad_x * 2.0;
                    let hy = by - l.descent * 0.85 - hl_box_pad_y;
                    let hh = l.ascent + l.descent * 0.85 + hl_box_pad_y * 2.0;
                    let radius = (font_size * 0.18).min(hh * 0.45);
                    fill_rounded_rect(
                        &ctx,
                        CGRect::new(CGPoint::new(hx, hy), CGSize::new(hw, hh)),
                        radius,
                        style.highlight_color,
                    );
                }
            }
        }
    }

    // 3. Configure shadow for text rendering (skip harsh double shadow if background pill already present).
    let has_shadow = style.shadow_color.a > 0.005 && (style.shadow_blur > 0.0 || style.shadow_y.abs() > 0.01);
    let shadow_cg = if has_shadow { Some(create_cg_color(style.shadow_color)) } else { None };
    let apply_shadow = |c: &CGContext| {
        if let Some(ref sc) = shadow_cg {
            CGContext::set_shadow_with_color(
                Some(c),
                CGSize::new(0.0, -shadow_y_px),
                shadow_blur_px,
                Some(sc),
            );
        }
    };

    let is_pop = style.highlight == Highlight::Pop;

    // Build visible-char limit for Typewriter mode.
    let mut remaining_chars = visible_chars.unwrap_or(usize::MAX);

    // Helper: draw one word (stroke outside fill, then fill on top).
    let draw_word = |c: &CGContext,
                     line: &WrappedLine,
                     w: &LineWord,
                     lx: f64,
                     by: f64,
                     char_limit: usize,
                     word_color: Rgba,
                     stroke_alpha_mul: f32,
                     word_scale: f64,
                     with_shadow: bool| {
        if char_limit == 0 {
            return;
        }
        let u_end = if char_limit >= w.text.chars().count() {
            w.utf16_end
        } else {
            let prefix: String = w.text.chars().take(char_limit).collect();
            (w.utf16_start + prefix.encode_utf16().count()).min(w.utf16_end)
        };
        if w.utf16_start >= u_end {
            return;
        }

        CGContext::save_g_state(Some(c));
        if (word_scale - 1.0).abs() > 0.001 {
            let cx = lx + (w.x_start + w.x_end) * 0.5;
            let cy = by + (line.ascent - line.descent) * 0.45;
            CGContext::translate_ctm(Some(c), cx, cy);
            CGContext::scale_ctm(Some(c), word_scale, word_scale);
            CGContext::translate_ctm(Some(c), -cx, -cy);
        }

        // Stroke pass (2x stroke width behind fill = crisp outer stroke only!).
        let effective_stroke = Rgba { a: style.stroke_color.a * stroke_alpha_mul, ..style.stroke_color };
        if stroke_px > 0.1 && effective_stroke.a > 0.001 {
            if with_shadow {
                apply_shadow(c);
            }
            let sc = create_cg_color(effective_stroke);
            CGContext::set_stroke_color_with_color(Some(c), Some(&sc));
            CGContext::set_line_width(Some(c), stroke_px * 2.0);
            CGContext::set_line_join(Some(c), CGLineJoin::Round);
            CGContext::set_line_cap(Some(c), CGLineCap::Round);
            draw_line_range(c, &line.line, lx, by, w.utf16_start, u_end, CGTextDrawingMode::Stroke, true);
            // Clear shadow before fill so the fill doesn't double-shadow onto its own stroke.
            CGContext::set_shadow_with_color(Some(c), CGSize::new(0.0, 0.0), 0.0, None);
        } else if with_shadow {
            apply_shadow(c);
        }

        // Fill pass (draws normal glyphs in word_color and color emoji intact).
        let fill_cg = create_cg_color(word_color);
        CGContext::set_fill_color_with_color(Some(c), Some(&fill_cg));
        draw_line_range(c, &line.line, lx, by, w.utf16_start, u_end, CGTextDrawingMode::Fill, false);
        CGContext::restore_g_state(Some(c));
    };

    // Pass A: non-popped words. Popped active word is drawn last so it sits cleanly on top.
    let mut deferred_pop: Option<(&WrappedLine, &LineWord, f64, f64, usize)> = None;
    for (i, l) in lines.iter().enumerate() {
        let by = top_baseline - i as f64 * line_step;
        let lx = line_x(l.width);
        for (wi, w) in l.words.iter().enumerate() {
            if wi > 0 && remaining_chars > 0 && remaining_chars != usize::MAX {
                remaining_chars = remaining_chars.saturating_sub(1); // space
            }
            let w_chars = w.text.chars().count();
            let take = remaining_chars.min(w_chars);
            if remaining_chars != usize::MAX {
                remaining_chars = remaining_chars.saturating_sub(take);
            }
            if take == 0 {
                continue;
            }
            let is_active = active_word == Some(w.word_idx);
            if is_pop && is_active {
                deferred_pop = Some((l, w, lx, by, take));
                continue;
            }
            let (word_color, stroke_mul) = match (style.highlight, active_word) {
                (Highlight::Color, Some(a)) if w.word_idx == a => (style.highlight_color, 1.0),
                (Highlight::Box, Some(a)) if w.word_idx == a => {
                    let ink = readable_on(style.highlight_color, style.color);
                    (ink, if ink == style.color { 1.0 } else { 0.0 })
                }
                (Highlight::Pop, Some(a)) if w.word_idx == a => (style.highlight_color, 1.0),
                (Highlight::Karaoke, Some(a)) if w.word_idx > a => {
                    (Rgba { a: style.color.a * 0.42, ..style.color }, 0.42)
                }
                (Highlight::Karaoke, None) => (Rgba { a: style.color.a * 0.42, ..style.color }, 0.42),
                _ => (style.color, 1.0),
            };
            draw_word(&ctx, l, w, lx, by, take, word_color, stroke_mul, 1.0, style.background.is_none());
        }
    }

    // Pass B: draw popped active word on top.
    if let Some((l, w, lx, by, take)) = deferred_pop {
        draw_word(&ctx, l, w, lx, by, take, style.highlight_color, 1.0, pop_scale, style.background.is_none());
    }

    let cg_img = CGBitmapContextCreateImage(Some(&ctx))?;
    let ci_img = image_from_cg_image(&cg_img);
    Some(RasterizedText {
        image: SendCIImage(ci_img),
        width: bmp_w as f64,
        height: bmp_h as f64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapping_leaves_no_word_alone() {
        let words: Vec<(usize, String)> =
            "captions because most people".split(' ').map(String::from).enumerate().collect();
        let lines = balanced_lines(&words, 22.0, &|t| t.len() as f64);
        let text: Vec<String> =
            lines.iter().map(|l| l.iter().map(|w| w.1.as_str()).collect::<Vec<_>>().join(" ")).collect();
        assert_eq!(text, ["captions because", "most people"]);
        assert_eq!(balanced_lines(&words, 100.0, &|t| t.len() as f64).len(), 1);
    }

    #[test]
    fn boxed_word_stays_readable() {
        let yellow = Rgba { r: 1.0, g: 0.84, b: 0.2, a: 1.0 };
        assert!(readable_on(yellow, Rgba::WHITE).r < 0.2);
        assert_eq!(readable_on(Rgba { r: 0.8, g: 0.0, b: 0.1, a: 1.0 }, Rgba::WHITE), Rgba::WHITE);
    }
}
