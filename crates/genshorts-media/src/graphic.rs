//! Drawings: SVG in, a transparent picture out. Stickers, cards, icons and the like.
use crate::{MediaError, Result};
use resvg::{tiny_skia, usvg};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

/// A finished drawing.
pub struct Graphic {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Longer than any drawing a person would make; more is a mistake.
const MOST_TEXT: usize = 512 * 1024;
pub const SIDES: std::ops::RangeInclusive<u32> = 16..=3840;

/// *Blocking.* Draws an SVG so its longer side is `side` pixels. It can use installed fonts and
/// those in `fonts`. It can't reach files or the internet.
pub fn draw_svg(svg: &str, side: u32, fonts: &[PathBuf]) -> Result<Graphic> {
    let fail = |why: String| MediaError::Message(why);
    if svg.len() > MOST_TEXT {
        return Err(fail(format!("The SVG is {} KB; {} KB is the most.", svg.len() / 1024, MOST_TEXT / 1024)));
    }
    let mine = fonts.to_vec();
    let fonts = usvg::FontdbResolver::new(move || {
        let mut all = installed();
        for font in &mine {
            // One that is gone is replaced by another, as in titles.
            let _ = Arc::make_mut(&mut all).load_font_file(font);
        }
        all
    });
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver { resolve_data: Box::new(|_, _, _, _| None), resolve_string: Box::new(|_, _, _| None) },
        font: &fonts,
    };
    let options = usvg::Options {
        font_family: if cfg!(windows) { "Segoe UI" } else { "Helvetica Neue" }.into(),
        max_depth: 128,
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(svg, &options, &resolvers).map_err(|e| fail(format!("That SVG can't be drawn: {e}")))?;
    let size = tree.size();
    let scale = side.clamp(*SIDES.start(), *SIDES.end()) as f32 / size.width().max(size.height());
    let (width, height) = ((size.width() * scale).round().max(1.0) as u32, (size.height() * scale).round().max(1.0) as u32);
    let mut picture = tiny_skia::Pixmap::new(width, height).ok_or_else(|| fail("The SVG has no usable size.".into()))?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut picture.as_mut());
    if picture.pixels().iter().all(|p| p.alpha() == 0) {
        return Err(fail("Nothing in that SVG can be seen. Check its viewBox, and that shapes have a fill or stroke. <image> isn't supported.".into()));
    }
    let png = picture.encode_png().map_err(|e| fail(e.to_string()))?;
    Ok(Graphic { png, width, height })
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
}
