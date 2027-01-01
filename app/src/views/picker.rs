//! The model picker: an icon for each AI down the side, its models beside it. The model in use
//! opens up to show how hard it thinks, so model, version and effort are read in one place.

use crate::ai::{PickerGroup, PickerRow, PickerTab};
use crate::state::AppState;
use crate::theme::{GenshortsTokens, brands, icons, mono_style};
use rune::{Align, Color, El, Icon, ScrollSpec, Side, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Spinner, TextInput};
use genshorts_agent::{AgentInfo, AgentKind};

pub const SEARCH_KEY: &str = "model-search";
const LABEL: TextStyle = TextStyle::new(13.0, 450.0);
const SMALL: TextStyle = TextStyle::new(11.5, 400.0);

pub fn brand(kind: AgentKind, size: f32, t: GenshortsTokens) -> El {
    let (mark, color): (&'static Icon, Color) = match kind {
        AgentKind::Claude => (&brands::CLAUDE, Color::srgb(0xd97757)),
        AgentKind::Codex => (&brands::OPENAI, t.text_primary),
        AgentKind::OpenCode => (&brands::OPENCODE, t.text_primary),
        AgentKind::Antigravity => (&brands::ANTIGRAVITY, Color::srgb(0x4285f4)),
        AgentKind::Gemini => (&brands::GEMINI, Color::srgb(0x4285f4)),
        AgentKind::Cursor => (&brands::CURSOR, t.text_primary),
        AgentKind::Copilot => (&brands::GITHUB, t.text_primary),
        AgentKind::Muse => (&brands::META, Color::srgb(0x0081fb)),
    };
    icon(mark, size).color(color)
}

/// The button that opens the picker, always naming the model, version and effort in use.
pub fn trigger(s: &AppState, k: &Kit, t: GenshortsTokens, overlays: &mut Vec<El>) -> El {
    let label = s.current_model_label();
    let mut button = row()
        .key("agent-picker-trigger")
        .role("button")
        .label(label.as_ref().map_or("Choose an AI".into(), |l| format!("Model: {l}. Change")))
        .h(26.0)
        .px(8.0)
        .gap(6.0)
        .radius(7.0)
        .center_y()
        .shrink()
        .hover(k.c.hover)
        .on_press(|st: &mut AppState, tx: &mut Tx| {
            if st.current_agent().is_none() && !st.detecting_agents {
                st.open_welcome();
            } else if st.agent_picker_open {
                st.close_picker();
            } else {
                st.open_picker();
                tx.focus(SEARCH_KEY, false);
            }
        });
    if s.agent_picker_open {
        button = button.fill(t.accent_soft);
    }
    button = match (s.current_agent(), label) {
        (Some(agent), Some(label)) => button
            .child(brand(agent.kind, 13.0, t))
            .child(text(label).font(TextStyle::new(12.0, 550.0)).color(t.text_primary).truncate()),
        _ if s.detecting_agents => button
            .child(Spinner::new().size(11.0).build(k))
            .child(text("Finding your AI…").font(TextStyle::new(12.0, 450.0)).color(t.text_muted)),
        _ => button
            .child(icon(&icons::SPARKLE, 12.0).color(t.accent_text))
            .child(text("Connect an AI").font(TextStyle::new(12.0, 550.0)).color(t.accent_text)),
    };

    if s.agent_picker_open {
        overlays.push(
            el().key("agent-picker-backdrop")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .on_press(|st: &mut AppState| st.close_picker()),
        );
        overlays.push(menu(s, k, t).anchored("agent-picker-trigger", Side::Top, Align::Start, 8.0));
    }
    button
}

