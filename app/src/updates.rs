//! Checks GitHub once a day for a newer release, off the UI thread.
//! Sends nothing personal, no version and no identifier; User-Agent is just `genshorts`.

use crate::ai::Settings;
use crate::jobs::{JobEvent, JobSender};
use serde_json::Value;
use std::process::Stdio;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

pub const RELEASE_URL_PREFIX: &str = "https://github.com/Kamleshpaul/genshorts/";
const LATEST_API: &str = "https://api.github.com/repos/Kamleshpaul/genshorts/releases/latest";
const MAX_BYTES: usize = 262_144;
pub const CHECK_INTERVAL_SECS: u64 = 86_400;
pub const START_DELAY_SECS: f64 = 6.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateNotice {
    pub version: String,
    pub url: String,
}

pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn allowed_url(url: &str) -> bool {
    url.starts_with(RELEASE_URL_PREFIX)
}

/// Parses a plain numeric version like `"0.5.0"` or `"v1.2.3"`.
/// Rejects prereleases (`-beta`), build metadata (`+...`), and anything unparsable.
pub fn parse_version(raw: &str) -> Option<(u64, u64, u64)> {
    let s = raw.trim();
    let s = s.strip_prefix('v').or_else(|| s.strip_prefix('V')).unwrap_or(s);
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let mut parts = s.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = match parts.next() {
        Some(p) => p.parse::<u64>().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

#[cfg(test)]
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(cand), Some(curr)) => cand > curr,
        _ => false,
    }
}

pub fn parse_release_json(bytes: &[u8], current_version: &str) -> Option<UpdateNotice> {
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return None;
    }
    let val: Value = serde_json::from_slice(bytes).ok()?;
    if val.get("draft").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    if val.get("prerelease").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    let tag = val.get("tag_name").and_then(Value::as_str)?;
    let (maj, min, pat) = parse_version(tag)?;
    let current = parse_version(current_version)?;
    if (maj, min, pat) <= current {
        return None;
    }
    let url = val.get("html_url").and_then(Value::as_str)?;
    if !allowed_url(url) {
        return None;
    }
    Some(UpdateNotice {
        version: format!("{maj}.{min}.{pat}"),
        url: url.to_string(),
    })
}

pub fn should_check(settings: &Settings, now_unix: u64) -> bool {
    if !settings.check_updates {
        return false;
    }
    match settings.last_update_check {
        Some(last) => now_unix.saturating_sub(last) >= CHECK_INTERVAL_SECS,
        None => true,
    }
}

/// Starts a background check in release builds only. Never hits the network in debug or tests.
pub fn spawn_check(sender: JobSender, current_version: &'static str) {
    if cfg!(debug_assertions) || cfg!(test) {
        return;
    }
    thread::spawn(move || {
        let checked_at = unix_now();
        let notice = fetch_latest().and_then(|bytes| parse_release_json(&bytes, current_version));
        sender.send(JobEvent::UpdateChecked { checked_at, notice });
    });
}

fn fetch_latest() -> Option<Vec<u8>> {
    let out = crate::os::command("curl")
        .args([
            "-q",
            "--silent",
            "--fail",
            "--location",
            "--max-redirs",
            "5",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "10",
            "--max-time",
            "15",
            "--max-filesize",
            "262144",
            "--user-agent",
            "genshorts",
            "--header",
            "Accept: application/vnd.github+json",
            "--url",
            LATEST_API,
        ])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if out.status.code() != Some(0) || out.stdout.len() > MAX_BYTES {
        return None;
    }
    Some(out.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_compares_versions_as_numbers() {
        assert_eq!(parse_version("0.4.0"), Some((0, 4, 0)));
        assert_eq!(parse_version("v0.10.2"), Some((0, 10, 2)));
        assert_eq!(parse_version("V1.2"), Some((1, 2, 0)));
        assert_eq!(parse_version("0.5.0-beta.1"), None);
        assert_eq!(parse_version("0.5.0+build"), None);
        assert_eq!(parse_version("latest"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert_eq!(parse_version(""), None);

        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("v0.5.0", "0.4.0"));
        assert!(!is_newer("0.4.0", "0.4.0"));
        assert!(!is_newer("0.3.9", "0.4.0"));
        assert!(!is_newer("0.5.0-rc.1", "0.4.0"));
    }

    #[test]
    fn release_json_filters_drafts_prereleases_and_bad_urls() {
        let ok = br#"{"tag_name":"v0.5.0","draft":false,"prerelease":false,"html_url":"https://github.com/Kamleshpaul/genshorts/releases/tag/v0.5.0"}"#;
        let notice = parse_release_json(ok, "0.4.0").expect("should accept valid release");
        assert_eq!(notice.version, "0.5.0");
        assert_eq!(notice.url, "https://github.com/Kamleshpaul/genshorts/releases/tag/v0.5.0");

        let draft = br#"{"tag_name":"v0.5.0","draft":true,"prerelease":false,"html_url":"https://github.com/Kamleshpaul/genshorts/releases/tag/v0.5.0"}"#;
        assert_eq!(parse_release_json(draft, "0.4.0"), None);

        let pre = br#"{"tag_name":"v0.5.0","draft":false,"prerelease":true,"html_url":"https://github.com/Kamleshpaul/genshorts/releases/tag/v0.5.0"}"#;
        assert_eq!(parse_release_json(pre, "0.4.0"), None);

        let evil = br#"{"tag_name":"v0.5.0","draft":false,"prerelease":false,"html_url":"https://evil.example/genshorts"}"#;
        assert_eq!(parse_release_json(evil, "0.4.0"), None);

        let old = br#"{"tag_name":"v0.4.0","draft":false,"prerelease":false,"html_url":"https://github.com/Kamleshpaul/genshorts/releases/tag/v0.4.0"}"#;
        assert_eq!(parse_release_json(old, "0.4.0"), None);

        let huge = vec![b' '; MAX_BYTES + 1];
        assert_eq!(parse_release_json(&huge, "0.4.0"), None);
        assert_eq!(parse_release_json(b"not json", "0.4.0"), None);
    }

    #[test]
    fn checks_at_most_once_per_day_when_enabled() {
        let mut s = Settings::default();
        assert!(s.check_updates);
        assert!(should_check(&s, 100_000));

        s.last_update_check = Some(100_000);
        assert!(!should_check(&s, 100_000 + CHECK_INTERVAL_SECS - 1));
        assert!(should_check(&s, 100_000 + CHECK_INTERVAL_SECS));

        s.check_updates = false;
        assert!(!should_check(&s, 100_000 + CHECK_INTERVAL_SECS * 10));
    }
}
