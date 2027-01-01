//! Drawings: SVG in, a transparent picture out. Stickers, cards, icons and the like.
use crate::{MediaError, Result};
use resvg::{tiny_skia, usvg};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

/// A finished drawing.
pub struct Graphic {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Longer than any drawing a person would make; more is a mistake.
pub(crate) const MOST_TEXT: usize = 512 * 1024;
pub const SIDES: std::ops::RangeInclusive<u32> = 16..=3840;

/// What usvg needs to read a drawing. It can't reach files or the internet.
pub(crate) struct Reading {
    pub options: usvg::Options,
    fonts: usvg::FontdbResolver,
}

impl Reading {
    pub fn resolvers(&self) -> usvg::Resolvers<'_> {
        usvg::Resolvers {
            image_href: usvg::ImageHrefResolver { resolve_data: Box::new(|_, _, _, _| None), resolve_string: Box::new(|_, _, _| None) },
            font: &self.fonts,
        }
    }
}

/// With installed fonts and those in `fonts`.
pub(crate) fn options_with(fonts: &[PathBuf]) -> Reading {
    let mine = fonts.to_vec();
    Reading {
        options: usvg::Options {
            font_family: if cfg!(windows) { "Segoe UI" } else { "Helvetica Neue" }.into(),
            max_depth: 128,
            ..Default::default()
        },
        fonts: usvg::FontdbResolver::new(move || fonts_with(&mine)),
    }
}

/// *Blocking.* An SVG as pixels, its longer side `side` of them.
pub(crate) fn rendered(svg: &str, side: u32, fonts: &[PathBuf]) -> Result<tiny_skia::Pixmap> {
    let fail = |why: String| MediaError::Message(why);
    let reading = options_with(fonts);
    let tree = usvg::Tree::from_str(svg, &reading.options, &reading.resolvers()).map_err(|e| fail(format!("That SVG can't be drawn: {e}")))?;
    let size = tree.size();
    let scale = side.clamp(*SIDES.start(), *SIDES.end()) as f32 / size.width().max(size.height());
    let (width, height) = ((size.width() * scale).round().max(1.0) as u32, (size.height() * scale).round().max(1.0) as u32);
    let mut picture = tiny_skia::Pixmap::new(width, height).ok_or_else(|| fail("The SVG has no usable size.".into()))?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut picture.as_mut());
    Ok(picture)
}

/// *Blocking.* Draws an SVG so its longer side is `side` pixels. It can use installed fonts and
/// those in `fonts`. It can't reach files or the internet.
pub fn draw_svg(svg: &str, side: u32, fonts: &[PathBuf]) -> Result<Graphic> {
    let fail = |why: String| MediaError::Message(why);
    if svg.len() > MOST_TEXT {
        return Err(fail(format!("The SVG is {} KB; {} KB is the most.", svg.len() / 1024, MOST_TEXT / 1024)));
    }
    let picture = rendered(svg, side, fonts)?;
    if picture.pixels().iter().all(|p| p.alpha() == 0) {
        return Err(fail(NOTHING.into()));
    }
    let png = picture.encode_png().map_err(|e| fail(e.to_string()))?;
    Ok(Graphic { png, width: picture.width(), height: picture.height() })
}

pub(crate) const NOTHING: &str = "Nothing in that SVG can be seen. Check its viewBox, and that shapes have a fill or stroke. <image> isn't supported.";

/// Family names inside a `.ttf`, `.otf` or `.ttc` file's bytes, or an error if it isn't a valid font.
pub fn font_families_in(bytes: &[u8]) -> Result<Vec<String>> {
    let mut db = usvg::fontdb::Database::new();
    let ids = db.load_font_source(usvg::fontdb::Source::Binary(Arc::new(bytes.to_vec())));
    if ids.is_empty() {
        return Err(MediaError::Message("Not a valid font file.".into()));
    }
    let mut names = Vec::new();
    for id in ids {
        if let Some(face) = db.face(id) {
            for (family, _) in &face.families {
                if !family.is_empty() && !names.iter().any(|n: &String| n.eq_ignore_ascii_case(family)) {
                    names.push(family.clone());
                }
            }
        }
    }
    if names.is_empty() {
        return Err(MediaError::Message("The font has no family name.".into()));
    }
    Ok(names)
}

/// The installed fonts and these. A drawing that moves asks for them on every frame, so the last
/// answer is kept.
fn fonts_with(mine: &[PathBuf]) -> Arc<usvg::fontdb::Database> {
    type Known = Mutex<Option<(Vec<PathBuf>, Arc<usvg::fontdb::Database>)>>;
    static LAST: Known = Mutex::new(None);
    if mine.is_empty() {
        return installed();
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, all)) = last.as_ref().filter(|(of, _)| of == mine) {
        return all.clone();
    }
    let mut all = installed();
    for font in mine {
        // One that is gone is replaced by another, as in titles.
        let _ = Arc::make_mut(&mut all).load_font_file(font);
    }
    *last = Some((mine.to_vec(), all.clone()));
    all
}

/// Reading every font takes a while, so it is done once.
fn installed() -> Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut fonts = usvg::fontdb::Database::new();
            fonts.load_system_fonts();
            let (sans, serif, mono) = if cfg!(windows) { ("Segoe UI", "Georgia", "Consolas") } else { ("Helvetica Neue", "Georgia", "Menlo") };
            fonts.set_sans_serif_family(sans);
            fonts.set_serif_family(serif);
            fonts.set_monospace_family(mono);
            Arc::new(fonts)
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawing_is_transparent_around_and_sized_as_asked() {
        let g = draw_svg(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><rect x="50" y="25" width="100" height="50" fill="#ff0000"/></svg>"##, 400, &[]).unwrap();
        assert_eq!((g.width, g.height), (400, 200));
        let img = image::load_from_memory(&g.png).unwrap().into_rgba8();
        assert_eq!(img.get_pixel(5, 5)[3], 0);
        assert_eq!(img.get_pixel(200, 100).0, [255, 0, 0, 255]);
    }

    #[test]
    fn words_are_drawn_and_mistakes_are_explained() {
        assert!(draw_svg(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 100"><text x="10" y="70" font-size="60" fill="white">Hi नमस्ते</text></svg>"##, 300, &[]).is_ok());
        assert!(draw_svg("not a drawing", 300, &[]).is_err());
        assert!(draw_svg(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"/>"#, 300, &[]).is_err());
        // It can't show a file from the computer.
        let file = std::env::temp_dir().join("genshorts-secret.svg");
        std::fs::write(&file, r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>"#).unwrap();
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><image href="{}" width="10" height="10"/></svg>"#, file.display());
        assert!(draw_svg(&svg, 300, &[]).is_err());
    }

    #[test]
    fn font_families_in_checks_real_and_invalid_fonts() {
        assert!(font_families_in(b"").is_err());
        assert!(font_families_in(b"not a font at all").is_err());
        let png = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../samples/still.png");
        if let Ok(bytes) = std::fs::read(png) {
            assert!(font_families_in(&bytes).is_err());
        }
        let font = PathBuf::from("/System/Library/Fonts/Supplemental/Andale Mono.ttf");
        if let Ok(bytes) = std::fs::read(font) {
            let families = font_families_in(&bytes).unwrap();
            assert!(!families.is_empty());
        }
    }
}
