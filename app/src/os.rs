//! What differs between macOS and Windows: folders, words, and the system's own helpers.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const APP: &str = "Genshorts";
/// What the app was called up to version 0.2. Its folders are still looked in.
pub const OLD_APP: &str = "AI Video Editor";

/// "Mac" or "PC".
pub const COMPUTER: &str = if cfg!(windows) { "PC" } else { "Mac" };
pub const TRASH: &str = if cfg!(windows) { "Recycle Bin" } else { "Trash" };
pub const SHOW_FILE: &str = if cfg!(windows) { "Show in Explorer" } else { "Show in Finder" };
/// How the main shortcut key is written before a letter.
const COMMAND: &str = if cfg!(windows) { "Ctrl+" } else { "⌘" };

pub fn shortcut(key: impl std::fmt::Display) -> String {
    format!("{COMMAND}{key}")
}

/// *Blocking.* Whether this computer's clock is India's, which is how a map knows whose borders
/// are wanted without asking where anyone is.
pub fn in_india() -> bool {
    if cfg!(windows) {
        let zone = command("tzutil").arg("/g").stdin(Stdio::null()).output();
        return zone.is_ok_and(|z| String::from_utf8_lossy(&z.stdout).trim() == "India Standard Time");
    }
    std::fs::read_link("/etc/localtime").is_ok_and(|z| z.ends_with("Asia/Kolkata") || z.ends_with("Asia/Calcutta"))
}

pub fn home() -> Option<PathBuf> {
    std::env::home_dir().filter(|h| !h.as_os_str().is_empty())
}

/// Where people keep videos: `~/Movies`, or `Videos` on Windows.
pub fn videos_dir() -> PathBuf {
    // Tests make projects too, and must not leave them among the person's own.
    if cfg!(test) {
        return support_dir().join("Movies");
    }
    home().unwrap_or_else(|| PathBuf::from(".")).join(if cfg!(windows) { "Videos" } else { "Movies" })
}

/// Settings and working files: `~/Library/Application Support/Genshorts`, or
/// `AppData\Roaming\Genshorts`.
pub fn support_dir() -> PathBuf {
    // Tests leave the person's own settings, recent projects and conversations alone.
    if cfg!(test) {
        return std::env::temp_dir().join("genshorts-app-tests");
    }
    let base = if cfg!(windows) { std::env::var_os("APPDATA").map(PathBuf::from) } else { home().map(|h| h.join("Library").join("Application Support")) };
    let base = base.unwrap_or_else(|| PathBuf::from("."));
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| bring_over(&base.join(OLD_APP), &base.join(APP)));
    base.join(APP)
}

/// Copies settings, recent projects and conversations kept under the app's old name, the first
/// time it runs under the new one. The old ones stay as they are.
fn bring_over(old: &Path, new: &Path) {
    if new.exists() || !old.is_dir() {
        return;
    }
    let _ = std::fs::create_dir_all(new.join("chats"));
    for name in ["settings.json", "recent.json"] {
        let _ = std::fs::copy(old.join(name), new.join(name));
    }
    for chat in std::fs::read_dir(old.join("chats")).into_iter().flatten().flatten() {
        let _ = std::fs::copy(chat.path(), new.join("chats").join(chat.file_name()));
    }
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

/// *Blocking.* Free bytes available on the disk containing `path`, if the system tells us.
pub fn free_space(path: &Path) -> Option<u64> {
    let mut probe = path;
    while !probe.exists() {
        probe = probe.parent()?;
    }
    if cfg!(windows) {
        let out = command("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Get-Item -LiteralPath $env:GENSHORTS_FILE | ForEach-Object { (Get-PSDrive $_.PSDrive.Name).Free }",
            ])
            .env("GENSHORTS_FILE", probe)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        return String::from_utf8_lossy(&out.stdout).trim().parse::<u64>().ok();
    }
    let out = command("df").args(["-Pk"]).arg(probe).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().nth(1)?;
    let kb: u64 = line.split_whitespace().nth(3)?.parse().ok()?;
    kb.checked_mul(1024)
}

/// *Blocking.* Local timezone offset from UTC in seconds (positive east of UTC).
pub fn local_utc_offset_secs() -> i64 {
    if cfg!(windows) {
        let out = command("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", "[int][System.DateTimeOffset]::Now.Offset.TotalSeconds"])
            .output();
        return out
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<i64>().ok())
            .unwrap_or(0);
    }
    let out = command("date").arg("+%z").output();
    out.ok()
        .filter(|o| o.status.success())
        .and_then(|o| parse_utc_offset(String::from_utf8_lossy(&o.stdout).trim()))
        .unwrap_or(0)
}

