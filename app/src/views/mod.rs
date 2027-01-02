//! Root view shell and pane layout.

pub mod agent;
pub mod comments;
pub mod connect;
pub mod cutter;
pub mod empty;
pub mod export;
pub mod extras;
pub mod files;
pub mod home;
pub mod import;
pub mod inspector;
pub mod library;
pub mod my_style;
pub mod picker;
pub mod preview;
pub mod questions;
pub mod start;
pub mod tabs;
pub mod timeline;
pub mod titlebar;
pub mod voices;
pub mod welcome;

use crate::glyphs;
use crate::theme::icons;
use crate::projects::Screen;
use crate::state::{AppState, ContextMenuKind};
use crate::theme::GenshortsTokens;
use genshorts_core::{EditCommand, TrackKind, Transition};
use rune::{Color, Cx, Drag, El, Icon, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, KitCx, Toast, ToastRegion};

/// What is asked before something that can't be taken back.
pub(super) struct Ask {
    pub(super) title: &'static str,
    pub(super) why: String,
    pub(super) yes: &'static str,
    pub(super) picture: &'static Icon,
}

pub(super) fn ask_first(
    ask: Ask,
    go: impl Fn(&mut AppState) + 'static,
    leave: impl Fn(&mut AppState) + Copy + 'static,
    k: &Kit,
    t: GenshortsTokens,
    overlays: &mut Vec<El>,
) {
    let why = text(ask.why).font(TextStyle::new(13.0, 400.0)).color(t.text_secondary).wrap();
    let cancel = Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Regular).on_press(leave);
    let yes = Button::new(ask.yes)
        .leading(icon(ask.picture, 13.0).color(t.danger))
        .variant(ButtonVariant::Danger)
        .control_size(ControlSize::Regular)
        .on_press(go);
    Dialog::new("ask", ask.title)
        .open(true)
        .width(400.0)
        .fit()
        .child(col().w_full().px(16.0).pt(2.0).pb(18.0).child(why))
        .footer(row().w_full().gap(8.0).justify_end().child(cancel.build(k).key("ask-cancel")).child(yes.build(k).key("ask-yes")))
        .on_close(leave)
        .build(k, overlays);
}

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let dark = s.settings.theme.is_dark(cx.system_dark());
    let t = GenshortsTokens::for_scheme(dark);
    let chrome = cx.chrome_insets();

    cx.with_kit(&s.theme, |cx| {
        let k = cx.kit();
        let k = &*k;
        let mut overlays: Vec<El> = Vec::new();

        if s.watching && s.screen == Screen::Editor {
            return preview::watch(s, k);
        }

        let bar = titlebar::view(s, k, t, chrome, &mut overlays);

        let body = if s.screen == Screen::Welcome {
            welcome::view(s, k, t)
        } else if s.screen == Screen::Home {
            home::view(s, k, t)
        } else if s.screen == Screen::Library {
            library::view(s, k, t, &mut overlays)
        } else if let Some(tab) = s.youtube.tab() {
            cutter::view(s, tab, k, t)
        } else if s.starting() && !s.export.open {
            start::view(s, k, t, &mut overlays)
        } else if s.is_empty() && !s.export.open && s.messages.is_empty() {
            empty::view(s, k, t)
        } else {
            editor_shell(s, cx, k, t, &mut overlays)
        };

        // Export sheet modal dialog.
        export::view(s, k, t, &mut overlays);
        if s.screen == Screen::Editor {
            my_style::dialogs(s, k, t, &mut overlays);
            import::view(s, k, t, &mut overlays);
            files::view(s, k, t, &mut overlays);
        }
        extras::view(s, k, t, &mut overlays);
        tabs::confirm_close(s, k, t, &mut overlays);
        my_style::import_dialog(s, k, t, &mut overlays);
        if s.screen == Screen::Home {
            home::confirm_delete(s, k, t, &mut overlays);
        }
        if s.screen == Screen::Library {
            library::dialogs(s, k, t, &mut overlays);
        }

        // Timeline right-click context menu.
        if let Some(menu) = &s.context_menu {
            let window = cx.layout_size("genshorts-root").unwrap_or([1360.0, 860.0]);
            overlays.push(context_menu_overlay(s, menu, window, k, t));
        }

        // Bring-back-a-cut popover.
        if let Some(pop) = &s.cut_popover {
            let window = cx.layout_size("genshorts-root").unwrap_or([1360.0, 860.0]);
            if let Some(el) = cut_popover_overlay(s, pop, window, k, t) {
                overlays.push(el);
            }
        }

        // Quiet new-version notice (never shown over export or while AI is working).
        if s.should_show_update_notice()
            && let Some(notice) = &s.update_notice
        {
            // Over the preview, so the tabs beside it stay free.
            let beside = if s.inspector_open { s.inspector_width.max(240.0) } else { 0.0 };
            overlays.push(update_notice_overlay(notice, beside, k, t));
        }

        // Toasts in bottom-right above timeline.
        if !s.toasts.is_empty() {
            let mut region = ToastRegion::new();
            for toast_item in &s.toasts {
                let tid = toast_item.id;
                let mut toast = Toast::new(format!("toast-{tid}"), toast_item.message.clone())
                    .wrap_title(true)
                    .closable()
                    .on_close(move |st: &mut AppState| {
                        st.dismiss_toast(tid);
                    });
                if toast_item.error {
                    toast = toast.icon(k, &crate::theme::icons::CLOSE);
                }
                if let Some(show_path) = toast_item.show_path.clone() {
                    toast = toast.action(k, "Show", true, move |_: &mut AppState, tx: &mut Tx| {
                        let _ = tx.reveal_path(&show_path);
                    });
                }
                region = region.toast(toast.build(k));
            }
            overlays.push(region.build(k));
        }

        // Drop-anywhere overlay when dragging files over the window.
        if s.drop_hover {
            overlays.push(
                el()
                    .key("drop-anywhere-overlay")
                    .absolute(0.0, 0.0)
                    .w_full()
                    .h_full()
                    .fill(if dark {
                        Color::srgba(0x0b0b0dc8)
                    } else {
                        Color::srgba(0xfafafad8)
                    })
                    .center()
                    .child(
                        col()
                            .padding(32.0)
                            .radius(12.0)
                            .fill(k.c.layer_01)
                            .border(1.5, t.accent)
                            .border_dash(6.0, 4.0)
                            .gap(8.0)
                            .items_center()
                            .child(rune::icon(&crate::theme::icons::UPLOAD, 24.0).color(t.accent))
                            .child(
                                text("Drop media, fonts, a style, or a project file")
                                    .font(k.ty.ui_medium)
                                    .color(t.text_primary),
                            ),
                    ),
            );
        }

        let root = col()
            .key("genshorts-root")
            .w_full()
            .h_full()
            .fill(t.surface_canvas)
            .on_window_focus(|st: &mut AppState, focused, _| {
                if !focused {
                    st.release_holds();
                }
            })
            .on_drop_files(|st: &mut AppState, paths, _| {
                st.drop_hover = false;
                st.import_paths(paths);
            })
            .on_drop_hover(|st: &mut AppState, hovering, _| {
                st.drop_hover = hovering;
            })
            .child(bar)
            .child(h_rule("titlebar-rule", t))
            .children(tabs::view(s, k, t))
            .child(body);

        rune_kit::root(root, overlays)
    })
}

