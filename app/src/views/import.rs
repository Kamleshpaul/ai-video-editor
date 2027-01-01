//! The window that brings things in: files from the computer, or parts of YouTube videos.

use crate::glyphs;
use crate::state::{AppState, format_secs};
use crate::theme::{GenshortsTokens, icons};
use crate::youtube::{Found, Helper, SEARCH_KEY};
use rune::{Color, El, ScrollSpec, SurfaceFit, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, SegmentedControl, Spinner, TextInput};

const SMALL: TextStyle = TextStyle::new(11.5, 400.0);
const HEADING: TextStyle = TextStyle::new(13.0, 600.0);

pub fn view(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) {
    if !s.youtube.dialog {
        return;
    }
    let body = col().w_full().px(16.0).pt(2.0).pb(16.0).gap(18.0).child(files(s, k, t)).child(youtube(s, k, t));
    Dialog::new("import", "Import")
        .open(true)
        .width(600.0)
        .fit()
        .child(body)
        .on_close(|st: &mut AppState| st.youtube.dialog = false)
        .build(k, overlays);
}

fn files(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let over = s.youtube.hover;
    col()
        .key("import-drop")
        .role("button")
        .label("Choose files")
        .w_full()
        .h(128.0)
        .center()
        .gap(4.0)
        .radius(12.0)
        .fill(if over { t.accent_soft } else { k.c.layer_02 })
        .border(1.0, if over { t.accent } else { t.border_strong })
        .border_dash(6.0, 5.0)
        .hover(k.c.hover)
        .on_press(|_: &mut AppState, tx: &mut Tx| crate::keys::open_import_dialog(tx))
        .on_drop_files(|st: &mut AppState, paths, _| {
            st.youtube.hover = false;
            st.import_paths(paths);
        })
        .on_drop_hover(|st: &mut AppState, over, _| st.youtube.hover = over)
        .child(icon(&icons::UPLOAD, 20.0).color(if over { t.accent } else { t.text_muted }))
        .child(text("Drop files here, or press to choose").font(TextStyle::new(13.5, 500.0)).color(t.text_primary).pt(6.0))
        .child(text("Videos, pictures, music and fonts").font(SMALL).color(t.text_muted))
}

