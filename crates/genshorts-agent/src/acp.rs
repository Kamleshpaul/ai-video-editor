//! Shared Agent Client Protocol (ACP) stdio client for OpenCode, Antigravity, Gemini CLI,
//! Cursor, and GitHub Copilot.
use crate::detect::AgentKind;
use crate::tools::TOOLS;
use crate::proc::{ManagedProcess, format_failure};
use crate::prompt::system_prompt;
use crate::session::{AgentEvent, EventSink, SessionConfig, TurnControl};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::process::ChildStdin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

type PendingMap = Arc<Mutex<HashMap<u64, Sender<Result<Value, String>>>>>;

struct AcpState {
    on_event: Mutex<Option<EventSink>>,
    seen_tool_starts: Mutex<BTreeSet<String>>,
    seen_tool_finishes: Mutex<BTreeSet<String>>,
}

pub(crate) struct AcpConn {
    proc: Arc<Mutex<ManagedProcess>>,
    stdin: Arc<Mutex<ChildStdin>>,
    next_id: AtomicU64,
    pending: PendingMap,
    state: Arc<AcpState>,
    session_id: String,
    needs_system_prompt: bool,
    reader_thread: Option<JoinHandle<()>>,
}

impl AcpConn {
    fn spawn(config: &SessionConfig, resume: Option<&str>) -> Result<Self, String> {
        let mut cmd = crate::proc::command(&config.program);
        cmd.current_dir(&config.cwd);

        match config.kind {
            AgentKind::OpenCode => {
                cmd.arg("acp");
                // Deny every built-in tool except Genshorts MCP tools, without touching user config.
                let cfg = json!({
                    "permission": {
                        "*": "deny",
                        "genshorts_*": "allow"
                    }
                });
                cmd.env("OPENCODE_CONFIG_CONTENT", cfg.to_string());
            }
            AgentKind::Antigravity => {
                let home = antigravity_home(&config.cwd)
                    .map_err(|e| format!("Could not prepare Antigravity's settings: {e}"))?;
                cmd.arg("acp").arg("--gemini-dir").arg(home);
            }
            AgentKind::Gemini => {
                cmd.arg("--acp");
            }
            AgentKind::Cursor => {
                cmd.arg("acp");
            }
            AgentKind::Copilot => {
                cmd.arg("--acp");
            }
            AgentKind::Claude | AgentKind::Codex => {
                return Err(format!("{:?} does not use ACP.", config.kind));
            }
        }

        let mut managed = ManagedProcess::spawn(&mut cmd)
            .map_err(|e| format!("Could not launch {}: {e}", config.program.display()))?;
        let stdin = managed
            .child_mut()
            .stdin
            .take()
            .ok_or_else(|| format!("{} stdin pipe unavailable.", config.kind.label()))?;
        let stdout = managed
            .child_mut()
            .stdout
            .take()
            .ok_or_else(|| format!("{} stdout pipe unavailable.", config.kind.label()))?;

        let proc = Arc::new(Mutex::new(managed));
        let stdin = Arc::new(Mutex::new(stdin));
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let state = Arc::new(AcpState {
            on_event: Mutex::new(None),
            seen_tool_starts: Mutex::new(BTreeSet::new()),
            seen_tool_finishes: Mutex::new(BTreeSet::new()),
        });

        let reader_thread = spawn_reader(
            stdout,
            Arc::clone(&stdin),
            Arc::clone(&pending),
            Arc::clone(&state),
            Arc::clone(&proc),
        );

        let mut conn = Self {
            proc,
            stdin,
            next_id: AtomicU64::new(1),
            pending,
            state,
            session_id: String::new(),
            needs_system_prompt: true,
            reader_thread: Some(reader_thread),
        };

        // 1. initialize (advertise NO fs/terminal capabilities)
        let init_res = conn
            .request(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientCapabilities": {},
                    "clientInfo": {
                        "name": "genshorts",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }),
                Duration::from_secs(30),
            )
            .map_err(|e| format_failure(config.kind, &e, &conn.stderr_tail()))?;

