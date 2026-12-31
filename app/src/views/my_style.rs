//! Saving how the person likes their videos, and choosing that for the next one.

use super::{Ask, ask_first};
use crate::glyphs;
use crate::my_style::NAME_KEY;
use crate::state::AppState;
use crate::theme::{GenshortsTokens, icons};
use rune::{Color, El, TextStyle, Tx, col, el, icon, row, text};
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

/// The saved ones, to switch on or off. None while there are none.
pub fn chips(s: &AppState, k: &Kit, t: GenshortsTokens) -> Option<El> {
    if s.my_styles.list.is_empty() {
        return None;
    }
    let chosen = s.chosen_style().map(|c| c.name.as_str());
    let mut chips = row().gap(6.0).flex_wrap();
    for (i, style) in s.my_styles.list.iter().enumerate() {
        let on = chosen == Some(style.name.as_str());
        let (switch, delete) = (style.name.clone(), style.name.clone());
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
