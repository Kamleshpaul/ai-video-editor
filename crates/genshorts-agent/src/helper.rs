//! Running a helper program that isn't an agent, with the user's own PATH, and stopping it together
//! with everything it started.
use crate::proc::{ManagedProcess, command};
use std::ffi::OsStr;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

/// *Blocking.* Runs it to its end and gives each line it prints to `on_line`. Stops it as soon as
/// `stop` says so. What went wrong is the last of what it said about it.
pub fn run<S: AsRef<OsStr>>(program: &Path, args: &[S], stop: &dyn Fn() -> bool, on_line: &mut dyn FnMut(&str)) -> Result<(), String> {
    let mut cmd = command(program);
    cmd.args(args);
    listen(cmd, stop, on_line)
}

/// The same for a program that needs more than arguments.
pub(crate) fn listen(mut cmd: Command, stop: &dyn Fn() -> bool, on_line: &mut dyn FnMut(&str)) -> Result<(), String> {
    let mut process = ManagedProcess::spawn(&mut cmd).map_err(|e| format!("{} couldn't start: {e}", cmd.get_program().display()))?;
    drop(process.child_mut().stdin.take());
    let Some(said) = process.child_mut().stdout.take() else { return Err("it can't be listened to".into()) };
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut said = BufReader::new(said);
        let mut line = Vec::new();
        while said.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            if tx.send(String::from_utf8_lossy(&line).trim_end().to_string()).is_err() {
                return;
            }
            line.clear();
        }
    });
    loop {
        if stop() {
            process.terminate_and_wait(Duration::from_millis(500));
            return Err("stopped".into());
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => on_line(&line),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    match process.wait() {
        Some(status) if status.success() => Ok(()),
        _ => Err(process.stderr_tail()),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Instant;

    fn sh(script: &str, stop: &dyn Fn() -> bool) -> (Result<(), String>, Vec<String>) {
        let mut lines = Vec::new();
        let done = run(Path::new("/bin/sh"), &["-c", script], stop, &mut |line| lines.push(line.to_string()));
        (done, lines)
    }

    #[test]
    fn what_it_prints_arrives_and_what_went_wrong_is_told() {
        let (done, lines) = sh("echo one; echo two", &|| false);
        assert!(done.is_ok());
        assert_eq!(lines, ["one", "two"]);
        let (done, _) = sh("echo 'no such video' >&2; exit 3", &|| false);
        assert!(done.unwrap_err().contains("no such video"));
    }

    #[test]
    fn stopping_it_stops_what_it_started_too() {
        let left = std::env::temp_dir().join(format!("genshorts-helper-{}", std::process::id()));
        let began = Instant::now();
        let script = format!("(sleep 2; touch '{}') & wait", left.display());
        let (done, _) = sh(&script, &|| began.elapsed() > Duration::from_millis(200));
        assert!(done.is_err() && began.elapsed() < Duration::from_millis(1800));
        std::thread::sleep(Duration::from_millis(2200));
        assert!(!left.exists(), "what it started went on without it");
    }
}
