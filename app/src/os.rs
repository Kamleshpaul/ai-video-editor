//! What differs between macOS and Windows: folders, words, and the system's own helpers.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const APP: &str = "AI Video Editor";

/// "Mac" or "PC".
pub const COMPUTER: &str = if cfg!(windows) { "PC" } else { "Mac" };
pub const TRASH: &str = if cfg!(windows) { "Recycle Bin" } else { "Trash" };
pub const SHOW_FILE: &str = if cfg!(windows) { "Show in Explorer" } else { "Show in Finder" };
/// How the main shortcut key is written before a letter.
const COMMAND: &str = if cfg!(windows) { "Ctrl+" } else { "⌘" };

pub fn shortcut(key: impl std::fmt::Display) -> String {
    format!("{COMMAND}{key}")
}

pub fn home() -> Option<PathBuf> {
    std::env::home_dir().filter(|h| !h.as_os_str().is_empty())
}

/// Where people keep videos: `~/Movies`, or `Videos` on Windows.
pub fn videos_dir() -> PathBuf {
    home().unwrap_or_else(|| PathBuf::from(".")).join(if cfg!(windows) { "Videos" } else { "Movies" })
}

/// Settings and working files: `~/Library/Application Support/AI Video Editor`, or
/// `AppData\Roaming\AI Video Editor`.
pub fn support_dir() -> PathBuf {
    let base = if cfg!(windows) { std::env::var_os("APPDATA").map(PathBuf::from) } else { home().map(|h| h.join("Library").join("Application Support")) };
    base.unwrap_or_else(|| PathBuf::from(".")).join(APP)
}

/// "~/Movies" rather than the whole way from the root.
pub fn short_path(path: &Path) -> String {
    match home().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(rest) => Path::new("~").join(rest).display().to_string(),
        None => path.display().to_string(),
    }
}

/// The whole path, with links followed. As people write it: Windows' own answer starts with
/// `\\?\`, which its media functions don't take.
pub fn full_path(path: &Path) -> std::io::Result<PathBuf> {
    let full = std::fs::canonicalize(path)?;
    Ok(full.to_str().and_then(plain).map_or_else(|| full.clone(), PathBuf::from))
}

fn plain(path: &str) -> Option<&str> {
    path.strip_prefix(r"\\?\").filter(|p| p.as_bytes().get(1) == Some(&b':'))
}

/// A helper program that runs out of sight.
pub fn command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    // Without this a console window would flash up.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    cmd.stdin(Stdio::null());
    cmd
}

fn succeeds(cmd: &mut Command) -> bool {
    cmd.status().is_ok_and(|s| s.success())
}

/// Runs PowerShell with the path in `$env:AIVIDEO_FILE`, where nothing in it can be taken for code.
#[cfg(windows)]
fn powershell(script: &str, path: &Path) -> bool {
    succeeds(command("powershell").args(["-NoProfile", "-NonInteractive", "-Sta", "-Command", script]).env("AIVIDEO_FILE", path))
}

/// *Blocking.* Moves a file where the person can still get it back.
#[cfg(windows)]
pub fn trash(path: &Path) -> bool {
    let script = "$ErrorActionPreference='Stop'; Add-Type -AssemblyName Microsoft.VisualBasic; \
        [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($env:AIVIDEO_FILE, 'OnlyErrorDialogs', 'SendToRecycleBin')";
    powershell(script, path)
}

/// *Blocking.* Moves a file where the person can still get it back.
#[cfg(not(windows))]
pub fn trash(path: &Path) -> bool {
    // The system's own tool, so Finder can put it back.
    succeeds(command("/usr/bin/trash").arg(path))
}

/// *Blocking.* Puts the file itself on the clipboard, to paste into a chat or a folder.
#[cfg(windows)]
pub fn copy_file(path: &Path) -> bool {
    powershell("$ErrorActionPreference='Stop'; Set-Clipboard -LiteralPath $env:AIVIDEO_FILE", path)
}

/// *Blocking.* Puts the file itself on the clipboard, to paste into a chat or a folder.
#[cfg(not(windows))]
pub fn copy_file(path: &Path) -> bool {
    let path = path.display().to_string().replace('\\', "\\\\").replace('"', "\\\"");
    succeeds(command("osascript").args(["-e", &format!("set the clipboard to (POSIX file \"{path}\")")]))
}

/// *Blocking.* Opens a terminal on an agent's own sign-in, which may need a browser or a code.
pub fn sign_in(program: &Path, args: &[&str]) -> bool {
    let script = support_dir().join(if cfg!(windows) { "sign-in.cmd" } else { "sign-in.command" });
    let text = if cfg!(windows) { batch_sign_in(program, args) } else { shell_sign_in(program, args) };
    let written = std::fs::create_dir_all(support_dir()).and_then(|()| std::fs::write(&script, text));
    #[cfg(unix)]
    let written = written.and_then(|()| std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o700)));
    if written.is_err() {
        return false;
    }
    if cfg!(windows) { succeeds(command("cmd").args(["/C", "start", ""]).arg(&script)) } else { succeeds(command("open").arg(&script)) }
}

const DONE: &str = "Done? Go back to AI Video Editor and press Check again.";

fn shell_sign_in(program: &Path, args: &[&str]) -> String {
    let quoted = program.to_string_lossy().replace('\'', "'\\''");
    format!("#!/bin/sh\nclear\n'{quoted}' {}\necho\necho '{DONE}'\n", args.join(" "))
}

fn batch_sign_in(program: &Path, args: &[&str]) -> String {
    // `call`, or a program that is itself a .cmd would end this script with it.
    let quoted = program.to_string_lossy().replace('%', "%%");
    format!("@echo off\r\nchcp 65001 >nul\r\ncall \"{quoted}\" {}\r\necho.\r\necho {DONE}\r\npause >nul\r\n", args.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_scripts_keep_the_program_in_one_piece() {
        let script = shell_sign_in(Path::new("/a b/it's"), &["auth", "login"]);
        assert!(script.contains("'/a b/it'\\''s' auth login"), "{script}");
        let script = batch_sign_in(Path::new("C:\\100% me\\claude.cmd"), &["auth", "login"]);
        assert!(script.contains("call \"C:\\100%% me\\claude.cmd\" auth login\r\n"), "{script}");
    }

    #[test]
    fn windows_paths_lose_their_prefix_only_when_they_can() {
        assert_eq!(plain(r"\\?\C:\Videos\a.mp4"), Some(r"C:\Videos\a.mp4"));
        assert_eq!(plain(r"\\?\UNC\server\share"), None);
        assert_eq!(plain("/Users/me/a.mp4"), None);
    }
}
