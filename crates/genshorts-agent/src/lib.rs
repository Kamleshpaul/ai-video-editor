//! Coding agents as video editors: finds the agent CLIs the user already has signed in, runs a
//! conversation with one, and gives it tools that act on the open project.
//!
//! How a turn works: [`Session::send`] runs the agent; the agent is configured with one MCP
//! server, `genshorts mcp --socket <path>` ([`mcp::run_stdio`]), a thin stdio proxy to the app's
//! [`ToolServer`]; tool calls reach the app's [`ToolHost`], which edits the live timeline. The agent
//! gets no shell and no file access: only Genshorts's tools.
#![forbid(unsafe_code)]

mod acp;
mod bridge;
mod claude;
mod codex;
pub mod detect;
pub mod helper;
pub mod install;
pub mod mcp;
mod path;
mod proc;
pub mod prompt;
mod rpc;
mod secret;
pub mod server;
pub mod session;
mod sign_in;
pub mod tools;

pub use detect::{AgentEffort, AgentInfo, AgentKind, AgentModel, detect, detect_using, detect_with, look_at};
pub use secret::{Secret, TokenHelp};
pub use server::{ToolContent, ToolHost, ToolReply, ToolServer};
pub use session::{AgentEvent, Desk, Session, SessionConfig};
pub use sign_in::{NotSignedIn, sign_in, signed_in};