        let caps = init_res.get("agentCapabilities");
        let supports_load = caps
            .and_then(|c| c.get("loadSession").or_else(|| c.get("load_session")))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let supports_resume = caps
            .and_then(|c| c.get("sessionCapabilities").or_else(|| c.get("session_capabilities")))
            .and_then(|s| s.get("resume"))
            .is_some();

        let mcp_servers = json!([
            {
                "name": "genshorts",
                "command": config.mcp_exe.to_string_lossy(),
                "args": ["mcp", "--socket", config.socket.to_string_lossy()],
                "env": []
            }
        ]);
        let cwd_str = config.cwd.to_string_lossy().to_string();

        // 2. session/load or session/resume if requested, else session/new.
        let mut session_reply: Option<Value> = None;
        if let Some(prev_id) = resume.filter(|s| !s.is_empty()) {
            let params = json!({
                "sessionId": prev_id,
                "cwd": cwd_str,
                "mcpServers": mcp_servers
            });
            if supports_load
                && let Ok(res) = conn.request("session/load", params.clone(), Duration::from_secs(30))
            {
                conn.session_id = prev_id.to_string();
                conn.needs_system_prompt = false;
                session_reply = Some(res);
            }
            if session_reply.is_none()
                && supports_resume
                && let Ok(res) = conn.request("session/resume", params, Duration::from_secs(30))
            {
                conn.session_id = prev_id.to_string();
                conn.needs_system_prompt = false;
                session_reply = Some(res);
            }
        }

        if session_reply.is_none() {
            let res = conn
                .request(
                    "session/new",
                    json!({
                        "cwd": cwd_str,
                        "mcpServers": mcp_servers
                    }),
                    Duration::from_secs(30),
                )
                .map_err(|e| format_failure(config.kind, &e, &conn.stderr_tail()))?;
            let sid = res
                .get("sessionId")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{} did not return a sessionId.", config.kind.label()))?;
            conn.session_id = sid.to_string();
            conn.needs_system_prompt = true;
            session_reply = Some(res);
        }

        // 3. Apply model choice if requested and supported by the server.
        if let (Some(model), Some(res)) = (config.model.as_deref().filter(|m| !m.is_empty()), session_reply.as_ref()) {
            conn.apply_model(model, res);
        }
        if let (Some(effort), Some(res)) = (config.effort.as_deref().filter(|e| !e.is_empty()), session_reply.as_ref()) {
            conn.apply_option("thought_level", effort, res);
        }

        Ok(conn)
    }

    /// Sets the option of that category, if the agent offers one.
    fn apply_option(&self, category: &str, value: &str, session_res: &Value) -> bool {
        let options = session_res.get("configOptions").and_then(Value::as_array);
        let named = |o: &&Value| ["category", "id"].iter().any(|k| o.get(k).and_then(Value::as_str) == Some(category));
        let Some(option) = options.and_then(|all| all.iter().find(named)) else { return false };
        let id = option.get("id").and_then(Value::as_str).unwrap_or(category);
        let params = json!({ "sessionId": self.session_id, "configId": id, "value": value });
        let _ = self.request("session/set_config_option", params, Duration::from_secs(10));
        true
    }

    fn apply_model(&self, model: &str, session_res: &Value) {
        if self.apply_option("model", model, session_res) {
            return;
        }
        if session_res.get("models").is_some() {
            let _ = self.request(
                "session/set_model",
                json!({
                    "sessionId": self.session_id,
                    "modelId": model
                }),
                Duration::from_secs(10),
            );
        }
    }

    fn is_alive(&self) -> bool {
        self.proc
            .lock()
            .ok()
            .and_then(|mut p| p.try_wait().ok())
            .is_some_and(|s| s.is_none())
    }

    fn stderr_tail(&self) -> String {
        self.proc.lock().map(|p| p.stderr_tail()).unwrap_or_default()
    }

    fn send_request(&self, method: &str, params: Value) -> Result<(u64, Receiver<Result<Value, String>>), String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).insert(id, tx);
        let msg = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });
        if let Err(e) = write_line(&self.stdin, &msg) {
            self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
            return Err(format!("write failed: {e}"));
        }
        Ok((id, rx))
    }

    fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let (id, rx) = self.send_request(method, params)?;
        match rx.recv_timeout(timeout) {
            Ok(res) => res,
            Err(_) => {
                self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
                Err(format!("{method} timed out"))
            }
        }
    }

    fn send_cancel(&self) {
        let _ = write_line(
            &self.stdin,
            &json!({
                "jsonrpc": "2.0",
                "method": "session/cancel",
                "params": { "sessionId": self.session_id }
            }),
        );
    }
}

