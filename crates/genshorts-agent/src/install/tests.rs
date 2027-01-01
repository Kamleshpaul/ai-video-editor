use super::*;
use std::cell::Cell;
use std::collections::HashMap;

const MAC: Computer = Computer { windows: false, arm: true };
const INTEL: Computer = Computer { windows: false, arm: false };
const PC: Computer = Computer { windows: true, arm: false };
const PC_ARM: Computer = Computer { windows: true, arm: true };

#[test]
fn every_agent_has_an_official_way_on_every_computer() {
    let official = [
        "https://chatgpt.com/", "https://cursor.com/", "https://github.com/anomalyco/opencode/", "https://github.com/github/copilot-cli/",
        "https://dev.meta.ai/",
    ];
    for on in [MAC, INTEL, PC, PC_ARM] {
        for kind in AgentKind::ALL {
            let offer = offer_for(kind, on);
            assert!(!offer.maker.is_empty() && (100..700).contains(&offer.megabytes), "{kind:?} {offer:?}");
            assert_eq!(offer.needs_node, matches!(way(kind, on), Way::Npm { .. }), "Node is only asked for when nothing else will do");
            match way(kind, on) {
                Way::Script { url } | Way::Release { base: url, .. } => assert!(official.iter().any(|o| url.starts_with(o)), "{url}"),
                _ => {}
            }
        }
    }
    assert_eq!(way(AgentKind::Claude, INTEL), Way::Claude { platform: "darwin-x64" });
    assert_eq!(way(AgentKind::Claude, PC), Way::Claude { platform: "win32-x64" });
    assert_eq!(way(AgentKind::Codex, MAC), Way::Codex { target: "aarch64-apple-darwin" });
    assert_eq!(way(AgentKind::Codex, PC_ARM), Way::Script { url: "https://chatgpt.com/codex/install.ps1" });
    let Way::Release { file, .. } = way(AgentKind::Copilot, PC_ARM) else { panic!() };
    assert_eq!(file, "copilot-win32-arm64.zip");
}

#[test]
fn what_went_wrong_is_told_plainly() {
    assert_eq!(plain_reason("curl: (6) Could not resolve host: claude.ai"), "no internet connection");
    assert_eq!(plain_reason("curl: (23) Failure writing output to destination"), "it couldn't be saved. Is the disk full?");
    assert_eq!(plain_reason("curl: (99) what"), "the download failed (curl 99)");
    assert_eq!(plain_reason(""), "the download failed");
    assert_eq!(last_line("one\nkey sk-ant-api03-FAKE0123456789\n\n"), ": key [redacted]");
}

#[test]
fn only_versions_and_sums_are_taken_for_them() {
    assert!(is_version("2.1.358") && is_version("0.181.0-alpha.2"));
    for bad in ["", "latest", "2.1", "../../1.2.3", "1.2.3/../x", "<!doctype html>", "1.2.3 4"] {
        assert!(!is_version(bad), "{bad}");
    }
    let sum = "A".repeat(64);
    let list = format!("{}  other.zip\n{sum} *the.zip\nshort  bad.zip\n", "b".repeat(64));
    assert_eq!(published_sum(&list, "the.zip"), Some("a".repeat(64)));
    assert_eq!(published_sum(&list, "bad.zip"), None);
}

#[cfg(unix)]
mod on_a_mac {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Answers from a list. Files arrive in two halves, with a look at `stop` between them.
    #[derive(Default)]
    struct FakeWeb(HashMap<String, Vec<u8>>);

    impl FakeWeb {
        fn with(mut self, url: &str, body: impl Into<Vec<u8>>) -> Self {
            self.0.insert(url.into(), body.into());
            self
        }
    }

    impl Web for FakeWeb {
        fn text(&self, url: &str, _: &dyn Fn() -> bool) -> Result<String, NotInstalled> {
            self.0.get(url).map(|b| String::from_utf8_lossy(b).into_owned()).ok_or_else(|| "no internet connection".into())
        }

