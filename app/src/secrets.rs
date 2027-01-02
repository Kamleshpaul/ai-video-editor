//! Where tokens and server secrets are kept: the Mac's Keychain or Windows' Credential Manager.
//! Never in a file of ours.

use genshorts_agent::{AgentKind, Secret};
use std::sync::Arc;

/// What the person is told.
pub const PLACE: &str = if cfg!(windows) { "Windows' Credential Manager" } else { "your Mac's Keychain" };
#[cfg(not(test))]
const SERVICE: &str = "app.genshorts.editor.token";

/// All of it is *blocking*. What goes wrong is told without a word of the token.
pub trait Store: Send + Sync {
    fn keep(&self, kind: AgentKind, token: &Secret) -> Result<(), String>;
    /// None: there is none.
    fn read(&self, kind: AgentKind) -> Result<Option<Secret>, String>;
    fn forget(&self, kind: AgentKind) -> Result<(), String>;
}

/// String-keyed secret storage for MCP server environment variables and headers.
/// All of it is *blocking*. What goes wrong is told without a word of the value.
pub trait KeyStore: Send + Sync {
    fn keep_key(&self, key: &str, value: &Secret) -> Result<(), String>;
    fn read_key(&self, key: &str) -> Result<Option<Secret>, String>;
    fn forget_key(&self, key: &str) -> Result<(), String>;

    /// Keeps a server secret value (which may include spaces like `"Bearer ..."`, or be shorter
    /// than `Secret::new`'s 12-character minimum). Never logged, written to JSON, or shown.
    fn keep_server_secret(&self, key: &str, value: &str) -> Result<(), String> {
        let secret = Secret::new(value).map_err(|e| e.to_string())?;
        self.keep_key(key, &secret)
    }

    /// Reads a server secret value stored with `keep_server_secret`.
    fn read_server_secret(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self.read_key(key)?.map(|s| s.expose().to_string()))
    }
}

/// Replaces every non-empty secret value in `text` with `[redacted]`.
/// Uses `Secret::hidden_in` for values accepted by `Secret::new`, and replaces raw values too
/// (longest first so a value containing another is hidden whole).
pub fn redact_text(text: &str, values: &[String]) -> String {
    let mut sorted: Vec<&str> = values.iter().map(String::as_str).filter(|v| !v.is_empty()).collect();
    sorted.sort_by_key(|v| std::cmp::Reverse(v.len()));
    let mut out = text.to_string();
    for val in sorted {
        out = match Secret::new(val) {
            Ok(secret) => secret.hidden_in(&out),
            Err(_) => out.replace(val, "[redacted]"),
        };
    }
    out
}

/// Validates a string account key so it is safe for both Keychain and Credential Manager.
pub fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 160
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

#[cfg(any(target_os = "macos", test))]
const ENCODED_PREFIX: &str = "gs-b64:";

#[cfg(any(target_os = "macos", test))]
fn encode_server_secret(value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Err("Secret value cannot be empty.".into());
    }
    if value.len() > 4096 {
        return Err("That secret value is too long.".into());
    }
    if value.contains('\0') {
        return Err("That secret value contains an invalid character.".into());
    }
    if Secret::new(value).is_ok() {
        Ok(value.to_string())
    } else {
        use base64::Engine as _;
        Ok(format!("{ENCODED_PREFIX}{}", base64::engine::general_purpose::STANDARD.encode(value.as_bytes())))
    }
}

#[cfg(any(target_os = "macos", test))]
fn decode_server_secret(stored: &str) -> Result<String, String> {
    if let Some(b64) = stored.strip_prefix(ENCODED_PREFIX) {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|_| "a saved secret couldn't be read".to_string())?;
        String::from_utf8(bytes).map_err(|_| "a saved secret couldn't be read".to_string())
    } else {
        Ok(stored.to_string())
    }
}

/// The system's own. Tests have one in memory and never touch the person's.
pub fn store() -> Arc<dyn Store> {
    #[cfg(test)]
    return Arc::new(tests::Memory::default());
    #[cfg(all(not(test), target_os = "macos"))]
    return Arc::new(keychain::Keychain { service: SERVICE, file: None });
    #[cfg(all(not(test), windows))]
    return Arc::new(Credentials);
    #[cfg(all(not(test), not(any(windows, target_os = "macos"))))]
    return Arc::new(Nowhere);
}

