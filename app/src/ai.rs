//! Which AI edits the project: its model and version, how hard it thinks, and whether there is
//! one at all.

use crate::jobs;
use crate::projects::Screen;
use crate::state::AppState;
use rune::TextEdit;
use serde::{Deserialize, Serialize};
use t3_video_agent::{AgentEffort, AgentInfo, AgentKind, AgentModel};

/// Kept between launches.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// They have been asked once whether to connect an AI.
    pub welcomed: bool,
    /// Editing by hand: no assistant pane.
    pub by_hand: bool,
    pub agent: Option<AgentKind>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Default)]
pub struct Picker {
    pub search: TextEdit,
    pub show_older: bool,
}

/// One line of the model list. `model` is None for an agent that doesn't say what it offers.
#[derive(Clone, Copy)]
pub struct PickerRow<'a> {
    pub agent: &'a AgentInfo,
    pub model: Option<&'a AgentModel>,
}

impl PickerRow<'_> {
    pub fn model_id(&self) -> Option<String> {
        self.model.map(|m| m.id.clone())
    }

    pub fn label(&self) -> String {
        match self.model {
            Some(m) => m.label.clone(),
            None => format!("{} default", self.agent.label),
        }
    }
}

impl AppState {
    pub fn current_agent(&self) -> Option<&AgentInfo> {
        let kind = self.settings.agent?;
        self.detected_agents.iter().find(|a| a.kind == kind && a.ready())
    }

    pub fn current_model(&self) -> Option<&AgentModel> {
        let id = self.settings.model.as_deref()?;
        self.current_agent()?.models.iter().find(|m| m.id == id)
    }

    pub fn current_effort(&self) -> Option<&AgentEffort> {
        self.current_model()?.effort(self.settings.effort.as_deref()?)
    }

    /// "Opus 5.6 Medium": exactly what the next message goes to.
    pub fn current_model_label(&self) -> Option<String> {
        let agent = self.current_agent()?;
        let Some(model) = self.current_model() else {
            return Some(format!("{} default", agent.label));
        };
        Some(match self.current_effort() {
            Some(effort) => format!("{} {}", model.label, effort.label()),
            None => model.label.clone(),
        })
    }

    /// Keeps the saved choice if it still exists, else picks the first agent that can be used.
    pub fn agents_detected(&mut self, agents: Vec<AgentInfo>) {
        self.detecting_agents = false;
        self.detected_agents = agents;
        let kind = self
            .current_agent()
            .or_else(|| self.detected_agents.iter().find(|a| a.ready()))
            .map(|a| a.kind);
        let Some(kind) = kind else { return };
        let same = self.settings.agent == Some(kind);
        self.settings.agent = Some(kind);
        if !same || self.current_model().is_none() {
            self.settings.model = self.current_agent().and_then(|a| a.models.first()).map(|m| m.id.clone());
        }
        self.settle_effort();
    }

    /// Keeps the effort if the model has it, else falls back to the model's own middle setting.
    fn settle_effort(&mut self) {
        if self.current_effort().is_none() {
            self.settings.effort = self.current_model().and_then(AgentModel::default_effort).map(|e| e.id.clone());
        }
    }

    fn may_change_ai(&mut self) -> bool {
        if self.agent_busy {
            self.push_toast("Stop the current edit before changing the model", true);
        }
        !self.agent_busy
    }

    pub fn choose_model(&mut self, kind: AgentKind, model: Option<String>) {
        if (self.settings.agent == Some(kind) && self.settings.model == model) || !self.may_change_ai() {
            return;
        }
        self.settings.agent = Some(kind);
        self.settings.model = model;
        self.settle_effort();
        self.end_session();
        self.save_settings();
    }

    pub fn choose_effort(&mut self, effort: &str) {
        if self.settings.effort.as_deref() == Some(effort) || !self.may_change_ai() {
            return;
        }
        self.settings.effort = Some(effort.to_string());
        self.end_session();
        self.save_settings();
    }

    /// The agent process goes; the conversation can be picked up again by the next one.
    pub fn end_session(&mut self) {
        self.agent_busy = false;
        if let Some(session) = self.session.take() {
            // Dropping it waits for the process to leave.
            std::thread::spawn(move || drop(session));
        }
    }

    pub fn open_picker(&mut self) {
        self.picker = Picker::default();
        self.agent_picker_open = true;
    }

    /// What the picker lists, agent by agent, and whether older models are left out.
    pub fn picker_rows(&self) -> (Vec<PickerRow<'_>>, bool) {
        let words = self.picker.search.text.to_lowercase();
        let words: Vec<&str> = words.split_whitespace().collect();
        let mut rows = Vec::new();
        let mut hidden = false;
        for agent in self.detected_agents.iter().filter(|a| a.ready()) {
            let models = agent.models.iter().map(Some).chain(agent.models.is_empty().then_some(None));
            for model in models {
                let row = PickerRow { agent, model };
                if words.is_empty() {
                    if model.is_some_and(|m| m.older) && !self.picker.show_older && !self.is_current(row) {
                        hidden = true;
                        continue;
                    }
                } else {
                    let id = model.map_or("", |m| m.id.as_str());
                    let haystack = format!("{} {} {id}", row.label(), agent.label).to_lowercase();
                    if !words.iter().all(|w| haystack.contains(w)) {
                        continue;
                    }
                }
                rows.push(row);
            }
        }
        (rows, hidden)
    }

    pub fn is_current(&self, row: PickerRow<'_>) -> bool {
        self.settings.agent == Some(row.agent.kind) && self.settings.model == row.model_id()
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
            jobs::spawn_detect_agents(sender);
        }
    }

    pub fn open_welcome(&mut self) {
        self.agent_picker_open = false;
        self.welcome_from = self.screen;
        self.screen = Screen::Welcome;
        self.look_for_agents();
    }

    /// The answer to the welcome screen: an agent, or None to edit by hand.
    pub fn finish_welcome(&mut self, agent: Option<AgentKind>) {
        if let Some(kind) = agent
            && (self.settings.agent != Some(kind) || self.current_model().is_none())
        {
            let model = self.detected_agents.iter().find(|a| a.kind == kind).and_then(|a| a.models.first());
            let model = model.map(|m| m.id.clone());
            self.choose_model(kind, model);
        }
        self.settings.welcomed = true;
        self.settings.by_hand = agent.is_none();
        self.save_settings();
        self.close_welcome();
    }

    pub fn close_welcome(&mut self) {
        match self.welcome_from {
            Screen::Editor => self.screen = Screen::Editor,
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