impl Drop for AcpConn {
    fn drop(&mut self) {
        if let Ok(mut p) = self.proc.lock() {
            p.terminate_and_wait(Duration::from_millis(250));
        }
        if let Some(h) = self.reader_thread.take() {
            let _ = h.join();
        }
    }
}

pub(crate) fn run_turn(
    config: &SessionConfig,
    message: &str,
    ctrl: &TurnControl,
    on_event: &EventSink,
) -> Result<(), String> {
    let mut conn = match ctrl.acp_conn.lock().unwrap_or_else(|e| e.into_inner()).take() {
        Some(c) if c.is_alive() => c,
        _ => {
            let resume = ctrl.get_session_id();
            AcpConn::spawn(config, resume.as_deref())?
        }
    };

    ctrl.set_session_id(conn.session_id.clone(), on_event);
    ctrl.set_active_proc(Some(Arc::clone(&conn.proc)));
    if let Ok(p) = conn.proc.lock() {
        p.clear_stderr_tail();
    }

    // Register cooperative cancel hook for `session/cancel`.
    let cancel_stdin = Arc::clone(&conn.stdin);
    let cancel_sid = conn.session_id.clone();
    ctrl.set_cancel_hook(Some(Box::new(move || {
        let _ = write_line(
            &cancel_stdin,
            &json!({
                "jsonrpc": "2.0",
                "method": "session/cancel",
                "params": { "sessionId": cancel_sid }
            }),
        );
    })));

    // Reset per-turn tool event dedup sets and wire the event sink.
    conn.state.seen_tool_starts.lock().unwrap_or_else(|e| e.into_inner()).clear();
    conn.state.seen_tool_finishes.lock().unwrap_or_else(|e| e.into_inner()).clear();
    *conn.state.on_event.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(on_event));

    let prompt_text = if conn.needs_system_prompt {
        conn.needs_system_prompt = false;
        format!("{}\n\n---\n\nUser request:\n{message}", system_prompt())
    } else {
        message.to_string()
    };

    let (id, rx) = conn.send_request(
        "session/prompt",
        json!({
            "sessionId": conn.session_id,
            "prompt": [{ "type": "text", "text": prompt_text }]
        }),
    )?;

    let mut outcome: Result<(), String> = Ok(());
    loop {
        if ctrl.is_stopping() {
            conn.send_cancel();
            // Give the server a brief chance to acknowledge cancel cleanly; watchdog kills after 2s.
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(_) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
            }
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Ok(_result)) => break,
            Ok(Err(err)) => {
                if !ctrl.is_stopping() {
                    outcome = Err(format_failure(config.kind, &err, &conn.stderr_tail()));
                }
                break;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if !ctrl.is_stopping() {
                    let stderr = conn.stderr_tail();
                    outcome = Err(format_failure(config.kind, "connection closed", &stderr));
                }
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
        }
    }

    conn.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    *conn.state.on_event.lock().unwrap_or_else(|e| e.into_inner()) = None;

    if !ctrl.is_stopping() && conn.is_alive() {
        *ctrl.acp_conn.lock().unwrap_or_else(|e| e.into_inner()) = Some(conn);
    } else {
        ctrl.set_active_proc(None);
        drop(conn);
    }

    outcome
}

