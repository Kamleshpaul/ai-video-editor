//! Comments: writing one under the preview, the list waiting to be fixed, and pins on the ruler.

use crate::comments::INPUT_KEY;
use crate::glyphs;
use crate::state::{AppState, format_tc};
use crate::theme::{GenshortsTokens, icons, mono_medium};
use genshorts_core::Area;
use rune::{Color, Drag, El, ScrollSpec, TextStyle, Tx, col, el, icon, row, text};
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
pub fn draft_bar(s: &AppState, room: f32, k: &Kit, t: GenshortsTokens) -> Option<El> {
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
                row()
                    .key("comment-hint")
                    .gap(5.0)
                    .center_y()
                    .child(icon(&glyphs::AREA, 14.0).color(if draft.area.is_some() { t.warning } else { t.text_secondary }))
                    .children((room >= 560.0).then(|| {
                        let hint = if draft.area.is_some() { "About this part" } else { "Drag on the picture to point at something" };
                        text(hint).font(TextStyle::new(11.5, 400.0)).color(t.text_secondary)
                    })),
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
    for (i, (at, comment)) in open.into_iter().enumerate() {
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
                .children(comment.area.is_some().then(|| {
                    row()
                        .key(format!("comment-area-{}", comment.id))
                        .label("About a part of the picture")
                        .gap(2.0)
                        .center_y()
                        .child(icon(&glyphs::AREA, 13.0).color(t.warning))
                        .child(text((i + 1).to_string()).font(mono_medium(10.5)).color(t.warning))
                }))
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

/// Yellow as on the dark theme: it lies on the picture, whatever the window looks like.
fn mark() -> Color {
    Color::srgb(0xf2b84b)
}

/// A part of the picture with a line around it that shows on light and dark pictures.
fn outline(key: String, a: &Area) -> El {
    el().key(key)
        .absolute_frac(a.x, a.y)
        .right_frac(1.0 - a.x - a.w)
        .bottom_frac(1.0 - a.y - a.h)
        .radius(3.0)
        .border(1.0, Color::srgba(0x000000a0))
        .padding(1.0)
        .child(el().w_full().h_full().radius(2.0).border(1.5, mark()))
}

/// Over the picture while a comment is written: drag or click to say what it is about.
pub fn pointer(s: &AppState) -> Vec<El> {
    let mut layer = el()
        .key("comment-pointer")
        .label("Point at something in the picture")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .cursor(rune::Cursor::Crosshair)
        .preserve_focus_on_press(true)
        .on_drag(|st: &mut AppState, drag: &mut Drag, tx: &mut Tx| st.point(drag, tx));
    let Some(a) = s.draft_area() else { return vec![layer] };
    let (right, bottom) = (a.x + a.w, a.y + a.h);
    // Around it: above, below, and at both sides.
    for (i, [x, y, r, b]) in [[0.0, 0.0, 1.0, a.y], [0.0, bottom, 1.0, 1.0], [0.0, a.y, a.x, bottom], [right, a.y, 1.0, bottom]].into_iter().enumerate() {
        layer = layer.child(
            el().key(format!("comment-dim-{i}"))
                .absolute_frac(x, y)
                .right_frac(1.0 - r)
                .bottom_frac(1.0 - b)
                .fill(Color::srgba(0x00000070)),
        );
    }
    layer = layer.child(outline("comment-area".into(), &a));
    let mut over = vec![layer];
    if s.comment_draft.as_ref().is_some_and(|d| d.pointing.is_none()) {
        // On its corner, and always within reach.
        let (w, h) = (s.preview_size.0.max(20.0), s.preview_size.1.max(20.0));
        let (rx, ry) = (10.0 / w, 10.0 / h);
        let (x, y) = (right.clamp(rx, 1.0 - rx), a.y.clamp(ry, 1.0 - ry));
        over.push(
            el().key("comment-area-clear")
                .role("button")
                .label("Clear the area")
                .absolute_frac(x - rx, y - ry)
                .size(20.0, 20.0)
                .radius(10.0)
                .center()
                .fill(mark())
                .border(1.0, Color::srgba(0x000000a0))
                .preserve_focus_on_press(true)
                .on_press(|st: &mut AppState| {
                    if let Some(draft) = &mut st.comment_draft {
                        draft.area = None;
                    }
                })
                .child(icon(&icons::CLOSE, 10.0).color(Color::BLACK)),
        );
    }
    over
}

/// What the comments written about this moment point at, with their numbers in the list.
pub fn areas(s: &AppState) -> Vec<El> {
    let open = s.open_comments();
    s.areas_here()
        .into_iter()
        .filter_map(|(i, id)| {
            let area = open.get(i)?.1.area?;
            Some(
                outline(format!("comment-shown-{id}"), &area).child(
                    row()
                        .absolute(0.0, 0.0)
                        .h(16.0)
                        .min_w(16.0)
                        .px(4.0)
                        .center()
                        .radius(3.0)
                        .fill(mark())
                        .child(text((i + 1).to_string()).font(mono_medium(10.5)).color(Color::BLACK)),
                ),
            )
        })
        .collect()
}
