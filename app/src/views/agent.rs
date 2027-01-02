//! Left pane: the agent thread. Messages, streamed Markdown replies, quiet
//! one-line tool rows with undo, working state with Stop, starter prompts, and auto-growing
//! composer with attachment/font drop target and agent+model picker.

use super::{Ask, ask_first};
use crate::glyphs;
use crate::state::{AppState, ChatMessage, ChatRole};
use crate::theme::{GenshortsTokens, icons};
use rune::{Color, El, ScrollSpec, TextStyle, Tx, col, el, icon, memo, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Markdown, ScrollBar, Spinner, TextArea,
};

pub fn view(
    s: &AppState,
    k: &Kit,
    t: GenshortsTokens,
    width: f32,
    overlays: &mut Vec<El>,
) -> El {
    // Pane header
    let header = row()
        .key("agent-header")
        .w_full()
        .h(36.0)
        .px(12.0)
        .center_y()
        .justify_between()
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(icon(&icons::SPARKLE, 13.0).color(t.text_secondary))
                .child(text(if s.in_library { "Library assistant" } else { "Edit assistant" }).font(k.ty.ui_medium).color(t.text_primary)),
        )
        .child(if s.agent_busy {
            row()
                .gap(6.0)
                .center_y()
                .child(Spinner::new().size(12.0).build(k))
                .child(text("Working").font(k.ty.small).color(t.text_muted))
        } else {
            let setup = row()
                .key("agent-setup")
                .role("button")
                .label("Footage and references")
                .h(24.0)
                .px(7.0)
                .gap(5.0)
                .radius(6.0)
                .center_y()
                .hover(k.c.hover)
                .on_press(|st: &mut AppState| st.brief.open = true)
                .child(icon(&icons::FOLDER, 12.0).color(t.text_muted))
                .child(text("Footage and references").font(k.ty.small).color(t.text_secondary));
            let new_chat = (!s.messages.is_empty()).then(|| {
                IconButton::new(&glyphs::NEW_CHAT)
                    .label("New chat")
                    .variant(IconButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(|st: &mut AppState| st.ending_chat = true)
                    .build(k)
                    .key("agent-new-chat")
            });
            row().gap(2.0).center_y().children((!s.in_library).then_some(setup)).children(new_chat)
        });
    if s.ending_chat {
        let ask = Ask {
            title: "Start a new chat?",
            why: format!(
                "This chat is deleted and the AI forgets it. {}",
                if s.in_library { "Your files and folders stay as they are." } else { "Your video stays as it is." }
            ),
            yes: "New chat",
            picture: &glyphs::NEW_CHAT,
        };
        ask_first(ask, AppState::new_chat, |st| st.ending_chat = false, k, t, overlays);
    }

    // Scrollable thread
    let mut thread = col()
        .key("agent-thread")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(12.0)
        .py(12.0)
        .gap(10.0)
        .scroll(ScrollSpec { stick_bottom: true });

    if s.messages.is_empty() {
        thread = thread.child(empty_thread(s, k, t));
    } else {
        for msg in &s.messages {
            let newest = s.undoable_message() == Some(msg.id);
            thread = thread.child(memo(format!("msg-{}", msg.id), (msg, newest, t.dark), || message_row(msg, newest, k, t)));
        }
        if let Some(edits) = s.undoable_turn() {
            thread = thread.child(
                row().child(
                    Button::new(format!("Undo all {edits} changes"))
                        .leading(icon(&icons::UNDO, 12.0).color(t.text_secondary))
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|st: &mut AppState| st.undo_ai_turn())
                        .build(k)
                        .key("undo-turn"),
                ),
            );
        }
        if s.agent_busy {
            thread = thread.child(working_row(s.in_library, k, t));
        }
    }

    let mut composer = col().w_full().gap(8.0);
    if let Some(questions) = super::questions::card(s, k, t) {
        composer = composer.child(el().w_full().px(10.0).child(questions));
    }
    if let Some(voices) = super::voices::card(s, k, t) {
        composer = composer.child(el().w_full().px(10.0).child(voices));
    }
    if let Some(comments) = super::comments::list(s, k, t) {
        composer = composer.child(el().w_full().px(10.0).child(comments));
    }
    let composer = composer.child(composer_box(s, k, t, overlays));

    col()
        .key("agent-pane")
        .w(width)
        .h_full()
        .min_h(0.0)
        .fill(t.surface_panel)
        .child(header)
        .child(super::h_rule("agent-header-rule", t))
        .child(thread.scroll_bar(k))
        .child(composer)
}