fn editor_shell(
    s: &AppState,
    cx: &mut Cx<AppState>,
    k: &Kit,
    t: GenshortsTokens,
    overlays: &mut Vec<El>,
) -> El {
    s.place_needle();
    let win_size = cx.layout_size("genshorts-root").unwrap_or([1360.0, 860.0]);
    let narrow = win_size[0] < 1120.0;

    // Dragging an edge stops where the pane does, or it would seem stuck on the way back.
    let widest_agent = if narrow { 310.0 } else { 480.0 };
    let widest_inspector = if narrow { 268.0 } else { 360.0 };
    let (shortest, tallest) = if win_size[1] < 720.0 { (198.0, 206.0) } else { (248.0, (win_size[1] * 0.6).max(420.0)) };
    let agent_w = s.agent_width.clamp(260.0, widest_agent);
    let inspector_w = s.inspector_width.clamp(240.0, widest_inspector);
    let timeline_h = s.timeline_height.clamp(shortest, tallest);

    let beside = if s.inspector_open { agent_w + inspector_w } else { agent_w };
    let center_pane = preview::view(s, win_size[0] - beside, k, t);

    let mut upper = row()
        .key("upper-workspace")
        .w_full()
        .grow(1.0)
        .min_h(0.0);
    if !s.settings.by_hand {
        upper = upper.child(agent::view(s, k, t, agent_w, overlays)).child(v_resize_handle(
            "resize-agent",
            t,
            move |st: &mut AppState, dx: f32| {
                st.agent_width = (agent_w + dx).clamp(260.0, widest_agent);
            },
        ));
    }
    upper = upper.child(center_pane);

    if s.inspector_open {
        upper = upper
            .child(v_resize_handle("resize-inspector", t, move |st: &mut AppState, dx: f32| {
                st.inspector_width = (inspector_w - dx).clamp(240.0, widest_inspector);
            }))
            .child(inspector::view(s, k, t, inspector_w, overlays));
    }

    let bottom = timeline::view(s, cx, k, t, timeline_h);

    col()
        .key("editor-shell")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(upper)
        .child(h_resize_handle("resize-timeline", t, move |st: &mut AppState, dy: f32| {
            st.timeline_height = (timeline_h - dy).clamp(shortest, tallest);
        }))
        .child(bottom)
}