fn menu(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let (groups, more) = s.picker_groups();
    let mut list = col()
        .key("picker-models")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(8.0)
        .pt(6.0)
        .pb(8.0)
        .gap(2.0)
        .scroll(ScrollSpec { stick_bottom: false });
    let open = match s.picker.tab {
        PickerTab::Agent(kind) if s.picker.search.text.trim().is_empty() => s.detected_agents.iter().find(|a| a.kind == kind),
        _ => None,
    };
    if let Some(agent) = open.filter(|a| !a.ready()) {
        list = list.child(super::connect::panel(s, agent, k, t));
    } else if groups.is_empty() {
        let note = if !s.picker.search.text.trim().is_empty() {
            "No model matches that."
        } else if s.detecting_agents {
            "Looking for your models…"
        } else {
            "Press the star beside a model to keep it here."
        };
        list = list.child(text(note).font(k.ty.ui_compact).color(t.text_muted).wrap().px(8.0).py(12.0));
    }
    let mut index = 0;
    for group in &groups {
        if s.picker.tab != PickerTab::Favorites || !s.picker.search.text.trim().is_empty() {
            list = list.child(group_header(s, group, t));
        }
        for item in &group.rows {
            list = list.child(if s.is_current(*item) {
                current_model(s, index, *item, k, t)
            } else {
                model_row(s, index, *item, k, t)
            });
            index += 1;
        }
    }
    // Which account it uses is for the agent's own page.
    if let Some(details) = open.filter(|a| a.ready()).and_then(|a| super::connect::details(s, a, k, t)) {
        list = list.child(el().w_full().pt(6.0).child(details));
    }

    let link = |key: &'static str, label: &'static str| {
        row()
            .key(key)
            .role("button")
            .label(label)
            .h(26.0)
            .px(8.0)
            .radius(6.0)
            .center_y()
            .hover(k.c.hover)
            .child(text(label).font(SMALL).color(t.text_secondary))
    };
    let mut footer = row().w_full().h(40.0).px(8.0).center_y().justify_between().child(
        link("picker-add", "Connect another AI").on_press(|st: &mut AppState| st.open_welcome()),
    );
    if more {
        footer = footer
            .child(link("picker-more", "Show older models").on_press(|st: &mut AppState| st.picker.show_older = true));
    }

    let search = row()
        .w_full()
        .h(42.0)
        .px(16.0)
        .gap(4.0)
        .center_y()
        .child(icon(&icons::SEARCH, 13.0).color(t.text_muted))
        .child(
            TextInput::new(&s.picker.search)
                .label("Search models")
                .placeholder("Search models…")
                .plain()
                .on_edit(|st: &mut AppState| &mut st.picker.search)
                .on_submit(|st: &mut AppState, _| st.choose_picker_row(0))
                .build(k)
                .key(SEARCH_KEY)
                .grow(1.0),
        );
    let models = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(search)
        .child(super::h_rule("picker-search-rule", t))
        .child(list)
        .child(super::h_rule("picker-footer-rule", t))
        .child(footer);

    row()
        .key("agent-picker-menu")
        .w(404.0)
        .h(440.0)
        .radius(12.0)
        .clip_rounded(12.0)
        .fill(k.c.layer_02)
        .border(1.0, t.border_strong)
        .box_shadow(rune::Shadow {
            x: 0.0,
            y: 12.0,
            blur: 36.0,
            spread: 0.0,
            color: Color::srgba(0x00000055),
            inset: false,
        })
        .child(rail(s, k, t))
        .child(super::v_rule("picker-rail-rule", t))
        .child(models)
}

/// Favourites, then every AI that can be used, then those that can be made ready.
fn rail(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let button = |key: String, label: &'static str, tab: PickerTab, mark: El| {
        let active = s.picker.tab == tab && s.picker.search.text.trim().is_empty();
        row()
            .key(key)
            .role("button")
            .label(label)
            .w(44.0)
            .h(40.0)
            .radius(8.0)
            .center_y()
            .hover(k.c.hover)
            .on_press(move |st: &mut AppState, tx: &mut Tx| {
                st.show_picker_tab(tab);
                tx.focus(SEARCH_KEY, false);
            })
            .child(el().w(4.0))
            .child(el().grow(1.0).center().child(mark))
            .child(el().w(3.0).h(20.0).radius(1.5).fill(if active { t.accent } else { Color::TRANSPARENT }))
            .child(el().w(1.0))
    };
    let line = || el().w(32.0).h(1.0).fill(t.border_hairline);
    let star = icon(&icons::STAR_FILLED, 18.0).color(t.text_primary);
    let mut rail = col()
        .w(52.0)
        .h_full()
        .py(6.0)
        .gap(4.0)
        .items_center()
        .fill(t.surface_panel)
        .child(button("picker-tab-favorites".into(), "Favorites", PickerTab::Favorites, star))
        .child(line());
    let (ready, others): (Vec<_>, Vec<_>) = s.detected_agents.iter().partition(|a| a.ready());
    let divided = !ready.is_empty() && !others.is_empty();
    let tab = |agent: &AgentInfo, mark: El| button(format!("picker-tab-{:?}", agent.kind), agent.label, PickerTab::Agent(agent.kind), mark);
    for agent in ready {
        rail = rail.child(tab(agent, brand(agent.kind, 19.0, t)));
    }
    if divided {
        rail = rail.child(line());
    }
    for agent in others {
        rail = rail.child(tab(agent, brand(agent.kind, 19.0, t).opacity(0.45)));
    }
    rail
}