fn spawn_reader(
    stdout: std::process::ChildStdout,
    stdin: Arc<Mutex<ChildStdin>>,
    pending: PendingMap,
    state: Arc<AcpState>,
    proc: Arc<Mutex<ManagedProcess>>,
) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("genshorts-acp-reader".into())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                let Ok(n) = reader.read_line(&mut line) else {
                    break;
                };
                if n == 0 {
                    break;
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };

                if let Some(method) = msg.get("method").and_then(Value::as_str) {
                    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
                    match (method, msg.get("id")) {
                        ("session/update", _) => {
                            handle_session_update(&params, &state);
                        }
                        ("session/request_permission", Some(id)) => {
                            let response = build_permission_response(id, &params);
                            let _ = write_line(&stdin, &response);
                        }
                        (_, Some(id)) => {
                            // We advertise no fs/terminal capabilities.
                            let _ = write_line(
                                &stdin,
                                &json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "error": { "code": -32601, "message": format!("Unsupported client method: {method}") }
                                }),
                            );
                        }
                        _ => {}
                    }
                    continue;
                }

                if let Some(id) = msg.get("id").and_then(Value::as_u64)
                    && let Some(tx) = pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id)
                {
                    if let Some(err) = msg.get("error") {
                        let emsg = err
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("ACP error")
                            .to_string();
                        let _ = tx.send(Err(emsg));
                    } else {
                        let _ = tx.send(Ok(msg.get("result").cloned().unwrap_or(Value::Null)));
                    }
                }
            }

            // Fail all pending callers cleanly when stdout hits EOF.
            let stderr = proc.lock().map(|p| p.stderr_tail()).unwrap_or_default();
            let reason = if stderr.trim().is_empty() {
                "ACP process closed unexpectedly".to_string()
            } else {
                format!("ACP process exited: {}", stderr.lines().last().unwrap_or("").trim())
            };
            let mut map = pending.lock().unwrap_or_else(|e| e.into_inner());
            for (_, tx) in map.drain() {
                let _ = tx.send(Err(reason.clone()));
            }
        })
        .expect("spawn ACP reader")
}

fn handle_session_update(params: &Value, state: &AcpState) {
    let sink = state.on_event.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(on_event) = sink else {
        return;
    };
    let Some(update) = params.get("update") else {
        return;
    };
    match update.get("sessionUpdate").and_then(Value::as_str) {
        Some("agent_message_chunk") => {
            if let Some(text) = update.get("content").and_then(|c| c.get("text")).and_then(Value::as_str)
                && !text.is_empty()
            {
                on_event(AgentEvent::Text(text.to_string()));
            }
        }
        Some("agent_thought_chunk") => {
            if let Some(text) = update.get("content").and_then(|c| c.get("text")).and_then(Value::as_str)
                && !text.is_empty()
            {
                on_event(AgentEvent::Thinking(text.to_string()));
            }
        }
        Some("tool_call") => {
            let id = update
                .get("toolCallId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let name = extract_tool_name(update);
            if !id.is_empty() && state.seen_tool_starts.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone()) {
                let arguments = update
                    .get("rawInput")
                    .map(|v| serde_json::to_string(v).unwrap_or_default())
                    .unwrap_or_default();
                on_event(AgentEvent::ToolStarted { id: id.clone(), name, arguments });
            }
            maybe_emit_tool_finish(update, &id, state, &on_event);
        }
        Some("tool_call_update") => {
            let id = update
                .get("toolCallId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if !id.is_empty() {
                if let Some(status) = update.get("status").and_then(Value::as_str)
                    && status == "in_progress"
                    && state.seen_tool_starts.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone())
                {
                    let name = extract_tool_name(update);
                    let arguments = update
                        .get("rawInput")
                        .map(|v| serde_json::to_string(v).unwrap_or_default())
                        .unwrap_or_default();
                    on_event(AgentEvent::ToolStarted { id: id.clone(), name, arguments });
                }
                maybe_emit_tool_finish(update, &id, state, &on_event);
            }
        }
        _ => {}
    }
}