fn youtube(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let y = &s.youtube;
    let kind = SegmentedControl::new(&["Video", "Sound only"], Some(usize::from(y.sound_only)))
        .key("import-kind")
        .label("What to import")
        .icons(&[Some(&icons::FILM), Some(&icons::MUSIC)])
        .fit()
        .on_pick(|st: &mut AppState, i: usize, _: &mut Tx| st.youtube.sound_only = i == 1)
        .build(k);
    let head = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(icon(&glyphs::YOUTUBE, 16.0).color(t.text_secondary))
        .child(text("From YouTube").font(HEADING).color(t.text_primary))
        .child(el().grow(1.0))
        .child(kind);
    let part = col().w_full().gap(12.0).child(super::h_rule("import-rule", t)).child(head);
    if y.helper == Helper::Missing || matches!(y.helper, Helper::Getting(_)) {
        return part.child(helper(s, k, t)).children(problem(s, t));
    }
    let ready = y.helper == Helper::Ready && !y.searching && !y.search.text.trim().is_empty();
    let field = TextInput::new(&y.search)
        .placeholder("Search, or paste a YouTube link")
        .on_edit(|st: &mut AppState| &mut st.youtube.search)
        .on_submit(|st: &mut AppState, _| st.search_youtube())
        .build(k)
        .grow(1.0)
        .min_w(0.0)
        .key(SEARCH_KEY);
    let go = Button::new("Search")
        .leading(icon(&icons::SEARCH, 13.0).color(Color::WHITE))
        .variant(ButtonVariant::Contrast)
        .control_size(ControlSize::Regular)
        .disabled(!ready)
        .on_press(|st: &mut AppState| st.search_youtube())
        .build(k)
        .key("youtube-go");
    let results = if y.searching {
        Some(row().w_full().h(64.0).center().gap(8.0).child(Spinner::new().size(13.0).build(k)).child(text("Searching YouTube…").font(SMALL).color(t.text_muted)))
    } else {
        (!y.found.is_empty()).then(|| {
            col()
                .key("youtube-results")
                .w_full()
                .max_h(292.0)
                .gap(2.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .children(y.found.iter().map(|video| result(s, video, k, t)))
        })
    };
    part.child(row().key("youtube-ask").w_full().gap(8.0).center_y().child(field).child(go))
        .children(problem(s, t))
        .children(results)
        .child(text("Use only videos you made, or that their makers let you use.").font(SMALL).color(t.text_muted).key("youtube-rights"))
}

fn problem(s: &AppState, t: GenshortsTokens) -> Option<El> {
    s.youtube.problem.clone().map(|why| text(why).font(SMALL).color(t.danger).wrap().key("youtube-problem"))
}

/// Asked once, before anything is downloaded and run.
fn helper(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let act = match s.youtube.helper {
        Helper::Getting(bytes) => {
            let here = if bytes == 0 { "Downloading…".to_string() } else { format!("Downloading… {} MB", bytes / 1_000_000) };
            row().gap(8.0).center_y().child(Spinner::new().size(13.0).build(k)).child(text(here).font(SMALL).color(t.text_secondary))
        }
        _ => Button::new("Download yt-dlp")
            .leading(icon(&icons::UPLOAD, 13.0).color(Color::WHITE).rotate(std::f32::consts::PI))
            .variant(ButtonVariant::Contrast)
            .control_size(ControlSize::Regular)
            .on_press(|st: &mut AppState| st.get_youtube_helper())
            .build(k)
            .key("youtube-helper"),
    };
    let why = "This needs yt-dlp, a free program that fetches videos. It's downloaded once from its makers on GitHub, about 40 MB.";
    row()
        .w_full()
        .gap(16.0)
        .padding(14.0)
        .radius(10.0)
        .center_y()
        .fill(k.c.layer_02)
        .child(text(why).font(TextStyle::new(12.5, 400.0)).color(t.text_secondary).wrap().grow(1.0).w(0.0))
        .child(act)
}

fn result(s: &AppState, video: &Found, k: &Kit, t: GenshortsTokens) -> El {
    let open = video.clone();
    let mut about = vec![format_secs(video.seconds)];
    if !video.channel.is_empty() {
        about.insert(0, video.channel.clone());
    }
    row()
        .key(format!("youtube-{}", video.id))
        .role("button")
        .label(format!("Open {}", video.title))
        .w_full()
        .padding(6.0)
        .gap(12.0)
        .radius(8.0)
        .center_y()
        .hover(k.c.hover)
        .on_press(move |st: &mut AppState| st.open_youtube(open.clone()))
        .child(poster(s, &video.id, 96.0, 54.0, k, t))
        .child(
            col()
                .grow(1.0)
                .w(0.0)
                .gap(3.0)
                .child(text(video.title.clone()).font(k.ty.ui_medium).color(t.text_primary).truncate())
                .child(text(about.join(" · ")).font(SMALL).color(t.text_muted).truncate()),
        )
        .child(icon(&icons::CHEVRON_RIGHT, 13.0).color(t.text_muted))
}

/// A video's small picture, or a film while it isn't here.
pub fn poster(s: &AppState, id: &str, w: f32, h: f32, k: &Kit, t: GenshortsTokens) -> El {
    let frame = el().size(w, h).radius(6.0).clip_rounded(6.0).fill(k.c.layer_03).center();
    match s.youtube.pictures.get(id) {
        Some(px) => frame.child(el().w_full().h_full().pixels_fit(px, SurfaceFit::Fill)),
        None => frame.child(icon(&icons::FILM, 16.0).color(t.text_muted)),
    }
}
