//! Claude Code driver (`claude -p --input-format stream-json --output-format stream-json`).
use crate::proc::{ManagedProcess, format_failure};
use crate::prompt::system_prompt;
use crate::session::{AgentEvent, EventSink, SessionConfig, TurnControl};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, ChildStdout};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub(crate) struct ClaudeConn {
    proc: Arc<Mutex<ManagedProcess>>,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl ClaudeConn {
    fn spawn(config: &SessionConfig, resume: Option<&str>) -> Result<Self, String> {
        let mcp_config = json!({
            "mcpServers": {
                "genshorts": {
                    "type": "stdio",
                    "command": config.mcp_exe.to_string_lossy(),
                    "args": ["mcp", "--socket", config.socket.to_string_lossy()],
                }
            }
        });

        let mut cmd = crate::proc::command(&config.program);
        cmd.current_dir(&config.cwd)
            .arg("-p")
            .args(["--input-format", "stream-json"])
            .args(["--output-format", "stream-json"])
            .arg("--verbose")
            .arg("--include-partial-messages")
            .arg("--strict-mcp-config")
            .args(["--mcp-config", &mcp_config.to_string()])
            .args(["--tools", ""])
            .args(["--allowedTools", "mcp__genshorts__*"])
            .args(["--setting-sources", ""])
            .arg("--disable-slash-commands")
            .arg("--no-chrome")
            .args(["--system-prompt", system_prompt()]);

        if let Some(model) = config.model.as_deref().filter(|m| !m.is_empty()) {
            cmd.args(["--model", model]);
        }
        if let Some(effort) = config.effort.as_deref().filter(|e| !e.is_empty()) {
            cmd.args(["--effort", effort]);
        }
        if let Some(session_id) = resume.filter(|s| !s.is_empty()) {
            cmd.args(["--resume", session_id]);
        }

        let mut managed = ManagedProcess::spawn(&mut cmd)
            .map_err(|e| format!("Could not launch {}: {e}", config.program.display()))?;
        let stdin = managed
            .child_mut()
            .stdin
            .take()
            .ok_or_else(|| "Claude stdin pipe unavailable.".to_string())?;
        let stdout = managed
            .child_mut()
            .stdout
            .take()
            .ok_or_else(|| "Claude stdout pipe unavailable.".to_string())?;

        Ok(Self {
            proc: Arc::new(Mutex::new(managed)),
            stdin,
            stdout: BufReader::new(stdout),
        })
    }

    fn is_alive(&self) -> bool {
        self.proc
            .lock()
            .ok()
            .and_then(|mut p| p.try_wait().ok())
            .is_some_and(|s| s.is_none())
    }
}

impl Drop for ClaudeConn {
    fn drop(&mut self) {
        if let Ok(mut p) = self.proc.lock() {
            p.terminate_and_wait(Duration::from_millis(250));
        }
    }
}

pub(crate) fn run_turn(
    config: &SessionConfig,
    message: &str,
    ctrl: &TurnControl,
    on_event: &EventSink,
) -> Result<(), String> {
    let mut conn = match ctrl.claude_conn.lock().unwrap_or_else(|e| e.into_inner()).take() {
        Some(c) if c.is_alive() => c,
        _ => {
            let resume = ctrl.get_session_id();
            ClaudeConn::spawn(config, resume.as_deref())?
        }
    };

    ctrl.set_active_proc(Some(Arc::clone(&conn.proc)));
    if let Ok(p) = conn.proc.lock() {
        p.clear_stderr_tail();
    }

    let payload = json!({
        "type": "user",
        "message": { "role": "user", "content": message }
    });
    let mut line_out = serde_json::to_vec(&payload).map_err(|e| format!("encode error: {e}"))?;
    line_out.push(b'\n');

    if let Err(e) = conn.stdin.write_all(&line_out).and_then(|()| conn.stdin.flush()) {
        let stderr = conn.proc.lock().map(|p| p.stderr_tail()).unwrap_or_default();
        return Err(format_failure(config.kind, &format!("failed to send message: {e}"), &stderr));
    }

    let mut line = String::new();
    let mut saw_stream_text = false;
    let mut saw_stream_thinking = false;
    let mut seen_tool_starts = BTreeSet::new();
    let mut seen_tool_finishes = BTreeSet::new();
    let mut keep_alive = false;
    let mut outcome: Result<(), String> = Ok(());

    loop {
        if ctrl.is_stopping() {
            break;
        }
        line.clear();
        match conn.stdout.read_line(&mut line) {
            Ok(0) => {
                if !ctrl.is_stopping() {
                    let (detail, stderr) = conn
                        .proc
                        .lock()
                        .map(|mut p| {
                            let status = p.wait().ok();
                            let detail = status
                                .map(|s| format!("exited with {s}"))
                                .unwrap_or_else(|| "closed stdout unexpectedly".into());
                            (detail, p.stderr_tail())
                        })
                        .unwrap_or_else(|_| ("closed stdout unexpectedly".into(), String::new()));
                    outcome = Err(format_failure(config.kind, &detail, &stderr));
                }
                break;
            }
            Err(e) => {
                if !ctrl.is_stopping() {
                    let stderr = conn.proc.lock().map(|p| p.stderr_tail()).unwrap_or_default();
                    outcome = Err(format_failure(config.kind, &e.to_string(), &stderr));
                }
                break;
            }
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                if let Some(sid) = val.get("session_id").and_then(Value::as_str)
                    && !sid.is_empty()
                {
                    ctrl.set_session_id(sid.to_string(), on_event);
                }

                match val.get("type").and_then(Value::as_str) {
                    Some("stream_event") => {
                        handle_stream_event(
                            &val,
                            on_event,
                            &mut saw_stream_text,
                            &mut saw_stream_thinking,
                        );
                    }
                    Some("assistant") => {
                        handle_assistant_event(
                            &val,
                            on_event,
                            saw_stream_text,
                            saw_stream_thinking,
                            &mut seen_tool_starts,
                        );
                    }
                    Some("user") => {
                        handle_user_event(&val, on_event, &mut seen_tool_finishes);
                    }
                    Some("result") => {
                        let is_error = val.get("is_error").and_then(Value::as_bool).unwrap_or(false)
                            || val
                                .get("subtype")
                                .and_then(Value::as_str)
                                .is_some_and(|s| s.starts_with("error"));
                        if is_error {
                            let detail = val
                                .get("result")
                                .and_then(Value::as_str)
                                .or_else(|| val.get("error").and_then(Value::as_str))
                                .unwrap_or("turn returned an error");
                            let stderr = conn.proc.lock().map(|p| p.stderr_tail()).unwrap_or_default();
                            outcome = Err(format_failure(config.kind, detail, &stderr));
                        }
                        keep_alive = !ctrl.is_stopping() && conn.is_alive();
                        break;
                    }
                    Some("error") => {
                        let detail = val
                            .get("error")
                            .and_then(|e| e.get("message").and_then(Value::as_str).or_else(|| e.as_str()))
                            .unwrap_or("stream error");
                        let stderr = conn.proc.lock().map(|p| p.stderr_tail()).unwrap_or_default();
                        outcome = Err(format_failure(config.kind, detail, &stderr));
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    if keep_alive {
        *ctrl.claude_conn.lock().unwrap_or_else(|e| e.into_inner()) = Some(conn);
    } else {
        ctrl.set_active_proc(None);
        drop(conn);
    }

    outcome
}

fn handle_stream_event(
    val: &Value,
    on_event: &EventSink,
    saw_stream_text: &mut bool,
    saw_stream_thinking: &mut bool,
) {
    let Some(event) = val.get("event") else {
        return;
    };
    if event.get("type").and_then(Value::as_str) != Some("content_block_delta") {
        return;
    }
    let Some(delta) = event.get("delta") else {
        return;
    };
    match delta.get("type").and_then(Value::as_str) {
        Some("text_delta") => {
            if let Some(text) = delta.get("text").and_then(Value::as_str)
                && !text.is_empty()
            {
                *saw_stream_text = true;
                on_event(AgentEvent::Text(text.to_string()));
            }
        }
        Some("thinking_delta") => {
            if let Some(text) = delta.get("thinking").and_then(Value::as_str)
                && !text.is_empty()
            {
                *saw_stream_thinking = true;
                on_event(AgentEvent::Thinking(text.to_string()));
            }
        }
        _ => {}
    }
}

fn handle_assistant_event(
    val: &Value,
    on_event: &EventSink,
    saw_stream_text: bool,
    saw_stream_thinking: bool,
    seen_tool_starts: &mut BTreeSet<String>,
) {
    let Some(content) = val
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
    else {
        return;
    };
    for block in content {
        match block.get("type").and_then(Value::as_str) {
            Some("text") if !saw_stream_text => {
                if let Some(text) = block.get("text").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    on_event(AgentEvent::Text(text.to_string()));
                }
            }
            Some("thinking") if !saw_stream_thinking => {
                if let Some(text) = block.get("thinking").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    on_event(AgentEvent::Thinking(text.to_string()));
                }
            }
            Some("tool_use") => {
                let id = block.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                let name = block.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                if !id.is_empty() && seen_tool_starts.insert(id.clone()) {
                    let arguments = block
                        .get("input")
                        .map(|v| serde_json::to_string(v).unwrap_or_default())
                        .unwrap_or_default();
                    on_event(AgentEvent::ToolStarted { id, name, arguments });
                }
            }
            _ => {}
        }
    }
}

fn handle_user_event(val: &Value, on_event: &EventSink, seen_tool_finishes: &mut BTreeSet<String>) {
    let Some(content) = val
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
    else {
        return;
    };
    for block in content {
        if block.get("type").and_then(Value::as_str) == Some("tool_result") {
            let id = block
                .get("tool_use_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if !id.is_empty() && seen_tool_finishes.insert(id.clone()) {
                let is_error = block.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                on_event(AgentEvent::ToolFinished { id, ok: !is_error });
            }
        }
    }
}
