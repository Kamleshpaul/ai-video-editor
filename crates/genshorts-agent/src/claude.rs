//! Claude Code (`claude -p`, with a JSON message a line both ways), as its Agent SDK runs it: one
//! process for the whole conversation, which stops a turn when asked and stays.
use crate::mcp::CALL_TIMEOUT;
use crate::proc::{ManagedProcess, format_failure};
use crate::prompt::system_prompt;
use crate::rpc::{locked, write_line};
use crate::session::{AgentEvent, Connection, EventSink, SessionConfig, TurnControl};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::process::{ChildStdin, ChildStdout};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub(crate) struct Claude {
    config: SessionConfig,
    process: Arc<Mutex<ManagedProcess>>,
    stdin: Arc<Mutex<ChildStdin>>,
    stdout: BufReader<ChildStdout>,
    /// It was asked to go on with an earlier conversation, and hasn't yet.
    resuming: bool,
}

enum Trouble {
    Failed(String),
    /// It doesn't have the conversation it was to go on with, for instance because it was deleted.
    ConversationGone(String),
}

impl Claude {
    pub(crate) fn start(config: &SessionConfig, ctrl: &TurnControl) -> Result<Self, String> {
        Self::start_with(config, ctrl.conversation().as_deref(), ctrl)
    }

    fn start_with(config: &SessionConfig, resume: Option<&str>, ctrl: &TurnControl) -> Result<Self, String> {
        let servers = json!({
            "mcpServers": {
                "genshorts": {
                    "type": "stdio",
                    "command": config.mcp_exe.to_string_lossy(),
                    "args": ["mcp", "--socket", config.socket.to_string_lossy()],
                    "timeout": CALL_TIMEOUT.as_millis() as u64,
                    // All of its tools are offered from the start, not looked up when needed.
                    "alwaysLoad": true,
                }
            }
        });
        let mut cmd = crate::proc::command(&config.program);
        cmd.current_dir(&config.cwd)
            // Without these the first turn can begin before the tools are there, and some reasons for
            // not starting are told only as text.
            .env("MCP_CONNECTION_NONBLOCKING", "0")
            .env("CLAUDE_CODE_STARTUP_FAILURE_RESULTS", "1")
            .arg("-p")
            .args(["--input-format", "stream-json"])
            .args(["--output-format", "stream-json"])
            .arg("--verbose")
            .arg("--include-partial-messages")
            .arg("--strict-mcp-config")
            .args(["--mcp-config", &servers.to_string()])
            .args(["--tools", ""])
            .args(["--allowedTools", "mcp__genshorts__*"])
            .args(["--setting-sources", ""])
            .arg("--disable-slash-commands")
            .arg("--no-chrome")
            .args(["--system-prompt", system_prompt()]);
        if let Some(model) = config.chosen_model() {
            cmd.args(["--model", model]);
        }
        if let Some(effort) = config.chosen_effort() {
            cmd.args(["--effort", effort]);
        }
        if let Some(conversation) = resume {
            cmd.args(["--resume", conversation]);
        }

        crate::secret::give(config.kind, config.token.as_ref(), &mut cmd);

        let mut process =
            ManagedProcess::spawn(&mut cmd).map_err(|e| format!("Could not launch {}: {e}", config.program.display()))?;
        let pipes = (process.child_mut().stdin.take(), process.child_mut().stdout.take());
        let (Some(stdin), Some(stdout)) = pipes else {
            return Err("Claude's input or output is not available.".into());
        };
        let process = Arc::new(Mutex::new(process));
        ctrl.runs(&process);
        Ok(Self {
            config: config.clone(),
            process,
            stdin: Arc::new(Mutex::new(stdin)),
            stdout: BufReader::new(stdout),
            resuming: resume.is_some(),
        })
    }

    fn failed(&self, detail: &str) -> String {
        format_failure(self.config.kind, detail, &locked(&self.process).last_words())
    }

    fn one_turn(&mut self, message: &str, ctrl: &TurnControl, on_event: &EventSink) -> Result<(), Trouble> {
        locked(&self.process).clear_stderr_tail();
        let interrupt = {
            let stdin = Arc::clone(&self.stdin);
            let request = json!({ "type": "control_request", "request_id": "stop", "request": { "subtype": "interrupt" } });
            move || drop(write_line(&stdin, &request))
        };
        ctrl.stops_with(Arc::new(interrupt.clone()));
        let sent = write_line(&self.stdin, &json!({ "type": "user", "message": { "role": "user", "content": message } }));
        if ctrl.is_stopping() {
            interrupt();
        }
        // One that couldn't start has said why, so what it printed is still read.
        let mut line = Vec::new();
        let mut heard = Heard::default();
        loop {
            line.clear();
            let read = self.stdout.read_until(b'\n', &mut line);
            if !matches!(read, Ok(n) if n > 0) {
                let mut process = locked(&self.process);
                let status = process.wait();
                drop(process);
                let detail = match (sent, read, status) {
                    (Err(e), ..) | (_, Err(e), _) => format!("lost the connection: {e}"),
                    (.., Some(status)) => format!("exited with {status}"),
                    _ => "closed the connection".into(),
                };
                return Err(self.trouble(&detail));
            }
            let Ok(event) = serde_json::from_slice::<Value>(&line) else { continue };
            let is_result = event["type"] == "result";
            let error_kind = event["subtype"].as_str().is_some_and(|s| s.starts_with("error"));
            if is_result && (event["is_error"] == true || error_kind) {
                return Err(self.result_trouble(&event));
            }
            // Not before: the answer to a conversation it can't find carries an id too.
            ctrl.set_conversation(event["session_id"].as_str().unwrap_or_default(), on_event);
            if is_result {
                self.resuming = false;
                return Ok(());
            }
            match event["type"].as_str() {
                Some("stream_event") => heard.stream_event(&event["event"], on_event),
                Some("assistant") => heard.assistant(&event, on_event),
                Some("user") => heard.tool_results(&event, on_event),
                Some("error") => {
                    let error = &event["error"];
                    let detail = error["message"].as_str().or(error.as_str()).unwrap_or("the connection failed");
                    return Err(Trouble::Failed(self.failed(detail)));
                }
                _ => {}
            }
        }
    }