        fn file(&self, url: &str, to: &Path, stop: &dyn Fn() -> bool) -> Result<(), NotInstalled> {
            let body = self.0.get(url).ok_or("no internet connection")?;
            std::fs::write(to, &body[..body.len() / 2])?;
            if stop() {
                return Err(NotInstalled::Stopped);
            }
            Ok(std::fs::write(to, body)?)
        }
    }

    struct Home(PathBuf);

    impl Home {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("genshorts-install-test-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("made")).unwrap();
            Self(dir)
        }

        fn places(&self) -> Places {
            let home = self.0.join("home");
            std::fs::create_dir_all(&home).unwrap();
            Places { caches: home.join("Library/Caches"), local: home.join("Local"), codex: home.join(".codex"), home }
        }

        /// An archive with these programs in it, and its sum.
        fn archive(&self, name: &str, files: &[(&str, &str)]) -> (Vec<u8>, String) {
            let from = self.0.join("made").join(name.replace('.', "-"));
            for (file, script) in files {
                let path = from.join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, script).unwrap();
                std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
            }
            let to = self.0.join("made").join(name);
            let done = Command::new("/usr/bin/tar").arg("-acf").arg(&to).arg("-C").arg(&from).arg(".").status().unwrap();
            assert!(done.success());
            let bytes = std::fs::read(to).unwrap();
            let sum = rune_sha::hex_lower(&rune_sha::sha256(&bytes));
            (bytes, sum)
        }

        /// Every file and link under the home folder.
        fn left(&self) -> Vec<String> {
            fn walk(dir: &Path, all: &mut Vec<String>) {
                for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                    if entry.file_type().unwrap().is_dir() { walk(&entry.path(), all) } else { all.push(entry.path().display().to_string()) }
                }
            }
            let mut all = Vec::new();
            walk(&self.0.join("home"), &mut all);
            all
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const WORKS: &str = "#!/bin/sh\necho 1.2.3\n";

    fn install(kind: AgentKind, home: &Home, web: &FakeWeb, stop: &dyn Fn() -> bool) -> (Result<PathBuf, NotInstalled>, Vec<Step>) {
        let steps = RefCell::new(Vec::new());
        let done = Work { kind, on: MAC, places: &home.places(), web, stop, tell: &|s| steps.borrow_mut().push(s) }.run();
        (done, steps.into_inner())
    }

    fn opencode(body: Vec<u8>, sum: &str) -> FakeWeb {
        let base = "https://github.com/anomalyco/opencode/releases/latest/download";
        FakeWeb::default()
            .with(&format!("{base}/SHA256SUMS"), format!("{sum}  opencode-darwin-arm64.zip\n"))
            .with(&format!("{base}/opencode-darwin-arm64.zip"), body)
    }

    #[test]
    fn a_release_is_checked_and_then_put_in_its_place() {
        let home = Home::new("release");
        let (zip, sum) = home.archive("opencode.zip", &[("opencode", WORKS)]);
        let (done, steps) = install(AgentKind::OpenCode, &home, &opencode(zip, &sum), &|| false);
        let program = done.unwrap();
        assert_eq!(program, home.places().home.join(".opencode/bin/opencode"));
        assert!(is_executable(&program));
        assert_eq!(home.left().len(), 1, "nothing but the program: {:?}", home.left());
        assert!(matches!(steps[1], Step::Downloading(0, total) if total > 100 * MB) && steps.last() == Some(&Step::Finishing));
        // A second press finds it there.
        assert_eq!(install(AgentKind::OpenCode, &home, &FakeWeb::default(), &|| false).0, Ok(program));
    }

    #[test]
    fn nothing_stays_of_one_that_failed() {
        let home = Home::new("failed");
        let (zip, sum) = home.archive("opencode.zip", &[("opencode", WORKS)]);
        let why = |web: &FakeWeb| match install(AgentKind::OpenCode, &home, web, &|| false).0 {
            Err(NotInstalled::Failed(why)) => why,
            other => panic!("{other:?}"),
        };
        assert_eq!(why(&FakeWeb::default()), "no internet connection");
        assert!(why(&opencode(zip.clone(), &"0".repeat(64))).contains("damaged"));
        assert!(why(&opencode(zip, "")).contains("list"), "without a sum it isn't used");
        let (broken, its_sum) = home.archive("broken.zip", &[("opencode", "#!/bin/sh\nexit 1\n")]);
        assert!(why(&opencode(broken, &its_sum)).contains("doesn't start"));
        let (other, its_sum) = home.archive("other.zip", &[("readme", WORKS)]);
        assert!(why(&opencode(other, &its_sum)).contains("isn't in the file"));
        assert_eq!(home.left(), Vec::<String>::new());
        assert_ne!(sum, its_sum);
    }