/// "Claude Code 2.1.358 … Claude Pro": whose models follow, and which account pays for them.
fn group_header(s: &AppState, group: &PickerGroup<'_>, t: GenshortsTokens) -> El {
    let agent = group.agent;
    let version = agent.version.as_deref().and_then(|v| v.split_whitespace().find(|w| w.contains('.')));
    // A provider's own name doesn't say which app it comes through.
    let about = match version {
        Some(version) if group.name.starts_with(agent.label) => version.to_string(),
        _ if group.name != agent.label => format!("in {}", agent.label),
        _ => String::new(),
    };
    let mut header = row()
        .w_full()
        .h(28.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .child(text(group.name.to_string()).font(TextStyle::new(11.5, 550.0)).color(t.text_secondary))
        .child(text(about).font(SMALL).color(t.text_muted))
        .child(el().grow(1.0));
    let account = match (agent.token, s.has_token(agent.kind)) {
        (true, _) => Some("Using your token".into()),
        (false, true) => Some("Using your sign-in".into()),
        (false, false) => agent.plan.clone(),
    };
    if let Some(account) = account {
        header = header.child(text(account).font(SMALL).color(t.text_muted));
    }
    header
}

fn star(s: &AppState, index: usize, item: PickerRow<'_>, k: &Kit, t: GenshortsTokens) -> El {
    let (kind, id) = (item.agent.kind, item.model_id().unwrap_or_default());
    let starred = s.is_favorite(kind, &id);
    el().key(format!("picker-star-{index}"))
        .role("button")
        .label(if starred { "Remove from favorites" } else { "Add to favorites" })
        .size(22.0, 22.0)
        .radius(5.0)
        .center()
        .hover(k.c.hover)
        .on_press(move |st: &mut AppState| st.toggle_favorite(kind, &id))
        .child(if starred {
            icon(&icons::STAR_FILLED, 12.0).color(t.warning)
        } else {
            icon(&icons::STAR, 12.0).color(t.text_muted)
        })
}

fn model_row(s: &AppState, index: usize, item: PickerRow<'_>, k: &Kit, t: GenshortsTokens) -> El {
    let kind = item.agent.kind;
    let id = item.model_id();
    let label = item.label();
    let mut line = row()
        .key(format!("picker-row-{index}"))
        .role("button")
        .label(label.clone())
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(8.0)
        .radius(7.0)
        .center_y()
        .hover(k.c.hover)
        .on_press(move |st: &mut AppState| st.choose_model(kind, id.clone()))
        .child(brand(kind, 14.0, t))
        .child(text(label).font(LABEL).color(t.text_primary).truncate().grow(1.0).min_w(0.0))
        .child(star(s, index, item, k, t));
    if index < 9 {
        line = line.child(text(crate::os::shortcut(index + 1)).font(mono_style(10.5)).color(t.text_muted));
    }
    line
}

/// The model in use, with its effort as a row of steps filled up to the chosen one.
fn current_model(s: &AppState, index: usize, item: PickerRow<'_>, k: &Kit, t: GenshortsTokens) -> El {
    let efforts = item.model.map_or(&[][..], |m| &m.efforts);
    let chosen = efforts.iter().position(|e| s.settings.effort.as_deref() == Some(e.id.as_str()));
    let mut card = col()
        .key(format!("picker-row-{index}"))
        .w_full()
        .px(10.0)
        .py(9.0)
        .gap(8.0)
        .radius(8.0)
        .fill(t.accent_soft)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(brand(item.agent.kind, 14.0, t))
                .child(text(item.label()).font(TextStyle::new(13.0, 600.0)).color(t.text_primary).truncate())
                .child(icon(&icons::CHECK, 12.0).color(t.accent_text))
                .child(el().grow(1.0))
                .child(star(s, index, item, k, t)),
        );
    if efforts.is_empty() {
        return card;
    }
    let mut steps = row().w_full().gap(4.0);
    for (i, effort) in efforts.iter().enumerate() {
        let id = effort.id.clone();
        let reached = chosen.is_some_and(|c| i <= c);
        let here = chosen == Some(i);
        steps = steps.child(
            col()
                .key(format!("effort-{id}"))
                .role("button")
                .label(format!("Effort: {}", effort.label()))
                .grow(1.0)
                .w(0.0)
                .py(4.0)
                .gap(6.0)
                .items_center()
                .on_press(move |st: &mut AppState| st.choose_effort(&id))
                .child(el().w_full().h(5.0).radius(2.5).fill(if reached { t.accent } else { t.border_strong }))
                .child(
                    text(effort.label())
                        .font(TextStyle::new(10.5, if here { 600.0 } else { 400.0 }))
                        .color(if here { t.text_primary } else { t.text_muted }),
                ),
        );
    }
    card = card.child(text("Effort").font(SMALL).color(t.text_secondary)).child(steps);
    card
}
