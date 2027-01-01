//! What can be done with an AI that isn't ready: install it, log in, or add a token. The welcome
//! screen and the model picker show the same.

use crate::connect::Doing;
use crate::glyphs;
use crate::secrets::PLACE;
use crate::state::AppState;
use crate::theme::{GenshortsTokens, icons};
use genshorts_agent::install::{Step, offer};
use genshorts_agent::{AgentInfo, AgentKind};
use rune::{Color, El, Icon, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Progress, Spinner, TextInput};

const TOKEN_KEY: &str = "token-field";
const SMALL: TextStyle = TextStyle::new(12.0, 400.0);
const TERMINAL: &str = if cfg!(windows) { "the black window" } else { "Terminal" };

/// One line about it.
pub fn status(s: &AppState, agent: &AgentInfo) -> String {
    if agent.path.is_none() {
        return match offer(agent.kind) {
            Some(offer) => {
                let node = if offer.needs_node { " · needs Node.js" } else { "" };
                format!("Not installed · made by {} · about {} MB{node}", offer.maker, offer.megabytes)
            }
            None => agent.setup_hint.replace('`', ""),
        };
    }
    if !agent.checked {
        return "Checking…".into();
    }
    let account = if agent.token {
        "Using your token".into()
    } else {
        match agent.signed_in {
            Some(true) if s.has_token(agent.kind) => "Using your sign-in".into(),
            Some(true) => agent.plan.clone().unwrap_or_else(|| "Signed in".into()),
            Some(false) => "Not signed in".into(),
            None => "Installed".into(),
        }
    };
    let models: Vec<&str> = agent.models.iter().filter(|m| !m.older).map(|m| m.label.as_str()).take(3).collect();
    if models.is_empty() || !agent.ready() { account } else { format!("{account} · {}", models.join(", ")) }
}

fn button(key: String, label: &str, mark: &'static Icon, look: ButtonVariant, k: &Kit, t: GenshortsTokens, press: impl Fn(&mut AppState, &mut Tx) + 'static) -> El {
    Button::new(label)
        .leading(icon(mark, 12.0).color(if matches!(look, ButtonVariant::Contrast) { Color::WHITE } else { t.text_secondary }))
        .variant(look)
        .control_size(ControlSize::Small)
        .on_press(press)
        .build(k)
        .key(key)
}

fn log_in(kind: AgentKind, look: ButtonVariant, k: &Kit, t: GenshortsTokens) -> El {
    button(format!("connect-log-in-{kind:?}"), "Log in", &glyphs::SIGN_IN, look, k, t, move |st, _| st.log_in(kind, false))
}

fn add_token(kind: AgentKind, label: &str, mark: &'static Icon, look: ButtonVariant, k: &Kit, t: GenshortsTokens) -> El {
    button(format!("connect-token-{kind:?}"), label, mark, look, k, t, move |st, tx| {
        st.type_token(kind);
        tx.focus(TOKEN_KEY, false);
    })
}

/// The buttons for what comes next, if it isn't ready.
pub fn actions(s: &AppState, agent: &AgentInfo, k: &Kit, t: GenshortsTokens) -> Option<El> {
    let kind = agent.kind;
    if let Some(task) = s.connect.tasks.get(&kind) {
        let stops = !matches!(task.doing, Doing::Saving | Doing::Installing(Step::Finishing));
        return stops.then(|| {
            button(format!("connect-stop-{kind:?}"), "Cancel", &icons::CLOSE, ButtonVariant::Neutral, k, t, move |st, _| st.stop_connecting(kind))
        });
    }
    if agent.path.is_none() {
        offer(kind)?;
        let label = if s.connect.problems.contains_key(&kind) { "Try again" } else { "Install" };
        return Some(button(format!("connect-install-{kind:?}"), label, &glyphs::DOWNLOAD, ButtonVariant::Contrast, k, t, move |st, _| st.install_agent(kind)));
    }
    if !agent.checked || agent.ready() || s.connect.typing == Some(kind) {
        return None;
    }
    let mut both = row().gap(4.0).center_y();
    if s.has_token(kind) {
        both = both.child(use_token(kind, k, t));
    } else if kind.token_help().is_some() {
        both = both.child(add_token(kind, "Add a token", &glyphs::KEY, ButtonVariant::Neutral, k, t));
    }
    Some(both.child(log_in(kind, ButtonVariant::Contrast, k, t)))
}

fn use_token(kind: AgentKind, k: &Kit, t: GenshortsTokens) -> El {
    button(format!("connect-use-token-{kind:?}"), "Use token", &glyphs::KEY, ButtonVariant::Neutral, k, t, move |st, _| st.use_token(kind, true))
}

/// What is going on with it, what went wrong, or which account it uses, below the rest.
pub fn details(s: &AppState, agent: &AgentInfo, k: &Kit, t: GenshortsTokens) -> Option<El> {
    let kind = agent.kind;
    if let Some(task) = s.connect.tasks.get(&kind) {
        return Some(doing(kind, &task.doing, k, t));
    }
    let problem = s.connect.problems.get(&kind).map(|why| {
        text(why.clone()).font(SMALL).color(t.danger).wrap().key(format!("connect-problem-{kind:?}"))
    });
    let rest = if s.connect.typing == Some(kind) { Some(token_field(s, kind, k, t)) } else { account(s, agent, k, t) };
    if problem.is_none() && rest.is_none() {
        return None;
    }
    let mut all = col().w_full().gap(6.0);
    for part in [problem, rest].into_iter().flatten() {
        all = all.child(part);
    }
    Some(all)
}