fn empty_thread(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let starters = s.starter_prompts();
    let (title, about) = if s.in_library {
        (
            "What should happen with your files?",
            "Ask it to sort them into folders, name them, or find what you can delete. Nothing is deleted before you say yes.",
        )
    } else {
        (
            "Describe the edit you want",
            "Cut pauses, style captions, match a reference frame, or build a teaser directly on your timeline.",
        )
    };
    let wrap = col()
        .key("agent-empty")
        .w_full()
        .py(16.0)
        .gap(12.0)
        .child(
            text(title)
                .font(k.ty.ui_medium)
                .color(t.text_primary),
        )
        .child(
            text(about)
                .font(k.ty.ui_compact)
                .color(t.text_secondary)
                .wrap(),
        );

    let mut chips = col().gap(6.0).pt(4.0);
    for (i, prompt) in starters.iter().enumerate() {
        let p_str = (*prompt).to_string();
        chips = chips.child(
            row()
                .key(format!("starter-{i}"))
                .role("button")
                .label(p_str.clone())
                .w_full()
                .px(10.0)
                .py(8.0)
                .gap(8.0)
                .radius(8.0)
                .center_y()
                .fill(k.c.layer_02)
                .border(1.0, t.border_hairline)
                .hover(k.c.hover)
                .on_press(move |st: &mut AppState| {
                    st.send_prompt(&p_str);
                })
                .child(icon(&icons::SPARKLE, 12.0).color(t.accent_text))
                .child(text(*prompt).font(k.ty.ui_compact).color(t.text_primary).shrink()),
        );
    }
    wrap.child(chips)
}

fn message_row(msg: &ChatMessage, newest_edit: bool, k: &Kit, t: GenshortsTokens) -> El {
    match &msg.role {
        ChatRole::User => col()
            .key(format!("msg-{}", msg.id))
            .w_full()
            .items_end()
            .gap(3.0)
            .child(
                col()
                    .max_w_full()
                    .px(12.0)
                    .py(8.0)
                    .radius(10.0)
                    .fill(t.user_bubble)
                    .border(1.0, t.border_hairline)
                    .child(
                        text(msg.text.clone())
                            .font(k.ty.ui)
                            .color(t.text_primary)
                            .wrap(),
                    ),
            )
            .children(msg.sent_to.as_ref().map(|model| {
                text(model.clone()).font(TextStyle::new(10.5, 400.0)).color(t.text_muted)
            })),
        ChatRole::Assistant => col()
            .key(format!("msg-{}", msg.id))
            .w_full()
            .py(2.0)
            .child(
                Markdown::new(msg.text.clone())
                    .selectable(true)
                    .build(k),
            ),
        ChatRole::Tool {
            label,
            ok,
            undoable,
            ..
        } => {
            let lead = match ok {
                None => Spinner::new().size(11.0).build(k),
                Some(true) => icon(&icons::CHECK, 12.0).color(t.success),
                Some(false) => icon(&icons::CLOSE, 12.0).color(t.danger),
            };
            let mut r = row()
                .key(format!("msg-{}", msg.id))
                .w_full()
                .h(26.0)
                .px(8.0)
                .gap(7.0)
                .radius(6.0)
                .center_y()
                .justify_between()
                .fill(if ok.is_none() {
                    k.c.layer_02
                } else {
                    Color::TRANSPARENT
                })
                .border(
                    1.0,
                    if ok.is_none() {
                        t.border_hairline
                    } else {
                        Color::TRANSPARENT
                    },
                )
                .child(
                    row()
                        .gap(7.0)
                        .center_y()
                        .shrink()
                        .child(lead)
                        .child(
                            text(label.clone())
                                .font(TextStyle::new(12.0, 400.0).lh(16.0))
                                .color(t.text_secondary)
                                .truncate(),
                        ),
                );
            if newest_edit && *undoable && *ok == Some(true) {
                r = r.child(
                    row()
                        .role("button")
                        .label("Undo")
                        .px(6.0)
                        .gap(4.0)
                        .h(20.0)
                        .radius(4.0)
                        .center_y()
                        .hover(k.c.hover)
                        .on_press(|st: &mut AppState| {
                            st.undo();
                        })
                        .child(icon(&icons::UNDO, 11.0).color(t.text_muted))
                        .child(
                            text("Undo")
                                .font(TextStyle::new(11.0, 500.0))
                                .color(t.text_muted),
                        ),
                );
            }
            r
        }
    }
}

