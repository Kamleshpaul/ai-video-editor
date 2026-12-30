//! Live end-to-end smoke test for installed, signed-in agents.
//!
//! This binary doubles as the MCP proxy when invoked as `<exe> mcp --socket <path>`, so it can
//! be run directly without building the full `ai-video-editor` app:
//!
//!   cargo run -p ai-video-agent --example live -- claude
//!   cargo run -p ai-video-agent --example live -- opencode
//!   cargo run -p ai-video-agent --example live -- agy
use ai_video_agent::{AgentEvent, AgentKind, Session, SessionConfig, ToolHost, ToolReply, ToolServer, detect, mcp};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct MockHost {
    calls: Mutex<Vec<String>>,
}

impl ToolHost for MockHost {
    fn call(&self, name: &str, arguments: Value) -> ToolReply {
        self.calls
            .lock()
            .unwrap()
            .push(format!("{name}({arguments})"));
        match name {
            "get_project" => ToolReply::text(
                json!({
                    "name": "Morning Espresso",
                    "canvas": { "width": 1080, "height": 1920, "fps": 30 },
                    "assets": [
                        { "id": "a1", "name": "espresso.mp4", "kind": "video", "duration": 14.2 }
                    ],
                    "tracks": [
                        {
                            "id": "v1",
                            "kind": "video",
                            "clips": [
                                { "id": "c1", "asset": "a1", "start": 0, "duration": 426, "start_s": 0.0, "end_s": 14.2 }
                            ]
                        }
                    ],
                    "style": { "name": "Clean", "caption": { "font": "Helvetica Neue", "y": 0.72 } },
                    "references": []
                })
                .to_string(),
            ),
            "list_styles" => ToolReply::text(json!(["Clean", "Bold", "Minimal"]).to_string()),
            _ => ToolReply::text(format!("ok from mock host for {name}")),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // Dual role: act as `ai-video-editor mcp --socket <path>` when spawned by the agent.
    if args.get(1).map(String::as_str) == Some("mcp") {
        let pos = args.iter().position(|a| a == "--socket").expect("missing --socket");
        let socket = PathBuf::from(args.get(pos + 1).expect("missing socket path"));
        mcp::run_stdio(&socket).expect("mcp stdio failed");
        return;
    }

    let filter = args.get(1).map(|s| s.to_ascii_lowercase());
    let agents = detect();
    println!("Detected agents:");
    for a in &agents {
        println!(
            "  - {:14} installed={} version={:?} models={}",
            format!("{:?}", a.kind),
            a.path.is_some(),
            a.version,
            a.models.len()
        );
    }

    let target_kind = match filter.as_deref() {
        Some("claude") | None => AgentKind::Claude,
        Some("opencode") => AgentKind::OpenCode,
        Some("agy") | Some("antigravity") => AgentKind::Antigravity,
        Some(other) => panic!("unsupported live target: {other}"),
    };

    let info = agents
        .into_iter()
        .find(|a| a.kind == target_kind)
        .expect("agent missing from detect()");
    let Some(program) = info.path else {
        eprintln!("{:?} is not installed.", target_kind);
        std::process::exit(1);
    };

    let model = args.get(2).cloned().or_else(|| match target_kind {
        AgentKind::Claude => Some("haiku".to_string()),
        _ => info.models.first().map(|m| m.id.clone()),
    });

    let host = Arc::new(MockHost { calls: Mutex::new(Vec::new()) });
    let server = ToolServer::start(host.clone()).expect("start ToolServer");
    let cwd = std::env::temp_dir().join(format!("aivideo-live-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&cwd);

    let done = Arc::new(Mutex::new(None::<Result<(), String>>));
    let done_cb = Arc::clone(&done);
    let on_event = Arc::new(move |ev: AgentEvent| match ev {
        AgentEvent::Started { session_id } => eprintln!("[event] started: {session_id}"),
        AgentEvent::Text(t) => {
            print!("{t}");
            let _ = std::io::Write::flush(&mut std::io::stdout());
        }
        AgentEvent::Thinking(_) => {}
        AgentEvent::ToolStarted { id, name, arguments } => {
            eprintln!("\n[event] tool_started: {id} {name} {arguments}");
        }
        AgentEvent::ToolFinished { id, ok } => {
            eprintln!("[event] tool_finished: {id} ok={ok}");
        }
        AgentEvent::Finished => {
            eprintln!("\n[event] finished");
            *done_cb.lock().unwrap() = Some(Ok(()));
        }
        AgentEvent::Failed(msg) => {
            eprintln!("\n[event] failed: {msg}");
            *done_cb.lock().unwrap() = Some(Err(msg));
        }
    });

    let cfg = SessionConfig {
        kind: target_kind,
        program,
        model,
        effort: std::env::args().nth(3),
        cwd: cwd.clone(),
        mcp_exe: std::env::current_exe().expect("current_exe"),
        socket: server.socket().to_path_buf(),
        resume: None,
    };

    println!("\nRunning live prompt with {:?}...", target_kind);
    let session = Session::new(cfg, on_event);
    session
        .send("Call get_project and reply in one short sentence with the project name and duration in seconds.")
        .expect("send failed");

    let deadline = Instant::now() + Duration::from_secs(90);
    while Instant::now() < deadline {
        if done.lock().unwrap().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    drop(session);
    let _ = std::fs::remove_dir_all(&cwd);

    let calls = host.calls.lock().unwrap().clone();
    println!("Tool calls received by MockHost: {calls:?}");
    match done.lock().unwrap().clone() {
        Some(Ok(())) => {
            assert!(
                calls.iter().any(|c| c.starts_with("get_project(")),
                "expected agent to call get_project"
            );
            println!("LIVE TEST PASSED for {:?}", target_kind);
        }
        Some(Err(e)) => {
            eprintln!("LIVE TEST FAILED for {:?}: {e}", target_kind);
            std::process::exit(1);
        }
        None => {
            eprintln!("LIVE TEST TIMED OUT for {:?}", target_kind);
            std::process::exit(1);
        }
    }
}
