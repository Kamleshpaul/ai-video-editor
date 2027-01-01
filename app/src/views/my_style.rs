//! Saving how the person likes their videos, and choosing that for the next one.

use super::{Ask, ask_first};
use crate::glyphs;
use crate::my_style::{NAME_KEY, free_style_name};
use crate::state::AppState;
use crate::theme::{GenshortsTokens, icons};
use rune::{Color, El, ScrollSpec, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, TextInput};

pub fn button(k: &Kit, t: GenshortsTokens) -> El {
    Button::new("Remember my style")
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .leading(icon(&glyphs::MY_STYLE, 12.0).color(t.text_secondary))
        .on_press(|st: &mut AppState, tx: &mut Tx| st.name_my_style(tx))
        .build(k)
        .key("my-style-save")
}

pub fn import_button(k: &Kit, t: GenshortsTokens) -> El {
    Button::new("Import a style")
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .leading(icon(&glyphs::DOWNLOAD, 12.0).color(t.text_secondary))
        .on_press(|_: &mut AppState, tx: &mut Tx| crate::keys::open_import_style_dialog(tx))
        .build(k)
        .key("my-style-import")
}

/// The saved ones, to switch on or off. None while there are none.
pub fn chips(s: &AppState, k: &Kit, t: GenshortsTokens) -> Option<El> {
    if s.my_styles.list.is_empty() {
        return None;
    }
    let chosen = s.chosen_style().map(|c| c.name.as_str());
    let mut chips = row().gap(6.0).flex_wrap();
    for (i, style) in s.my_styles.list.iter().enumerate() {
        let on = chosen == Some(style.name.as_str());
        let (switch, export, delete) = (style.name.clone(), style.name.clone(), style.name.clone());
        chips = chips.child(
            row()
                .key(format!("my-style-chip-{}", style.name))
                .h(28.0)
                .pr(3.0)
                .gap(1.0)
                .radius(7.0)
                .center_y()
                .fill(if on { t.accent_soft } else { t.surface_panel })
                .border(1.0, if on { t.accent } else { t.border_hairline })
                .child(
                    row()
                        .key(format!("my-style-{i}"))
                        .role("button")
                        .label(format!("{} {}", if on { "Stop using" } else { "Use" }, style.name))
                        .h_full()
                        .max_w(260.0)
                        .pl(11.0)
                        .pr(5.0)
                        .gap(6.0)
                        .radius(7.0)
                        .center_y()
                        .hover(k.c.hover)
                        .on_press(move |st: &mut AppState| st.switch_my_style(&switch))
                        .child(icon(if on { &icons::CHECK } else { &glyphs::MY_STYLE }, 13.0).color(if on { t.accent_text } else { t.text_muted }))
                        .child(
                            text(style.name.clone())
                                .font(TextStyle::new(12.0, 500.0))
                                .color(if on { t.text_primary } else { t.text_secondary })
                                .truncate(),
                        ),
                )
                .child(
                    el().key(format!("my-style-export-{i}"))
                        .role("button")
                        .label(format!("Export {}", style.name))
                        .size(22.0, 22.0)
                        .radius(5.0)
                        .center()
                        .hover(k.c.hover)
                        .on_press(move |_: &mut AppState, tx: &mut Tx| crate::keys::open_export_style_dialog(export.clone(), tx))
                        .child(icon(&icons::EXPORT, 11.0).color(t.text_muted)),
                )
                .child(
                    el().key(format!("my-style-delete-{i}"))
                        .role("button")
                        .label(format!("Delete {}", style.name))
                        .size(22.0, 22.0)
                        .radius(5.0)
                        .center()
                        .hover(k.c.hover)
                        .on_press(move |st: &mut AppState| st.my_styles.deleting = Some(delete.clone()))
                        .child(icon(&icons::TRASH, 11.0).color(t.text_muted)),
                ),
        );
    }
    Some(chips)
}

pub fn dialogs(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) {
    if let Some(name) = s.my_styles.deleting.clone() {
        let ask = Ask {
            title: "Delete this style?",
            why: format!("“{name}” and what the AI learned with it are gone for good. Videos you made with it stay as they are."),
            yes: "Delete",
            picture: &icons::TRASH,
        };
        ask_first(ask, move |st| st.forget_my_style(&name), |st| st.my_styles.deleting = None, k, t, overlays);
    }
    let Some(name) = &s.my_styles.naming else { return };
    let why = "Saves this video's fonts, colours, captions and how it was cut. Your next video starts with it.";
    let again = s.my_styles.named(&name.text).is_some();
    let field = TextInput::new(name)
        .label("Name")
        .on_edit(|st: &mut AppState| st.my_styles.naming.get_or_insert_default())
        .on_submit(|st: &mut AppState, _| st.remember_my_style())
        .build(k)
        .w_full()
        .key(NAME_KEY);
    let leave = |st: &mut AppState| st.my_styles.naming = None;
    let cancel = Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Regular).on_press(leave);
    let save = Button::new(if again { "Update" } else { "Save" })
        .leading(icon(&glyphs::MY_STYLE, 13.0).color(Color::WHITE))
        .variant(ButtonVariant::Contrast)
        .control_size(ControlSize::Regular)
        .on_press(|st: &mut AppState| st.remember_my_style());
    Dialog::new("my-style", "Remember my style")
        .open(true)
        .width(400.0)
        .fit()
        .child(
            col()
                .w_full()
                .px(16.0)
                .pt(2.0)
                .pb(18.0)
                .gap(14.0)
                .child(text(why).font(TextStyle::new(13.0, 400.0)).color(t.text_secondary).wrap())
                .child(field),
        )
        .footer(row().w_full().gap(8.0).justify_end().child(cancel.build(k).key("my-style-cancel")).child(save.build(k).key("my-style-yes")))
        .on_close(leave)
        .build(k, overlays);
}

