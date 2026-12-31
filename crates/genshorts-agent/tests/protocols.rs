use genshorts_agent::{AgentEvent, AgentKind, Session, SessionConfig};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "genshorts-agent-test-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/usr/bin/env python3\n{body}")).unwrap();
    let mut perms = fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).unwrap();
    path
}

fn base_config(kind: AgentKind, program: PathBuf, cwd: &Path) -> SessionConfig {
    SessionConfig {
        kind,
        program,
        model: Some("test-model".into()),
        effort: Some("high".into()),
        cwd: cwd.to_path_buf(),
        mcp_exe: PathBuf::from("/usr/bin/true"),
        socket: cwd.join("dummy.sock"),
        resume: None,
    }
}

fn wait_until(events: &Arc<Mutex<Vec<AgentEvent>>>, pred: impl Fn(&[AgentEvent]) -> bool, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred(&events.lock().unwrap()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for event; got: {:?}", *events.lock().unwrap());
}

fn done_count(events: &[AgentEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, AgentEvent::Finished | AgentEvent::Failed(_)))
        .count()
}

#[test]
fn claude_streaming_tools_resume_and_failure() {
    let dir = TempDir::new("claude");
    let script = write_script(
        dir.path(),
        "fake-claude",
        r#"
import sys, json, time
args = sys.argv[1:]
resumed = args[args.index("--resume") + 1] if "--resume" in args else None
sid = resumed or "claude-sess-1"
print(json.dumps({"type":"system","subtype":"init","session_id":sid}), flush=True)
for line in sys.stdin:
    msg = json.loads(line)
    text = msg["message"]["content"]
    if text == "fail-auth":
        sys.stderr.write("Error: Invalid API key\n")
        sys.stderr.flush()
        print(json.dumps({"type":"result","subtype":"error_during_execution","is_error":True,"result":"Unauthorized","session_id":sid}), flush=True)
        continue
    if text == "fail-boom":
        sys.stderr.write("boom detail on stderr\n")
        sys.stderr.flush()
        print(json.dumps({"type":"result","subtype":"error_during_execution","is_error":True,"result":"model exploded","session_id":sid}), flush=True)
        continue
    if text == "hang":
        time.sleep(30)
        continue
    print(json.dumps({"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"plan..."}}}), flush=True)
    print(json.dumps({"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Hi "}}}), flush=True)
    print(json.dumps({"type":"assistant","message":{"content":[
        {"type":"text","text":"Hi there"},
        {"type":"tool_use","id":"tu1","name":"mcp__genshorts__get_project","input":{}}
    ]}}), flush=True)
    print(json.dumps({"type":"user","message":{"content":[
        {"type":"tool_result","tool_use_id":"tu1","is_error":False}
    ]}}), flush=True)
    assert args[args.index("--model") + 1] == "test-model" and args[args.index("--effort") + 1] == "high"
    tag = f"resumed={resumed}" if resumed else "fresh"
    print(json.dumps({"type":"stream_event","event":{"type":"content_block_delta","index":2,"delta":{"type":"text_delta","text":tag}}}), flush=True)
    print(json.dumps({"type":"result","subtype":"success","is_error":False,"result":"done","session_id":sid}), flush=True)
"#,
    );

    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = {
        let e = Arc::clone(&events);
        Arc::new(move |ev| e.lock().unwrap().push(ev))
    };
    let sess = Session::new(base_config(AgentKind::Claude, script.clone(), dir.path()), sink);
    sess.send("hello").unwrap();
    wait_until(&events, |ev| done_count(ev) == 1, Duration::from_secs(5));
    {
        let ev = events.lock().unwrap();
        assert!(ev.contains(&AgentEvent::Started { session_id: "claude-sess-1".into() }));
        assert!(ev.contains(&AgentEvent::Thinking("plan...".into())));
        assert!(ev.contains(&AgentEvent::Text("Hi ".into())));
        assert!(ev.contains(&AgentEvent::Text("fresh".into())));
        assert!(!ev.contains(&AgentEvent::Text("Hi there".into())), "should not duplicate text from assistant block");
        assert!(ev.contains(&AgentEvent::ToolStarted {
            id: "tu1".into(),
            name: "get_project".into(),
            arguments: "{}".into()
        }));
        assert!(ev.contains(&AgentEvent::ToolFinished { id: "tu1".into(), ok: true }));
        assert_eq!(ev.last(), Some(&AgentEvent::Finished));
    }

    // Auth failure produces friendly sign-in hint
    sess.send("fail-auth").unwrap();
    wait_until(&events, |ev| done_count(ev) == 2, Duration::from_secs(5));
    match events.lock().unwrap().last() {
        Some(AgentEvent::Failed(msg)) => assert!(msg.contains("not signed in"), "got: {msg}"),
        other => panic!("expected Failed, got {other:?}"),
    }

    // Non-auth failure includes detail and stderr tail
    sess.send("fail-boom").unwrap();
    wait_until(&events, |ev| done_count(ev) == 3, Duration::from_secs(5));
    match events.lock().unwrap().last() {
        Some(AgentEvent::Failed(msg)) => {
            assert!(msg.contains("model exploded"), "got: {msg}");
            assert!(msg.contains("boom detail on stderr"), "got: {msg}");
        }
        other => panic!("expected Failed, got {other:?}"),
    }

    // Stop interrupts a hung turn cleanly and emits Finished
    sess.send("hang").unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(sess.is_busy());
    sess.stop();
    wait_until(&events, |ev| done_count(ev) == 4, Duration::from_secs(5));
    assert!(!sess.is_busy());
    assert_eq!(events.lock().unwrap().last(), Some(&AgentEvent::Finished));

    // New Session with resume passes --resume
    let events2 = Arc::new(Mutex::new(Vec::new()));
    let sink2 = {
        let e = Arc::clone(&events2);
        Arc::new(move |ev| e.lock().unwrap().push(ev))
    };
    let mut cfg2 = base_config(AgentKind::Claude, script, dir.path());
    cfg2.resume = Some("claude-sess-1".into());
    let sess2 = Session::new(cfg2, sink2);
    sess2.send("follow up").unwrap();
    wait_until(&events2, |ev| done_count(ev) == 1, Duration::from_secs(5));
    assert!(events2.lock().unwrap().contains(&AgentEvent::Text("resumed=claude-sess-1".into())));
}

#[test]
fn acp_streaming_permissions_tools_stop_and_resume() {
    let dir = TempDir::new("acp");
    let log_path = dir.path().join("acp.log");
    let script = write_script(
        dir.path(),
        "fake-acp",
        &format!(
            r#"
import sys, json, time, threading, os
log_path = {:?}
write_lock = threading.Lock()
cancel_event = threading.Event()
def send(obj):
    with write_lock:
        sys.stdout.write(json.dumps(obj) + "\n")
        sys.stdout.flush()
def log(msg):
    with open(log_path, "a") as f:
        f.write(msg + "\n")

log("OPENCODE_CONFIG=" + os.environ.get("OPENCODE_CONFIG_CONTENT", ""))
pending_perms = {{}}
sid = "acp-sess-99"
selected_model = None
def handle_prompt(rid, text):
    cancel_event.clear()
    if text.endswith("fail"):
        send({{"jsonrpc":"2.0","id":rid,"error":{{"code":-32000,"message":"Authentication required"}}}})
        return
    if text.endswith("hang"):
        cancel_event.wait(timeout=30)
        send({{"jsonrpc":"2.0","id":rid,"result":{{"stopReason":"cancelled"}}}})
        return
    send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":sid,"update":{{"sessionUpdate":"agent_thought_chunk","content":{{"type":"text","text":"thinking"}}}}}}}})
    # Ask permission for a genshorts tool (must be allowed)
    ev1 = threading.Event()
    pending_perms[100] = ev1
    send({{"jsonrpc":"2.0","id":100,"method":"session/request_permission","params":{{"sessionId":sid,"toolCall":{{"title":"genshorts_get_project","kind":"other"}},"options":[{{"optionId":"allow1","kind":"allow_once"}},{{"optionId":"deny1","kind":"reject_once"}}]}}}} )
    ev1.wait(timeout=5)
    # Ask permission for bash (must be denied!)
    ev2 = threading.Event()
    pending_perms[101] = ev2
    send({{"jsonrpc":"2.0","id":101,"method":"session/request_permission","params":{{"sessionId":sid,"toolCall":{{"title":"bash","kind":"execute"}},"options":[{{"optionId":"allow2","kind":"allow_once"}},{{"optionId":"deny2","kind":"reject_once"}}]}}}} )
    ev2.wait(timeout=5)
    send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":sid,"update":{{"sessionUpdate":"tool_call","toolCallId":"tc1","title":"genshorts_get_project","rawInput":{{}}}}}}}})
    send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":sid,"update":{{"sessionUpdate":"tool_call_update","toolCallId":"tc1","status":"completed"}}}}}})
    send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":sid,"update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":f"model={{selected_model}}"}}}}}}}})
    send({{"jsonrpc":"2.0","id":rid,"result":{{"stopReason":"end_turn"}}}})

for line in sys.stdin:
    msg = json.loads(line)
    mid = msg.get("id")
    method = msg.get("method")
    if method is None and mid in pending_perms:
        log(f"PERM:{{mid}}:{{json.dumps(msg.get('result'))}}")
        pending_perms.pop(mid).set()
        continue
    if method == "initialize":
        log("CAPS=" + json.dumps(msg["params"].get("clientCapabilities")))
        send({{"jsonrpc":"2.0","id":mid,"result":{{"protocolVersion":1,"agentCapabilities":{{"loadSession":True}}}}}})
    elif method == "session/new":
        send({{"jsonrpc":"2.0","id":mid,"result":{{"sessionId":sid,"configOptions":[{{"id":"model","category":"model","type":"select","currentValue":"default","options":[{{"value":"test-model","name":"Test"}}]}}]}}}})
    elif method == "session/load":
        sid = msg["params"]["sessionId"]
        log("LOADED=" + sid)
        send({{"jsonrpc":"2.0","id":mid,"result":{{"configOptions":[{{"id":"model","category":"model","type":"select","currentValue":"default","options":[]}}]}}}})
    elif method == "session/set_config_option":
        selected_model = msg["params"]["value"]
        send({{"jsonrpc":"2.0","id":mid,"result":{{}}}})
    elif method == "session/prompt":
        txt = msg["params"]["prompt"][0]["text"]
        threading.Thread(target=handle_prompt, args=(mid, txt), daemon=True).start()
    elif method == "session/cancel":
        log("CANCELLED")
        cancel_event.set()
"#,
            log_path.to_string_lossy()
        ),
    );

    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = {
        let e = Arc::clone(&events);
        Arc::new(move |ev| e.lock().unwrap().push(ev))
    };
    let sess = Session::new(base_config(AgentKind::OpenCode, script.clone(), dir.path()), sink);
    sess.send("hello").unwrap();
    wait_until(&events, |ev| done_count(ev) == 1, Duration::from_secs(5));
    {
        let ev = events.lock().unwrap();
        assert!(ev.contains(&AgentEvent::Started { session_id: "acp-sess-99".into() }));
        assert!(ev.contains(&AgentEvent::Thinking("thinking".into())));
        assert!(ev.contains(&AgentEvent::ToolStarted {
            id: "tc1".into(),
            name: "get_project".into(),
            arguments: "{}".into()
        }));
        assert!(ev.contains(&AgentEvent::ToolFinished { id: "tc1".into(), ok: true }));
        assert!(ev.contains(&AgentEvent::Text("model=test-model".into())));
        assert_eq!(ev.last(), Some(&AgentEvent::Finished));
    }

    let log = fs::read_to_string(&log_path).unwrap();
    assert!(log.contains("CAPS={}"), "must advertise no fs/terminal capabilities: {log}");
    assert!(log.contains("OPENCODE_CONFIG="), "must pass OPENCODE_CONFIG_CONTENT: {log}");
    assert!(log.contains("\"allow1\""), "must allow genshorts tool: {log}");
    assert!(log.contains("\"deny2\""), "must deny bash tool: {log}");

    // Stop cancels cooperatively
    sess.send("hang").unwrap();
    std::thread::sleep(Duration::from_millis(100));
    sess.stop();
    wait_until(&events, |ev| done_count(ev) == 2, Duration::from_secs(5));
    assert_eq!(events.lock().unwrap().last(), Some(&AgentEvent::Finished));
    assert!(fs::read_to_string(&log_path).unwrap().contains("CANCELLED"));

    // Auth failure
    sess.send("fail").unwrap();
    wait_until(&events, |ev| done_count(ev) == 3, Duration::from_secs(5));
    match events.lock().unwrap().last() {
        Some(AgentEvent::Failed(msg)) => assert!(msg.contains("opencode auth login"), "got: {msg}"),
        other => panic!("expected Failed, got {other:?}"),
    }

    // Resume calls session/load
    let events2 = Arc::new(Mutex::new(Vec::new()));
    let sink2 = {
        let e = Arc::clone(&events2);
        Arc::new(move |ev| e.lock().unwrap().push(ev))
    };
    let mut cfg2 = base_config(AgentKind::OpenCode, script, dir.path());
    cfg2.resume = Some("acp-sess-99".into());
    let sess2 = Session::new(cfg2, sink2);
    sess2.send("next").unwrap();
    wait_until(&events2, |ev| done_count(ev) == 1, Duration::from_secs(5));
    assert!(fs::read_to_string(&log_path).unwrap().contains("LOADED=acp-sess-99"));
}

#[test]
fn codex_streaming_tools_resume_failure_and_stop() {
    let dir = TempDir::new("codex");
    let script = write_script(
        dir.path(),
        "fake-codex",
        r#"
import sys, json, time
args = sys.argv[1:]
prompt = sys.stdin.read()
assert "--json" in args
assert "--sandbox" in args and "read-only" in args
assert "--skip-git-repo-check" in args
is_resume = "resume" in args
tid = args[args.index("resume") + 1] if False else "codex-thread-7"
if is_resume:
    for a in args:
        if a.startswith("codex-thread-"):
            tid = a
if prompt.strip().endswith("fail"):
    sys.stderr.write("not logged in\n")
    sys.stderr.flush()
    print(json.dumps({"type":"turn.failed","error":{"message":"401 unauthorized"}}), flush=True)
    sys.exit(1)
if prompt.strip().endswith("hang"):
    print(json.dumps({"type":"thread.started","thread_id":tid}), flush=True)
    time.sleep(30)
    sys.exit(0)
print(json.dumps({"type":"thread.started","thread_id":tid}), flush=True)
print(json.dumps({"type":"item.started","item":{"id":"m1","type":"mcp_tool_call","tool":"get_project","arguments":{}}}), flush=True)
print(json.dumps({"type":"item.completed","item":{"id":"m1","type":"mcp_tool_call","tool":"get_project","arguments":{},"status":"completed"}}), flush=True)
print(json.dumps({"type":"item.completed","item":{"id":"a1","type":"agent_message","text":"resumed" if is_resume else "fresh"}}), flush=True)
print(json.dumps({"type":"turn.completed","usage":{}}), flush=True)
"#,
    );

    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = {
        let e = Arc::clone(&events);
        Arc::new(move |ev| e.lock().unwrap().push(ev))
    };
    let sess = Session::new(base_config(AgentKind::Codex, script.clone(), dir.path()), sink);
    sess.send("hello").unwrap();
    wait_until(&events, |ev| done_count(ev) == 1, Duration::from_secs(5));
    {
        let ev = events.lock().unwrap();
        assert!(ev.contains(&AgentEvent::Started { session_id: "codex-thread-7".into() }));
        assert!(ev.contains(&AgentEvent::ToolStarted {
            id: "m1".into(),
            name: "get_project".into(),
            arguments: "{}".into()
        }));
        assert!(ev.contains(&AgentEvent::ToolFinished { id: "m1".into(), ok: true }));
        assert!(ev.contains(&AgentEvent::Text("fresh".into())));
        assert_eq!(ev.last(), Some(&AgentEvent::Finished));
    }

    // Resume passes previous thread id
    sess.send("again").unwrap();
    wait_until(&events, |ev| done_count(ev) == 2, Duration::from_secs(5));
    assert!(events.lock().unwrap().contains(&AgentEvent::Text("resumed".into())));

    // Failure gives friendly login hint
    sess.send("fail").unwrap();
    wait_until(&events, |ev| done_count(ev) == 3, Duration::from_secs(5));
    match events.lock().unwrap().last() {
        Some(AgentEvent::Failed(msg)) => assert!(msg.contains("codex login"), "got: {msg}"),
        other => panic!("expected Failed, got {other:?}"),
    }

    // Stop kills hung turn and emits Finished
    sess.send("hang").unwrap();
    std::thread::sleep(Duration::from_millis(100));
    sess.stop();
    wait_until(&events, |ev| done_count(ev) == 4, Duration::from_secs(5));
    assert_eq!(events.lock().unwrap().last(), Some(&AgentEvent::Finished));
}
