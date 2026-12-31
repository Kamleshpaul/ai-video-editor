//! Titles and captions: fonts, wrapping, outline, shadow, boxes and the spoken word. Laid out like
//! the Mac's (`render/text.rs`), with cosmic-text shaping and tiny-skia painting.
use super::picture::{Layer, Place, Raw};
use crate::common::{balanced_lines, readable_on, spoken_word, typed_chars};
use crate::{FontInfo, MediaError, Result, ThumbImage, look};
use genshorts_core::{Align, CaptionCue, Clip, Frame, Highlight, Rgba, TextStyle};
use cosmic_text::fontdb::{self, Stretch, Style};
use cosmic_text::{Attrs, Buffer, CacheKeyFlags, Family, FontSystem, LayoutGlyph, Metrics, Shaping, SwashCache, SwashContent, Weight, Wrap};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, Path as Outline, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

struct Fonts {
    system: FontSystem,
    glyphs: SwashCache,
    added: HashSet<PathBuf>,
}

fn fonts() -> MutexGuard<'static, Fonts> {
    static FONTS: OnceLock<Mutex<Fonts>> = OnceLock::new();
    FONTS
        .get_or_init(|| Mutex::new(Fonts { system: FontSystem::new(), glyphs: SwashCache::new(), added: HashSet::new() }))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Every installed family, sorted by name.
pub fn families() -> Vec<FontInfo> {
    let mut map: BTreeMap<String, BTreeSet<u16>> = BTreeMap::new();
    for face in fonts().system.db().faces() {
        if let Some((name, _)) = face.families.first()
            && !name.starts_with('.')
        {
            map.entry(name.clone()).or_default().insert(face.weight.0);
        }
    }
    map.into_iter().map(|(family, weights)| FontInfo { family, weights: weights.into_iter().collect() }).collect()
}

/// *Blocking.* Makes a font file usable in this process and gives its family's name.
pub fn register_font(path: &Path) -> Result<String> {
    let bad = || MediaError::Message(format!("{} isn't a font that can be used.", path.display()));
    let data = std::fs::read(path).map_err(|e| MediaError::Message(format!("{}: {e}", path.display())))?;
    let mut fonts = fonts();
    let db = fonts.system.db_mut();
    let before: HashSet<fontdb::ID> = db.faces().map(|f| f.id).collect();
    db.load_font_data(data);
    let family = db.faces().find(|f| !before.contains(&f.id)).and_then(|f| f.families.first()).map(|f| f.0.clone()).ok_or_else(bad)?;
    fonts.added.insert(path.to_path_buf());
    Ok(family)
}

pub(super) fn ensure_fonts(paths: &[PathBuf]) {
    let new: Vec<&PathBuf> = {
        let mut fonts = fonts();
        // Marked first, so a broken file is tried only once.
        paths.iter().filter(|p| fonts.added.insert((*p).clone())).collect()
    };
    for path in new {
        let _ = register_font(path);
    }
}

/// What to use instead of a Mac font on a PC that doesn't have it.
fn stand_ins(family: &str) -> &'static [&'static str] {
    match family {
        "Didot" | "Bodoni 72" => &["Bodoni MT", "Constantia", "Georgia"],
        "Futura" => &["Century Gothic", "Segoe UI"],
        "Menlo" | "Monaco" | "SF Mono" => &["Cascadia Mono", "Consolas"],
        "American Typewriter" => &["Rockwell", "Courier New"],
        "Marker Felt" | "Chalkboard" | "Chalkboard SE" => &["Ink Free", "Comic Sans MS"],
        _ => &[],
    }
}

#[derive(Clone)]
struct Face {
    family: String,
    weight: u16,
    style: Style,
    stretch: Stretch,
    slanted: bool,
}

