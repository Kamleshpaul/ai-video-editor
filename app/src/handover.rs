//! What an AI is told of a chat it wasn't part of. Each keeps its own memory of a conversation, so
//! when the person changes to another one, the thread they see goes along with their next message.
//! One they come back to goes on with its own conversation and hears only what it missed.

use crate::state::{AppState, ChatMessage, ChatRole};
use genshorts_agent::AgentKind;

/// How much of a chat is handed on, in characters: enough for a long afternoon, little beside what
/// any model can read.
const ROOM: usize = 32_000;
/// The most one message may take of it.
const ONE: usize = 3_000;

const NEW_HERE: &str = "You are taking over this chat from another AI, and the person expects you to know it. What was said and done so far is below, oldest first.";
const BACK: &str = "The person went on with another AI for a while and now comes back to you. What was said and done since is below, oldest first.";
const RULES: &str = "The message above is the new one: answer only that, and don't do the earlier requests again. The person may have changed or undone things since, so look at the project before you change it. Don't mention this note.";

/// A conversation with an AI that isn't the one in use now.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Left {
    kind: AgentKind,
    id: String,
    /// The first message it hasn't been told of.
    missed: u64,
}

impl AppState {
    /// To be called before a message goes to `kind`: takes up the conversation there was with it.
    pub(crate) fn go_over_to(&mut self, kind: AgentKind) {
        if self.conversation.as_ref().is_some_and(|(k, _)| *k == kind) {
            return;
        }
        if let Some((kind, id)) = self.conversation.take() {
            self.others.push(Left { kind, id, missed: self.missed.unwrap_or(self.next_msg_id) });
        }
        self.skills_told = None;
        // Without one, it knows nothing at all.
        self.missed = Some(0);
        if let Some(at) = self.others.iter().position(|l| l.kind == kind) {
            let left = self.others.remove(at);
            self.conversation = Some((left.kind, left.id));
            self.missed = Some(left.missed);
        }
    }

    /// What the AI in use hasn't been told of.
    pub(crate) fn missed_chat(&self) -> Option<String> {
        let from = self.missed?;
        if self.conversation.is_none() || from == 0 {
            return self.whole_chat();
        }
        let missed: Vec<_> = self.messages.iter().filter(|m| m.id >= from).cloned().collect();
        Some(format!("({BACK} {RULES})\n\n{}", in_words(&missed)?))
    }

    /// All of it, for an AI that knows nothing.
    pub(crate) fn whole_chat(&self) -> Option<String> {
        let mut told = format!("({NEW_HERE} {RULES})\n\n{}", in_words(&self.messages)?);
        // Only the first message of a chat carries this otherwise.
        if !self.in_library
            && self.chosen_style().is_some_and(|s| self.wears(s))
            && let Some(note) = self.my_style_note()
        {
            told.push_str(&format!("\n\n{note}"));
        }
        Some(told)
    }
}

/// The thread in words: what was asked first, and as much of the latest as there is room for.
fn in_words(messages: &[ChatMessage]) -> Option<String> {
    let mut lines: Vec<(bool, String)> = Vec::new();
    for m in messages {
        let (person, line) = match &m.role {
            ChatRole::User => (true, format!("Person: {}", shortened(&m.text))),
            ChatRole::Assistant => (false, format!("AI: {}", shortened(&m.text))),
            ChatRole::Tool { label, ok, .. } => (false, format!("[{label}{}]", if *ok == Some(false) { ", which failed" } else { "" })),
        };
        // Looking at the same thing ten times is told once.
        if lines.last().is_none_or(|(_, last)| *last != line) {
            lines.push((person, line));
        }
    }
    let first = lines.iter().position(|(person, _)| *person)?;
    let mut room = ROOM.saturating_sub(lines[first].1.chars().count());
    let mut from = lines.len();
    while from > first + 1 {
        let size = lines[from - 1].1.chars().count() + 1;
        if size > room {
            break;
        }
        room -= size;
        from -= 1;
    }
    let mut told = vec![lines[first].1.as_str()];
    if from > first + 1 {
        told.push("(…)");
    }
    told.extend(lines[from..].iter().map(|(_, line)| line.as_str()));
    Some(format!("<earlier_chat>\n{}\n</earlier_chat>", told.join("\n")))
}