pub fn h_rule(key: &str, t: GenshortsTokens) -> El {
    el().key(key)
        .w_full()
        .h(1.0)
        .fill(t.border_hairline)
        .a11y_hidden()
}

pub fn v_rule(key: &str, t: GenshortsTokens) -> El {
    el().key(key)
        .w(1.0)
        .h_full()
        .fill(t.border_hairline)
        .a11y_hidden()
}

fn v_resize_handle(
    key: &'static str,
    t: GenshortsTokens,
    on_dx: impl Fn(&mut AppState, f32) + 'static,
) -> El {
    el().key(key)
        .w(5.0)
        .h_full()
        .cursor(rune::Cursor::ResizeEw)
        .justify_center()
        .on_drag(move |st: &mut AppState, drag: &mut Drag, tx: &mut Tx| {
            if matches!(drag.phase, rune::Phase::Move) {
                on_dx(st, drag.x - drag.start_x);
                tx.instant();
            }
        })
        .child(el().w(1.0).h_full().fill(t.border_hairline))
}

fn h_resize_handle(
    key: &'static str,
    t: GenshortsTokens,
    on_dy: impl Fn(&mut AppState, f32) + 'static,
) -> El {
    el().key(key)
        .w_full()
        .h(5.0)
        .cursor(rune::Cursor::ResizeNs)
        .items_center()
        .on_drag(move |st: &mut AppState, drag: &mut Drag, tx: &mut Tx| {
            if matches!(drag.phase, rune::Phase::Move) {
                on_dy(st, drag.y - drag.start_y);
                tx.instant();
            }
        })
        .child(el().w_full().h(1.0).fill(t.border_hairline))
}