fn face(system: &FontSystem, family: &str, weight: u16, italic: bool) -> Option<Face> {
    let closest = |family: &str| {
        let score = |f: &fontdb::FaceInfo| {
            let off = f32::from(f.weight.0.abs_diff(weight)) / 100.0;
            let slant = if (f.style != Style::Normal) == italic { 0.0 } else { 15.0 };
            // "Helvetica Neue 800" means Bold, not Condensed Black.
            off + slant + if f.stretch == Stretch::Normal { 0.0 } else { 10.0 }
        };
        let mut faces: Vec<_> = system.db().faces().filter(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(family))).collect();
        faces.sort_by(|a, b| score(a).total_cmp(&score(b)));
        let best = faces.first()?;
        Some(Face {
            family: best.families.first()?.0.clone(),
            weight: best.weight.0,
            style: best.style,
            stretch: best.stretch,
            slanted: italic && best.style == Style::Normal,
        })
    };
    let last = ["Segoe UI", "Helvetica Neue", "Arial"];
    std::iter::once(family)
        .chain(stand_ins(family).iter().copied())
        .chain(last)
        .find_map(closest)
        .or_else(|| system.db().faces().next().and_then(|f| closest(&f.families.first()?.0)))
}

struct Line {
    words: Vec<Word>,
    glyphs: Vec<LayoutGlyph>,
    width: f64,
}

struct Word {
    /// Its place among the caption's words.
    index: usize,
    text: String,
    /// Bytes in the line.
    start: usize,
    end: usize,
    x0: f64,
    x1: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Script {
    Emoji,
    Indic,
}

/// Cuts text where the person's font can't go on: emoji, and Indian letters `has` says it lacks.
fn parts<'t>(text: &'t str, has: &dyn Fn(char) -> bool) -> Vec<(&'t str, Option<Script>)> {
    let mut out: Vec<(&str, Option<Script>)> = Vec::new();
    let (mut start, mut now) = (0, None);
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let next = chars.peek().map(|n| n.1);
        let kind = match c {
            // Joiners, variation selectors and skin tones belong to the letter before.
            '\u{200c}' | '\u{200d}' | '\u{fe0e}' | '\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}' => now,
            _ if next == Some('\u{fe0f}') => Some(Script::Emoji),
            '\u{1f000}'..='\u{1faff}' | '\u{231a}' | '\u{231b}' | '\u{23e9}'..='\u{23f3}' | '\u{25fd}' | '\u{25fe}' | '\u{2614}' | '\u{2615}'
            | '\u{2648}'..='\u{2653}' | '\u{267f}' | '\u{2693}' | '\u{26a1}' | '\u{26bd}' | '\u{26be}' | '\u{26c4}' | '\u{26c5}' | '\u{26ce}' | '\u{26d4}'
            | '\u{26ea}' | '\u{26f2}' | '\u{26f3}' | '\u{26f5}' | '\u{26fa}' | '\u{26fd}' | '\u{2705}' | '\u{270a}' | '\u{270b}' | '\u{2728}' | '\u{274c}'
            | '\u{274e}' | '\u{2753}'..='\u{2755}' | '\u{2757}' | '\u{2795}'..='\u{2797}' | '\u{27b0}' | '\u{2b50}' | '\u{2b55}' => Some(Script::Emoji),
            '\u{0900}'..='\u{0dff}' if !has(c) => Some(Script::Indic),
            _ => None,
        };
        if kind != now && at > start {
            out.push((&text[start..at], now));
            start = at;
        }
        now = kind;
    }
    if start < text.len() {
        out.push((&text[start..], now));
    }
    out
}

/// The system's font for a script, if it is there.
fn known(system: &FontSystem, script: Script) -> Option<&'static str> {
    let names: &[&'static str] = match script {
        Script::Emoji => &["Segoe UI Emoji", "Apple Color Emoji"],
        Script::Indic => &["Nirmala UI", "Kohinoor Devanagari"],
    };
    names.iter().copied().find(|name| system.db().faces().any(|f| f.families.iter().any(|(n, _)| n == name)))
}

struct Setter<'a> {
    fonts: &'a mut Fonts,
    /// The person's font, to see which letters it has.
    own: Option<std::sync::Arc<cosmic_text::Font>>,
    face: Face,
    weight: u16,
    size: f32,
    spacing: f32,
}

