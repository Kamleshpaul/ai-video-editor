//! Questions the AI asks: choices to press, and room to type another answer.
//!
//! Asking ends the AI's turn and the answer is the next message. That works with every agent, and
//! no tool call has to stay open while someone thinks.

use crate::state::AppState;
use rune::TextEdit;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const MOST_QUESTIONS: usize = 4;
const MOST_OPTIONS: usize = 6;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Choice {
    pub label: String,
    #[serde(default)]
    pub description: String,
}

/// A question as the AI asks it, and as it is kept with the chat.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Asked {
    question: String,
    #[serde(default)]
    options: Vec<Choice>,
    #[serde(default)]
    several: bool,
}

pub struct Question {
    pub text: String,
    pub options: Vec<Choice>,
    /// More than one option may be picked.
    pub several: bool,
    pub picked: BTreeSet<usize>,
    pub typed: TextEdit,
}

impl From<Asked> for Question {
    fn from(q: Asked) -> Self {
        Self { text: q.question, options: q.options, several: q.several, picked: BTreeSet::new(), typed: TextEdit::new("") }
    }
}

impl Question {
    pub fn asked(&self) -> Asked {
        Asked { question: self.text.clone(), options: self.options.clone(), several: self.several }
    }

    fn answer(&self) -> Option<String> {
        let mut parts: Vec<&str> = self.picked.iter().filter_map(|i| self.options.get(*i)).map(|o| o.label.as_str()).collect();
        let typed = self.typed.text.trim();
        if !typed.is_empty() {
            parts.push(typed);
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

impl AppState {
    /// Shows the AI's questions, replacing any it asked before.
    pub fn ask(&mut self, questions: &serde_json::Value) -> Result<(), String> {
        let asked: Vec<Asked> = serde_json::from_value(questions.clone()).map_err(|e| format!("Invalid questions: {e}"))?;
        if asked.is_empty() || asked.len() > MOST_QUESTIONS {
            return Err(format!("Ask 1 to {MOST_QUESTIONS} questions at a time."));
        }
        if asked.iter().any(|q| q.question.trim().is_empty() || q.options.len() > MOST_OPTIONS || q.options.iter().any(|o| o.label.trim().is_empty())) {
            return Err(format!("Each question needs text and at most {MOST_OPTIONS} options, each with a label."));
        }
        self.questions = asked.into_iter().map(Question::from).collect();
        Ok(())
    }

    /// A lone question is answered by pressing an option; otherwise it is marked and sent with the rest.
    pub fn pick_option(&mut self, question: usize, option: usize) {
        let alone = self.questions.len() == 1;
        let Some(q) = self.questions.get_mut(question) else { return };
        if q.several {
            if !q.picked.remove(&option) {
                q.picked.insert(option);
            }
            return;
        }
        q.picked = BTreeSet::from([option]);
        if alone && q.typed.text.trim().is_empty() {
            self.send_answers();
        }
    }

    pub fn may_answer(&self) -> bool {
        !self.questions.is_empty() && self.questions.iter().all(|q| q.answer().is_some())
    }

    pub fn send_answers(&mut self) {
        if !self.may_answer() {
            return;
        }
        let answers: Vec<String> =
            self.questions.iter().map(|q| format!("{}\n{}", q.text, q.answer().unwrap_or_default())).collect();
        self.questions.clear();
        self.reply_to_ai(answers.join("\n\n"));
    }

    pub fn let_ai_decide(&mut self) {
        self.questions.clear();
        self.reply_to_ai("You decide.".into());
    }

    /// The AI may still be finishing the turn it asked in; then the answer goes out right after.
    pub fn reply_to_ai(&mut self, reply: String) {
        if !self.agent_busy && self.agent_ready() {
            return self.send_message(&reply, "");
        }
        // It may ask again in the same turn: what was answered first still counts.
        self.answer_waiting = Some(match self.answer_waiting.take() {
            Some(first) => format!("{first}\n\n{reply}"),
            None => reply,
        });
        if !self.agent_busy {
            self.keep_answer();
        }
    }
}