fn cut_popover_overlay(
    s: &AppState,
    pop: &crate::state::CutPopover,
    window: [f32; 2],
    k: &Kit,
    t: GenshortsTokens,
) -> Option<El> {
    let p = s.history.project();
    let cut = genshorts_core::removed_cuts(p)
        .into_iter()
        .find(|c| c.left_clip == pop.left_clip && c.right_clip == pop.right_clip)?;

    let dismiss = el()
        .key("cut-popover-dismiss")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .on_press(|st: &mut AppState| {
            st.cut_popover = None;
        });

    let w = 248.0;
    let x = (pop.pos[0] - w / 2.0).clamp(8.0, (window[0] - w - 8.0).max(8.0));
    let (top, bottom) = if pop.pos[1] > window[1] / 2.0 {
        (None, Some((window[1] - pop.pos[1] + 10.0).max(8.0)))
    } else {
        (Some(pop.pos[1].max(48.0) + 10.0), None)
    };

    let left = cut.left_clip.clone();
    let right = cut.right_clip.clone();
    let mut body = col()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(icon(&icons::SCISSORS, 12.0).color(t.accent_text))
                .child(
                    text(format!("Cut here: {:.1} s", cut.seconds))
                        .font(TextStyle::new(12.5, 600.0))
                        .color(t.text_primary),
                ),
        );

    if !cut.words.is_empty() {
        body = body.child(
            text(format!("\"{}\"", cut.words_preview(110)))
                .font(k.ty.small)
                .color(t.text_secondary)
                .wrap(),
        );
    }

    body = body.child(
        row()
            .w_full()
            .justify_end()
            .gap(6.0)
            .child(
                Button::new("Bring back")
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Small)
                    .on_press(move |st: &mut AppState| {
                        let _ = st.apply_edit(
                            "Bring back cut",
                            &[EditCommand::RestoreCut {
                                left_clip: left.clone(),
                                right_clip: right.clone(),
                            }],
                        );
                        st.cut_popover = None;
                    })
                    .build(k)
                    .key("cut-popover-restore"),
            ),
    );

    let card = col()
        .key("cut-popover-card")
        .pin(Some(x), top, None, bottom)
        .w(w)
        .padding(12.0)
        .radius(10.0)
        .fill(k.c.layer_02)
        .border(1.0, t.border_strong)
        .box_shadow(rune::Shadow {
            x: 0.0,
            y: 8.0,
            blur: 24.0,
            spread: 0.0,
            color: Color::srgba(0x00000055),
            inset: false,
        })
        .child(body);

    Some(
        el().key("cut-popover-overlay")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .child(dismiss)
            .child(card),
    )
}

fn update_notice_overlay(
    notice: &crate::updates::UpdateNotice,
    beside: f32,
    k: &Kit,
    t: GenshortsTokens,
) -> El {
    let url = notice.url.clone();
    row()
        .key("update-notice")
        .pin(None, Some(crate::views::titlebar::TITLEBAR_H + 10.0), Some(beside + 14.0), None)
        .h(34.0)
        .pl(12.0)
        .pr(6.0)
        .gap(10.0)
        .center_y()
        .radius(8.0)
        .fill(k.c.layer_02)
        .border(1.0, t.border_strong)
        .box_shadow(rune::Shadow {
            x: 0.0,
            y: 6.0,
            blur: 18.0,
            spread: 0.0,
            color: Color::srgba(0x00000038),
            inset: false,
        })
        .child(
            text(format!("Genshorts {} is out", notice.version))
                .font(TextStyle::new(12.0, 500.0))
                .color(t.text_primary),
        )
        .child(
            el().key("update-notice-open")
                .role("button")
                .px(8.0)
                .h(22.0)
                .radius(5.0)
                .center()
                .fill(t.accent_soft)
                .hover(k.c.hover)
                .cursor(rune::Cursor::Pointer)
                .on_press(move |_st: &mut AppState, tx: &mut Tx| {
                    if crate::updates::allowed_url(&url) {
                        let _ = tx.open_url(&url);
                    }
                })
                .child(
                    text("See what's new")
                        .font(TextStyle::new(11.5, 500.0))
                        .color(t.accent_text),
                ),
        )
        .child(
            el().key("update-notice-close")
                .role("button")
                .label("Close notice")
                .size(22.0, 22.0)
                .radius(5.0)
                .center()
                .hover(k.c.hover)
                .cursor(rune::Cursor::Pointer)
                .on_press(|st: &mut AppState| {
                    st.dismiss_update_notice();
                })
                .child(icon(&icons::CLOSE, 11.0).color(t.text_muted)),
        )
}