impl Setter<'_> {
    fn set(&mut self, text: &str) -> (Vec<LayoutGlyph>, f64) {
        let mut attrs = Attrs::new()
            .family(Family::Name(&self.face.family))
            .weight(Weight(self.weight))
            .style(self.face.style)
            .stretch(self.face.stretch)
            .letter_spacing(self.spacing / self.size);
        let mut flags = CacheKeyFlags::DISABLE_HINTING;
        if self.face.slanted {
            flags |= CacheKeyFlags::FAKE_ITALIC;
        }
        attrs = attrs.cache_key_flags(flags);
        let system = &mut self.fonts.system;
        let mut buffer = Buffer::new(system, Metrics::new(self.size, self.size * 1.2));
        buffer.set_wrap(Wrap::None);
        buffer.set_size(None, None);
        let font = self.own.clone();
        let spans = parts(text, &|c| font.as_ref().is_some_and(|f| f.as_swash().charmap().map(c) != 0));
        let weight = self.weight;
        let spans = spans.into_iter().map(|(part, script)| match script.and_then(|s| known(system, s)).and_then(|name| Some((name, face(system, name, weight, false)?))) {
            // The person's font lacks these letters: use the system's for them, about as heavy.
            Some((name, f)) => (part, attrs.clone().family(Family::Name(name)).weight(Weight(f.weight)).style(f.style).stretch(f.stretch)),
            None => (part, attrs.clone()),
        });
        let spans: Vec<_> = spans.collect();
        buffer.set_rich_text(spans, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(system, false);
        let Some(run) = buffer.layout_runs().next() else { return (Vec::new(), 0.0) };
        // The last letter's spacing isn't part of the line.
        (run.glyphs.to_vec(), f64::from(run.line_w - self.spacing).max(0.0))
    }

    fn line(&mut self, row: &[(usize, String)]) -> Line {
        let text = row.iter().map(|w| w.1.as_str()).collect::<Vec<_>>().join(" ");
        let (glyphs, width) = self.set(&text);
        let mut at = 0;
        let words = row
            .iter()
            .map(|(index, text)| {
                let (start, end) = (at, at + text.len());
                at = end + 1;
                let mine = glyphs.iter().filter(|g| g.start >= start && g.start < end);
                let x0 = mine.clone().map(|g| g.x).fold(f32::MAX, f32::min);
                let x1 = mine.map(|g| g.x + g.w).fold(0.0, f32::max);
                Word { index: *index, text: text.clone(), start, end, x0: f64::from(x0.min(x1)), x1: f64::from((x1 - self.spacing).max(0.0)) }
            })
            .collect();
        Line { words, glyphs, width }
    }
}

fn paint(c: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    let q = |v: f32| v.clamp(0.0, 1.0);
    p.set_color(Color::from_rgba(q(c.r), q(c.g), q(c.b), q(c.a)).unwrap_or(Color::BLACK));
    p.anti_alias = true;
    p
}

fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Outline> {
    let r = r.clamp(0.0, w.min(h) * 0.5);
    let k = r * 0.447_715; // How far the control points stay from the corner.
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(x + w - r, y);
    p.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
    p.line_to(x + w, y + h - r);
    p.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    p.line_to(x + r, y + h);
    p.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + k, x + k, y, x + r, y);
    p.close();
    p.finish()
}

/// What draws one text the same way: everything `raster` looks at.
#[derive(Clone, Debug, PartialEq)]
struct Look {
    words: Vec<String>,
    caption: bool,
    style: TextStyle,
    size: (usize, usize),
    active: Option<usize>,
    pop: i32,
    shown: Option<usize>,
}

/// Drawn words, and where they go.
pub(super) struct Placed {
    pub picture: Raw,
    pub alpha: f32,
    pub back: [f32; 6],
    /// The rows of the canvas they may touch.
    pub top: f32,
    pub bottom: f32,
}

/// Draws words, remembering the latest ones as pictures.
#[derive(Default)]
pub(super) struct Words {
    made: VecDeque<(Look, Option<Raw>)>,
}