    fn result_trouble(&self, result: &Value) -> Trouble {
        let errors = result["errors"].as_array().into_iter().flatten().filter_map(Value::as_str);
        let all = errors.collect::<Vec<_>>().join(" ");
        let detail = [&result["result"], &result["error"]].into_iter().find_map(|v| v.as_str().filter(|s| !s.is_empty()));
        let detail = detail.or((!all.is_empty()).then_some(all.as_str())).unwrap_or("the turn ended with an error");
        if result["startup_failure_reason"] == "resume_target_not_found" {
            return Trouble::ConversationGone(self.failed(detail));
        }
        self.trouble(detail)
    }

    fn trouble(&self, detail: &str) -> Trouble {
        let said = format!("{detail}\n{}", locked(&self.process).last_words());
        let gone = self.resuming && said.contains("No conversation found");
        let failure = self.failed(detail);
        if gone { Trouble::ConversationGone(failure) } else { Trouble::Failed(failure) }
    }
}

impl Connection for Claude {
    fn turn(&mut self, message: &str, ctrl: &TurnControl, on_event: &EventSink) -> Result<(), String> {
        let gone = match self.one_turn(message, ctrl, on_event) {
            Ok(()) => return Ok(()),
            Err(Trouble::Failed(why)) => return Err(why),
            Err(Trouble::ConversationGone(why)) => why,
        };
        if ctrl.is_stopping() {
            return Ok(());
        }
        // The message matters more than what was said before it: the video is as it was left.
        *self = Self::start_with(&self.config, None, ctrl).map_err(|_| gone)?;
        match self.one_turn(message, ctrl, on_event) {
            Err(Trouble::Failed(why) | Trouble::ConversationGone(why)) => Err(why),
            Ok(()) => Ok(()),
        }
    }

    fn is_alive(&self) -> bool {
        matches!(locked(&self.process).try_wait(), Ok(None))
    }
}

impl Drop for Claude {
    fn drop(&mut self) {
        locked(&self.process).terminate_and_wait(Duration::from_millis(250));
    }
}

/// What a turn has brought so far. The same things come twice: in pieces, then whole.
#[derive(Default)]
struct Heard {
    text: bool,
    thinking: bool,
    started: HashSet<String>,
    finished: HashSet<String>,
}

impl Heard {
    fn stream_event(&mut self, event: &Value, on_event: &EventSink) {
        if event["type"] != "content_block_delta" {
            return;
        }
        let delta = &event["delta"];
        let piece = |key: &str| delta[key].as_str().filter(|t| !t.is_empty()).map(str::to_string);
        match delta["type"].as_str() {
            Some("text_delta") => {
                if let Some(text) = piece("text") {
                    self.text = true;
                    on_event(AgentEvent::Text(text));
                }
            }
            Some("thinking_delta") => {
                if let Some(text) = piece("thinking") {
                    self.thinking = true;
                    on_event(AgentEvent::Thinking(text));
                }
            }
            _ => {}
        }
    }

    fn assistant(&mut self, event: &Value, on_event: &EventSink) {
        for block in event["message"]["content"].as_array().into_iter().flatten() {
            let whole = |key: &str| block[key].as_str().filter(|t| !t.is_empty()).map(str::to_string);
            match block["type"].as_str() {
                Some("text") if !self.text => whole("text").into_iter().for_each(|t| on_event(AgentEvent::Text(t))),
                Some("thinking") if !self.thinking => {
                    whole("thinking").into_iter().for_each(|t| on_event(AgentEvent::Thinking(t)));
                }
                Some("tool_use") => {
                    let (Some(id), Some(name)) = (whole("id"), whole("name")) else { continue };
                    if self.started.insert(id.clone()) {
                        on_event(AgentEvent::ToolStarted { id, name, arguments: arguments(&block["input"]) });
                    }
                }
                _ => {}
            }
        }
    }

    fn tool_results(&mut self, event: &Value, on_event: &EventSink) {
        for block in event["message"]["content"].as_array().into_iter().flatten() {
            let id = block["tool_use_id"].as_str().unwrap_or_default();
            if block["type"] == "tool_result" && !id.is_empty() && self.finished.insert(id.into()) {
                on_event(AgentEvent::ToolFinished { id: id.into(), ok: block["is_error"] != true });
            }
        }
    }
}

/// A tool's arguments as text.
pub(crate) fn arguments(input: &Value) -> String {
    if input.is_null() { String::new() } else { input.to_string() }
}