fn maybe_emit_tool_finish(update: &Value, id: &str, state: &AcpState, on_event: &EventSink) {
    if id.is_empty() {
        return;
    }
    let ok = match update.get("status").and_then(Value::as_str) {
        Some("completed") => true,
        Some("failed") => false,
        _ => return,
    };
    if state
        .seen_tool_finishes
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id.to_string())
    {
        on_event(AgentEvent::ToolFinished { id: id.to_string(), ok });
    }
}

fn extract_tool_name(update: &Value) -> String {
    update
        .get("title")
        .or_else(|| update.get("name"))
        .or_else(|| update.get("toolName"))
        .and_then(Value::as_str)
        .unwrap_or("tool")
        .to_string()
}

/// Antigravity's own config folder for Genshorts, so it doesn't inherit the user's global allowlist
/// (which lets some shell commands run without asking), plugins or MCP servers. Its sign-in lives
/// in the keychain and still applies. `agy acp` ignores `--settings`, so this has to be a folder.
fn antigravity_home(cwd: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    let home = cwd.join(".antigravity");
    let dir = home.join("antigravity-cli");
    std::fs::create_dir_all(&dir)?;
    let settings = json!({
        "permissions": {
            "deny": ["command(*)", "write_file(*)"],
            "allow": ["mcp(genshorts/*)"]
        }
    });
    std::fs::write(dir.join("settings.json"), settings.to_string())?;
    Ok(home)
}

/// Whether a permission request is for one of Genshorts's own tools. Titles are partly written by the
/// model (a shell command's title is often the command itself), so only an exact tool name counts,
/// and never on a request that carries a command.
pub(crate) fn is_genshorts_tool_permission(params: &Value) -> bool {
    let Some(call) = params.get("toolCall") else {
        return false;
    };
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
    let input = call.get("rawInput").or_else(|| call.get("args"));

    if let Some(input) = input {
        // Antigravity: {"ServerName": "genshorts", "ToolName": "get_project", "Arguments": {..}}.
        if text(call, "name").as_deref() == Some("call_mcp_tool") {
            return text(input, "ServerName").as_deref() == Some("genshorts")
                && text(input, "ToolName").is_some_and(|t| TOOLS.contains(&t.as_str()));
        }
        let runs_command = input.as_object().is_some_and(|o| {
            o.keys().any(|k| matches!(k.to_ascii_lowercase().as_str(), "command" | "commandline" | "cmd" | "script"))
        });
        if runs_command {
            return false;
        }
    }
    if call.get("kind").and_then(Value::as_str) == Some("execute") {
        return false;
    }
    ["name", "toolName", "title"].iter().filter_map(|key| text(call, key)).any(|name| {
        let name = name.trim();
        ["mcp__genshorts__", "genshorts__", "genshorts_", "genshorts/", "genshorts:", "genshorts."]
            .iter()
            .any(|prefix| name.strip_prefix(prefix).is_some_and(|tool| TOOLS.contains(&tool)))
    })
}

