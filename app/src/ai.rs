//! Which AI edits the project: its model and version, how hard it thinks, and whether there is
//! one at all.

use crate::jobs;
use crate::projects::Screen;
use crate::state::AppState;
use rune::TextEdit;
use serde::{Deserialize, Serialize};
use genshorts_agent::{AgentEffort, AgentInfo, AgentKind, AgentModel};

/// Kept between launches.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// They have been asked once whether to connect an AI.
    pub welcomed: bool,
    /// Editing by hand: no assistant pane.
    pub by_hand: bool,
    /// The AI chosen last, which new projects start with. Each project has its own in `AppState::ai`.
    pub agent: Option<AgentKind>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Starred models.
    pub favorites: Vec<(AgentKind, String)>,
    /// Agents with a token in the system's own store, and whether it is used instead of their own
    /// account. The tokens themselves are never here.
    pub tokens: Vec<(AgentKind, bool)>,
    /// What people speak in their videos, one of [`LANGUAGES`]; None is the Mac's own language.
    pub spoken: Option<String>,
    /// The person's own style that new videos start with.
    pub my_style: Option<String>,
    /// The name they last saved one under.
    pub style_name: Option<String>,
    pub theme: crate::theme::Theme,
    /// Ask GitHub once a day whether a newer version is out.
    #[serde(default = "yes")]
    pub check_updates: bool,
    /// Unix time (seconds) of the last version check.
    pub last_update_check: Option<u64>,
    /// Version the person closed the notice for, so it isn't shown again.
    pub dismissed_update: Option<String>,
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            welcomed: false,
            by_hand: false,
            agent: None,
            model: None,
            effort: None,
            favorites: Vec::new(),
            tokens: Vec::new(),
            spoken: None,
            my_style: None,
            style_name: None,
            theme: crate::theme::Theme::default(),
            check_updates: true,
            last_update_check: None,
            dismissed_update: None,
        }
    }
}

/// An agent, its model and how hard it thinks.
pub type AiChoice = (Option<AgentKind>, Option<String>, Option<String>);

/// Spoken languages to offer, all recognised on the Mac itself. Indian English writes the Hindi in
/// mixed speech in Latin letters; "hi-IN-translit" does the opposite, English in Devanagari.
pub const LANGUAGES: [(Option<&str>, &str); 4] = [
    (None, if cfg!(windows) { "PC's language" } else { "Mac's language" }),
    (Some("hi-IN"), "Hindi"),
    (Some("en-IN"), "Hinglish"),
    (Some("en-US"), "English"),
];

/// What the icons down the side of the picker choose between.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PickerTab {
    #[default]
    Favorites,
    Agent(AgentKind),
}

#[derive(Default)]
pub struct Picker {
    pub tab: PickerTab,
    pub search: TextEdit,
    pub show_older: bool,
}

/// One agent's models, or those of one provider inside it.
pub struct PickerGroup<'a> {
    pub agent: &'a AgentInfo,
    pub name: &'a str,
    pub rows: Vec<PickerRow<'a>>,
}

/// One line of the model list. `model` is None for an agent that doesn't say what it offers.
#[derive(Clone, Copy)]
pub struct PickerRow<'a> {
    pub agent: &'a AgentInfo,
    pub model: Option<&'a AgentModel>,
}

impl<'a> PickerRow<'a> {
    pub fn group(&self) -> &'a str {
        self.model.and_then(|m| m.group.as_deref()).unwrap_or(self.agent.label)
    }

    pub fn model_id(&self) -> Option<String> {
        self.model.map(|m| m.id.clone())
    }

    pub fn label(&self) -> String {
        match self.model {
            Some(m) if self.agent.kind == AgentKind::Claude => format!("Claude {}", m.label),
            Some(m) => m.label.clone(),
            None => format!("{} default", self.agent.label),
        }
    }
}

impl AppState {
    /// What a new project starts with.
    pub fn usual_ai(&self) -> AiChoice {
        (self.settings.agent, self.settings.model.clone(), self.settings.effort.clone())
    }

    fn set_usual_ai(&mut self, ai: AiChoice) {
        (self.settings.agent, self.settings.model, self.settings.effort) = ai;
    }

    pub fn current_agent(&self) -> Option<&AgentInfo> {
        let kind = self.ai.0?;
        self.detected_agents.iter().find(|a| a.kind == kind && a.ready())
    }

    pub fn current_model(&self) -> Option<&AgentModel> {
        let id = self.ai.1.as_deref()?;
        self.current_agent()?.models.iter().find(|m| m.id == id)
    }

    pub fn current_effort(&self) -> Option<&AgentEffort> {
        self.current_model()?.effort(self.ai.2.as_deref()?)
    }

    /// "Opus 5.6 Medium": exactly what the next message goes to.
    pub fn current_model_label(&self) -> Option<String> {
        self.label_of(&self.ai).map(|(_, label)| label)
    }

    /// What new projects are edited with, for the home screen.
    pub fn usual_ai_label(&self) -> Option<(AgentKind, String)> {
        self.label_of(&self.usual_ai())
    }