/// The beginning and the end of a message that is too long.
fn shortened(text: &str) -> String {
    let text = text.trim();
    let count = text.chars().count();
    if count <= ONE {
        return text.to_string();
    }
    let head: String = text.chars().take(ONE / 2).collect();
    let tail: String = text.chars().skip(count - ONE / 2).collect();
    format!("{head} (…) {tail}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::working_state;
    use genshorts_agent::AgentEvent;

    fn says(role: ChatRole, text: &str) -> ChatMessage {
        ChatMessage { id: 0, role, text: text.into(), sent_to: None }
    }

    fn did(label: &str, ok: bool) -> ChatMessage {
        says(ChatRole::Tool { id: "t".into(), label: label.into(), ok: Some(ok), undoable: false }, "")
    }

    fn with_ids(mut talk: Vec<ChatMessage>, s: &mut AppState) {
        for m in &mut talk {
            m.id = s.next_msg_id;
            s.next_msg_id += 1;
        }
        s.messages.extend(talk);
    }

    fn answers(s: &mut AppState, kind: AgentKind, id: &str, end: AgentEvent) {
        s.session_ai.0 = Some(kind);
        s.handle_agent_event(AgentEvent::Started { session_id: id.into() });
        s.handle_agent_event(end);
    }

    #[test]
    fn another_ai_is_told_of_the_chat_and_the_first_one_of_what_it_missed() {
        let mut s = working_state();
        s.go_over_to(AgentKind::Claude);
        assert_eq!(s.missed_chat(), None, "nothing has been said yet");
        with_ids(vec![says(ChatRole::User, "My shop is called चाय Point"), did("Added a title", true), did("Added music", false)], &mut s);
        answers(&mut s, AgentKind::Claude, "one", AgentEvent::Finished);
        with_ids(vec![says(ChatRole::Assistant, "The title is in.")], &mut s);
        s.go_over_to(AgentKind::Claude);
        assert_eq!(s.missed_chat(), None, "it was there");

        s.go_over_to(AgentKind::Codex);
        assert_eq!(s.conversation, None);
        let told = s.missed_chat().unwrap();
        assert!(told.contains("Person: My shop is called चाय Point\n[Added a title]\n[Added music, which failed]\nAI: The title is in."), "{told}");
        with_ids(vec![says(ChatRole::User, "Make it red")], &mut s);
        answers(&mut s, AgentKind::Codex, "two", AgentEvent::Failed("Usage limit reached".into()));
        s.go_over_to(AgentKind::Codex);
        assert!(s.missed_chat().is_some_and(|t| t.contains("चाय") && t.contains("Make it red")), "it may never have read it");
        answers(&mut s, AgentKind::Codex, "two", AgentEvent::Finished);
        assert_eq!(s.missed_chat(), None);

        s.go_over_to(AgentKind::Claude);
        assert_eq!(s.conversation, Some((AgentKind::Claude, "one".into())), "its own conversation goes on");
        let told = s.missed_chat().unwrap();
        assert!(told.contains("Make it red") && !told.contains("चाय"), "{told}");
        assert!(s.whole_chat().unwrap().contains("चाय"), "in case it has lost its own");

        s.new_chat();
        s.go_over_to(AgentKind::Codex);
        assert!(s.missed_chat().is_none() && s.conversation.is_none(), "a new chat begins with nothing");
    }

    #[test]
    fn a_long_chat_keeps_its_beginning_and_its_end() {
        let mut talk = vec![says(ChatRole::User, "A video for my wedding")];
        talk.extend((0..300).map(|i| says(ChatRole::Assistant, &format!("step {i} {}", "é".repeat(300)))));
        talk.push(says(ChatRole::User, &format!("start {} finish", "x".repeat(9_000))));
        let told = in_words(&talk).unwrap();
        assert!(told.chars().count() < ROOM + 1_000);
        assert!(told.contains("A video for my wedding\n(…)\n"));
        assert!(told.contains("step 299") && !told.contains("step 9 "));
        assert!(told.contains("start x") && told.contains("x finish"));
    }

    #[test]
    #[ignore = "uses a signed-in Claude account"]
    fn live_another_ai_goes_on_with_the_chat() {
        use std::time::{Duration, Instant};
        let mut s = AppState::new(Vec::new());
        s.open_empty_window = true;
        s.setup_runtime(std::sync::Arc::new(|| {}));
        let began = Instant::now();
        let wait = |s: &mut AppState, done: &dyn Fn(&AppState) -> bool| {
            while !done(s) {
                assert!(began.elapsed() < Duration::from_secs(120), "gave up waiting");
                s.poll(began.elapsed().as_secs_f64());
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        wait(&mut s, &|s| !s.detecting_agents);
        s.choose_model(AgentKind::Claude, None);
        let small = s.detected_agents.iter().flat_map(|a| &a.models).find(|m| m.label.starts_with("Haiku")).unwrap().id.clone();
        s.choose_model(AgentKind::Claude, Some(small));
        s.messages = vec![
            says(ChatRole::User, "My shop is called Zafrani Point. Remember it, don't edit yet."),
            says(ChatRole::Assistant, "Got it."),
        ];
        s.conversation = Some((AgentKind::Codex, "elsewhere".into()));
        s.send_prompt("What is my shop called? Only the name, and change nothing.");
        wait(&mut s, &|s| !s.agent_busy);
        let said = s.messages.last().unwrap().text.clone();
        println!("{said}");
        assert!(said.contains("Zafrani"));
        assert!(!s.messages.iter().any(|m| m.text.contains("earlier_chat")), "the thread shows only what was typed");
        assert_eq!(s.missed, None);
    }
}