    #[test]
    fn nothing_stays_of_one_that_was_stopped() {
        let home = Home::new("stopped");
        let (zip, sum) = home.archive("opencode.zip", &[("opencode", WORKS)]);
        let web = opencode(zip, &sum);
        // At every point where it looks whether to go on.
        let mut times = 0;
        for n in 0..50 {
            let asked = Cell::new(0);
            let (done, steps) = install(AgentKind::OpenCode, &home, &web, &|| asked.replace(asked.get() + 1) >= n);
            if done.is_ok() {
                break;
            }
            assert_eq!(done, Err(NotInstalled::Stopped));
            assert!(!steps.contains(&Step::Finishing), "it can't be stopped after that");
            assert_eq!(home.left(), Vec::<String>::new(), "stopped the {n}th time it asked");
            times += 1;
        }
        assert!(times >= 4, "{times}");
    }

    #[test]
    fn claude_is_fetched_by_its_manifest_and_installs_itself() {
        let home = Home::new("claude");
        let program = "#!/bin/sh\n[ \"$1\" = install ] || { echo 9.8.7; exit; }\nmkdir -p \"$HOME/.local/bin\"\ncp \"$0\" \"$HOME/.local/bin/claude\"\n";
        let sum = rune_sha::hex_lower(&rune_sha::sha256(program.as_bytes()));
        let base = "https://downloads.claude.ai/claude-code-releases";
        let manifest = format!(r#"{{"platforms":{{"darwin-arm64":{{"checksum":"{sum}","size":1}}}}}}"#);
        let web = || {
            FakeWeb::default()
                .with(&format!("{base}/latest"), "9.8.7\n")
                .with(&format!("{base}/9.8.7/manifest.json"), manifest.clone())
                .with(&format!("{base}/9.8.7/darwin-arm64/claude"), program)
        };
        let blocked = web().with(&format!("{base}/latest"), "<html>not in your country</html>");
        let (done, _) = install(AgentKind::Claude, &home, &blocked, &|| false);
        assert!(matches!(&done, Err(NotInstalled::Failed(why)) if why.contains("country")), "{done:?}");
        assert_eq!(home.left(), Vec::<String>::new());

        let (done, _) = install(AgentKind::Claude, &home, &web(), &|| false);
        assert_eq!(done, Ok(home.places().home.join(".local/bin/claude")));
        assert_eq!(home.left().len(), 1, "{:?}", home.left());
    }

    fn codex(home: &Home, program: &str) -> FakeWeb {
        let files = [("bin/codex", program), ("bin/codex-code-mode-host", WORKS), ("codex-package.json", "{}")];
        let (archive, sum) = home.archive("codex.tar.gz", &files);
        let base = "https://github.com/openai/codex/releases/download/rust-v1.2.3";
        FakeWeb::default()
            .with("https://registry.npmjs.org/@openai/codex/latest", r#"{"name":"@openai/codex","version":"1.2.3"}"#)
            .with(&format!("{base}/codex-package_SHA256SUMS"), format!("{sum}  codex-package-aarch64-apple-darwin.tar.gz\n"))
            .with(&format!("{base}/codex-package-aarch64-apple-darwin.tar.gz"), archive)
    }

    #[test]
    fn codex_lies_as_its_own_script_lays_it() {
        let home = Home::new("codex");
        let (done, _) = install(AgentKind::Codex, &home, &codex(&home, "#!/bin/sh\nexit 1\n"), &|| false);
        assert!(done.is_err());
        assert_eq!(home.left(), Vec::<String>::new());

        let (done, _) = install(AgentKind::Codex, &home, &codex(&home, WORKS), &|| false);
        let places = home.places();
        assert_eq!(done, Ok(places.home.join(".local/bin/codex")));
        let root = places.codex.join("packages/standalone");
        assert_eq!(std::fs::read_link(root.join("current")).unwrap(), root.join("releases/1.2.3-aarch64-apple-darwin"));
        assert_eq!(std::fs::read_link(places.home.join(".local/bin/codex")).unwrap(), root.join("current/bin/codex"));
        assert!(is_executable(&root.join("current/codex")));
        assert_eq!(std::fs::read_dir(&places.caches).unwrap().count(), 0);
    }

    #[test]
    fn a_script_that_is_stopped_takes_its_helpers_with_it() {
        let home = Home::new("script");
        let url = "https://cursor.com/install";
        let filler = "# a line\n".repeat(20);
        let slow = format!("#!/bin/bash\n{filler}trap 'rm -f \"$HOME/half\"' EXIT\ntouch \"$HOME/half\"\nsleep 20\n");
        let began = std::time::Instant::now();
        let stop = || began.elapsed() > Duration::from_millis(600);
        let (done, steps) = install(AgentKind::Cursor, &home, &FakeWeb::default().with(url, slow), &stop);
        assert_eq!(done, Err(NotInstalled::Stopped));
        assert!(steps.contains(&Step::Working) && began.elapsed() < Duration::from_secs(3));
        assert_eq!(home.left(), Vec::<String>::new());

        let sorry = FakeWeb::default().with(url, format!("<html>{filler}</html>"));
        assert!(matches!(install(AgentKind::Cursor, &home, &sorry, &|| false).0, Err(NotInstalled::Failed(_))));
        let fails = FakeWeb::default().with(url, format!("#!/bin/bash\n{filler}echo 'no such platform' >&2; exit 1\n"));
        let Err(NotInstalled::Failed(why)) = install(AgentKind::Cursor, &home, &fails, &|| false).0 else { panic!() };
        assert_eq!(why, "its installer failed: no such platform");
        let lies = FakeWeb::default().with(url, format!("#!/bin/bash\n{filler}exit 0\n"));
        assert!(matches!(install(AgentKind::Cursor, &home, &lies, &|| false).0, Err(NotInstalled::Failed(why)) if why.contains("isn't there")));
    }

    #[test]
    fn a_muse_launcher_without_its_program_is_not_muse() {
        let home = Home::new("muse");
        let url = "https://dev.meta.ai/install.sh";
        let filler = "# a real script is longer\n".repeat(30);
        let launcher = "mkdir -p \"$HOME/.local/bin\"; printf '#!/bin/sh\\necho 1.5.5\\n' > \"$HOME/.local/bin/muse\"; chmod +x \"$HOME/.local/bin/muse\"";
        let slow = format!("#!/bin/bash\n{filler}{launcher}\nsleep 20\n");
        let began = std::time::Instant::now();
        let stop = || began.elapsed() > Duration::from_millis(600);
        assert_eq!(install(AgentKind::Muse, &home, &FakeWeb::default().with(url, slow), &stop).0, Err(NotInstalled::Stopped));
        assert_eq!(home.left(), Vec::<String>::new());

        let whole = format!("#!/bin/bash\n{filler}[ \"$MUSE_LOGIN\" = 0 ] || exit 1\n{launcher}\necho 1.5.5-R1 > \"$HOME/.local/bin/.muse-version\"\n");
        let program = install(AgentKind::Muse, &home, &FakeWeb::default().with(url, whole), &|| false).0.unwrap();
        assert!(program.ends_with(".local/bin/muse"));
        assert_eq!(install(AgentKind::Muse, &home, &FakeWeb::default(), &|| false).0, Ok(program), "it is there already");
    }

    #[test]
    fn npm_installs_into_a_folder_of_its_own() {
        let home = Home::new("npm");
        let npm = home.0.join("npm");
        // `npm install --global … --prefix DIR PACKAGE`: the program is a link, as npm makes it.
        let script = "#!/bin/sh\nwhile [ \"$1\" != --prefix ]; do shift; done\nmkdir -p \"$2/bin\" \"$2/lib\"\nprintf '#!/bin/sh\\necho 0.1.0\\n' > \"$2/lib/gemini.js\"\nchmod +x \"$2/lib/gemini.js\"\nln -s ../lib/gemini.js \"$2/bin/gemini\"\n";
        std::fs::write(&npm, script).unwrap();
        std::fs::set_permissions(&npm, PermissionsExt::from_mode(0o755)).unwrap();
        let places = home.places();
        let staging = Staging::new(&places.caches, AgentKind::Gemini).unwrap();
        let program = places.program(AgentKind::Gemini, MAC);
        let work = Work { kind: AgentKind::Gemini, on: MAC, places: &places, web: &FakeWeb::default(), stop: &|| false, tell: &|_| {} };
        work.npm_with(&npm, &staging, "@google/gemini-cli", &program).unwrap();
        drop(staging);
        assert!(is_executable(&program));
        assert_eq!(std::fs::read_dir(&places.caches).unwrap().count(), 0);
    }
}

/// Installs for real, into a temporary home. By hand, one at a time:
/// `GENSHORTS_INSTALL=Claude cargo test -p genshorts-agent really_installs -- --ignored --nocapture`.
/// `GENSHORTS_INSTALL_FILE` is the big file if it is here already.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "downloads hundreds of megabytes"]
fn really_installs() {
    struct Have(Option<PathBuf>);
    impl Web for Have {
        fn text(&self, url: &str, stop: &dyn Fn() -> bool) -> Result<String, NotInstalled> {
            println!("reads {url}");
            Curl.text(url, stop)
        }
        fn file(&self, url: &str, to: &Path, stop: &dyn Fn() -> bool) -> Result<(), NotInstalled> {
            println!("gets {url}");
            match &self.0 {
                Some(file) => std::fs::copy(file, to).map(drop).map_err(Into::into),
                None => Curl.file(url, to, stop),
            }
        }
    }
    let wanted = std::env::var("GENSHORTS_INSTALL").unwrap();
    let kind = AgentKind::ALL.into_iter().find(|k| format!("{k:?}") == wanted).unwrap();
    let home = std::env::temp_dir().join(format!("genshorts-real-install-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let places = Places { caches: home.join("Library/Caches"), local: home.join("Local"), codex: home.join(".codex"), home: home.clone() };
    let on = Computer::this().unwrap();

    // Changing one's mind after a moment, over the real connection.
    let got = Cell::new(0);
    let script = Cell::new(None);
    let tell = |step| match step {
        Step::Downloading(bytes, _) => got.set(bytes),
        Step::Working => script.set(Some(std::time::Instant::now())),
        _ => {}
    };
    let stop = || got.get() > 0 || script.get().is_some_and(|at| at.elapsed() > Duration::from_secs(6));
    let stopped = Work { kind, on, places: &places, web: &Curl, stop: &stop, tell: &tell }.run();
    println!("stopped after {} bytes: {stopped:?}", got.get());
    assert_eq!(stopped, Err(NotInstalled::Stopped));
    assert_eq!(std::fs::read_dir(&places.caches).unwrap().count(), 0);
    assert!(!is_executable(&places.program(kind, on)));

    let web = Have(std::env::var_os("GENSHORTS_INSTALL_FILE").map(PathBuf::from));
    let began = std::time::Instant::now();
    let done = Work { kind, on, places: &places, web: &web, stop: &|| false, tell: &|step| println!("{step:?}") }.run();
    let program = done.unwrap();
    println!("{} in {:?}: {:?}", program.display(), began.elapsed(), crate::detect::run_quick(&program, &["--version"], FIRST_START));
    assert_eq!(std::fs::read_dir(&places.caches).unwrap().filter(|e| e.as_ref().is_ok_and(|e| e.file_name().to_string_lossy().starts_with(STAGING))).count(), 0);
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn what_is_installed_is_found_without_a_restart() {
    let (Some(places), Some(on)) = (Places::real(), Computer::this()) else { return };
    let looked_in = crate::path::usual_places();
    for kind in AgentKind::ALL {
        let program = places.program(kind, on);
        assert!(looked_in.iter().any(|dir| Some(dir.as_path()) == program.parent()), "{kind:?}: {program:?}");
    }
}