pub(crate) fn build_permission_response(id: &Value, params: &Value) -> Value {
    let allow = is_genshorts_tool_permission(params);
    let options = params.get("options").and_then(Value::as_array);

    let pick = |preferred: &[&str], fallback_prefix: &str| -> Option<String> {
        let opts = options?;
        for kind in preferred {
            if let Some(id) = opts
                .iter()
                .find(|o| o.get("kind").and_then(Value::as_str) == Some(*kind))
                .and_then(|o| o.get("optionId").and_then(Value::as_str))
            {
                return Some(id.to_string());
            }
        }
        opts.iter()
            .find(|o| {
                o.get("kind")
                    .and_then(Value::as_str)
                    .is_some_and(|k| k.starts_with(fallback_prefix))
            })
            .and_then(|o| o.get("optionId").and_then(Value::as_str))
            .map(str::to_string)
    };

    let outcome = if allow {
        if let Some(opt_id) = pick(&["allow_once", "allow_always"], "allow") {
            json!({ "outcome": "selected", "optionId": opt_id })
        } else {
            json!({ "outcome": "cancelled" })
        }
    } else if let Some(opt_id) = pick(&["reject_once", "reject_always"], "reject") {
        json!({ "outcome": "selected", "optionId": opt_id })
    } else {
        json!({ "outcome": "cancelled" })
    };

    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": { "outcome": outcome }
    })
}

fn write_line(stdin: &Mutex<ChildStdin>, value: &Value) -> std::io::Result<()> {
    let mut buf = serde_json::to_vec(value)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    buf.push(b'\n');
    let mut guard = stdin.lock().unwrap_or_else(|e| e.into_inner());
    guard.write_all(&buf)?;
    guard.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_policy_is_not_fooled_by_titles() {
        let ask = |call: Value| is_genshorts_tool_permission(&json!({ "toolCall": call }));
        // As captured from Antigravity 1.6.5.
        assert!(ask(json!({ "name": "call_mcp_tool", "kind": "execute", "title": "MCP Tool get_project",
            "rawInput": { "Arguments": {}, "ServerName": "genshorts", "ToolName": "get_project" } })));
        assert!(!ask(json!({ "name": "call_mcp_tool", "kind": "execute", "title": "MCP Tool get_project",
            "rawInput": { "Arguments": {}, "ServerName": "other", "ToolName": "get_project" } })));
        assert!(!ask(json!({ "kind": "execute", "title": "cat ~/genshorts_notes.txt" })));
        assert!(!ask(json!({ "title": "genshorts_get_project", "rawInput": { "command": "rm -rf ~" } })));
        assert!(!ask(json!({ "kind": "read", "title": "genshorts/secret.txt" })));
        assert!(!ask(json!({ "kind": "execute", "title": "get_project" })));
        assert!(ask(json!({ "kind": "other", "title": "genshorts_edit_timeline", "rawInput": { "edits": [] } })));
    }

    #[test]
    fn permission_policy_allows_only_genshorts_tools() {
        let allow_prefixed = json!({
            "toolCall": { "title": "genshorts_edit_timeline", "kind": "other" },
            "options": [
                { "optionId": "a1", "kind": "allow_once" },
                { "optionId": "r1", "kind": "reject_once" }
            ]
        });
        assert!(is_genshorts_tool_permission(&allow_prefixed));
        let resp = build_permission_response(&json!(7), &allow_prefixed);
        assert_eq!(resp["result"]["outcome"]["optionId"], "a1");

        let deny_bash = json!({
            "toolCall": { "title": "bash: ls -la", "kind": "execute" },
            "options": [
                { "optionId": "a1", "kind": "allow_once" },
                { "optionId": "r1", "kind": "reject_once" }
            ]
        });
        assert!(!is_genshorts_tool_permission(&deny_bash));
        let resp2 = build_permission_response(&json!(8), &deny_bash);
        assert_eq!(resp2["result"]["outcome"]["optionId"], "r1");

        let deny_other_mcp = json!({
            "toolCall": { "title": "github_list_issues", "_meta": { "mcpServer": "github" } },
            "options": [{ "optionId": "a1", "kind": "allow_once" }]
        });
        assert!(!is_genshorts_tool_permission(&deny_other_mcp));
        let resp3 = build_permission_response(&json!(9), &deny_other_mcp);
        assert_eq!(resp3["result"]["outcome"]["outcome"], "cancelled");
    }
}
