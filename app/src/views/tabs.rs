//! The row of tabs under the title bar: every open project, and the YouTube videos of the one in front.

use super::{Ask, ask_first};
use crate::desks::Tab;
use crate::glyphs;
use crate::projects::Screen;
use crate::state::AppState;
use crate::theme::{GenshortsTokens, icons};
use rune::{El, Icon, el, icon, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit};

const WIDEST: f32 = 220.0;

/// Whether there is anything to choose between.
pub fn shown(s: &AppState) -> bool {
    match s.screen {
        Screen::Welcome => false,
        Screen::Editor => !s.youtube.tabs.is_empty() || s.desk_order.len() > 1,
        _ => !s.desk_order.is_empty(),
    }
}

pub fn view(s: &AppState, k: &Kit, t: GenshortsTokens) -> Option<El> {
    if !shown(s) {
        return None;
    }
    let mut all = row()
        .key("tabs")
        .role("tablist")
        .w_full()
        .h(32.0)
        .fill(t.surface_chrome)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.border_hairline);
    for one in s.tabs() {
        let front = one.desk == s.epoch;
        all = all.child(project_tab(s, &one, k, t));
        // Its videos are beside it, and only while it is the one on screen.
        if front && s.screen == Screen::Editor {
            for video in &s.youtube.tabs {
                let id = video.id;
                let mark = if video.sound_only { &icons::MUSIC } else { &glyphs::YOUTUBE };
                let on = s.youtube.active == Some(id);
                all = all.child(
                    tab(format!("tab-{id}"), mark, &video.video.title, on, k, t)
                        .on_press(move |st: &mut AppState| st.show_tab(Some(id)))
                        .child(close(format!("tab-close-{id}"), &video.video.title, k, t).on_press(move |st: &mut AppState| st.close_tab(id))),
                );
            }
        }
    }
    Some(
        all.child(
            el().h_full().px(4.0).center().child(
                IconButton::new(&icons::PLUS)
                    .label("New project")
                    .variant(IconButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(|st: &mut AppState| st.new_project())
                    .build(k)
                    .key("tab-new"),
            ),
        ),
    )
}

fn project_tab(s: &AppState, one: &Tab, k: &Kit, t: GenshortsTokens) -> El {
    let desk = one.desk;
    let on = one.front && s.youtube.active.is_none();
    // With one project open its tab keeps the name it always had.
    let key = if desk == s.epoch { "tab-project".to_string() } else { format!("project-tab-{desk}") };
    let mut tab = tab(key, &icons::MARK, &one.name, on, k, t).on_press(move |st: &mut AppState| {
        if desk == st.epoch && st.screen == Screen::Editor {
            st.show_tab(None);
        } else {
            st.show_desk(desk);
        }
    });
    if one.busy || (one.unseen && !one.front) {
        let (color, says) = if one.busy { (t.accent, "Working") } else { (t.success, "Finished") };
        tab = tab.child(el().key(format!("tab-dot-{desk}")).label(says).size(6.0, 6.0).radius(3.0).fill(color));
    }
    tab.child(close(format!("project-tab-close-{desk}"), &one.name, k, t).on_press(move |st: &mut AppState| st.close_desk(desk)))
}

fn tab(key: String, mark: &'static Icon, name: &str, on: bool, k: &Kit, t: GenshortsTokens) -> El {
    row()
        .key(key)
        .role("tab")
        .label(name.to_string())
        .h_full()
        .max_w(WIDEST)
        .shrink()
        .min_w(64.0)
        .pl(12.0)
        .pr(6.0)
        .gap(7.0)
        .center_y()
        .fill(if on { t.surface_canvas } else { t.surface_chrome })
        .border_sides([0.0, 1.0, 0.0, 0.0], t.border_hairline)
        .hover(k.c.hover)
        .child(icon(mark, 13.0).color(if on { t.accent_text } else { t.text_muted }))
        .child(text(name.to_string()).font(k.ty.ui_compact).color(if on { t.text_primary } else { t.text_secondary }).truncate())
}

fn close(key: String, name: &str, k: &Kit, t: GenshortsTokens) -> El {
    el().key(key)
        .role("button")
        .label(format!("Close {name}"))
        .size(18.0, 18.0)
        .radius(4.0)
        .center()
        .hover(k.c.hover)
        .child(icon(&icons::CLOSE, 10.0).color(t.text_muted))
}

/// Asks before a project closes that something is still at work in.
pub fn confirm_close(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) {
    let Some(desk) = s.closing_desk else { return };
    let Some(one) = s.tabs().into_iter().find(|tab| tab.desk == desk) else { return };
    let ask = Ask {
        title: "Close this project?",
        why: format!("“{}” is still being worked on. Closing it stops that. What is done so far is saved.", one.name),
        yes: "Stop and close",
        picture: &icons::CLOSE,
    };
    ask_first(ask, move |st| st.close_desk_now(desk), |st| st.closing_desk = None, k, t, overlays);
}