fn parse_utc_offset(s: &str) -> Option<i64> {
    if s.len() != 5 {
        return None;
    }
    let sign = match s.as_bytes()[0] {
        b'+' => 1i64,
        b'-' => -1i64,
        _ => return None,
    };
    let hh: i64 = s[1..3].parse().ok()?;
    let mm: i64 = s[3..5].parse().ok()?;
    Some(sign * (hh * 3600 + mm * 60))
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

/// Runs PowerShell with the path in `$env:GENSHORTS_FILE`, where nothing in it can be taken for code.
#[cfg(windows)]
fn powershell(script: &str, path: &Path) -> bool {
    succeeds(command("powershell").args(["-NoProfile", "-NonInteractive", "-Sta", "-Command", script]).env("GENSHORTS_FILE", path))
}

/// *Blocking.* Puts the file itself on the clipboard, to paste into a chat or a folder.
#[cfg(windows)]
pub fn copy_file(path: &Path) -> bool {
    powershell("$ErrorActionPreference='Stop'; Set-Clipboard -LiteralPath $env:GENSHORTS_FILE", path)
}

/// *Blocking.* Puts the file itself on the clipboard, to paste into a chat or a folder.
#[cfg(not(windows))]
pub fn copy_file(path: &Path) -> bool {
    let path = path.display().to_string().replace('\\', "\\\\").replace('"', "\\\"");
    succeeds(command("osascript").args(["-e", &format!("set the clipboard to (POSIX file \"{path}\")")]))
}

/// *Blocking.* Opens a terminal on an agent's own sign-in, which may need a browser or a code. How
/// it ended is written to `ended`.
pub fn sign_in(program: &Path, args: &[&str], ended: &Path) -> bool {
    let script = support_dir().join(if cfg!(windows) { "sign-in.cmd" } else { "sign-in.command" });
    let text = if cfg!(windows) { batch_sign_in(program, args, ended) } else { shell_sign_in(program, args, ended) };
    let written = std::fs::create_dir_all(support_dir()).and_then(|()| std::fs::write(&script, text));
    #[cfg(unix)]
    let written = written.and_then(|()| std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o700)));
    if written.is_err() {
        return false;
    }
    if cfg!(windows) { succeeds(command("cmd").args(["/C", "start", ""]).arg(&script)) } else { succeeds(command("open").arg(&script)) }
}

const DONE: &str = "You can go back to Genshorts now.";

fn shell_sign_in(program: &Path, args: &[&str], ended: &Path) -> String {
    let quoted = |path: &Path| path.to_string_lossy().replace('\'', "'\\''");
    format!("#!/bin/sh\nclear\n'{}' {}\necho $? > '{}'\necho\necho '{DONE}'\n", quoted(program), args.join(" "), quoted(ended))
}

fn batch_sign_in(program: &Path, args: &[&str], ended: &Path) -> String {
    // `call`, or a program that is itself a .cmd would end this script with it.
    let quoted = |path: &Path| path.to_string_lossy().replace('%', "%%");
    format!("@echo off\r\nchcp 65001 >nul\r\ncall \"{}\" {}\r\n>\"{}\" echo %errorlevel%\r\necho.\r\necho {DONE}\r\npause >nul\r\n", quoted(program), args.join(" "), quoted(ended))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_scripts_keep_the_program_in_one_piece() {
        let script = shell_sign_in(Path::new("/a b/it's"), &["auth", "login"], Path::new("/tmp/en d"));
        assert!(script.contains("'/a b/it'\\''s' auth login\necho $? > '/tmp/en d'\n"), "{script}");
        let script = batch_sign_in(Path::new("C:\\100% me\\claude.cmd"), &["auth", "login"], Path::new("C:\\T\\end"));
        assert!(script.contains(">\"C:\\T\\end\" echo %errorlevel%"), "{script}");
        assert!(script.contains("call \"C:\\100%% me\\claude.cmd\" auth login\r\n"), "{script}");
    }

    #[test]
    fn what_was_kept_under_the_old_name_is_copied_once() {
        let dir = std::env::temp_dir().join(format!("genshorts-bring-over-{}", std::process::id()));
        let (old, new) = (dir.join("old"), dir.join("new"));
        std::fs::create_dir_all(old.join("chats")).unwrap();
        std::fs::write(old.join("settings.json"), "first").unwrap();
        std::fs::write(old.join("chats/a.json"), "hello").unwrap();
        bring_over(&old, &new);
        assert_eq!(std::fs::read_to_string(new.join("settings.json")).unwrap(), "first");
        assert_eq!(std::fs::read_to_string(new.join("chats/a.json")).unwrap(), "hello");
        // Later changes under the new name are kept.
        std::fs::write(new.join("settings.json"), "second").unwrap();
        bring_over(&old, &new);
        assert_eq!(std::fs::read_to_string(new.join("settings.json")).unwrap(), "second");
        assert!(old.join("settings.json").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn windows_paths_lose_their_prefix_only_when_they_can() {
        assert_eq!(plain(r"\\?\C:\Videos\a.mp4"), Some(r"C:\Videos\a.mp4"));
        assert_eq!(plain(r"\\?\UNC\server\share"), None);
        assert_eq!(plain("/Users/me/a.mp4"), None);
    }
}