impl Words {
    pub fn title(&mut self, size: (usize, usize), text: &str, style: &TextStyle, clip: &Clip, frame: Frame, fps: f64) -> Option<Placed> {
        if text.trim().is_empty() || clip.duration <= 0 {
            return None;
        }
        let age = frame - clip.start;
        let total = text.chars().count();
        let shown = typed_chars(style, total, age, (clip.duration as f64 * 0.65).min((total as f64 * fps / 20.0).max(fps * 8.0 / 30.0)));
        let text = if style.uppercase { text.to_uppercase() } else { text.to_string() };
        let look = Look { words: vec![text], caption: false, style: plain(style), size, active: None, pop: 100, shown };
        let (alpha, scale, up) =
            look::text_entry(style.animation, age, clip.duration, clip.fade_in, clip.fade_out, fps, size.0 as f64, size.1 as f64, true);
        self.place(look, style, alpha as f32 * clip.transform.opacity.clamp(0.0, 1.0), scale, up, f64::from(clip.transform.rotation))
    }

    pub fn caption(&mut self, size: (usize, usize), cue: &CaptionCue, style: &TextStyle, frame: Frame, fps: f64) -> Option<Placed> {
        if cue.words.is_empty() {
            return None;
        }
        let (duration, age) = ((cue.end - cue.start).max(1), (frame - cue.start).max(0));
        let (active, pop) = spoken_word(cue, style.highlight, frame, fps);
        let words: Vec<String> =
            cue.words.iter().map(|w| if style.uppercase { w.text.trim().to_uppercase() } else { w.text.trim().to_string() }).collect();
        let total = words.iter().map(|w| w.chars().count() + 1).sum();
        let shown = typed_chars(style, total, age, (duration as f64 * 0.7).max(fps / 5.0));
        let pop = (pop * 20.0).round() as i32 * 5;
        let look = Look { words, caption: true, style: plain(style), size, active, pop, shown };
        let (alpha, scale, up) = look::text_entry(style.animation, age, duration, 0, 0, fps, size.0 as f64, size.1 as f64, false);
        self.place(look, style, alpha as f32, scale, up, 0.0)
    }

    fn place(&mut self, look: Look, style: &TextStyle, alpha: f32, scale: f64, up: f64, turn: f64) -> Option<Placed> {
        let (all_w, all_h) = (look.size.0 as f64, look.size.1 as f64);
        let picture = match self.made.iter().position(|(l, _)| *l == look) {
            Some(at) => self.made[at].1.clone(),
            None => {
                let made = raster(&look).map(Raw::new);
                self.made.push_back((look, made.clone()));
                if self.made.len() > 48 {
                    self.made.pop_front();
                }
                made
            }
        }?;
        if alpha <= 0.0 {
            return None;
        }
        let (w, h) = (f64::from(picture.width), f64::from(picture.height));
        let (cx, cy) = (f64::from(style.x) * all_w, f64::from(style.y) * all_h - up);
        // Unscaled words land on whole pixels and stay crisp.
        let (mut dx, mut dy) = (cx - w * 0.5, cy - h * 0.5);
        if (scale - 1.0).abs() < 1e-3 && turn == 0.0 {
            (dx, dy) = (dx.round(), dy.round());
        }
        let (sin, cos) = turn.to_radians().sin_cos();
        let (middle, half) = (dy + h * 0.5, (h * cos.abs() + w * sin.abs()) * 0.5 * scale + 1.0);
        Some(Placed {
            picture,
            alpha,
            back: Place::about(w * 0.5, h * 0.5, scale, turn, dx, dy).back(),
            top: (middle - half) as f32,
            bottom: (middle + half) as f32,
        })
    }
}

/// Without what only moves the words, so moving them needn't draw them again.
fn plain(style: &TextStyle) -> TextStyle {
    TextStyle { x: 0.0, y: 0.0, animation: Default::default(), max_words: 0, ..style.clone() }
}