fn working_row(library: bool, k: &Kit, t: GenshortsTokens) -> El {
    row()
        .key("agent-working-bar")
        .w_full()
        .pt(2.0)
        .gap(8.0)
        .center_y()
        .justify_between()
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(Spinner::new().size(12.0).build(k))
                .child(text(if library { "Working…" } else { "Editing…" }).font(k.ty.small).color(t.text_muted)),
        )
        .child(
            row()
                .key("agent-stop-inline")
                .role("button")
                .label(if library { "Stop the AI" } else { "Stop editing" })
                .h(22.0)
                .px(8.0)
                .gap(4.0)
                .radius(5.0)
                .center_y()
                .fill(k.c.layer_02)
                .border(1.0, t.border_hairline)
                .hover(k.c.hover)
                .on_press(|st: &mut AppState| st.stop_agent())
                .child(icon(&icons::STOP, 10.0).color(t.text_primary))
                .child(text("Stop").font(TextStyle::new(11.0, 500.0)).color(t.text_primary)),
        )
}

fn composer_box(
    s: &AppState,
    k: &Kit,
    t: GenshortsTokens,
    overlays: &mut Vec<El>,
) -> El {
    let mut box_col = col()
        .key("composer-box")
        .w_full()
        .padding(8.0)
        .gap(6.0)
        .radius(10.0)
        .fill(k.c.layer_02)
        .border(1.0, t.border_strong);
    if !s.in_library {
        box_col = box_col.on_drop_files(|st: &mut AppState, paths, _| {
            st.attach_paths(paths);
        });
    }

    // Attachment chips (style references / fonts).
    if !s.attachments.is_empty() {
        let mut chips = row().gap(6.0).flex_wrap();
        for att in &s.attachments {
            let aid = att.id.clone();
            chips = chips.child(
                row()
                    .h(22.0)
                    .px(7.0)
                    .gap(5.0)
                    .radius(5.0)
                    .center_y()
                    .fill(k.c.layer_03)
                    .border(1.0, t.border_hairline)
                    .child(
                        icon(
                            if att.is_font { &icons::FONT } else { &icons::IMAGE },
                            11.0,
                        )
                        .color(t.text_secondary),
                    )
                    .child(
                        text(att.label.clone())
                            .font(TextStyle::new(11.0, 400.0))
                            .color(t.text_primary)
                            .truncate(),
                    )
                    .child(
                        el().role("button")
                            .label("Remove attachment")
                            .hover(k.c.hover)
                            .on_press(move |st: &mut AppState| st.detach(&aid))
                            .child(icon(&icons::CLOSE, 10.0).color(t.text_muted)),
                    ),
            );
        }
        box_col = box_col.child(chips);
    }

    // Auto-growing prompt input; plain Return sends.
    let area = TextArea::new(&s.composer)
        .label("Prompt")
        .placeholder(if s.in_library { "Ask to sort, name or clean up…" } else { "Ask to cut, caption, style, or pace…" })
        .auto_grow(1, 5)
        .plain()
        .on_edit(|st: &mut AppState| &mut st.composer)
        .on_submit(|st: &mut AppState, _| {
            let text = st.composer.text.clone();
            st.send_prompt(&text);
        })
        .build(k)
        .key("composer-input")
        .w_full();

    let picker_trigger = super::picker::trigger(s, k, t, overlays);

    let attach_btn = IconButton::new(&icons::PAPERCLIP)
        .label("Attach style reference or font")
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(|_: &mut AppState, tx: &mut Tx| {
            crate::keys::open_attach_dialog(tx);
        })
        .build(k)
        .key("composer-attach");

    let send_or_stop = if s.agent_busy {
        el().key("composer-stop")
            .role("button")
            .label("Stop")
            .size(26.0, 26.0)
            .radius(7.0)
            .fill(t.text_primary)
            .center()
            .on_press(|st: &mut AppState| st.stop_agent())
            .child(icon(&icons::STOP, 11.0).color(t.surface_panel))
    } else {
        let can_send = !s.composer.text.trim().is_empty();
        el().key("composer-send")
            .role("button")
            .label("Send prompt")
            .size(26.0, 26.0)
            .radius(7.0)
            .fill(if can_send { t.accent } else { k.c.layer_03 })
            .center()
            .on_press(|st: &mut AppState| {
                let text = st.composer.text.clone();
                st.send_prompt(&text);
            })
            .child(icon(&icons::ARROW_UP, 13.0).color(if can_send {
                Color::WHITE
            } else {
                t.text_muted
            }))
    };

    let footer = row()
        .key("composer-footer")
        .w_full()
        .center_y()
        .justify_between()
        .child(
            row()
                .gap(4.0)
                .center_y()
                .shrink()
                .children((!s.in_library).then_some(attach_btn))
                .children((!s.in_library).then(|| super::extras::button(k, t)))
                .child(picker_trigger),
        )
        .child(send_or_stop);

    col()
        .key("composer-outer")
        .w_full()
        .px(10.0)
        .pb(10.0)
        .pt(6.0)
        .child(box_col.child(area).child(footer))
}
