//! Left pane: the agent thread (T3 Code-inspired). Messages, streamed Markdown replies, quiet
//! one-line tool rows with undo, working state with Stop, starter prompts, and auto-growing
//! composer with attachment/font drop target and agent+model picker.

use crate::state::{AppState, ChatMessage, ChatRole};
use crate::theme::{T3VideoTokens, icons, mono_style};
use rune::{Align, Color, El, ScrollSpec, Side, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{
    ControlSize, IconButton, IconButtonVariant, Kit, Markdown, ScrollBar, Spinner, TextArea,
};

pub fn view(
    s: &AppState,
    k: &Kit,
    t: T3VideoTokens,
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
                .child(text("Edit assistant").font(k.ty.ui_medium).color(t.text_primary)),
        )
        .child(if s.agent_busy {
            row()
                .gap(6.0)
                .center_y()
                .child(Spinner::new().size(12.0).build(k))
                .child(text("Working").font(k.ty.small).color(t.text_muted))
        } else {
            el()
        });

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
            thread = thread.child(message_row(msg, k, t));
        }
        if s.agent_busy {
            thread = thread.child(working_row(k, t));
        }
    }

    let composer = composer_box(s, k, t, overlays);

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

fn empty_thread(s: &AppState, k: &Kit, t: T3VideoTokens) -> El {
    let starters = s.starter_prompts();
    let wrap = col()
        .key("agent-empty")
        .w_full()
        .py(16.0)
        .gap(12.0)
        .child(
            text("Describe the edit you want")
                .font(k.ty.ui_medium)
                .color(t.text_primary),
        )
        .child(
            text("Cut pauses, style captions, match a reference frame, or build a teaser directly on your timeline.")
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

fn message_row(msg: &ChatMessage, k: &Kit, t: T3VideoTokens) -> El {
    match &msg.role {
        ChatRole::User => row()
            .key(format!("msg-{}", msg.id))
            .w_full()
            .justify_end()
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
            ),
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
            if *undoable && *ok == Some(true) {
                r = r.child(
                    row()
                        .role("button")
                        .label("Undo")
                        .px(6.0)
                        .h(20.0)
                        .radius(4.0)
                        .center_y()
                        .hover(k.c.hover)
                        .on_press(|st: &mut AppState| {
                            st.undo();
                        })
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

fn working_row(k: &Kit, t: T3VideoTokens) -> El {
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
                .child(text("Editing…").font(k.ty.small).color(t.text_muted)),
        )
        .child(
            row()
                .key("agent-stop-inline")
                .role("button")
                .label("Stop editing")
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
    t: T3VideoTokens,
    overlays: &mut Vec<El>,
) -> El {
    let mut box_col = col()
        .key("composer-box")
        .w_full()
        .padding(8.0)
        .gap(6.0)
        .radius(10.0)
        .fill(k.c.layer_02)
        .border(1.0, t.border_strong)
        .on_drop_files(|st: &mut AppState, paths, _| {
            st.attach_paths(paths);
        });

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
                            .on_press(move |st: &mut AppState| {
                                st.attachments.retain(|a| a.id != aid);
                            })
                            .child(icon(&icons::CLOSE, 10.0).color(t.text_muted)),
                    ),
            );
        }
        box_col = box_col.child(chips);
    }

    // Auto-growing prompt input; plain Return sends.
    let area = TextArea::new(&s.composer)
        .label("Prompt")
        .placeholder("Ask to cut, caption, style, or pace…")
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

    // Agent + model picker trigger
    let picker_trigger = row()
        .key("agent-picker-trigger")
        .role("button")
        .label("Choose agent and model")
        .h(24.0)
        .px(7.0)
        .gap(4.0)
        .radius(6.0)
        .center_y()
        .hover(k.c.hover)
        .on_press(|st: &mut AppState| {
            st.agent_picker_open = !st.agent_picker_open;
        })
        .child(
            text(s.current_agent_label())
                .font(TextStyle::new(11.5, 500.0))
                .color(t.text_secondary)
                .truncate(),
        )
        .child(icon(&icons::CHEVRON_DOWN, 11.0).color(t.text_muted));

    if s.agent_picker_open {
        overlays.push(
            el().key("agent-picker-backdrop")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .on_press(|st: &mut AppState| st.agent_picker_open = false),
        );
        overlays.push(
            agent_picker_menu(s, k, t)
                .anchored("agent-picker-trigger", Side::Top, Align::Start, 6.0),
        );
    }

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
                .child(attach_btn)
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

fn agent_picker_menu(s: &AppState, k: &Kit, t: T3VideoTokens) -> El {
    let mut menu = col()
        .key("agent-picker-menu")
        .w(292.0)
        .max_h(320.0)
        .padding(6.0)
        .gap(2.0)
        .radius(9.0)
        .fill(k.c.layer_02)
        .border(1.0, t.border_strong)
        .scroll(ScrollSpec { stick_bottom: false })
        .box_shadow(rune::Shadow {
            x: 0.0,
            y: 10.0,
            blur: 28.0,
            spread: 0.0,
            color: Color::srgba(0x00000055),
            inset: false,
        });

    if s.detected_agents.is_empty() {
        menu = menu.child(
            col()
                .padding(10.0)
                .gap(4.0)
                .child(text("Checking installed agents…").font(k.ty.ui_compact).color(t.text_primary))
                .child(
                    text("Claude Code, Codex, Gemini, and OpenCode are detected automatically.")
                        .font(k.ty.small)
                        .color(t.text_muted)
                        .wrap(),
                ),
        );
        return menu;
    }

    let installed: Vec<_> = s.detected_agents.iter().filter(|a| a.path.is_some()).collect();
    let missing: Vec<_> = s.detected_agents.iter().filter(|a| a.path.is_none()).collect();

    if !installed.is_empty() {
        menu = menu.child(
            text("Detected")
                .font(crate::theme::section_label_style())
                .color(t.text_muted)
                .px(8.0)
                .py(4.0),
        );
        for agent in installed {
            let kind = agent.kind;
            let active = s.selected_agent == Some(kind);
            let ver = agent.version.as_deref().unwrap_or("");
            let default_model = agent.models.first().map(|m| m.id.clone());
            menu = menu.child(
                row()
                    .w_full()
                    .px(8.0)
                    .py(6.0)
                    .radius(6.0)
                    .center_y()
                    .justify_between()
                    .fill(if active { t.accent_soft } else { Color::TRANSPARENT })
                    .hover(k.c.hover)
                    .on_press(move |st: &mut AppState| {
                        st.selected_agent = Some(kind);
                        st.selected_model = default_model.clone();
                        st.session = None;
                        st.agent_picker_open = false;
                    })
                    .child(
                        row()
                            .gap(6.0)
                            .center_y()
                            .child(text(agent.label).font(k.ty.ui_compact).color(t.text_primary))
                            .child(text(ver).font(mono_style(10.0)).color(t.text_muted)),
                    )
                    .child(if active {
                        icon(&icons::CHECK, 12.0).color(t.accent_text)
                    } else {
                        el()
                    }),
            );
            if active && !agent.models.is_empty() {
                for m in &agent.models {
                    let mid = m.id.clone();
                    let m_active = s.selected_model.as_deref() == Some(mid.as_str());
                    menu = menu.child(
                        row()
                            .w_full()
                            .pl(22.0)
                            .pr(8.0)
                            .h(24.0)
                            .radius(5.0)
                            .center_y()
                            .justify_between()
                            .hover(k.c.hover)
                            .on_press(move |st: &mut AppState| {
                                st.selected_model = Some(mid.clone());
                                st.session = None;
                                st.agent_picker_open = false;
                            })
                            .child(
                                text(m.label.clone())
                                    .font(TextStyle::new(11.5, if m_active { 500.0 } else { 400.0 }))
                                    .color(if m_active {
                                        t.text_primary
                                    } else {
                                        t.text_secondary
                                    }),
                            ),
                    );
                }
            }
        }
    }

    if !missing.is_empty() {
        menu = menu.child(
            text("Not installed")
                .font(crate::theme::section_label_style())
                .color(t.text_muted)
                .px(8.0)
                .pt(8.0)
                .pb(4.0),
        );
        for agent in missing {
            menu = menu.child(
                col()
                    .w_full()
                    .px(8.0)
                    .py(5.0)
                    .gap(2.0)
                    .child(text(agent.label).font(k.ty.ui_compact).color(t.text_muted))
                    .child(
                        text(agent.setup_hint)
                            .font(mono_style(10.0))
                            .color(t.text_muted)
                            .wrap(),
                    ),
            );
        }
    }

    menu
}
