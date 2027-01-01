//! Where the user's own programs are. An app opened from Finder or the Dock is given only the
//! system's folders, which have neither the agents nor the Node that many of them are started with,
//! so this asks the login shell.
use crate::detect::run_command;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// A shell profile can take a second or two; one that takes longer is not waited for.
const SHELL_PATIENCE: Duration = Duration::from_secs(5);
const START: &str = "__GENSHORTS_PATH_START__";
const END: &str = "__GENSHORTS_PATH_END__";

static DIRS: Mutex<Option<Arc<[PathBuf]>>> = Mutex::new(None);

/// Every folder to look for programs in, the user's own first. *Blocking* the first time.
fn dirs() -> Arc<[PathBuf]> {
    let known = DIRS.lock().unwrap_or_else(PoisonError::into_inner).clone();
    known.unwrap_or_else(look_again)
}

/// The same, asked anew: something may have been installed since. *Blocking*.
pub(crate) fn look_again() -> Arc<[PathBuf]> {
    let given = std::env::var_os("PATH").unwrap_or_default();
    let shells = if cfg!(unix) && is_bare(&given) { from_login_shell() } else { None };
    let mut dirs: Vec<PathBuf> = shells.iter().flat_map(std::env::split_paths).collect();
    dirs.extend(std::env::split_paths(&given));
    dirs.extend(usual_places());
    let dirs: Arc<[PathBuf]> = without_repeats(dirs).into();
    *DIRS.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&dirs));
    dirs
}

/// The PATH to start `program` with: what it needs is often in the folder it is in itself.
pub(crate) fn for_program(program: &Path) -> Option<OsString> {
    let own = program.parent().filter(|dir| dir.is_absolute()).map(Path::to_path_buf);
    std::env::join_paths(without_repeats(own.into_iter().chain(dirs().iter().cloned()).collect())).ok()
}

/// Whether these are only the folders every Mac has, as when no shell had a say in it.
fn is_bare(path: &OsStr) -> bool {
    let system = ["", "/usr/bin", "/bin", "/usr/sbin", "/sbin", "/usr/local/bin"];
    std::env::split_paths(path).all(|dir| system.iter().any(|s| dir == Path::new(s)))
}

fn from_login_shell() -> Option<OsString> {
    let own = std::env::var_os("SHELL").map(PathBuf::from).filter(|s| s.is_file());
    let usual = PathBuf::from(if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/bash" });
    let shells = without_repeats(own.into_iter().chain([usual]).collect());
    shells.iter().find_map(|shell| ask_shell(shell, SHELL_PATIENCE))
}

/// A login shell that is also interactive, because many people set their PATH in `.zshrc`.
fn ask_shell(shell: &Path, patience: Duration) -> Option<OsString> {
    let mut command = Command::new(shell);
    command.args(["-ilc", &format!("echo {START}; /usr/bin/printenv PATH; echo {END}")]);
    // A profile may start something that keeps the output open, so the last line is the sign.
    let (output, _) = run_command(command, None, patience, |line| line.trim_end() == END)?;
    let (_, rest) = output.split_once(START)?;
    let path = rest.split_once(END)?.0.trim();
    (!path.is_empty()).then(|| path.into())
}

/// Where installers put things, for when the shell can't be asked.
pub(crate) fn usual_places() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::home_dir() {
        const IN_HOME: [&str; 15] = [
            ".local/bin", ".opencode/bin", ".bun/bin", ".cargo/bin", ".volta/bin", ".npm-global/bin", ".npm/bin",
            ".yarn/bin", ".deno/bin", "Library/pnpm", ".local/share/pnpm", ".local/share/mise/shims", ".asdf/shims",
            ".local/share/fnm/aliases/default/bin", ".fnm/aliases/default/bin",
        ];
        dirs.extend(IN_HOME.map(|dir| home.join(dir)));
        dirs.extend(newest_first(&home.join(".nvm/versions/node"), "bin"));
        dirs.extend(newest_first(&home.join(".local/share/fnm/node-versions"), "installation/bin"));
        dirs.extend(newest_first(&home.join(".fnm/node-versions"), "installation/bin"));
    }
    if cfg!(windows) {
        let under = |var: &str, rest: &str| std::env::var_os(var).map(|dir| PathBuf::from(dir).join(rest));
        dirs.extend(under("APPDATA", "npm"));
        // Where the makers' own installers, and `install.rs`, put them.
        dirs.extend(under("LOCALAPPDATA", "Programs/OpenAI/Codex/bin"));
        dirs.extend(under("LOCALAPPDATA", "Programs/muse"));
        dirs.extend(under("LOCALAPPDATA", "agy/bin"));
        dirs.extend(under("LOCALAPPDATA", "cursor-agent"));
        dirs.extend(under("LOCALAPPDATA", "gemini-cli"));
        dirs.extend(under("LOCALAPPDATA", "Microsoft/WinGet/Links"));
        dirs.extend(under("LOCALAPPDATA", "pnpm"));
        dirs.extend(under("LOCALAPPDATA", "Volta/bin"));
        dirs.extend(under("USERPROFILE", "scoop/shims"));
        dirs.extend(under("ProgramFiles", "nodejs"));
        dirs.extend(under("ProgramData", "chocolatey/bin"));
    } else {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"].map(PathBuf::from));
    }
    dirs
}

