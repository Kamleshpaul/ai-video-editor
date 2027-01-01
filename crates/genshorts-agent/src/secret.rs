//! An API key or token the person gave the app, and how each agent is handed it: through its
//! environment or its input, never as an argument, which every program on the computer can read.
use crate::detect::AgentKind;
use std::fmt;
use std::process::Command;

/// Long enough for every maker's keys; Windows' own store takes no more.
const LONGEST: usize = 1200;
/// Claude's own variables. More than one at once, and which of them wins is Claude's choice.
const CLAUDE: [&str; 6] = [
    "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX", "CLAUDE_CODE_USE_FOUNDRY",
];

/// Shows nothing of itself when printed, and can't be saved with the rest of the app's state.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[secret]")
    }
}

impl Secret {
    /// What was typed or pasted, if it could be a token at all.
    pub fn new(typed: &str) -> Result<Self, &'static str> {
        let typed = typed.trim();
        if typed.is_empty() {
            return Err("Paste a token first.");
        }
        // The rest would also mean something to the programs that store it.
        if !typed.chars().all(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\'' | '\\' | '`')) {
            return Err("A token has no spaces or quotes in it. Copy it again.");
        }
        if typed.len() < 12 {
            return Err("That is too short. Copy the whole token.");
        }
        if typed.len() > LONGEST {
            return Err("That is too long to be a token.");
        }
        Ok(Self(typed.into()))
    }

    /// The token itself. Only for giving it to the agent or to the system's own store.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// The text without it, for whatever is shown or kept.
    pub fn hidden_in(&self, text: &str) -> String {
        text.replace(&self.0, "[redacted]")
    }
}

/// What to ask the person for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenHelp {
    /// "Anthropic API key, or a token from `claude setup-token`".
    pub what: &'static str,
    /// The maker's page that gives one.
    pub page: &'static str,
}

impl AgentKind {
    /// None: it can't be given one without changing its own settings.
    pub fn token_help(self) -> Option<TokenHelp> {
        let (what, page) = match self {
            Self::Claude => ("an Anthropic API key, or a token made with “claude setup-token”", "https://platform.claude.com/settings/keys"),
            Self::Codex => ("an OpenAI API key", "https://platform.openai.com/api-keys"),
            Self::OpenCode => ("an OpenCode Zen or Go key", "https://opencode.ai/auth"),
            Self::Gemini => ("a Gemini API key", "https://aistudio.google.com/apikey"),
            Self::Cursor => ("a Cursor API key", "https://cursor.com/dashboard"),
            Self::Copilot => ("a GitHub token with the “Copilot Requests” permission", "https://github.com/settings/personal-access-tokens/new"),
            Self::Muse => ("a Meta API key", "https://dev.meta.ai/docs/muse-code/auth"),
            Self::Antigravity => return None,
        };
        Some(TokenHelp { what, page })
    }

    /// A token this agent could use. Another maker's key is never sent to the wrong one.
    pub fn token(self, typed: &str) -> Result<Secret, String> {
        let secret = Secret::new(typed)?;
        let token = secret.expose();
        let theirs = |who: &str| Err(format!("That looks like a key for {who}, not for {}.", self.label()));
        match self {
            Self::Claude if !token.starts_with("sk-ant-") => Err("Claude's keys start with “sk-ant-”. Copy it again.".into()),
            Self::Claude => Ok(secret),
            Self::Antigravity => Err("Antigravity can't use a token. Log in instead.".into()),
            _ if token.starts_with("sk-ant-") => theirs("Claude"),
            Self::Codex if !token.starts_with("sk-") => Err("OpenAI's keys start with “sk-”. Copy it again.".into()),
            // Copilot ignores these without a word.
            Self::Copilot if token.starts_with("ghp_") => {
                Err("Copilot doesn't take classic tokens (ghp_…). Make a fine-grained one.".into())
            }
            Self::Gemini | Self::Cursor | Self::Muse if token.starts_with("sk-") => theirs("another AI"),
            _ => Ok(secret),
        }
    }
}