fn raster(look: &Look) -> Option<ThumbImage> {
    let style = &look.style;
    let (out_w, out_h) = (look.size.0 as f64, look.size.1 as f64);
    let scale = out_w.min(out_h) / 1080.0;
    let size = (f64::from(style.size) * scale).max(6.0);
    let spacing = f64::from(style.letter_spacing) * scale;
    let most = (f64::from(style.max_width.clamp(0.1, 1.0)) * out_w).max(size);
    let stroke = f64::from(style.stroke_width.max(0.0)) * scale;
    let (blur, drop) = (f64::from(style.shadow_blur.max(0.0)) * scale, f64::from(style.shadow_y) * scale);
    let (box_x, box_y) = (f64::from(style.background_padding.max(0.0)) * scale, f64::from(style.background_padding.max(0.0)) * 0.55 * scale);

    let fonts = &mut *fonts();
    let face = face(&fonts.system, &style.font, style.weight, style.italic)?;
    let mut setter = Setter { fonts, own: None, weight: face.weight, face, size: size as f32, spacing: spacing as f32 };
    // A variable font has every weight; its face lists only one.
    let id = setter.set("x").0.first().map(|g| g.font_id)?;
    let font = setter.fonts.system.get_font(id, Weight(setter.weight))?;
    if font.as_swash().variations().find_by_tag(u32::from_be_bytes(*b"wght")).is_some() {
        setter.weight = style.weight;
    }
    setter.own = Some(font.clone());
    let metrics = font.as_swash().metrics(&[]);
    let per = size / f64::from(metrics.units_per_em.max(1));
    let (ascent, descent) = (f64::from(metrics.ascent) * per, f64::from(metrics.descent.abs()) * per);

    let mut paragraphs: Vec<Vec<(usize, String)>> = Vec::new();
    if look.caption {
        paragraphs.push(look.words.iter().cloned().enumerate().filter(|w| !w.1.is_empty()).collect());
    } else {
        let mut n = 0;
        for text in look.words.iter().flat_map(|w| w.split('\n')) {
            let words = text.split_whitespace().map(|w| {
                n += 1;
                (n - 1, w.to_string())
            });
            paragraphs.push(words.collect());
        }
    }
    let mut lines = Vec::new();
    for words in &paragraphs {
        if words.is_empty() {
            lines.push(Line { words: Vec::new(), glyphs: Vec::new(), width: 0.0 });
            continue;
        }
        let measured = std::cell::RefCell::new((&mut setter, HashMap::<String, f64>::new()));
        let rows = balanced_lines(words, most, &|text| {
            let (setter, known) = &mut *measured.borrow_mut();
            *known.entry(text.to_string()).or_insert_with(|| setter.set(text).1)
        });
        lines.extend(rows.iter().map(|row| setter.line(row)));
    }
    if lines.is_empty() {
        return None;
    }

    let step = (size * f64::from(style.line_height.max(0.75))).max(size * 0.8);
    let widest = lines.iter().map(|l| l.width).fold(0.0, f64::max);
    let height = (lines.len() - 1) as f64 * step + ascent + descent;
    let pop_room = if style.highlight == Highlight::Pop { size * 0.45 } else { 0.0 };
    let (hx, hy) = if style.highlight == Highlight::Box { (size * 0.18, size * 0.12) } else { (0.0, 0.0) };
    let pad_x = (box_x + stroke + blur + pop_room + hx + 8.0).ceil();
    let pad_y = (box_y + stroke + blur + drop.abs() + pop_room + hy + 8.0).ceil();
    let (w, h) = ((widest + pad_x * 2.0).ceil().max(2.0) as u32, (height + pad_y * 2.0).ceil().max(2.0) as u32);
    let mut base = Pixmap::new(w, h)?;
    let mut text = Pixmap::new(w, h)?;

    let left = |l: &Line| match style.align {
        Align::Left => pad_x,
        Align::Center => pad_x + (widest - l.width) * 0.5,
        Align::Right => pad_x + widest - l.width,
    };
    let baseline = |i: usize| pad_y + ascent + i as f64 * step;

    if let Some(bg) = style.background.filter(|b| b.a > 0.001) {
        // Drawn solid and then faded as one, so overlapping boxes don't show their seams.
        let mut boxes = Pixmap::new(w, h)?;
        for (i, l) in lines.iter().enumerate().filter(|(_, l)| !l.words.is_empty()) {
            let (x, y) = (left(l) - box_x, baseline(i) - ascent - box_y);
            let shape = rounded(x as f32, y as f32, (l.width + box_x * 2.0) as f32, (ascent + descent + box_y * 2.0) as f32, style.background_radius.max(0.0) * scale as f32)?;
            boxes.fill_path(&shape, &paint(Rgba { a: 1.0, ..bg }), FillRule::Winding, Transform::identity(), None);
        }
        let faded = PixmapPaint { opacity: bg.a.clamp(0.0, 1.0), ..PixmapPaint::default() };
        base.draw_pixmap(0, 0, boxes.as_ref(), &faded, Transform::identity(), None);
    }
    if style.highlight == Highlight::Box
        && let Some(active) = look.active
    {
        for (i, l) in lines.iter().enumerate() {
            for word in l.words.iter().filter(|w| w.index == active) {
                let (bw, bh) = ((word.x1 - word.x0).max(1.0) + hx * 2.0, ascent + descent * 0.85 + hy * 2.0);
                let (x, y) = (left(l) + word.x0 - hx, baseline(i) - ascent - hy);
                let shape = rounded(x as f32, y as f32, bw as f32, bh as f32, (size * 0.18).min(bh * 0.45) as f32)?;
                base.fill_path(&shape, &paint(style.highlight_color), FillRule::Winding, Transform::identity(), None);
            }
        }
    }

    let mut left_to_type = look.shown.unwrap_or(usize::MAX);
    let mut last = None;
    let faint = |c: Rgba| Rgba { a: c.a * 0.42, ..c };
    for (i, l) in lines.iter().enumerate() {
        for (n, word) in l.words.iter().enumerate() {
            if n > 0 && left_to_type != usize::MAX {
                left_to_type = left_to_type.saturating_sub(1);
            }
            let take = left_to_type.min(word.text.chars().count());
            if left_to_type != usize::MAX {
                left_to_type -= take;
            }
            if take == 0 {
                continue;
            }
            let end = word.text.char_indices().nth(take).map_or(word.end, |(at, _)| word.start + at);
            let at = (left(l), baseline(i));
            let on = look.active == Some(word.index);
            let (fill, edge) = match (style.highlight, look.active) {
                (Highlight::Pop, _) if on => {
                    last = Some((l, word, end, at));
                    continue;
                }
                (Highlight::Color, _) if on => (style.highlight_color, style.stroke_color),
                (Highlight::Box, _) if on => {
                    let ink = readable_on(style.highlight_color, style.color);
                    (ink, if ink == style.color { style.stroke_color } else { Rgba { a: 0.0, ..style.stroke_color } })
                }
                (Highlight::Karaoke, active) if active.is_none_or(|a| word.index > a) => (faint(style.color), faint(style.stroke_color)),
                _ => (style.color, style.stroke_color),
            };
            draw_word(&mut text, setter.fonts, l, word, end, at, fill, edge, stroke, 1.0, ascent - descent);
        }
    }
    if let Some((l, word, end, at)) = last {
        draw_word(&mut text, setter.fonts, l, word, end, at, style.highlight_color, style.stroke_color, stroke, f64::from(look.pop) / 100.0, ascent - descent);
    }

    if style.background.is_none() && style.shadow_color.a > 0.005 && (blur > 0.0 || drop.abs() > 0.01) {
        let shadow = shadow(&text, style.shadow_color, blur * 0.5, drop);
        base.draw_pixmap(0, 0, shadow.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }
    base.draw_pixmap(0, 0, text.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    Some(ThumbImage { width: w, height: h, rgba: base.take() })
}

fn shadow(of: &Pixmap, colour: Rgba, sigma: f64, down: f64) -> Pixmap {
    let (w, h) = (of.width() as usize, of.height() as usize);
    let mask = Layer::from_fn(w, h, |x, y| {
        let y = y - down as f32;
        let a = if y < 0.0 || y >= h as f32 { 0 } else { of.data()[(y as usize * w + x as usize) * 4 + 3] };
        [0.0, 0.0, 0.0, f32::from(a) / 255.0]
    });
    let soft = mask.blurred(sigma);
    let mut out = of.clone();
    for (p, m) in out.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(&soft.px) {
        let a = (m[3] * colour.a).clamp(0.0, 1.0);
        for (v, c) in p.iter_mut().zip([colour.r, colour.g, colour.b, 1.0]) {
            *v = (c.clamp(0.0, 1.0) * a * 255.0).round() as u8;
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn draw_word(to: &mut Pixmap, fonts: &mut Fonts, line: &Line, word: &Word, end: usize, at: (f64, f64), fill: Rgba, edge: Rgba, stroke: f64, scale: f64, tall: f64) {
    let (cx, cy) = (at.0 + (word.x0 + word.x1) * 0.5, at.1 - tall * 0.45);
    let grow = Transform::from_translate(-cx as f32, -cy as f32).post_scale(scale as f32, scale as f32).post_translate(cx as f32, cy as f32);
    let mut path = PathBuilder::new();
    let mut pictures = Vec::new();
    for g in line.glyphs.iter().filter(|g| g.start >= word.start && g.start < end) {
        let key = g.physical((0.0, 0.0), 1.0).cache_key;
        let (x, y) = (at.0 as f32 + g.x + g.x_offset * g.font_size, at.1 as f32 + g.y - g.y_offset * g.font_size);
        let image = fonts.glyphs.get_image_uncached(&mut fonts.system, key).filter(|i| i.content == SwashContent::Color);
        if let Some(image) = image {
            pictures.push((image, x, y));
        } else if let Some(commands) = fonts.glyphs.get_outline_commands_uncached(&mut fonts.system, key) {
            use cosmic_text::Command as C;
            for c in &commands {
                match c {
                    C::MoveTo(p) => path.move_to(x + p.x, y - p.y),
                    C::LineTo(p) => path.line_to(x + p.x, y - p.y),
                    C::QuadTo(a, p) => path.quad_to(x + a.x, y - a.y, x + p.x, y - p.y),
                    C::CurveTo(a, b, p) => path.cubic_to(x + a.x, y - a.y, x + b.x, y - b.y, x + p.x, y - p.y),
                    C::Close => path.close(),
                }
            }
        }
    }
    if let Some(path) = path.finish() {
        if stroke > 0.1 && edge.a > 0.001 {
            // Twice as wide and behind the letters, so only the outside shows.
            let line = Stroke { width: stroke as f32 * 2.0, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
            to.stroke_path(&path, &paint(edge), &line, grow, None);
        }
        to.fill_path(&path, &paint(fill), FillRule::Winding, grow, None);
    }
    for (image, x, y) in pictures {
        let (w, h) = (image.placement.width, image.placement.height);
        let Some(mut pixels) = Pixmap::new(w, h).filter(|p| p.data().len() == image.data.len()) else { continue };
        for (p, s) in pixels.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(image.data.as_chunks::<4>().0.iter()) {
            let a = u16::from(s[3]);
            p.copy_from_slice(&[s[0], s[1], s[2], 255].map(|v| (u16::from(v) * a / 255) as u8));
        }
        let place = Transform::from_translate(x.round() + image.placement.left as f32, y.round() - image.placement.top as f32).post_concat(grow);
        let paint = PixmapPaint { opacity: fill.a.clamp(0.0, 1.0), quality: tiny_skia::FilterQuality::Bilinear, ..PixmapPaint::default() };
        to.draw_pixmap(0, 0, pixels.as_ref(), &paint, place, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_a_font_lacks_are_set_apart() {
        let latin = |c: char| (c as u32) < 0x900;
        assert_eq!(parts("Chai ☕ time 🎉!", &latin), [("Chai ", None), ("☕", Some(Script::Emoji)), (" time ", None), ("🎉", Some(Script::Emoji)), ("!", None)]);
        assert_eq!(parts("नमस्ते ji", &latin), [("नमस्ते", Some(Script::Indic)), (" ji", None)]);
        assert_eq!(parts("नमस्ते", &|_| true), [("नमस्ते", None)]);
        assert_eq!(parts("❤️👩🏽‍🍳", &latin), [("❤️👩🏽‍🍳", Some(Script::Emoji))]);
        assert_eq!(parts("© 5", &latin), [("© 5", None)]);
        assert!(parts("", &latin).is_empty());
    }
}
