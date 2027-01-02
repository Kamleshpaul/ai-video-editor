//! `genshorts mcp --socket <path>`: a Model Context Protocol stdio server that forwards tool calls.
use crate::server::{WireContent, WireReply, WireRequest};
use crate::session::Desk;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

const SUPPORTED_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const DEFAULT_VERSION: &str = "2025-03-26";
/// Writing captions for a long recording takes a while. The agents are told to wait as long.
pub(crate) const CALL_TIMEOUT: Duration = Duration::from_secs(65 * 60);

/// *Blocking* until stdin closes.
pub fn run_stdio(socket: &Path, desk: Desk) -> std::io::Result<()> {
    let stdin = std::io::stdin();
    let stdout = Arc::new(Mutex::new(std::io::stdout()));
    run_with_io(BufReader::new(stdin.lock()), stdout, socket, desk)
}

pub(crate) fn run_with_io<R: BufRead, W: Write + Send + 'static>(
    mut reader: R,
    writer: Arc<Mutex<W>>,
    socket: &Path,
    desk: Desk,
) -> std::io::Result<()> {
    let mut line = String::new();
    let mut workers: Vec<JoinHandle<()>> = Vec::new();

    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let _ = write_json(
                    &writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": Value::Null,
                        "error": { "code": -32700, "message": format!("Parse error: {e}") }
                    }),
                );
                continue;
            }
        };

        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            continue;
        };
        // Notifications have no id; never reply to them.
        let Some(id) = msg.get("id").cloned() else {
            continue;
        };
        let params = msg.get("params").cloned().unwrap_or(Value::Object(Default::default()));

        match method {
            "initialize" => {
                let client_ver = params.get("protocolVersion").and_then(Value::as_str);
                let negotiated = client_ver
                    .filter(|v| SUPPORTED_VERSIONS.contains(v))
                    .unwrap_or(DEFAULT_VERSION);
                write_json(
                    &writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": negotiated,
                            "capabilities": { "tools": {} },
                            "serverInfo": {
                                "name": "genshorts",
                                "version": env!("CARGO_PKG_VERSION")
                            }
                        }
                    }),
                )?;
            }
            "ping" => {
                write_json(&writer, &json!({ "jsonrpc": "2.0", "id": id, "result": {} }))?;
            }
            "tools/list" => {
                write_json(
                    &writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "tools": crate::tools::definitions_for(desk) }
                    }),
                )?;
            }
            "tools/call" => {
                let Some(name) = params.get("name").and_then(Value::as_str).map(str::to_string) else {
                    write_json(
                        &writer,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32602, "message": "tools/call requires string `name`" }
                        }),
                    )?;
                    continue;
                };
                let arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                let sock = socket.to_path_buf();
                let out = Arc::clone(&writer);
                // Reap finished threads so long sessions never accumulate handles.
                workers.retain(|h| !h.is_finished());
                if let Ok(handle) = std::thread::Builder::new()
                    .name("genshorts-mcp-call".into())
                    .spawn(move || {
                        let response = forward_tool_call(&sock, id, name, arguments);
                        let _ = write_json(&out, &response);
                    })
                {
                    workers.push(handle);
                }
            }
            _ => {
                write_json(
                    &writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32601, "message": format!("Method not found: {method}") }
                    }),
                )?;
            }
        }
    }

    for handle in workers {
        let _ = handle.join();
    }
    Ok(())
}

fn forward_tool_call(socket: &Path, id: Value, name: String, arguments: Value) -> Value {
    match call_socket(socket, &id, &name, arguments) {
        Ok(reply) => {
            let content: Vec<Value> = reply
                .content
                .into_iter()
                .map(|c| match c {
                    WireContent::Text { text } => json!({ "type": "text", "text": text }),
                    WireContent::Image { mime, data } => {
                        json!({ "type": "image", "data": data, "mimeType": mime })
                    }
                })
                .collect();
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": content,
                    "isError": reply.is_error
                }
            })
        }
        Err(reason) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{ "type": "text", "text": reason }],
                "isError": true
            }
        }),
    }
}

fn call_socket(socket: &Path, id: &Value, name: &str, arguments: Value) -> Result<WireReply, String> {
    let mut stream = crate::bridge::connect(socket)
        .map_err(|e| format!("Genshorts is not reachable (the app may have closed): {e}"))?;
    let _ = stream.set_read_timeout(Some(CALL_TIMEOUT));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));

    let req = WireRequest { id: id.clone(), name: name.to_string(), arguments };
    let mut payload = serde_json::to_vec(&req).map_err(|e| format!("Failed to encode tool call: {e}"))?;
    payload.push(b'\n');
    stream
        .write_all(&payload)
        .and_then(|()| stream.flush())
        .map_err(|e| format!("Tool connection closed before sending `{name}`: {e}"))?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .map_err(|e| format!("Timed out or lost connection waiting for `{name}`: {e}"))?;
    if n == 0 {
        return Err(format!("Genshorts closed the connection before answering `{name}`."));
    }
    serde_json::from_str::<WireReply>(line.trim())
        .map_err(|e| format!("Invalid reply from Genshorts for `{name}`: {e}"))
}