fn context_menu_overlay(
    s: &AppState,
    menu: &crate::state::ContextMenuState,
    window: [f32; 2],
    k: &Kit,
    t: GenshortsTokens,
) -> El {
    let dismiss = el()
        .key("ctx-menu-dismiss")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .on_press(|st: &mut AppState| {
            st.context_menu = None;
        });

    let w = if matches!(menu.kind, ContextMenuKind::Cut(_)) { 264.0 } else { 212.0 };
    let x = menu.pos[0].min(window[0] - w - 8.0).max(8.0);
    // Up from the pointer in the lower half of the window, where the timeline is.
    let (top, bottom) = if menu.pos[1] > window[1] / 2.0 { (None, Some(window[1] - menu.pos[1] + 6.0)) } else { (Some(menu.pos[1].max(48.0)), None) };

    let mut card = col()
        .key("ctx-menu-card")
        .pin(Some(x), top, None, bottom)
        .w(w)
        .py(4.0)
        .px(4.0)
        .gap(2.0)
        .radius(8.0)
        .fill(k.c.layer_02)
        .border(1.0, t.border_strong)
        .box_shadow(rune::Shadow {
            x: 0.0,
            y: 8.0,
            blur: 24.0,
            spread: 0.0,
            color: Color::srgba(0x00000055),
            inset: false,
        });

    match &menu.kind {
        ContextMenuKind::Clip(clip_id) => {
            let (cid, cid2, cid3) = (clip_id.clone(), clip_id.clone(), clip_id.clone());
            let p = s.history.project();
            let found = p.clip(clip_id);
            let heard = found.is_some_and(|(track, c)| {
                track.kind == TrackKind::Video && c.volume > 0.0 && c.asset_id().and_then(|id| p.asset(id)).is_some_and(|a| a.has_audio)
            });
            card = card
                .child(ctx_item(&icons::SCISSORS, "Split at playhead", "B", k, t, move |st, _| {
                    st.selected_clips = vec![cid.clone()];
                    st.split_at_playhead();
                    st.context_menu = None;
                }))
                .child(ctx_item(&glyphs::KEEP_AFTER, "Cut away before playhead", "Q", k, t, {
                    let id = clip_id.clone();
                    move |st, _| {
                        st.selected_clips = vec![id.clone()];
                        st.keep_side(true);
                        st.context_menu = None;
                    }
                }))
                .child(ctx_item(&glyphs::KEEP_BEFORE, "Cut away after playhead", "W", k, t, {
                    let id = clip_id.clone();
                    move |st, _| {
                        st.selected_clips = vec![id.clone()];
                        st.keep_side(false);
                        st.context_menu = None;
                    }
                }))
                .child(h_rule("ctx-sep-copy", t))
                .child(ctx_item(&icons::COPY, "Copy", crate::os::shortcut("C"), k, t, |st, _| {
                    st.copy_selected();
                    st.context_menu = None;
                }))
                .child(ctx_item(&icons::PLUS, "Duplicate", crate::os::shortcut("D"), k, t, |st, _| {
                    st.duplicate_selected();
                    st.context_menu = None;
                }));
            if heard {
                card = card.child(ctx_item(&glyphs::SOUND, "Separate audio", "", k, t, move |st, _| {
                    st.detach_audio(&cid3);
                    st.context_menu = None;
                }));
            }
            card = card
                .child(ctx_item(&icons::SLIDERS, "Inspect clip", "", k, t, move |st, _| {
                    st.select_clip(cid2.clone(), false);
                    st.context_menu = None;
                }))
                .child(h_rule("ctx-sep", t))
                .child(ctx_item(&icons::TRASH, "Delete", "⌫", k, t, |st, _| {
                    st.delete_selected();
                    st.context_menu = None;
                }));
        }
        ContextMenuKind::Cut(clip_id) => card = cut_card(s, card, clip_id, k, t),
        ContextMenuKind::EmptyTimeline { frame } => {
            let f = *frame;
            card = card
                .child(ctx_item(&glyphs::PLAYHEAD, "Seek here", "", k, t, move |st, _| {
                    st.seek(f);
                    st.context_menu = None;
                }))
                .child(ctx_item(&glyphs::PASTE, "Paste here", crate::os::shortcut("V"), k, t, move |st, _| {
                    st.seek(f);
                    st.paste();
                    st.context_menu = None;
                }))
                .child(ctx_item(&icons::TYPE_T, "Add title", "", k, t, move |st, _| {
                    st.add_title(f);
                    st.context_menu = None;
                }))
                .child(ctx_item(&icons::UPLOAD, "Import media…", crate::os::shortcut("I"), k, t, |st, tx| {
                    st.context_menu = None;
                    st.open_import(tx);
                }));
        }
    }

    el().key("ctx-menu-layer")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .child(dismiss)
        .child(card)
}

