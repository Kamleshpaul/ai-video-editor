//! Comments: writing one under the preview, the list waiting to be fixed, and pins on the ruler.

use crate::comments::INPUT_KEY;
use crate::state::{AppState, format_tc};
use crate::theme::{GenshortsTokens, icons, mono_medium};
use rune::{Color, El, ScrollSpec, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, TextInput};

/// In the transport bar.
pub fn button(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let active = s.comment_draft.is_some();
    row()
        .key("comment-start")
        .role("button")
        .label(if active { "Close the comment" } else { "Comment at this moment" })
        .h(26.0)
        .px(8.0)
        .gap(5.0)
        .radius(6.0)
        .center_y()
        .fill(if active { t.accent_soft } else { rune::Color::TRANSPARENT })
        .hover(k.c.hover)
        .on_press(|st: &mut AppState, tx: &mut Tx| st.toggle_comment(tx))
        .child(icon(&icons::COMMENT, 13.0).color(t.text_secondary))
        .child(text("Comment").font(TextStyle::new(12.0, 500.0)).color(t.text_primary))
}

/// Between the picture and the transport bar while one is being written.
pub fn draft_bar(s: &AppState, k: &Kit, t: GenshortsTokens) -> Option<El> {
    let draft = s.comment_draft.as_ref()?;
    let fps = s.history.project().canvas.fps;
    Some(
        row()
            .key("comment-draft")
            .w_full()
            .h(46.0)
            .px(12.0)
            .gap(8.0)
            .center_y()
            .fill(t.surface_chrome)
            .child(text(format_tc(draft.at, fps)).font(mono_medium(11.5)).color(t.warning))
            .child(
                TextInput::new(&draft.text)
                    .label("Comment")
                    .placeholder("What should change here?")
                    .on_edit(|st: &mut AppState| {
                        &mut st.comment_draft.get_or_insert_with(Default::default).text
                    })
                    .on_submit(|st: &mut AppState, _| st.finish_comment())
                    .build(k)
                    .key(INPUT_KEY)
                    .grow(1.0),
            )
            .child(
                Button::new("Add")
                    .leading(icon(&icons::PLUS, 12.0).color(Color::WHITE))
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Small)
                    .on_press(|st: &mut AppState| st.finish_comment())
                    .build(k)
                    .key("comment-add"),
            ),
    )
}

/// Above the message box: everything still to fix, and one button to fix it.
pub fn list(s: &AppState, k: &Kit, t: GenshortsTokens) -> Option<El> {
    let open = s.open_comments();
    if open.is_empty() {
        return None;
    }
    let fps = s.history.project().canvas.fps;
    let count = open.len();
    let head = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(
            text(if count == 1 { "1 comment".into() } else { format!("{count} comments") })
                .font(TextStyle::new(12.0, 600.0))
                .color(t.text_primary),
        )
        .child(
            Button::new(if count == 1 { "Fix it" } else { "Fix all" })
                .leading(icon(&icons::WAND, 12.0).color(Color::WHITE))
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .disabled(s.agent_busy)
                .on_press(|st: &mut AppState| st.fix_comments())
                .build(k)
                .key("comments-fix"),
        );
    let mut rows = col()
        .key("comments-rows")
        .w_full()
        .max_h(148.0)
        .scroll(ScrollSpec { stick_bottom: false });
    for (at, comment) in open {
        let id = comment.id.clone();
        rows = rows.child(
            row()
                .key(format!("comment-{}", comment.id))
                .role("button")
                .label(format!("Go to comment: {}", comment.text))
                .w_full()
                .py(4.0)
                .pl(6.0)
                .gap(8.0)
                .radius(6.0)
                .center_y()
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| {
                    st.pause();
                    st.seek(at);
                })
                .child(text(format_tc(at, fps)).font(mono_medium(10.5)).color(t.warning))
                .child(
                    text(comment.text.clone())
                        .font(TextStyle::new(12.0, 400.0).lh(16.0))
                        .color(t.text_primary)
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    IconButton::new(&icons::CLOSE)
                        .label("Remove comment")
                        .variant(IconButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(move |st: &mut AppState| st.remove_comment(&id))
                        .build(k)
                        .key(format!("comment-remove-{}", comment.id)),
                ),
        );
    }
    Some(
        col()
            .key("comments")
            .w_full()
            .padding(10.0)
            .gap(6.0)
            .radius(10.0)
            .fill(k.c.layer_02)
            .border(1.0, t.border_strong)
            .child(head)
            .child(rows),
    )
}

/// A dot on the ruler; press it to go there.
pub fn pin(id: &str, x: f32, bottom: f32, frame: i64, t: GenshortsTokens) -> El {
    el().key(format!("comment-pin-{id}"))
        .role("button")
        .label("Go to comment")
        .absolute(x - 5.0, bottom - 11.0)
        .size(10.0, 10.0)
        .radius(5.0)
        .fill(t.warning)
        .border(1.5, t.surface_chrome)
        .on_press(move |st: &mut AppState| {
            st.pause();
            st.seek(frame);
        })
}