/// The folder of each installed version of Node.
fn newest_first(root: &Path, bin: &str) -> Vec<PathBuf> {
    let mut versions: Vec<PathBuf> = std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).collect();
    // By number: "v9" would come after "v22" by letter.
    let number = |path: &PathBuf| -> Vec<u32> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        name.trim_start_matches('v').split('.').map(|part| part.parse().unwrap_or(0)).collect()
    };
    versions.sort_by_key(|path| std::cmp::Reverse(number(path)));
    versions.into_iter().map(|v| v.join(bin)).filter(|dir| dir.is_dir()).collect()
}

fn without_repeats(dirs: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = Vec::with_capacity(dirs.len());
    for dir in dirs {
        if !dir.as_os_str().is_empty() && !seen.contains(&dir) {
            seen.push(dir);
        }
    }
    seen
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Instant;

    fn shell(name: &str, body: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("genshorts-{name}-{}", std::process::id()));
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn the_shell_is_asked_only_when_no_shell_had_a_say() {
        assert!(is_bare(OsStr::new("/usr/bin:/bin:/usr/sbin:/sbin")), "what Finder gives");
        assert!(is_bare(OsStr::new("")));
        assert!(!is_bare(OsStr::new("/opt/homebrew/bin:/usr/bin:/bin")));
    }

    #[test]
    fn a_noisy_profile_still_gives_its_path() {
        // What `-ilc COMMAND` is to a shell, with a greeting before it and a job left running after.
        let noisy = shell("noisy", "echo 'Welcome back!'; PATH=/my/node/bin:$PATH; export PATH; sleep 20 & eval \"$2\"");
        let started = Instant::now();
        let path = ask_shell(&noisy, Duration::from_secs(5)).unwrap();
        assert!(path.to_string_lossy().starts_with("/my/node/bin:"), "{path:?}");
        assert!(started.elapsed() < Duration::from_secs(4), "it didn't wait for the job");

        let stuck = shell("stuck", "sleep 20");
        let started = Instant::now();
        assert_eq!(ask_shell(&stuck, Duration::from_millis(300)), None);
        assert!(started.elapsed() < Duration::from_secs(4));
        for file in [noisy, stuck] {
            std::fs::remove_file(file).unwrap();
        }
    }

    #[test]
    fn a_program_finds_what_is_beside_it() {
        let path = for_program(Path::new("/somewhere/node-22/bin/gemini")).unwrap();
        let dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
        assert_eq!(dirs[0], Path::new("/somewhere/node-22/bin"));
        assert!(dirs.contains(&PathBuf::from("/usr/bin")) && dirs.contains(&PathBuf::from("/opt/homebrew/bin")));
    }

    #[test]
    fn the_newest_node_comes_first() {
        let root = std::env::temp_dir().join(format!("genshorts-nodes-{}", std::process::id()));
        for version in ["v9.11.2", "v22.3.0", "v20.10.1", "v20.9.0"] {
            std::fs::create_dir_all(root.join(version).join("bin")).unwrap();
        }
        let found: Vec<String> = newest_first(&root, "bin")
            .iter()
            .filter_map(|p| Some(p.parent()?.file_name()?.to_string_lossy().into_owned()))
            .collect();
        assert_eq!(found, ["v22.3.0", "v20.10.1", "v20.9.0", "v9.11.2"]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
