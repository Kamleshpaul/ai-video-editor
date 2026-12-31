//! The app's end of the tool bridge: the socket that MCP proxies connect to.
use crate::bridge::{self, Listener, Stream};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

static DIR_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub enum ToolContent {
    Text(String),
    /// PNG or JPEG bytes.
    Image { mime: &'static str, data: Vec<u8> },
}

#[derive(Clone)]
pub struct ToolReply {
    pub content: Vec<ToolContent>,
    pub is_error: bool,
}

impl ToolReply {
    pub fn text(s: impl Into<String>) -> Self {
        Self { content: vec![ToolContent::Text(s.into())], is_error: false }
    }
    pub fn error(s: impl Into<String>) -> Self {
        Self { content: vec![ToolContent::Text(s.into())], is_error: true }
    }
}

/// Runs a tool. Called on a server thread; may block (the app hands edits to its UI thread and
/// waits). Names and argument schemas are in [`crate::tools`].
pub trait ToolHost: Send + Sync + 'static {
    fn call(&self, name: &str, arguments: Value) -> ToolReply;
}

/// Internal wire request sent from `mcp::run_stdio` to `ToolServer`.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct WireRequest {
    pub id: Value,
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
}

/// Internal wire reply sent from `ToolServer` to `mcp::run_stdio`.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct WireReply {
    pub id: Value,
    pub is_error: bool,
    pub content: Vec<WireContent>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum WireContent {
    Text { text: String },
    Image { mime: String, data: String },
}

/// Listens until dropped. The socket is in a fresh 0700 directory and removed on drop.
pub struct ToolServer {
    dir: PathBuf,
    path: PathBuf,
    stop: Arc<AtomicBool>,
    acceptor: Option<JoinHandle<()>>,
}

impl ToolServer {
    pub fn start(host: Arc<dyn ToolHost>) -> std::io::Result<Self> {
        let dir = create_private_dir()?;
        let path = dir.join("tool.sock");
        let listener = match Listener::bind(&path) {
            Ok(l) => l,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                return Err(e);
            }
        };

        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        let acceptor = std::thread::Builder::new()
            .name("genshorts-tool-server".into())
            .spawn(move || {
                while !stop_bg.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok(stream) => {
                            let (host, secret) = (Arc::clone(&host), listener.secret().to_string());
                            let _ = std::thread::Builder::new()
                                .name("genshorts-tool-call".into())
                                .spawn(move || {
                                    if bridge::admit(&secret, &stream) {
                                        handle_connection(stream, host);
                                    }
                                });
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(20));
                        }
                        Err(_) => {
                            if stop_bg.load(Ordering::Relaxed) {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(20));
                        }
                    }
                }
            })?;

        Ok(Self { dir, path, stop, acceptor: Some(acceptor) })
    }

    pub fn socket(&self) -> &Path {
        &self.path
    }
}

impl Drop for ToolServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Nudge accept loop if needed.
        let _ = bridge::connect(&self.path);
        if let Some(handle) = self.acceptor.take() {
            let _ = handle.join();
        }
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn create_private_dir() -> std::io::Result<PathBuf> {
    let pid = std::process::id();
    for _ in 0..16 {
        let n = DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("genshorts-mcp-{pid}-{n}"));
        match bridge::private_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "could not create private socket directory"))
}

fn handle_connection(stream: Stream, host: Arc<dyn ToolHost>) {
    // Allow generous time for long tool calls like transcribe.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(600)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));

    let Ok(read_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_stream);
    let mut writer = stream;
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

        let req: WireRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                let err_reply = WireReply {
                    id: Value::Null,
                    is_error: true,
                    content: vec![WireContent::Text { text: format!("invalid tool request: {e}") }],
                };
                if write_wire_reply(&mut writer, &err_reply).is_err() {
                    break;
                }
                continue;
            }
        };

        let reply = host.call(&req.name, req.arguments);
        let wire = WireReply {
            id: req.id,
            is_error: reply.is_error,
            content: reply
                .content
                .into_iter()
                .map(|c| match c {
                    ToolContent::Text(text) => WireContent::Text { text },
                    ToolContent::Image { mime, data } => {
                        WireContent::Image { mime: mime.to_string(), data: base64_encode(&data) }
                    }
                })
                .collect(),
        };

        if write_wire_reply(&mut writer, &wire).is_err() {
            break;
        }
    }
}

fn write_wire_reply(writer: &mut impl Write, reply: &WireReply) -> std::io::Result<()> {
    let mut buf = serde_json::to_vec(reply)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    buf.push(b'\n');
    writer.write_all(&buf)?;
    writer.flush()
}

/// Standard RFC 4648 base64 encoder (no line wraps).
pub(crate) fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let (chunks, rem) = input.as_chunks::<3>();
    for c in chunks {
        let n = (u32::from(c[0]) << 16) | (u32::from(c[1]) << 8) | u32::from(c[2]);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push(TABLE[(n & 0x3f) as usize] as char);
    }
    match rem {
        [a] => {
            let n = u32::from(*a) << 16;
            out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
            out.push('=');
            out.push('=');
        }
        [a, b] => {
            let n = (u32::from(*a) << 16) | (u32::from(*b) << 8);
            out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
            out.push('=');
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct EchoHost;

    impl ToolHost for EchoHost {
        fn call(&self, name: &str, arguments: Value) -> ToolReply {
            if name == "img" {
                ToolReply {
                    content: vec![ToolContent::Image { mime: "image/png", data: vec![0x89, b'P', b'N', b'G'] }],
                    is_error: false,
                }
            } else {
                ToolReply::text(format!("{name}:{arguments}"))
            }
        }
    }

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn socket_dir_is_private_and_removed_on_drop() {
        let server = ToolServer::start(Arc::new(EchoHost)).expect("start server");
        let sock = server.socket().to_path_buf();
        let dir = sock.parent().expect("socket has parent dir").to_path_buf();
        #[cfg(unix)]
        {
            let mode = std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&dir).expect("dir metadata").permissions());
            assert_eq!(mode & 0o777, 0o700);
        }
        assert!(sock.exists());

        drop(server);
        assert!(!sock.exists());
        assert!(!dir.exists());
    }
}