/// The system's own string-keyed store. Tests use an in-memory store and never touch the person's.
pub fn key_store() -> Arc<dyn KeyStore> {
    #[cfg(test)]
    return Arc::new(tests::Memory::default());
    #[cfg(all(not(test), target_os = "macos"))]
    return Arc::new(keychain::Keychain { service: SERVICE, file: None });
    #[cfg(all(not(test), windows))]
    return Arc::new(Credentials);
    #[cfg(all(not(test), not(any(windows, target_os = "macos"))))]
    return Arc::new(Nowhere);
}

fn account(kind: AgentKind) -> String {
    format!("{kind:?}").to_lowercase()
}

#[cfg(target_os = "macos")]
mod keychain {
    use super::{KeyStore, Store, account, decode_server_secret, encode_server_secret, valid_key};
    use genshorts_agent::{AgentKind, Secret};
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::Stdio;

    const TROUBLE: &str = "the Keychain didn't allow it. Is it locked?";
    const BAD_KEY: &str = "invalid secret key name";
    /// What `security` ends with when there is no such item.
    const NOT_FOUND: i32 = 44;

    /// Through the Mac's own `security`. Asking the system directly would tie each token to this
    /// very build: the app isn't signed by Apple, so every update would ask for the Mac's password.
    pub struct Keychain {
        pub service: &'static str,
        /// None: the person's usual one.
        pub file: Option<PathBuf>,
    }

    impl Keychain {
        fn security(&self, args: &[&str]) -> std::process::Command {
            let mut cmd = crate::os::command("/usr/bin/security");
            cmd.args(args).stderr(Stdio::null());
            cmd
        }

        fn item<'a>(&'a self, verb: &'a str, account: &'a str) -> std::process::Command {
            let mut cmd = self.security(&[verb, "-s", self.service, "-a", account]);
            if verb == "find-generic-password" {
                cmd.arg("-w");
            }
            cmd.args(self.file.as_deref().map(Path::as_os_str));
            cmd
        }

        fn keep_raw(&self, account: &str, label: &str, value: &str) -> Result<(), String> {
            if !valid_key(account) {
                return Err(BAD_KEY.into());
            }
            // The command itself goes through the input: others can read a program's arguments.
            // Callers pass either a `Secret` (no quotes/spaces/backslashes) or a base64-encoded value.
            if !value.chars().all(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\'' | '\\' | '`')) {
                return Err("A secret value has unsafe characters.".into());
            }
            let file = self.file.as_ref().map_or_else(String::new, |f| format!(" \"{}\"", f.display()));
            let safe_label: String = label.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | ':' | '.')).collect();
            let line = format!(
                "add-generic-password -U -s \"{}\" -a \"{}\" -l \"{safe_label}\" -w \"{value}\"{file}\n",
                self.service, account
            );
            let mut child = self.security(&["-i"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().map_err(|_| TROUBLE)?;
            let sent = child.stdin.take().is_some_and(|mut pipe| pipe.write_all(line.as_bytes()).is_ok());
            let ended = child.wait().is_ok_and(|s| s.success());
            // It can end well without having done it.
            if sent && ended && self.read_raw(account)?.as_deref() == Some(value) { Ok(()) } else { Err(TROUBLE.into()) }
        }

        fn read_raw(&self, account: &str) -> Result<Option<String>, String> {
            if !valid_key(account) {
                return Err(BAD_KEY.into());
            }
            let out = self.item("find-generic-password", account).output().map_err(|_| TROUBLE)?;
            match out.status.code() {
                Some(0) => Ok(Some(String::from_utf8_lossy(&out.stdout).trim_end_matches(['\r', '\n']).to_string())),
                Some(NOT_FOUND) => Ok(None),
                _ => Err(TROUBLE.into()),
            }
        }

        fn forget_raw(&self, account: &str) -> Result<(), String> {
            if !valid_key(account) {
                return Err(BAD_KEY.into());
            }
            let done = self.item("delete-generic-password", account).stdout(Stdio::null()).status().map_err(|_| TROUBLE)?;
            if matches!(done.code(), Some(0 | NOT_FOUND)) { Ok(()) } else { Err(TROUBLE.into()) }
        }
    }

    impl Store for Keychain {
        fn keep(&self, kind: AgentKind, token: &Secret) -> Result<(), String> {
            self.keep_raw(&account(kind), &format!("Genshorts: {kind:?} token"), token.expose())
        }

        fn read(&self, kind: AgentKind) -> Result<Option<Secret>, String> {
            match self.read_raw(&account(kind))? {
                Some(raw) => Secret::new(&raw).map(Some).map_err(Into::into),
                None => Ok(None),
            }
        }

        fn forget(&self, kind: AgentKind) -> Result<(), String> {
            self.forget_raw(&account(kind))
        }
    }

    impl KeyStore for Keychain {
        fn keep_key(&self, key: &str, value: &Secret) -> Result<(), String> {
            self.keep_raw(key, "Genshorts: server secret", value.expose())
        }

        fn read_key(&self, key: &str) -> Result<Option<Secret>, String> {
            match self.read_raw(key)? {
                Some(raw) => Secret::new(&raw).map(Some).map_err(Into::into),
                None => Ok(None),
            }
        }

        fn forget_key(&self, key: &str) -> Result<(), String> {
            self.forget_raw(key)
        }

        fn keep_server_secret(&self, key: &str, value: &str) -> Result<(), String> {
            let encoded = encode_server_secret(value)?;
            self.keep_raw(key, "Genshorts: server secret", &encoded)
        }

        fn read_server_secret(&self, key: &str) -> Result<Option<String>, String> {
            match self.read_raw(key)? {
                Some(raw) => decode_server_secret(&raw).map(Some),
                None => Ok(None),
            }
        }
    }
}

