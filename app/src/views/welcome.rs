//! Connect an AI, or carry on by hand. Shown once at first, then whenever it's asked for.

use super::picker::brand;
use crate::glyphs;
use crate::jobs;
use crate::projects::Screen;
use crate::state::AppState;
use crate::theme::{GenshortsTokens, icons};
use rune::{Color, El, ScrollSpec, TextStyle, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Spinner};
use genshorts_agent::AgentInfo;

pub fn view(s: &AppState, k: &Kit, t: GenshortsTokens) -> El {
    let mut list = col().w_full().gap(6.0);
    if s.detected_agents.is_empty() {
        list = list.child(
            row()
                .h(56.0)
                .gap(8.0)
                .center_y()
                .child(Spinner::new().size(13.0).build(k))
                .child(text(format!("Looking for AI apps on this {}…", crate::os::COMPUTER)).font(k.ty.ui).color(t.text_secondary)),
        );
    }
    for agent in &s.detected_agents {
        list = list.child(agent_row(s, agent, k, t));
    }

    let first_time = !s.settings.welcomed;
    let mut actions = row().w_full().pt(6.0).gap(8.0).center_y().justify_between().child(
        Button::new("Edit by hand")
            .leading(icon(&glyphs::PENCIL, 14.0).color(t.text_secondary))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .on_press(|st: &mut AppState| st.finish_welcome(None))
            .build(k)
            .key("welcome-by-hand"),
    );
    let mut right = row().gap(8.0).center_y().child(
        Button::new(if s.detecting_agents { "Checking…" } else { "Check again" })
            .leading(icon(&glyphs::SPIN, 14.0).color(t.text_secondary))
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Large)
            .disabled(s.detecting_agents)
            .on_press(|st: &mut AppState| st.look_for_agents())
            .build(k)
            .key("welcome-check"),
    );
    if !first_time {
        right = right.child(
            Button::new(if s.welcome_from == Screen::Editor { "Back to project" } else { "Back" })
                .leading(icon(&glyphs::LEFT, 14.0).color(t.text_secondary))
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Large)
                .on_press(|st: &mut AppState| st.close_welcome())
                .build(k)
                .key("welcome-back"),
        );
    }
    actions = actions.child(right);

    let panel = col()
        .w(560.0)
        .gap(18.0)
        .py(28.0)
        .child(
            col()
                .gap(6.0)
                .child(rune::el().pb(8.0).child(icon(&icons::LOGO, 40.0).color(t.text_primary)))
                .child(
                    text(if first_time { "How do you want to edit?" } else { "Connect an AI" })
                        .font(TextStyle::new(22.0, 600.0).lh(28.0))
                        .color(t.text_primary),
                )
                .child(
                    text("Connect an AI you already use and tell it what to change, or do everything by hand. You can switch at any time.")
                        .font(k.ty.ui)
                        .color(t.text_secondary)
                        .wrap(),
                ),
        )
        .child(list)
        .child(actions);

    col()
        .key("welcome")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .fill(t.surface_canvas)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(el().grow(1.0))
        .child(panel)
        .child(el().grow(1.0))
}

fn agent_row(s: &AppState, agent: &AgentInfo, k: &Kit, t: GenshortsTokens) -> El {
    let kind = agent.kind;
    let installed = agent.path.is_some();
    let using = !s.settings.by_hand && s.settings.welcomed && s.settings.agent == Some(kind) && agent.ready();
    let status = if !installed {
        agent.setup_hint.replace('`', "")
    } else if !agent.checked {
        "Checking…".to_string()
    } else {
        let mut parts = vec![match agent.signed_in {
            Some(true) => agent.plan.clone().unwrap_or_else(|| "Signed in".into()),
            Some(false) => "Not signed in".into(),
            None => "Installed".into(),
        }];
        let names: Vec<&str> = agent.models.iter().filter(|m| !m.older).map(|m| m.label.as_str()).take(3).collect();
        if !names.is_empty() {
            parts.push(names.join(", "));
        }
        parts.join(" · ")
    };

    let mut right = row().gap(6.0).center_y();
    if let Some(program) = agent.path.clone().filter(|_| agent.checked && agent.signed_in != Some(true)) {
        right = right.child(
            Button::new("Sign in…")
                .leading(icon(&glyphs::SIGN_IN, 12.0).color(if agent.signed_in == Some(false) { Color::WHITE } else { t.text_secondary }))
                .variant(if agent.signed_in == Some(false) { ButtonVariant::Contrast } else { ButtonVariant::Ghost })
                .control_size(ControlSize::Small)
                .on_press(move |st: &mut AppState| {
                    if let Some(sender) = st.jobs_sender() {
                        jobs::spawn_sign_in(sender, program.clone(), kind.sign_in_args());
                    }
                })
                .build(k)
                .key(format!("welcome-sign-in-{kind:?}")),
        );
    }
    if agent.ready() {
        right = right.child(
            Button::new(if using { "In use" } else { "Use" })
                .leading(icon(&icons::CHECK, 12.0).color(if using { t.text_secondary } else { Color::WHITE }))
                .variant(if using { ButtonVariant::Neutral } else { ButtonVariant::Contrast })
                .control_size(ControlSize::Small)
                .on_press(move |st: &mut AppState| st.finish_welcome(Some(kind)))
                .build(k)
                .key(format!("welcome-use-{kind:?}")),
        );
    }

    let mut name = row().gap(6.0).center_y().child(
        text(agent.label)
            .font(TextStyle::new(13.5, 550.0))
            .color(if installed { t.text_primary } else { t.text_secondary }),
    );
    if agent.signed_in == Some(true) {
        name = name.child(icon(&icons::CHECK, 12.0).color(t.success));
    }
    row()
        .key(format!("welcome-{kind:?}"))
        .w_full()
        .px(14.0)
        .py(10.0)
        .gap(12.0)
        .radius(10.0)
        .center_y()
        .fill(if installed { t.surface_panel } else { rune::Color::TRANSPARENT })
        .border(1.0, t.border_hairline)
        .child(brand(kind, 20.0, t))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(name)
                .child(text(status).font(TextStyle::new(12.0, 400.0)).color(t.text_muted).wrap()),
        )
        .child(right)
}