    fn label_of(&self, (kind, model, effort): &AiChoice) -> Option<(AgentKind, String)> {
        let agent = self.detected_agents.iter().find(|a| Some(a.kind) == *kind && a.ready())?;
        let Some(model) = agent.models.iter().find(|m| Some(&m.id) == model.as_ref()) else {
            return Some((agent.kind, format!("{} default", agent.label)));
        };
        let label = match effort.as_deref().and_then(|e| model.effort(e)) {
            Some(effort) => format!("{} {}", model.label, effort.label()),
            None => model.label.clone(),
        };
        Some((agent.kind, label))
    }

    /// One agent, while the others are still being asked. The choice waits until all have answered.
    pub fn agent_found(&mut self, agent: AgentInfo) {
        if self.connect.newer.contains(&agent.kind) {
            return;
        }
        self.agent_looked_at(agent);
    }

    /// The same when it is known to be how things are now.
    pub fn agent_looked_at(&mut self, agent: AgentInfo) {
        self.detected_agents.retain(|a| a.kind != agent.kind);
        self.detected_agents.push(agent);
        self.detected_agents.sort_by_key(AgentInfo::place);
    }

    /// Keeps every project's choice if it still exists, else picks the first agent that can be used.
    pub fn agents_detected(&mut self, agents: Vec<AgentInfo>) {
        self.detecting_agents = false;
        for agent in agents {
            self.agent_found(agent);
        }
        let usual = self.usable_ai(self.usual_ai());
        self.set_usual_ai(usual);
        self.each_desk(Self::settle_ai);
    }

    /// Makes this project's choice one that can be used now.
    pub fn settle_ai(&mut self) {
        let wanted = if self.ai.0.is_some() { self.ai.clone() } else { self.usual_ai() };
        self.ai = if self.detecting_agents { wanted } else { self.usable_ai(wanted) };
    }

    /// The same choice, or the nearest to it that there is.
    fn usable_ai(&self, (kind, model, effort): AiChoice) -> AiChoice {
        let ready = |a: &&AgentInfo| a.ready();
        let wanted = self.detected_agents.iter().filter(ready).find(|a| Some(a.kind) == kind);
        let Some(agent) = wanted.or_else(|| self.detected_agents.iter().find(ready)) else { return (kind, model, effort) };
        let kept = agent.models.iter().find(|m| wanted.is_some() && Some(&m.id) == model.as_ref());
        let Some(model) = kept.or(agent.models.first()) else { return (Some(agent.kind), None, None) };
        let effort = effort.filter(|e| model.effort(e).is_some()).or_else(|| model.default_effort().map(|e| e.id.clone()));
        (Some(agent.kind), Some(model.id.clone()), effort)
    }

    /// Keeps the effort if the model has it, else falls back to the model's own middle setting.
    fn settle_effort(&mut self) {
        if self.current_effort().is_none() {
            self.ai.2 = self.current_model().and_then(AgentModel::default_effort).map(|e| e.id.clone());
        }
    }

    pub fn may_change_ai(&mut self) -> bool {
        if self.agent_busy {
            self.push_toast("Stop the current edit before changing the model", true);
        }
        !self.agent_busy
    }

    pub fn choose_model(&mut self, kind: AgentKind, model: Option<String>) {
        if (self.ai.0 == Some(kind) && self.ai.1 == model) || !self.may_change_ai() {
            return;
        }
        (self.ai.0, self.ai.1) = (Some(kind), model);
        self.settle_effort();
        self.ai_chosen();
    }

    /// The choice is this project's alone. Only projects made later begin with it too.
    fn ai_chosen(&mut self) {
        self.end_session();
        if !self.in_library || self.settings.agent.is_none() {
            self.set_usual_ai(self.ai.clone());
            self.save_settings();
        }
        self.save_chat();
    }

    pub fn choose_effort(&mut self, effort: &str) {
        if self.ai.2.as_deref() == Some(effort) || !self.may_change_ai() {
            return;
        }
        self.ai.2 = Some(effort.to_string());
        self.ai_chosen();
    }

    /// The agent process goes; the conversation can be picked up again by the next one.
    pub fn end_session(&mut self) {
        self.agent_busy = false;
        self.nobody_waits();
        if let Some(session) = self.session.take() {
            // Dropping it waits for the process to leave.
            jobs::spawn_to_the_end(move || drop(session));
        }
    }

    pub fn open_picker(&mut self) {
        let tab = self.current_agent().map_or(PickerTab::Favorites, |a| PickerTab::Agent(a.kind));
        self.show_picker_tab(tab);
        self.agent_picker_open = true;
    }

    pub fn show_picker_tab(&mut self, tab: PickerTab) {
        self.stop_typing_token();
        self.picker = Picker { tab, ..Picker::default() };
    }

    pub fn is_favorite(&self, kind: AgentKind, model: &str) -> bool {
        self.settings.favorites.iter().any(|(k, m)| *k == kind && m == model)
    }