#[cfg(all(not(test), windows))]
struct Credentials;

#[cfg(all(not(test), windows))]
impl Credentials {
    fn entry(key: &str) -> Result<keyring::Entry, String> {
        if !valid_key(key) {
            return Err("invalid secret key name".into());
        }
        keyring::Entry::new(SERVICE, key).map_err(|_| Self::trouble())
    }

    /// The library's own words can hold what it read, so they aren't told.
    fn trouble() -> String {
        "Windows' Credential Manager didn't allow it".into()
    }
}

#[cfg(all(not(test), windows))]
impl Store for Credentials {
    fn keep(&self, kind: AgentKind, token: &Secret) -> Result<(), String> {
        Self::entry(&account(kind))?.set_password(token.expose()).map_err(|_| Self::trouble())
    }

    fn read(&self, kind: AgentKind) -> Result<Option<Secret>, String> {
        match Self::entry(&account(kind))?.get_password() {
            Ok(token) => Secret::new(&token).map(Some).map_err(Into::into),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(Self::trouble()),
        }
    }

    fn forget(&self, kind: AgentKind) -> Result<(), String> {
        match Self::entry(&account(kind))?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(Self::trouble()),
        }
    }
}

#[cfg(all(not(test), windows))]
impl KeyStore for Credentials {
    fn keep_key(&self, key: &str, value: &Secret) -> Result<(), String> {
        Self::entry(key)?.set_password(value.expose()).map_err(|_| Self::trouble())
    }

    fn read_key(&self, key: &str) -> Result<Option<Secret>, String> {
        match Self::entry(key)?.get_password() {
            Ok(token) => Secret::new(&token).map(Some).map_err(Into::into),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(Self::trouble()),
        }
    }

    fn forget_key(&self, key: &str) -> Result<(), String> {
        match Self::entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(Self::trouble()),
        }
    }

    fn keep_server_secret(&self, key: &str, value: &str) -> Result<(), String> {
        if value.is_empty() || value.len() > 4096 || value.contains('\0') {
            return Err("That secret value can't be saved.".into());
        }
        Self::entry(key)?.set_password(value).map_err(|_| Self::trouble())
    }

    fn read_server_secret(&self, key: &str) -> Result<Option<String>, String> {
        match Self::entry(key)?.get_password() {
            Ok(val) => Ok(Some(val)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(Self::trouble()),
        }
    }
}

#[cfg(all(not(test), not(any(windows, target_os = "macos"))))]
struct Nowhere;

#[cfg(all(not(test), not(any(windows, target_os = "macos"))))]
impl Store for Nowhere {
    fn keep(&self, _: AgentKind, _: &Secret) -> Result<(), String> {
        Err("there is no safe place for it on this computer".into())
    }
    fn read(&self, _: AgentKind) -> Result<Option<Secret>, String> {
        Ok(None)
    }
    fn forget(&self, _: AgentKind) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(all(not(test), not(any(windows, target_os = "macos"))))]