fn doing(kind: AgentKind, doing: &Doing, k: &Kit, t: GenshortsTokens) -> El {
    let waiting = |words: String| {
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(Spinner::new().size(12.0).build(k))
            .child(text(words).font(SMALL).color(t.text_secondary).wrap().grow(1.0).min_w(0.0))
    };
    match doing {
        Doing::Installing(Step::Downloading(got, total)) => {
            let part = *got as f32 / (*total).max(1) as f32;
            let megabytes = |bytes: u64| bytes / 1_000_000;
            col()
                .w_full()
                .gap(6.0)
                .child(Progress::new(Some(part.min(1.0))).build(k))
                .child(
                    text(format!("Downloading… {} of {} MB", megabytes(*got), megabytes((*total).max(*got))))
                        .font(SMALL)
                        .color(t.text_secondary),
                )
        }
        Doing::Installing(step) => waiting(match step {
            Step::Working => format!("The installer from {} is working. This can take a few minutes.", offer(kind).map_or("its maker", |o| o.maker)),
            Step::Checking => "Checking the download…".into(),
            Step::Finishing => "Finishing…".into(),
            _ => "Starting…".into(),
        }),
        Doing::Saving => waiting(format!("Saving the token in {PLACE}…")),
        Doing::LoggingIn { terminal: true } => waiting(format!("Finish in {TERMINAL}. Genshorts notices when you are done.")),
        Doing::LoggingIn { terminal: false } => waiting("Finish in your browser. Genshorts notices when you are done.".into()).child(button(
            format!("connect-terminal-{kind:?}"), "Use Terminal", &glyphs::TERMINAL, ButtonVariant::Neutral, k, t, move |st, _| st.log_in(kind, true),
        )),
    }
}

fn token_field(s: &AppState, kind: AgentKind, k: &Kit, t: GenshortsTokens) -> El {
    let Some(help) = kind.token_help() else { return el() };
    col()
        .w_full()
        .gap(6.0)
        .child(text(format!("Paste {}.", help.what)).font(SMALL).color(t.text_secondary).wrap())
        .child(
            TextInput::new(&s.connect.field)
                .label("Token")
                .placeholder("Paste it here")
                .on_edit(|st: &mut AppState| &mut st.connect.field)
                .on_submit(|st: &mut AppState, _| st.save_token())
                .build(k)
                .key(TOKEN_KEY)
                .w_full()
                .fill(t.surface_canvas)
                .border(1.0, t.border_strong),
        )
        .child(
            row()
                .w_full()
                .gap(4.0)
                .center_y()
                .child(button("token-page".into(), "Get a key", &glyphs::EXPAND, ButtonVariant::Neutral, k, t, move |_, tx| {
                    let _ = tx.open_url(help.page);
                }))
                .child(el().grow(1.0))
                .child(button("token-cancel".into(), "Cancel", &icons::CLOSE, ButtonVariant::Neutral, k, t, |st, _| st.stop_typing_token()))
                .child(button("token-save".into(), "Save", &icons::CHECK, ButtonVariant::Contrast, k, t, |st, _| st.save_token())),
        )
        .child(text(format!("It is kept in {PLACE}, and only given to {}.", kind.label())).font(SMALL).color(t.text_muted).wrap())
}

/// The quieter choices: the other account, or another token.
fn account(s: &AppState, agent: &AgentInfo, k: &Kit, t: GenshortsTokens) -> Option<El> {
    let kind = agent.kind;
    if !agent.checked || agent.path.is_none() {
        return None;
    }
    let mut line = row().w_full().gap(4.0).center_y();
    if s.has_token(kind) {
        if agent.token {
            line = line.child(if agent.signed_in == Some(false) {
                log_in(kind, ButtonVariant::Neutral, k, t)
            } else {
                button(format!("connect-own-{kind:?}"), "Use sign-in", &glyphs::SIGN_IN, ButtonVariant::Neutral, k, t, move |st, _| st.use_token(kind, false))
            });
        } else if agent.ready() {
            line = line.child(use_token(kind, k, t));
        }
        return Some(
            line.child(add_token(kind, "Change token", &glyphs::PENCIL, ButtonVariant::Neutral, k, t))
                .child(button(format!("connect-remove-{kind:?}"), "Remove token", &icons::TRASH, ButtonVariant::Neutral, k, t, move |st, _| st.remove_token(kind))),
        );
    }
    // It can't say whether it is signed in, so it may need this.
    if agent.signed_in.is_some() {
        return None;
    }
    line = line.child(log_in(kind, ButtonVariant::Neutral, k, t));
    if kind.token_help().is_some() {
        line = line.child(add_token(kind, "Add a token", &glyphs::KEY, ButtonVariant::Neutral, k, t));
    }
    Some(line)
}

/// The model picker's page for an AI that can't be used yet.
pub fn panel(s: &AppState, agent: &AgentInfo, k: &Kit, t: GenshortsTokens) -> El {
    let mut page = col()
        .key("picker-connect")
        .w_full()
        .px(8.0)
        .py(10.0)
        .gap(10.0)
        .child(
            row()
                .gap(10.0)
                .center_y()
                .child(super::picker::brand(agent.kind, 20.0, t))
                .child(text(agent.label).font(TextStyle::new(14.0, 600.0)).color(t.text_primary)),
        )
        .child(text(status(s, agent)).font(SMALL).color(t.text_secondary).wrap());
    if let Some(details) = details(s, agent, k, t) {
        page = page.child(details);
    }
    if let Some(actions) = actions(s, agent, k, t) {
        page = page.child(row().child(actions));
    }
    page
}