    pub fn toggle_favorite(&mut self, kind: AgentKind, model: &str) {
        if self.is_favorite(kind, model) {
            self.settings.favorites.retain(|(k, m)| !(*k == kind && m == model));
        } else {
            self.settings.favorites.push((kind, model.to_string()));
        }
        self.save_settings();
    }

    /// The rows that show, in order: what ⌘1 to ⌘9 choose from.
    pub fn picker_rows(&self) -> (Vec<PickerRow<'_>>, bool) {
        let (groups, hidden) = self.picker_groups();
        (groups.into_iter().flat_map(|g| g.rows).collect(), hidden)
    }

    /// What the picker lists, group by group, and whether older models are left out.
    pub fn picker_groups(&self) -> (Vec<PickerGroup<'_>>, bool) {
        let words = self.picker.search.text.to_lowercase();
        let words: Vec<&str> = words.split_whitespace().collect();
        let mut groups: Vec<PickerGroup> = Vec::new();
        let mut hidden = false;
        for agent in self.detected_agents.iter().filter(|a| a.ready()) {
            let models = agent.models.iter().map(Some).chain(agent.models.is_empty().then_some(None));
            for model in models {
                let row = PickerRow { agent, model };
                let id = model.map_or("", |m| m.id.as_str());
                // A search looks everywhere, not just under the open tab.
                if words.is_empty() {
                    match self.picker.tab {
                        PickerTab::Agent(kind) if kind != agent.kind => continue,
                        PickerTab::Favorites if !self.is_favorite(agent.kind, id) => continue,
                        _ => {}
                    }
                    let starred = self.picker.tab == PickerTab::Favorites;
                    if !starred && model.is_some_and(|m| m.older) && !self.picker.show_older && !self.is_current(row) {
                        hidden = true;
                        continue;
                    }
                } else {
                    let haystack = format!("{} {} {} {id}", row.label(), row.group(), agent.label).to_lowercase();
                    if !words.iter().all(|w| haystack.contains(w)) {
                        continue;
                    }
                }
                let name = row.group();
                match groups.iter_mut().find(|g| g.agent.kind == agent.kind && g.name == name) {
                    Some(group) => group.rows.push(row),
                    None => groups.push(PickerGroup { agent, name, rows: vec![row] }),
                }
            }
        }
        (groups, hidden)
    }

    pub fn is_current(&self, row: PickerRow<'_>) -> bool {
        self.ai.0 == Some(row.agent.kind) && self.ai.1 == row.model_id()
    }

    /// ⌘1 to ⌘9 while the picker is open.
    pub fn choose_picker_row(&mut self, index: usize) {
        let chosen = self.picker_rows().0.get(index).map(|r| (r.agent.kind, r.model_id()));
        if let Some((kind, model)) = chosen {
            self.choose_model(kind, model);
        }
    }

    pub fn look_for_agents(&mut self) {
        if let Some(sender) = self.jobs_sender().filter(|_| !self.detecting_agents) {
            self.detecting_agents = true;
            self.connect.newer.clear();
            jobs::spawn_detect_agents(sender, self.settings.tokens.clone(), self.connect.store.clone());
        }
    }

    pub fn close_picker(&mut self) {
        self.stop_typing_token();
        self.agent_picker_open = false;
    }

    pub fn open_welcome(&mut self) {
        self.close_picker();
        self.welcome_from = self.screen;
        self.screen = Screen::Welcome;
        self.look_for_agents();
    }

    /// The answer to the welcome screen: an agent, or None to edit by hand.
    pub fn finish_welcome(&mut self, agent: Option<AgentKind>) {
        if let Some(kind) = agent
            && (self.welcome_ai() != Some(kind) || (self.welcome_from_project() && self.current_model().is_none()))
        {
            if self.welcome_from_project() {
                let model = self.detected_agents.iter().find(|a| a.kind == kind).and_then(|a| a.models.first());
                self.choose_model(kind, model.map(|m| m.id.clone()));
            } else {
                let usual = self.usable_ai((Some(kind), None, None));
                self.set_usual_ai(usual);
            }
        }
        self.settings.welcomed = true;
        self.settings.by_hand = agent.is_none();
        self.save_settings();
        self.close_welcome();
    }

    /// Whether the welcome screen was opened from a project or the library, and so chooses for that.
    fn welcome_from_project(&self) -> bool {
        matches!(self.welcome_from, Screen::Editor | Screen::Library)
    }

    /// The agent in use where the welcome screen was opened from.
    pub fn welcome_ai(&self) -> Option<AgentKind> {
        if self.welcome_from_project() { self.ai.0 } else { self.settings.agent }
    }

    pub fn close_welcome(&mut self) {
        self.stop_typing_token();
        match self.welcome_from {
            Screen::Editor => self.screen = Screen::Editor,
            Screen::Library => self.screen = Screen::Library,
            Screen::Welcome | Screen::Home => {
                self.screen = Screen::Home;
                self.refresh_projects();
            }
        }
    }

    pub fn save_settings(&self) {
        if self.keep_settings && let Some(sender) = self.jobs_sender() {
            jobs::spawn_save_settings(sender, self.settings.clone());
        }
    }
}
