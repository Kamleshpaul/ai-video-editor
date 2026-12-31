//! Every project, newest first.

use super::picker::brand;
use crate::jobs::ProjectCard;
use crate::state::{AppState, format_secs};
use crate::theme::{GenshortsTokens, icons};
use rune::{Color, El, ScrollSpec, SurfaceFit, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, IconButton, IconButtonVariant, Kit};
use std::time::SystemTime;

const CARD_W: f32 = 216.0;
const COLUMN_W: f32 = CARD_W * 4.0 + 16.0 * 3.0;

pub fn view(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let count = s.shelf.cards.len();
    let head = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(
            col()
                .gap(3.0)
                .child(text("Projects").font(TextStyle::new(22.0, 600.0).lh(28.0)).color(t.text_primary))
                .child(ai_line(s, k, t)),
        )
        .child(
            row()
                .gap(8.0)
                .child(
                    Button::new("Open file…")
                        .leading(icon(&icons::FOLDER, 14.0).color(t.text_secondary))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Large)
                        .on_press(|_: &mut AppState, tx: &mut Tx| crate::keys::open_project_dialog(tx))
                        .build(k)
                        .key("home-open"),
                )
                .child(
                    Button::new("New project")
                        .variant(ButtonVariant::Contrast)
                        .control_size(ControlSize::Large)
                        .leading(icon(&icons::PLUS, 14.0).color(Color::WHITE))
                        .on_press(|st: &mut AppState| st.new_project())
                        .build(k)
                        .key("home-new"),
                ),
        );

    let mut grid = row().key("project-grid").w_full().gap(16.0).flex_wrap();
    for (i, card) in s.shelf.cards.iter().enumerate() {
        grid = grid.child(project_card(s, i, card, k, t));
    }
    let body = if count == 0 {
        let note = if s.shelf.loaded {
            "No projects yet. Press New project, or drop your clips here to start one."
        } else {
            "Loading your projects…"
        };
        col().w_full().py(80.0).items_center().child(text(note).font(k.ty.ui).color(t.text_muted))
    } else {
        grid
    };

    col()
        .key("home")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .fill(t.surface_canvas)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(col().w(COLUMN_W).py(32.0).gap(24.0).child(head).child(body))
}

/// Which AI new edits go to.
fn ai_line(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let mut line = row()
        .key("home-ai")
        .role("button")
        .label("Change how you edit")
        .h(22.0)
        .gap(6.0)
        .radius(5.0)
        .center_y()
        .hover(k.c.hover)
        .on_press(|st: &mut AppState| st.open_welcome());
    let label = if s.settings.by_hand {
        "Editing by hand".to_string()
    } else if let (Some(agent), Some(label)) = (s.current_agent(), s.current_model_label()) {
        line = line.child(brand(agent.kind, 12.0, t));
        format!("Editing with {label}")
    } else if s.detecting_agents {
        "Finding your AI…".to_string()
    } else {
        "No AI connected".to_string()
    };
    line.child(text(label).font(TextStyle::new(12.5, 400.0)).color(t.text_secondary))
        .child(text("Change").font(TextStyle::new(12.5, 500.0)).color(t.accent_text))
}

fn project_card(s: &AppState, index: usize, card: &ProjectCard, k: &Kit, t: GenshortsTokens) -> El {
    let picture = el().w_full().h(150.0).fill(t.surface_stage).center();
    let picture = match s.shelf.posters.get(&card.path) {
        Some((_, px)) => picture.child(el().w_full().h_full().pixels_fit(px, SurfaceFit::Fit)),
        None => picture.child(icon(&icons::FILM, 22.0).color(t.text_muted)),
    };
    let length = if card.clips == 0 { "Empty".to_string() } else { format_secs(card.seconds) };
    let (open, trash) = (card.path.clone(), card.clone());
    col()
        .key(format!("project-{index}"))
        .role("button")
        .label(format!("Open {}", card.name))
        .w(CARD_W)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(t.surface_panel)
        .border(1.0, t.border_hairline)
        .hover(k.c.hover)
        .on_press(move |st: &mut AppState| st.open_project_file(open.clone()))
        .child(picture)
        .child(
            row()
                .w_full()
                .pl(12.0)
                .pr(6.0)
                .py(9.0)
                .gap(4.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(card.name.clone()).font(TextStyle::new(13.0, 550.0)).color(t.text_primary).truncate())
                        .child(
                            text(format!("{length} · {}", ago(card.modified, SystemTime::now())))
                                .font(TextStyle::new(11.5, 400.0))
                                .color(t.text_muted)
                                .truncate(),
                        ),
                )
                .child(
                    IconButton::new(&icons::TRASH)
                        .label(format!("Move {} to the {}", card.name, crate::os::TRASH))
                        .variant(IconButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(move |st: &mut AppState| st.shelf.deleting = Some(trash.clone()))
                        .build(k)
                        .key(format!("project-trash-{index}")),
                ),
        )
}

/// Asks before a project goes to the Trash.
pub fn confirm_delete(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) {
    let Some(card) = &s.shelf.deleting else { return };
    let going = card.clone();
    let body = text(format!(
        "“{}” moves to the {} and its chat is deleted. Your videos and photos stay where they are.",
        card.name,
        crate::os::TRASH
    ))
    .font(TextStyle::new(13.0, 400.0))
    .color(t.text_secondary)
    .wrap();
    let footer = row()
        .w_full()
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(|st: &mut AppState| st.shelf.deleting = None)
                .build(k)
                .key("delete-cancel-btn"),
        )
        .child(
            Button::new("Delete")
                .leading(icon(&icons::TRASH, 13.0).color(t.danger))
                .variant(ButtonVariant::Danger)
                .control_size(ControlSize::Regular)
                .on_press(move |st: &mut AppState| {
                    st.shelf.deleting = None;
                    st.trash_project(going.clone());
                })
                .build(k)
                .key("delete-confirm-btn"),
        );
    Dialog::new("delete-dialog", "Delete this project?")
        .open(true)
        .width(400.0)
        .fit()
        .child(col().w_full().px(16.0).pt(2.0).pb(18.0).child(body))
        .footer(footer)
        .on_close(|st: &mut AppState| st.shelf.deleting = None)
        .build(k, overlays);
}

pub fn ago(then: SystemTime, now: SystemTime) -> String {
    let mins = now.duration_since(then).map_or(0, |d| d.as_secs() / 60);
    let (n, unit) = match mins {
        0 => return "just now".into(),
        1..60 => (mins, "minute"),
        60..1440 => (mins / 60, "hour"),
        1440..43200 => (mins / 1440, "day"),
        43200..525600 => (mins / 43200, "month"),
        _ => (mins / 525600, "year"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}