fn write_json<W: Write>(writer: &Mutex<W>, value: &Value) -> std::io::Result<()> {
    let mut buf = serde_json::to_vec(value)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    buf.push(b'\n');
    let mut guard = writer.lock().unwrap_or_else(|e| e.into_inner());
    guard.write_all(&buf)?;
    guard.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::{ToolContent, ToolHost, ToolReply, ToolServer};
    use std::io::Cursor;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TestHost {
        active: AtomicUsize,
        max_active: AtomicUsize,
    }

    impl ToolHost for TestHost {
        fn call(&self, name: &str, arguments: Value) -> ToolReply {
            let cur = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_active.fetch_max(cur, Ordering::SeqCst);
            let reply = match name {
                "slow" => {
                    std::thread::sleep(Duration::from_millis(500));
                    ToolReply::text("slow-done")
                }
                "image" => ToolReply {
                    content: vec![ToolContent::Image { mime: "image/png", data: b"PNG!".to_vec() }],
                    is_error: false,
                },
                "echo" => ToolReply::text(arguments["msg"].as_str().unwrap_or("none")),
                _ => ToolReply::error("unknown tool"),
            };
            self.active.fetch_sub(1, Ordering::SeqCst);
            reply
        }
    }

    #[derive(Clone)]
    struct SharedBuf(Arc<Mutex<Vec<u8>>>);
    impl Write for SharedBuf {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn mcp_handles_protocol_images_and_concurrent_calls() {
        let host = Arc::new(TestHost { active: AtomicUsize::new(0), max_active: AtomicUsize::new(0) });
        let server = ToolServer::start(host.clone()).expect("start server");

        let input = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"ping"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"slow","arguments":{}}}),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"echo","arguments":{"msg":"hi"}}}),
            json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"image","arguments":{}}}),
        ]
        .into_iter()
        .map(|v| format!("{v}\n"))
        .collect::<String>();

        let bytes = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::new(Mutex::new(SharedBuf(bytes.clone())));
        run_with_io(Cursor::new(input), writer, server.socket(), Desk::Editor).expect("run mcp");

        let text = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        let replies: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(replies.len(), 6, "notification must not emit a reply");

        let by_id = |id: i64| replies.iter().find(|r| r["id"].as_i64() == Some(id)).unwrap();
        assert_eq!(by_id(1)["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(by_id(2)["result"], json!({}));
        let listed: Vec<&str> = by_id(3)["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(listed, crate::tools::TOOLS);
        assert_eq!(by_id(4)["result"]["content"][0]["text"], "slow-done");
        assert_eq!(by_id(5)["result"]["content"][0]["text"], "hi");
        assert_eq!(by_id(6)["result"]["content"][0]["type"], "image");
        assert_eq!(by_id(6)["result"]["content"][0]["mimeType"], "image/png");
        assert_eq!(by_id(6)["result"]["content"][0]["data"], "UE5HIQ==");
        assert!(host.max_active.load(Ordering::SeqCst) >= 2, "calls should execute concurrently");
    }

    #[test]
    fn mcp_lists_library_tools_for_library_desk() {
        let host = Arc::new(TestHost { active: AtomicUsize::new(0), max_active: AtomicUsize::new(0) });
        let server = ToolServer::start(host).expect("start server");
        let input = format!("{}\n", json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}));
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::new(Mutex::new(SharedBuf(bytes.clone())));
        run_with_io(Cursor::new(input), writer, server.socket(), Desk::Library).expect("run mcp library");

        let text = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        let reply: Value = serde_json::from_str(text.trim()).unwrap();
        let listed: Vec<&str> = reply["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(listed, crate::tools::LIBRARY_TOOLS);
    }

    #[test]
    fn mcp_returns_tool_error_when_app_closed() {
        let host = Arc::new(TestHost { active: AtomicUsize::new(0), max_active: AtomicUsize::new(0) });
        let server = ToolServer::start(host).expect("start server");
        let sock = server.socket().to_path_buf();
        drop(server);

        let input = format!(
            "{}\n",
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_project","arguments":{}}})
        );
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::new(Mutex::new(SharedBuf(bytes.clone())));
        run_with_io(Cursor::new(input), writer, &sock, Desk::Editor).expect("run mcp against closed server");

        let text = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        let reply: Value = serde_json::from_str(text.trim()).unwrap();
        assert_eq!(reply["result"]["isError"], true);
        assert!(reply["result"]["content"][0]["text"].as_str().unwrap().contains("not reachable"));
    }
}
