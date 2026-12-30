//! Codex CLI driver (`codex exec --json` / `codex exec resume --json`).
//!
//! Implemented from Codex CLI's documented JSONL output format; not installed on this machine,
//! so verified against a fake `codex` executable in tests.
use crate::proc::{ManagedProcess, format_failure};
use crate::prompt::system_prompt;
use crate::session::{AgentEvent, EventSink, SessionConfig, TurnControl};
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub(crate) fn run_turn(
    config: &SessionConfig,
    message: &str,
    ctrl: &TurnControl,
    on_event: &EventSink,
) -> Result<(), String> {
    let resume = ctrl.get_session_id();
    let mut cmd = Command::new(&config.program);
    cmd.current_dir(&config.cwd).arg("exec");

    if resume.is_some() {
        cmd.arg("resume");
    }

    let mcp_cmd = format!(
        "mcp_servers.t3video.command={}",
        toml_quote(&config.mcp_exe.to_string_lossy())
    );
    let mcp_args = format!(
        "mcp_servers.t3video.args=[{},{},{}]",
        toml_quote("mcp"),
        toml_quote("--socket"),
        toml_quote(&config.socket.to_string_lossy())
    );

    cmd.arg("--json")
        .args(["--sandbox", "read-only"])
        .arg("--skip-git-repo-check")
        .args(["-c", &mcp_cmd])
        .args(["-c", &mcp_args]);

    if let Some(model) = config.model.as_deref().filter(|m| !m.is_empty()) {
        cmd.args(["-m", model]);
    }
    if let Some(effort) = config.effort.as_deref().filter(|e| !e.is_empty()) {
        cmd.args(["-c", &format!("model_reasoning_effort={}", toml_quote(effort))]);
    }
    if let Some(sid) = resume.as_deref().filter(|s| !s.is_empty()) {
        cmd.arg(sid);
    }
    // Read the prompt from stdin so long prompts never hit argv limits or show in `ps`.
    cmd.arg("-");

    let mut managed = ManagedProcess::spawn(&mut cmd)
        .map_err(|e| format!("Could not launch {}: {e}", config.program.display()))?;
    let mut stdin = managed
        .child_mut()
        .stdin
        .take()
        .ok_or_else(|| "Codex stdin pipe unavailable.".to_string())?;
    let stdout = managed
        .child_mut()
        .stdout
        .take()
        .ok_or_else(|| "Codex stdout pipe unavailable.".to_string())?;

    let proc = Arc::new(Mutex::new(managed));
    ctrl.set_active_proc(Some(Arc::clone(&proc)));

    let prompt_text = if resume.is_none() {
        format!("{}\n\n---\n\nUser request:\n{message}", system_prompt())
    } else {
        message.to_string()
    };

    if let Err(e) = stdin.write_all(prompt_text.as_bytes()).and_then(|()| stdin.flush()) {
        let stderr = proc.lock().map(|p| p.stderr_tail()).unwrap_or_default();
        ctrl.set_active_proc(None);
        return Err(format_failure(config.kind, &format!("failed to send prompt: {e}"), &stderr));
    }
    drop(stdin);

    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let mut seen_tool_starts = BTreeSet::new();
    let mut seen_tool_finishes = BTreeSet::new();
    let mut saw_turn_done = false;
    let mut outcome: Result<(), String> = Ok(());

    loop {
        if ctrl.is_stopping() {
            break;
        }
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Err(e) => {
                if !ctrl.is_stopping() {
                    let stderr = proc.lock().map(|p| p.stderr_tail()).unwrap_or_default();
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
                match val.get("type").and_then(Value::as_str) {
                    Some("thread.started") => {
                        if let Some(tid) = val.get("thread_id").and_then(Value::as_str)
                            && !tid.is_empty()
                        {
                            ctrl.set_session_id(tid.to_string(), on_event);
                        }
                    }
                    Some("item.started") => {
                        if let Some(item) = val.get("item") {
                            handle_item_started(item, on_event, &mut seen_tool_starts);
                        }
                    }
                    Some("item.completed") => {
                        if let Some(item) = val.get("item") {
                            handle_item_completed(
                                item,
                                on_event,
                                &mut seen_tool_starts,
                                &mut seen_tool_finishes,
                            );
                        }
                    }
                    Some("turn.completed") => {
                        saw_turn_done = true;
                    }
                    Some("turn.failed") => {
                        saw_turn_done = true;
                        let detail = val
                            .get("error")
                            .and_then(|e| e.get("message").and_then(Value::as_str).or_else(|| e.as_str()))
                            .unwrap_or("turn failed");
                        let stderr = proc.lock().map(|p| p.stderr_tail()).unwrap_or_default();
                        outcome = Err(format_failure(config.kind, detail, &stderr));
                    }
                    Some("error") => {
                        let detail = val
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("codex error");
                        let stderr = proc.lock().map(|p| p.stderr_tail()).unwrap_or_default();
                        outcome = Err(format_failure(config.kind, detail, &stderr));
                    }
                    _ => {}
                }
            }
        }
    }

    if ctrl.is_stopping() {
        if let Ok(mut p) = proc.lock() {
            p.terminate_and_wait(Duration::from_millis(500));
        }
    } else if let Ok(mut p) = proc.lock() {
        let status = p.wait().ok();
        if outcome.is_ok()
            && !saw_turn_done
            && let Some(s) = status
            && !s.success()
        {
            outcome = Err(format_failure(
                config.kind,
                &format!("exited with {s}"),
                &p.stderr_tail(),
            ));
        }
    }
    ctrl.set_active_proc(None);

    outcome
}

fn handle_item_started(item: &Value, on_event: &EventSink, seen_tool_starts: &mut BTreeSet<String>) {
    if item.get("type").and_then(Value::as_str) == Some("mcp_tool_call") {
        let id = item.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        if !id.is_empty() && seen_tool_starts.insert(id.clone()) {
            let name = item.get("tool").and_then(Value::as_str).unwrap_or("tool").to_string();
            let arguments = item
                .get("arguments")
                .map(|v| serde_json::to_string(v).unwrap_or_default())
                .unwrap_or_default();
            on_event(AgentEvent::ToolStarted { id, name, arguments });
        }
    }
}

fn handle_item_completed(
    item: &Value,
    on_event: &EventSink,
    seen_tool_starts: &mut BTreeSet<String>,
    seen_tool_finishes: &mut BTreeSet<String>,
) {
    match item.get("type").and_then(Value::as_str) {
        Some("agent_message") => {
            if let Some(text) = item.get("text").and_then(Value::as_str)
                && !text.is_empty()
            {
                on_event(AgentEvent::Text(text.to_string()));
            }
        }
        Some("reasoning") => {
            if let Some(text) = item.get("text").and_then(Value::as_str)
                && !text.is_empty()
            {
                on_event(AgentEvent::Thinking(text.to_string()));
            }
        }
        Some("mcp_tool_call") => {
            handle_item_started(item, on_event, seen_tool_starts);
            let id = item.get("id").and_then(Value::as_str).unwrap_or("").to_string();
            if !id.is_empty() && seen_tool_finishes.insert(id.clone()) {
                let ok = item.get("status").and_then(Value::as_str) != Some("failed")
                    && item.get("error").is_none_or(Value::is_null);
                on_event(AgentEvent::ToolFinished { id, ok });
            }
        }
        _ => {}
    }
}

fn toml_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
