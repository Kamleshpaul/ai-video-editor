//! Where an AI edit begins: footage, videos to edit it like, a style, and a few words.

use crate::brief::{LENGTHS, RECIPES, Recipe};
use crate::jobs::Zone;
use crate::state::{AppState, AspectPreset, format_secs};
use crate::theme::{AiVideoTokens, icons};
use rune::{Align, Color, El, Icon, Pixels, ScrollSpec, SurfaceFit, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Spinner, TextArea};
use ai_video_core::{AssetKind, EditCommand};

const WIDTH: f32 = 900.0;
const SMALL: TextStyle = TextStyle::new(11.5, 400.0);
const HEADING: TextStyle = TextStyle::new(13.0, 600.0);

pub fn view(s: &AppState, k: &Kit, t: AiVideoTokens, overlays: &mut Vec<El>) -> El {
    let page = col()
        .w_full()
        .max_w(WIDTH + 48.0)
        .px(24.0)
        .py(28.0)
        .gap(26.0)
        .child(
            row()
                .w_full()
                .gap(14.0)
                .child(footage(s, k, t))
                .child(references(s, k, t)),
        )
        .child(about(s, k, t))
        .child(styles(s, k, t))
        .child(details(s, k, t));

    col()
        .key("start")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(t.surface_canvas)
        .child(
            col()
                .key("start-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .items_center()
                .scroll(ScrollSpec { stick_bottom: false })
                .child(page),
        )
        .child(super::h_rule("start-footer-rule", t))
        .child(footer(s, k, t, overlays))
}

fn section(title: &'static str, note: &'static str, t: AiVideoTokens) -> El {
    row()
        .gap(8.0)
        .center_y()
        .child(text(title).font(HEADING).color(t.text_primary))
        .child(text(note).font(SMALL).color(t.text_muted))
}

fn footage(s: &AppState, k: &Kit, t: AiVideoTokens) -> El {
    let mut tiles = Vec::new();
    for a in &s.history.project().assets {
        let tag = if s.is_broll_asset(&a.id) {
            Some("B-roll".to_string())
        } else {
            (a.duration > 0.0).then(|| format_secs(a.duration))
        };
        let mark = match a.kind {
            AssetKind::Audio => &icons::MUSIC,
            AssetKind::Image => &icons::IMAGE,
            AssetKind::Video => &icons::FILM,
        };
        let remove = EditCommand::RemoveAsset { asset: a.id.clone() };
        tiles.push(tile(&a.id, &a.name, tag, mark, s.asset_posters.get(&a.id), remove, k, t));
    }
    zone(s, Zone::Footage, "Your footage", "Drop videos or a whole folder", "Pictures and music work too", tiles, k, t)
        .grow(3.0)
}

fn references(s: &AppState, k: &Kit, t: AiVideoTokens) -> El {
    let mut tiles = Vec::new();
    for r in &s.history.project().references {
        let name = r.path.as_ref().and_then(|p| p.file_name()).map_or(r.note.clone(), |n| n.to_string_lossy().into());
        let remove = EditCommand::RemoveReference { reference: r.id.clone() };
        tiles.push(tile(&r.id, &name, None, &icons::FILM, s.asset_posters.get(&r.id), remove, k, t));
    }
    zone(
        s,
        Zone::References,
        "Edit it like these",
        "Drop videos you want yours to look like",
        "The AI copies their pace, captions and colour",
        tiles,
        k,
        t,
    )
    .grow(2.0)
}

#[allow(clippy::too_many_arguments)]
fn zone(
    s: &AppState,
    zone: Zone,
    title: &'static str,
    ask: &'static str,
    note: &'static str,
    tiles: Vec<El>,
    k: &Kit,
    t: AiVideoTokens,
) -> El {
    let over = s.brief.hover == Some(zone);
    let name = if zone == Zone::References { "references" } else { "footage" };
    let button = |label: &'static str, folder: bool| {
        Button::new(label)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .on_press(move |_: &mut AppState, tx: &mut Tx| crate::keys::open_zone_dialog(zone, folder, tx))
            .build(k)
            .key(format!("start-{name}-{}", if folder { "folder" } else { "files" }))
    };
    let mut head = row().w_full().h(24.0).gap(8.0).center_y().child(text(title).font(HEADING).color(t.text_primary));
    if zone == Zone::Footage && s.brief.reading > 0 {
        head = head
            .child(Spinner::new().size(11.0).build(k))
            .child(text("Reading files…").font(SMALL).color(t.text_muted));
    }
    let buttons = row().gap(6.0).child(button("Choose files…", false)).child(button("Choose folder…", true));
    let body = if tiles.is_empty() {
        col()
            .w_full()
            .grow(1.0)
            .center()
            .gap(4.0)
            .child(icon(&icons::UPLOAD, 20.0).color(if over { t.accent } else { t.text_muted }))
            .child(text(ask).font(TextStyle::new(13.5, 500.0)).color(t.text_primary).pt(6.0))
            .child(text(note).font(SMALL).color(t.text_muted))
            .child(buttons.pt(10.0))
    } else {
        head = head.child(el().grow(1.0)).child(buttons);
        let mut grid = row().w_full().gap(8.0).flex_wrap();
        for tile in tiles {
            grid = grid.child(tile);
        }
        col()
            .key(format!("start-{name}-tiles"))
            .w_full()
            .max_h(196.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(grid)
    };
    col()
        .key(format!("start-{name}"))
        .w(0.0)
        .min_h(150.0)
        .padding(14.0)
        .gap(12.0)
        .radius(12.0)
        .fill(if over { t.accent_soft } else { t.surface_panel })
        .border(1.0, if over { t.accent } else { t.border_strong })
        .border_dash(6.0, 5.0)
        .on_drop_files(move |st: &mut AppState, paths, _| {
            st.brief.hover = None;
            st.add_files(paths, zone);
        })
        .on_drop_hover(move |st: &mut AppState, over, _| {
            if over {
                st.brief.hover = Some(zone);
            } else if st.brief.hover == Some(zone) {
                st.brief.hover = None;
            }
        })
        .child(head)
        .child(body)
}

#[allow(clippy::too_many_arguments)]
fn tile(
    id: &str,
    name: &str,
    tag: Option<String>,
    mark: &'static Icon,
    poster: Option<&Pixels>,
    remove: EditCommand,
    k: &Kit,
    t: AiVideoTokens,
) -> El {
    let mut picture = el().w_full().h(58.0).radius(6.0).clip_rounded(6.0).fill(k.c.layer_03).center();
    picture = match poster {
        Some(px) => picture.child(el().w_full().h_full().pixels_fit(px, SurfaceFit::Fill)),
        None => picture.child(icon(mark, 15.0).color(t.text_muted)),
    };
    let badge = || Color::srgba(0x000000a8);
    if let Some(tag) = tag {
        picture = picture.child(
            el().absolute(4.0, 40.0)
                .px(4.0)
                .radius(3.0)
                .fill(badge())
                .child(text(tag).font(TextStyle::new(10.0, 500.0)).color(Color::WHITE)),
        );
    }
    picture = picture.child(
        el().key(format!("start-remove-{id}"))
            .role("button")
            .label(format!("Remove {name}"))
            .absolute(72.0, 4.0)
            .size(16.0, 16.0)
            .radius(8.0)
            .center()
            .fill(badge())
            .on_press(move |st: &mut AppState| {
                let _ = st.apply_edit("Remove file", std::slice::from_ref(&remove));
            })
            .child(icon(&icons::CLOSE, 9.0).color(Color::WHITE)),
    );
    col()
        .key(format!("start-tile-{id}"))
        .w(92.0)
        .gap(4.0)
        .child(picture)
        .child(text(name.to_string()).font(TextStyle::new(10.5, 400.0)).color(t.text_secondary).truncate())
}

fn styles(s: &AppState, k: &Kit, t: AiVideoTokens) -> El {
    let note = if s.history.project().references.is_empty() {
        "Or leave it to the AI"
    } else {
        "Optional: your references come first"
    };
    let mut grid = col().w_full().gap(10.0);
    for (r, four) in RECIPES.chunks(4).enumerate() {
        let mut line = row().w_full().gap(10.0);
        for (c, recipe) in four.iter().enumerate() {
            line = line.child(style_card(s, r * 4 + c, recipe, k, t));
        }
        grid = grid.child(line);
    }
    col().w_full().gap(10.0).child(section("Style", note, t)).child(grid)
}

fn style_card(s: &AppState, index: usize, recipe: &Recipe, k: &Kit, t: AiVideoTokens) -> El {
    let active = s.brief.recipe == Some(index);
    let mut sample = row().w_full().h(56.0).gap(5.0).center().fill(Color::srgb(0x17181c));
    if let Some(pack) = s.recipe_look(recipe) {
        let caption = &pack.caption;
        let font = TextStyle {
            family: rune::Family::intern(&caption.font),
            ..TextStyle::new(17.0, f32::from(caption.weight))
        };
        let word = |w: &str| if caption.uppercase { w.to_uppercase() } else { w.to_string() };
        sample = sample
            .child(text(word("Your")).font(font).color(super::preview::rgba_to_color(caption.color)))
            .child(text(word("words")).font(font).color(super::preview::rgba_to_color(caption.highlight_color)));
    }
    col()
        .key(format!("start-style-{index}"))
        .role("button")
        .label(format!("{} style: {}", recipe.name, recipe.blurb))
        .grow(1.0)
        .w(0.0)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(if active { t.accent_soft } else { t.surface_panel })
        .border(if active { 1.5 } else { 1.0 }, if active { t.accent } else { t.border_hairline })
        .hover(k.c.hover)
        .on_press(move |st: &mut AppState| {
            st.brief.recipe = if st.brief.recipe == Some(index) { None } else { Some(index) };
        })
        .child(sample)
        .child(
            col()
                .w_full()
                .px(11.0)
                .py(9.0)
                .gap(2.0)
                .child(text(recipe.name).font(TextStyle::new(12.5, 600.0)).color(t.text_primary))
                .child(text(recipe.blurb).font(TextStyle::new(11.5, 400.0).lh(15.0)).color(t.text_secondary).wrap()),
        )
}

fn details(s: &AppState, k: &Kit, t: AiVideoTokens) -> El {
    let chip = |key: String, label: String, active: bool| {
        row()
            .key(key)
            .role("button")
            .label(label.clone())
            .h(28.0)
            .px(11.0)
            .radius(7.0)
            .center_y()
            .fill(if active { t.accent_soft } else { t.surface_panel })
            .border(1.0, if active { t.accent } else { t.border_hairline })
            .hover(k.c.hover)
            .child(text(label).font(TextStyle::new(12.0, 500.0)).color(if active { t.text_primary } else { t.text_secondary }))
    };
    let mut lengths = row().gap(6.0);
    for length in LENGTHS {
        let label = length.map_or("AI decides".into(), |n| format!("{n} s"));
        let key = format!("start-length-{}", length.unwrap_or(0));
        lengths = lengths.child(
            chip(key, label, s.brief.length == length).on_press(move |st: &mut AppState| st.brief.length = length),
        );
    }
    let canvas = s.history.project().canvas;
    let current = AspectPreset::from_canvas(canvas.width, canvas.height);
    let mut shapes = row().gap(6.0);
    for aspect in AspectPreset::ALL {
        let (w, h) = aspect.size();
        shapes = shapes.child(
            chip(format!("start-shape-{}", aspect.short_label()), aspect.label().into(), aspect == current).on_press(
                move |st: &mut AppState| {
                    let canvas = EditCommand::SetCanvas { width: Some(w), height: Some(h), fps: None, background: None };
                    let _ = st.apply_edit("Set shape", &[canvas]);
                },
            ),
        );
    }
    let mut languages = row().gap(6.0);
    for (language, label) in crate::ai::LANGUAGES {
        let active = s.settings.spoken.as_deref() == language;
        languages = languages.child(
            chip(format!("start-language-{}", language.unwrap_or("mac")), label.into(), active)
                .on_press(move |st: &mut AppState| st.choose_language(language)),
        );
    }
    col()
        .w_full()
        .gap(18.0)
        .child(
            row()
                .w_full()
                .gap(32.0)
                .child(col().gap(10.0).child(section("Length", "", t)).child(lengths))
                .child(col().gap(10.0).child(section("Shape", "", t)).child(shapes)),
        )
        .child(col().gap(10.0).child(section("Spoken language", "For captions", t)).child(languages))
}

fn about(s: &AppState, k: &Kit, t: AiVideoTokens) -> El {
    let about = TextArea::new(&s.brief.about)
        .label("What is the video about?")
        .placeholder("What is it about? Anything to keep, leave out or say on screen?")
        .auto_grow(2, 5)
        .on_edit(|st: &mut AppState| &mut st.brief.about)
        .build(k)
        .key("start-about")
        .w_full();
    col().w_full().gap(10.0).child(section("Tell the AI more", "Optional, in any language", t)).child(about)
}

fn footer(s: &AppState, k: &Kit, t: AiVideoTokens, overlays: &mut Vec<El>) -> El {
    let mut right = row().gap(8.0).center_y();
    if !s.is_empty() {
        right = right.child(
            Button::new("Go to timeline")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Large)
                .on_press(|st: &mut AppState| st.brief.open = false)
                .build(k)
                .key("start-timeline"),
        );
    }
    right = right.child(
        Button::new("Edit my video")
            .variant(ButtonVariant::Contrast)
            .control_size(ControlSize::Large)
            .leading(icon(&icons::SPARKLE, 14.0).color(Color::WHITE))
            .disabled(!s.may_start())
            .on_press(|st: &mut AppState| st.start_ai_edit())
            .build(k)
            .key("start-edit"),
    );
    let left = row().gap(4.0).center_y().child(text("Editor").font(SMALL).color(t.text_muted)).child(
        super::picker::trigger(s, k, t, overlays),
    );
    row()
        .w_full()
        .h(60.0)
        .justify_center()
        .align(Align::Center)
        .fill(t.surface_chrome)
        .child(row().w_full().max_w(WIDTH + 48.0).px(24.0).center_y().justify_between().child(left).child(right))
}
