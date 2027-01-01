//! Where tokens are kept: the Mac's Keychain or Windows' Credential Manager. Never in a file of ours.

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

fn account(kind: AgentKind) -> String {
    format!("{kind:?}").to_lowercase()
}

#[cfg(target_os = "macos")]
mod keychain {
    use super::{Store, account};
    use genshorts_agent::{AgentKind, Secret};
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::Stdio;

    const TROUBLE: &str = "the Keychain didn't allow it. Is it locked?";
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
    }

    impl Store for Keychain {
        fn keep(&self, kind: AgentKind, token: &Secret) -> Result<(), String> {
            // The command itself goes through the input: others can read a program's arguments. A
            // `Secret` has no quotes or spaces that would mean something here.
            let file = self.file.as_ref().map_or_else(String::new, |f| format!(" \"{}\"", f.display()));
            let line = format!(
                "add-generic-password -U -s \"{}\" -a \"{}\" -l \"Genshorts: {kind:?} token\" -w \"{}\"{file}\n",
                self.service, account(kind), token.expose()
            );
            let mut child = self.security(&["-i"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().map_err(|_| TROUBLE)?;
            let sent = child.stdin.take().is_some_and(|mut pipe| pipe.write_all(line.as_bytes()).is_ok());
            let ended = child.wait().is_ok_and(|s| s.success());
            // It can end well without having done it.
            if sent && ended && self.read(kind)?.as_ref() == Some(token) { Ok(()) } else { Err(TROUBLE.into()) }
        }

        fn read(&self, kind: AgentKind) -> Result<Option<Secret>, String> {
            let out = self.item("find-generic-password", &account(kind)).output().map_err(|_| TROUBLE)?;
            match out.status.code() {
                Some(0) => Secret::new(&String::from_utf8_lossy(&out.stdout)).map(Some).map_err(Into::into),
                Some(NOT_FOUND) => Ok(None),
                _ => Err(TROUBLE.into()),
            }
        }

        fn forget(&self, kind: AgentKind) -> Result<(), String> {
            let done = self.item("delete-generic-password", &account(kind)).stdout(Stdio::null()).status().map_err(|_| TROUBLE)?;
            if matches!(done.code(), Some(0 | NOT_FOUND)) { Ok(()) } else { Err(TROUBLE.into()) }
        }
    }
}

#[cfg(all(not(test), windows))]
struct Credentials;

#[cfg(all(not(test), windows))]
impl Credentials {
    fn entry(kind: AgentKind) -> Result<keyring::Entry, String> {
        keyring::Entry::new(SERVICE, &account(kind)).map_err(|_| Self::trouble())
    }

    /// The library's own words can hold what it read, so they aren't told.
    fn trouble() -> String {
        "Windows' Credential Manager didn't allow it".into()
    }
}

#[cfg(all(not(test), windows))]
impl Store for Credentials {
    fn keep(&self, kind: AgentKind, token: &Secret) -> Result<(), String> {
        Self::entry(kind)?.set_password(token.expose()).map_err(|_| Self::trouble())
    }

    fn read(&self, kind: AgentKind) -> Result<Option<Secret>, String> {
        match Self::entry(kind)?.get_password() {
            Ok(token) => Secret::new(&token).map(Some).map_err(Into::into),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(Self::trouble()),
        }
    }

    fn forget(&self, kind: AgentKind) -> Result<(), String> {
        match Self::entry(kind)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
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

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    pub struct Memory {
        pub kept: Mutex<HashMap<String, Secret>>,
        pub locked: bool,
    }

    impl Store for Memory {
        fn keep(&self, kind: AgentKind, token: &Secret) -> Result<(), String> {
            if self.locked {
                return Err("it is locked".into());
            }
            self.kept.lock().unwrap().insert(account(kind), token.clone());
            Ok(())
        }
        fn read(&self, kind: AgentKind) -> Result<Option<Secret>, String> {
            Ok(self.kept.lock().unwrap().get(&account(kind)).cloned())
        }
        fn forget(&self, kind: AgentKind) -> Result<(), String> {
            self.kept.lock().unwrap().remove(&account(kind));
            Ok(())
        }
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
            Ok::<_, String>((none, one, other, codex, store.read(AgentKind::Claude)?))
        })();
        assert!(security(&["delete-keychain"]));
        assert_eq!(done, Ok((None, Some(first), Some(second), None, None)));
    }
}
