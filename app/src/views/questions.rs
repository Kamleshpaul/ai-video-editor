//! The AI's questions, above the message box.

use crate::state::AppState;
use crate::theme::{GenshortsTokens, icons};
use rune::{Color, El, ScrollSpec, TextStyle, col, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, TextInput};

/// Longer lists scroll, so the conversation stays in sight.
const TALLEST: f32 = 300.0;

pub fn card(s: &AppState, k: &Kit, t: GenshortsTokens) -> Option<El> {
    if s.questions.is_empty() {
        return None;
    }
    let mut card = col()
        .key("questions")
        .w_full()
        .padding(10.0)
        .gap(12.0)
        .radius(10.0)
        .fill(k.c.layer_02)
        .border(1.0, t.accent);
    let mut list = col().key("questions-list").w_full().max_h(TALLEST).gap(12.0).scroll(ScrollSpec { stick_bottom: false });
    for (qi, q) in s.questions.iter().enumerate() {
        let mut block = col()
            .w_full()
            .gap(5.0)
            .child(text(q.text.clone()).font(TextStyle::new(12.5, 600.0).lh(17.0)).color(t.text_primary).wrap());
        if q.several {
            block = block.child(text("Pick any that fit").font(TextStyle::new(11.0, 400.0)).color(t.text_muted));
        }
        for (oi, option) in q.options.iter().enumerate() {
            let picked = q.picked.contains(&oi);
            let mut words = col()
                .w(0.0)
                .grow(1.0)
                .gap(1.0)
                .child(text(option.label.clone()).font(TextStyle::new(12.0, 500.0).lh(16.0)).color(t.text_primary).wrap());
            if !option.description.trim().is_empty() {
                words = words.child(
                    text(option.description.clone()).font(TextStyle::new(11.0, 400.0).lh(15.0)).color(t.text_secondary).wrap(),
                );
            }
            let mut line = row()
                .key(format!("question-{qi}-option-{oi}"))
                .role("button")
                .label(option.label.clone())
                .w_full()
                .px(9.0)
                .py(7.0)
                .gap(8.0)
                .radius(7.0)
                .center_y()
                .fill(if picked { t.accent_soft } else { k.c.layer_03 })
                .border(1.0, if picked { t.accent } else { Color::TRANSPARENT })
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| st.pick_option(qi, oi))
                .child(words);
            if picked {
                line = line.child(icon(&icons::CHECK, 12.0).color(t.accent_text));
            }
            block = block.child(line);
        }
        block = block.child(
            TextInput::new(&q.typed)
                .label("Your answer")
                .placeholder(if q.options.is_empty() { "Type your answer" } else { "Or type your own answer" })
                .on_edit(move |st: &mut AppState| match st.questions.get_mut(qi) {
                    Some(q) => &mut q.typed,
                    None => &mut st.composer,
                })
                .on_submit(|st: &mut AppState, _| st.send_answers())
                .build(k)
                .key(format!("question-{qi}-typed"))
                .w_full(),
        );
        list = list.child(block);
    }
    card = card.child(list);
    Some(
        card.child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    Button::new("You decide")
                        .leading(icon(&icons::SPARKLE, 12.0).color(t.text_secondary))
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|st: &mut AppState| st.let_ai_decide())
                        .build(k)
                        .key("questions-skip"),
                )
                .child(
                    Button::new("Answer")
                        .leading(icon(&icons::ARROW_UP, 12.0).color(Color::WHITE))
                        .variant(ButtonVariant::Contrast)
                        .control_size(ControlSize::Small)
                        .disabled(!s.may_answer())
                        .on_press(|st: &mut AppState| st.send_answers())
                        .build(k)
                        .key("questions-send"),
                ),
        ),
    )
}