pub fn import_dialog(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) {
    let Some(pending) = &s.my_styles.importing else { return };
    let final_name = free_style_name(&s.my_styles.list, &pending.style.name);
    let renamed = final_name != pending.style.name;

    let mut body = col()
        .w_full()
        .px(16.0)
        .pt(2.0)
        .pb(18.0)
        .gap(12.0)
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(icon(&glyphs::MY_STYLE, 14.0).color(t.accent_text))
                        .child(
                            text(pending.style.name.clone())
                                .font(TextStyle::new(14.0, 600.0))
                                .color(t.text_primary)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        ),
                )
                .children(renamed.then(|| {
                    text(format!("“{}” is already saved, so this will be added as “{final_name}”.", pending.style.name))
                        .font(TextStyle::new(12.0, 400.0))
                        .color(t.text_secondary)
                        .wrap()
                })),
        );

    if !pending.fonts.is_empty() {
        let mut fonts_col = col().w_full().gap(4.0);
        for font in &pending.fonts {
            let line = match font.families.first() {
                Some(family) => format!("{family} ({})", font.display_name),
                None => font.display_name.clone(),
            };
            fonts_col = fonts_col.child(text(line).font(TextStyle::new(12.0, 400.0)).color(t.text_secondary).wrap());
        }
        body = body.child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(icon(&icons::FONT, 12.0).color(t.text_muted))
                        .child(text("Fonts included").font(TextStyle::new(12.0, 600.0)).color(t.text_primary)),
                )
                .child(fonts_col),
        );
    }

    if !pending.missing_fonts.is_empty() {
        body = body.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .padding(8.0)
                .radius(7.0)
                .fill(k.c.layer_02)
                .border(1.0, t.border_hairline)
                .child(icon(&icons::FONT, 12.0).color(t.warning))
                .child(
                    text(format!(
                        "Not on this computer: {}. Another font will be used instead.",
                        pending.missing_fonts.join(", ")
                    ))
                    .font(TextStyle::new(12.0, 400.0))
                    .color(t.warning)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
                ),
        );
    }

    let lessons_section = if pending.style.lessons.is_empty() {
        text("No lessons for the AI included.").font(TextStyle::new(12.0, 400.0)).color(t.text_muted).wrap()
    } else {
        let mut list = col().w_full().gap(6.0);
        for lesson in &pending.style.lessons {
            list = list.child(text(format!("• {lesson}")).font(TextStyle::new(12.5, 400.0)).color(t.text_primary).wrap());
        }
        col()
            .key("my-style-import-lessons")
            .w_full()
            .max_h(180.0)
            .padding(10.0)
            .radius(8.0)
            .fill(k.c.layer_02)
            .border(1.0, t.border_hairline)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(list)
    };

    body = body.child(
        col()
            .w_full()
            .gap(6.0)
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(icon(&icons::COMMENT, 12.0).color(t.text_muted))
                    .child(text("Lessons the AI will follow").font(TextStyle::new(12.0, 600.0)).color(t.text_primary)),
            )
            .children((!pending.style.lessons.is_empty()).then(|| {
                text("Check these before adding a style from someone else.")
                    .font(TextStyle::new(11.5, 400.0))
                    .color(t.text_muted)
                    .wrap()
            }))
            .child(lessons_section),
    );

    let leave = |st: &mut AppState| st.cancel_import_style();
    let cancel = Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Regular).on_press(leave);
    let add = Button::new("Add")
        .leading(icon(&icons::PLUS, 13.0).color(Color::WHITE))
        .variant(ButtonVariant::Contrast)
        .control_size(ControlSize::Regular)
        .on_press(|st: &mut AppState| st.confirm_import_style());

    Dialog::new("my-style-import-dialog", "Add this style?")
        .open(true)
        .width(440.0)
        .fit()
        .child(body)
        .footer(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(cancel.build(k).key("my-style-import-cancel"))
                .child(add.build(k).key("my-style-import-yes")),
        )
        .on_close(leave)
        .build(k, overlays);
}