/// Puts the token where the agent looks for one. Codex takes it through its input instead:
/// see [`crate::codex`].
pub(crate) fn give(kind: AgentKind, token: Option<&Secret>, cmd: &mut Command) {
    let Some(token) = token else { return };
    let name = match kind {
        AgentKind::Claude => {
            for other in CLAUDE {
                cmd.env_remove(other);
            }
            if token.expose().starts_with("sk-ant-oat") { "CLAUDE_CODE_OAUTH_TOKEN" } else { "ANTHROPIC_API_KEY" }
        }
        AgentKind::OpenCode => "OPENCODE_API_KEY",
        AgentKind::Gemini => "GEMINI_API_KEY",
        AgentKind::Cursor => "CURSOR_API_KEY",
        AgentKind::Copilot => "COPILOT_GITHUB_TOKEN",
        AgentKind::Muse => "META_API_KEY",
        AgentKind::Codex | AgentKind::Antigravity => return,
    };
    cmd.env(name, token.expose());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_shows_nothing_of_itself() {
        let secret = Secret::new("  sk-ant-api03-FAKE0123456789\n").unwrap();
        assert_eq!(secret.expose(), "sk-ant-api03-FAKE0123456789");
        assert_eq!(format!("{secret:?} {:?}", Some(&secret)), "[secret] Some([secret])");
        assert_eq!(secret.hidden_in("bad key sk-ant-api03-FAKE0123456789!"), "bad key [redacted]!");
        for bad in ["", "   ", "short", "has a space in it", "quote\"quote\"quote", &"x".repeat(LONGEST + 1)] {
            assert!(Secret::new(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_key_goes_only_to_its_own_maker() {
        assert!(AgentKind::Claude.token("sk-ant-oat01-FAKE0123456789").is_ok());
        assert!(AgentKind::Claude.token("sk-proj-FAKE0123456789").is_err());
        assert!(AgentKind::Codex.token("sk-proj-FAKE0123456789").is_ok());
        for other in [AgentKind::Codex, AgentKind::OpenCode, AgentKind::Gemini, AgentKind::Cursor, AgentKind::Copilot, AgentKind::Muse] {
            let why = other.token("sk-ant-api03-FAKE0123456789").unwrap_err();
            assert!(why.contains("Claude") && !why.contains("FAKE"), "{why}");
        }
        assert!(AgentKind::Copilot.token("ghp_FAKE0123456789").is_err());
        assert!(AgentKind::Antigravity.token("AIzaFAKE0123456789").is_err() && AgentKind::Antigravity.token_help().is_none());
    }

    #[test]
    fn it_travels_in_the_environment_and_not_in_the_arguments() {
        let secret = |text: &str| Secret::new(text).unwrap();
        let given = |kind, token: &Secret| {
            let mut cmd = Command::new("agent");
            give(kind, Some(token), &mut cmd);
            assert_eq!(cmd.get_args().count(), 0);
            let set: Vec<(String, Option<String>)> = cmd
                .get_envs()
                .map(|(k, v)| (k.to_string_lossy().into(), v.map(|v| v.to_string_lossy().into())))
                .collect();
            set
        };
        let login = given(AgentKind::Claude, &secret("sk-ant-oat01-FAKE0123456789"));
        assert!(login.contains(&("CLAUDE_CODE_OAUTH_TOKEN".into(), Some("sk-ant-oat01-FAKE0123456789".into()))));
        assert!(login.contains(&("ANTHROPIC_API_KEY".into(), None)), "one of the person's own would win over it");
        let key = given(AgentKind::Claude, &secret("sk-ant-api03-FAKE0123456789"));
        assert!(key.iter().any(|(k, v)| k == "ANTHROPIC_API_KEY" && v.is_some()));
        assert!(given(AgentKind::Codex, &secret("sk-proj-FAKE0123456789")).is_empty(), "its server ignores one there");
        let mut without = Command::new("agent");
        give(AgentKind::Claude, None, &mut without);
        assert_eq!(without.get_envs().count(), 0, "the person's own setup is left as it is");
    }
}