/// Choosing the transition into a clip, and how long it takes.
fn cut_card(s: &AppState, card: El, clip_id: &str, k: &Kit, t: GenshortsTokens) -> El {
    let p = s.history.project();
    let Some((track, clip)) = p.clip(clip_id) else { return card };
    let i = track.clips.iter().position(|c| c.id == clip_id).unwrap_or(0);
    let before = crate::hand::is_cut(&track.clips, i).then(|| &track.clips[i - 1]);
    let between = before.is_some();
    let choices: Vec<_> = inspector::TRANSITIONS.iter().copied().filter(|(_, kind)| between || kind.is_none_or(|k| k.stands_alone())).collect();
    let id = clip_id.to_string();
    let mut card = card
        .child(
            el().px(6.0).pt(4.0).child(text("Transition").font(k.ty.ui_compact).color(t.text_primary)),
        )
        .child(el().px(6.0).py(4.0).child(inspector::chips(
            "cut-kind",
            &choices,
            glyphs::transition,
            |kind| clip.transition.map(|tr| tr.kind) == kind,
            k,
            t,
            move |st, kind| st.set_transition(&id, kind),
        )));
    if let Some(now) = clip.transition {
        let fps = p.canvas.fps.max(1) as f32;
        let most = clip.longest_transition(before);
        let longest = (most as f32 / fps).clamp(0.2, 3.0);
        let seconds = (now.frames as f32 / fps).min(longest);
        let id = clip_id.to_string();
        card = card.child(el().px(6.0).py(4.0).child(inspector::slider_row(
            &glyphs::CLOCK,
            "Length",
            seconds,
            0.1,
            longest,
            format!("{seconds:.1} s"),
            "cut-length",
            k,
            t,
            move |st, seconds| {
                let frames = ((seconds * fps).round() as i64).clamp(2, most.max(2));
                let transition = Some(Transition { kind: now.kind, frames });
                let _ = st.apply_edit("Transition length", &[EditCommand::SetTransition { clip: id.clone(), transition }]);
            },
        )));
        if track.id == "v1" && track.clips.len() > 2 {
            card = card.child(ctx_item(&icons::TRANSITION, "Use on every cut", "", k, t, move |st, _| {
                let _ = st.apply_edit("Set every transition", &[EditCommand::SetAllTransitions { transition: Some(now) }]);
                st.context_menu = None;
            }));
        }
    }
    card
}

fn ctx_item(
    mark: &'static rune::Icon,
    label: &'static str,
    shortcut: impl Into<String>,
    k: &Kit,
    t: GenshortsTokens,
    action: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let mut r = row()
        .w_full()
        .h(26.0)
        .px(8.0)
        .radius(5.0)
        .center_y()
        .justify_between()
        .hover(k.c.hover)
        .on_press(action)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(icon(mark, 13.0).color(t.text_secondary))
                .child(text(label).font(k.ty.ui_compact).color(t.text_primary)),
        );
    let shortcut: String = shortcut.into();
    if !shortcut.is_empty() {
        r = r.child(
            text(shortcut)
                .font(crate::theme::mono_style(10.5))
                .color(t.text_muted),
        );
    }
    r
}