impl KeyStore for Nowhere {
    fn keep_key(&self, _: &str, _: &Secret) -> Result<(), String> {
        Err("there is no safe place for it on this computer".into())
    }
    fn read_key(&self, _: &str) -> Result<Option<Secret>, String> {
        Ok(None)
    }
    fn forget_key(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    pub struct Memory {
        pub kept: Mutex<HashMap<String, Secret>>,
        pub raw: Mutex<HashMap<String, String>>,
        pub locked: bool,
    }

    impl Store for Memory {
        fn keep(&self, kind: AgentKind, token: &Secret) -> Result<(), String> {
            self.keep_key(&account(kind), token)
        }
        fn read(&self, kind: AgentKind) -> Result<Option<Secret>, String> {
            self.read_key(&account(kind))
        }
        fn forget(&self, kind: AgentKind) -> Result<(), String> {
            self.forget_key(&account(kind))
        }
    }

    impl KeyStore for Memory {
        fn keep_key(&self, key: &str, value: &Secret) -> Result<(), String> {
            if self.locked {
                return Err("it is locked".into());
            }
            if !valid_key(key) {
                return Err("invalid secret key name".into());
            }
            self.kept.lock().unwrap().insert(key.to_string(), value.clone());
            self.raw.lock().unwrap().insert(key.to_string(), value.expose().to_string());
            Ok(())
        }
        fn read_key(&self, key: &str) -> Result<Option<Secret>, String> {
            Ok(self.kept.lock().unwrap().get(key).cloned())
        }
        fn forget_key(&self, key: &str) -> Result<(), String> {
            self.kept.lock().unwrap().remove(key);
            self.raw.lock().unwrap().remove(key);
            Ok(())
        }
        fn keep_server_secret(&self, key: &str, value: &str) -> Result<(), String> {
            if self.locked {
                return Err("it is locked".into());
            }
            if !valid_key(key) {
                return Err("invalid secret key name".into());
            }
            if let Ok(sec) = Secret::new(value) {
                self.kept.lock().unwrap().insert(key.to_string(), sec);
            }
            self.raw.lock().unwrap().insert(key.to_string(), value.to_string());
            Ok(())
        }
        fn read_server_secret(&self, key: &str) -> Result<Option<String>, String> {
            Ok(self.raw.lock().unwrap().get(key).cloned())
        }
    }

    #[test]
    fn key_store_roundtrips_and_redacts_secrets() {
        let mem = Memory::default();
        let sec = Secret::new("sk-test-FAKE_SECRET_12345").unwrap();
        mem.keep_key("mcp:demo:env:API_KEY", &sec).unwrap();
        assert_eq!(mem.read_key("mcp:demo:env:API_KEY").unwrap(), Some(sec));
        mem.keep_server_secret("mcp:demo:hdr:Authorization", "Bearer fake-token-998877").unwrap();
        assert_eq!(
            mem.read_server_secret("mcp:demo:hdr:Authorization").unwrap().as_deref(),
            Some("Bearer fake-token-998877")
        );
        let msg = "server said bad sk-test-FAKE_SECRET_12345 and Bearer fake-token-998877";
        let clean = redact_text(msg, &["sk-test-FAKE_SECRET_12345".into(), "Bearer fake-token-998877".into()]);
        assert_eq!(clean, "server said bad [redacted] and [redacted]");
        assert_eq!(encode_server_secret("Bearer a b c").and_then(|s| decode_server_secret(&s)), Ok("Bearer a b c".into()));
        assert!(!valid_key("bad\"key"));
        assert!(!valid_key("../escape"));
    }

    /// In a keychain of its own, made for this and deleted after; the person's isn't opened.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_keychain_keeps_changes_and_forgets_a_token() {
        let file = std::env::temp_dir().join(format!("genshorts-test-{}.keychain", std::process::id()));
        let security = |args: &[&str]| crate::os::command("/usr/bin/security").args(args).arg(&file).status().unwrap().success();
        assert!(security(&["create-keychain", "-p", "test"]));
        let store = keychain::Keychain { service: "app.genshorts.test", file: Some(file.clone()) };
        let token = |text: &str| Secret::new(text).unwrap();
        let (first, second) = (token("sk-ant-api03-FAKE_0123-456"), token(&format!("sk-ant-oat01-{}", "F".repeat(1100))));
        let done = (|| {
            let none = store.read(AgentKind::Claude)?;
            store.keep(AgentKind::Claude, &first)?;
            let one = store.read(AgentKind::Claude)?;
            store.keep(AgentKind::Claude, &second)?;
            let other = store.read(AgentKind::Claude)?;
            let codex = store.read(AgentKind::Codex)?;
            store.forget(AgentKind::Claude)?;
            store.forget(AgentKind::Claude)?;
            let k = "mcp:test-server:hdr:Authorization";
            store.keep_server_secret(k, "Bearer test-header-token-12345")?;
            let srv = store.read_server_secret(k)?;
            store.forget_key(k)?;
            Ok::<_, String>((none, one, other, codex, store.read(AgentKind::Claude)?, srv, store.read_server_secret(k)?))
        })();
        assert!(security(&["delete-keychain"]));
        assert_eq!(done, Ok((None, Some(first), Some(second), None, None, Some("Bearer test-header-token-12345".into()), None)));
    }
}
