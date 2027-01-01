//! Getting an agent from its makers when it isn't here. Nothing is fetched before the person asks,
//! all of it is checked before it is run, and it only takes its place once it is whole: stopping,
//! or a broken connection, leaves no trace. Never as an administrator.
//!
//! Most come as the same file their makers' own install script would fetch, so that there is
//! something to show while it arrives. Where that script does more than we could check here, it is
//! run itself.
use crate::detect::{AgentKind, find_binary, is_executable, run_command};
use crate::helper::listen;
use crate::proc::{command, redact_secrets};
use rune_sha::{Sha256, Sha512};
use serde_json::Value;
use std::cell::RefCell;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

const MB: u64 = 1_000_000;
/// The first start of a new program is slow: the system looks through all of it.
const FIRST_START: Duration = Duration::from_secs(60);
const STAGING: &str = ".genshorts-install-";
const SCRIPT_PATIENCE: Duration = Duration::from_secs(20 * 60);

/// What pressing Install would fetch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    /// "Anthropic".
    pub maker: &'static str,
    /// Roughly.
    pub megabytes: u64,
    /// It is written for Node, which has to be here already.
    pub needs_node: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Starting,
    /// Bytes so far, and about how many there are in all.
    Downloading(u64, u64),
    /// The maker's own installer is at work, and doesn't say how far it is.
    Working,
    Checking,
    /// Putting it in its place, which takes a moment and can't be stopped.
    Finishing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotInstalled {
    Stopped,
    NeedsNode,
    /// The rest of a sentence: "no internet connection".
    Failed(String),
}

impl From<String> for NotInstalled {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

impl From<&str> for NotInstalled {
    fn from(why: &str) -> Self {
        Self::Failed(why.into())
    }
}

impl From<std::io::Error> for NotInstalled {
    fn from(e: std::io::Error) -> Self {
        Self::Failed(match e.kind() {
            std::io::ErrorKind::StorageFull => "the disk is full".into(),
            std::io::ErrorKind::PermissionDenied => "this account isn't allowed to write there".into(),
            _ => e.to_string(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Computer {
    windows: bool,
    arm: bool,
}

impl Computer {
    /// None: no agent is offered for it.
    fn this() -> Option<Self> {
        let arm = match std::env::consts::ARCH {
            "aarch64" => true,
            "x86_64" => false,
            _ => return None,
        };
        (cfg!(windows) || cfg!(target_os = "macos")).then_some(Self { windows: cfg!(windows), arm })
    }

    fn pick<T>(self, mac_arm: T, mac_intel: T, windows_arm: T, windows_intel: T) -> T {
        match (self.windows, self.arm) {
            (false, true) => mac_arm,
            (false, false) => mac_intel,
            (true, true) => windows_arm,
            (true, false) => windows_intel,
        }
    }
}

/// How an agent is got.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Way {
    /// The version, then a manifest with sums, then the program, which puts itself in its place.
    Claude { platform: &'static str },
    /// The package OpenAI's script installs on a Mac, laid out as that script does.
    Codex { target: &'static str },
    /// A file of the newest release and the list of sums published with it.
    Release { base: &'static str, file: &'static str, sums: &'static str, program: &'static str },
    /// A small file says where the newest one is, and its sum.
    Antigravity { manifest: &'static str },
    /// The maker's own script, which checks what it fetches.
    Script { url: &'static str },
    Npm { package: &'static str },
}

fn way(kind: AgentKind, on: Computer) -> Way {
    match kind {
        AgentKind::Claude => Way::Claude { platform: on.pick("darwin-arm64", "darwin-x64", "win32-arm64", "win32-x64") },
        AgentKind::Codex if on.windows => Way::Script { url: "https://chatgpt.com/codex/install.ps1" },
        AgentKind::Codex => Way::Codex { target: if on.arm { "aarch64-apple-darwin" } else { "x86_64-apple-darwin" } },
        AgentKind::OpenCode => Way::Release {
            base: "https://github.com/anomalyco/opencode/releases/latest/download",
            // "baseline" also runs on processors from before 2013.
            file: on.pick("opencode-darwin-arm64.zip", "opencode-darwin-x64-baseline.zip", "opencode-windows-arm64.zip", "opencode-windows-x64-baseline.zip"),
            sums: "SHA256SUMS",
            program: "opencode",
        },
        AgentKind::Copilot => Way::Release {
            base: "https://github.com/github/copilot-cli/releases/latest/download",
            file: on.pick("copilot-darwin-arm64.tar.gz", "copilot-darwin-x64.tar.gz", "copilot-win32-arm64.zip", "copilot-win32-x64.zip"),
            sums: "SHA256SUMS.txt",
            program: "copilot",
        },
        AgentKind::Antigravity => Way::Antigravity { manifest: on.pick("darwin_arm64", "darwin_amd64", "windows_arm64", "windows_amd64") },
        AgentKind::Cursor => Way::Script { url: if on.windows { "https://cursor.com/install?win32=true" } else { "https://cursor.com/install" } },
        AgentKind::Muse => Way::Script { url: if on.windows { "https://dev.meta.ai/install.ps1" } else { "https://dev.meta.ai/install.sh" } },
        AgentKind::Gemini => Way::Npm { package: "@google/gemini-cli" },
    }
}

/// What could be installed here. None: only the written hint can help.
pub fn offer(kind: AgentKind) -> Option<Offer> {
    Some(offer_for(kind, Computer::this()?))
}

fn offer_for(kind: AgentKind, on: Computer) -> Offer {
    let (maker, megabytes) = match kind {
        AgentKind::Claude => ("Anthropic", on.pick(340, 320, 350, 330)),
        AgentKind::Codex => ("OpenAI", on.pick(180, 190, 195, 210)),
        AgentKind::OpenCode => ("OpenCode", on.pick(115, 115, 125, 135)),
        AgentKind::Antigravity => ("Google", on.pick(115, 120, 335, 335)),
        AgentKind::Gemini => ("Google", 125),
        AgentKind::Cursor => ("Cursor", 175),
        AgentKind::Copilot => ("GitHub", on.pick(175, 180, 165, 160)),
        AgentKind::Muse => ("Meta", on.pick(575, 605, 390, 425)),
    };
    Offer { maker, megabytes, needs_node: kind == AgentKind::Gemini }
}

/// Where things go. All of it belongs to the person.
struct Places {
    home: PathBuf,
    /// Where things can lie until they are whole, on the same disk as where they go.
    caches: PathBuf,
    /// Windows' `AppData\Local`.
    local: PathBuf,
    codex: PathBuf,
}

impl Places {
    fn real() -> Option<Self> {
        let home = std::env::home_dir().filter(|h| h.is_absolute())?;
        let folder = |var: &str| std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute());
        let local = folder("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData").join("Local"));
        let caches = if cfg!(windows) { local.clone() } else { home.join("Library").join("Caches") };
        let codex = folder("CODEX_HOME").unwrap_or_else(|| home.join(".codex"));
        Some(Self { home, caches, local, codex })
    }

    /// The program as it is found later, by [`crate::path`].
    fn program(&self, kind: AgentKind, on: Computer) -> PathBuf {
        let bin = self.home.join(".local").join("bin");
        match (kind, on.windows) {
            (AgentKind::OpenCode, windows) => self.home.join(".opencode").join("bin").join(if windows { "opencode.exe" } else { "opencode" }),
            (AgentKind::Codex, true) => self.local.join("Programs").join("OpenAI").join("Codex").join("bin").join("codex.exe"),
            (AgentKind::Antigravity, true) => self.local.join("agy").join("bin").join("agy.exe"),
            (AgentKind::Cursor, true) => self.local.join("cursor-agent").join("cursor-agent.cmd"),
            (AgentKind::Muse, true) => self.local.join("Programs").join("muse").join("muse.cmd"),
            (AgentKind::Gemini, true) => self.local.join("gemini-cli").join("gemini.cmd"),
            (kind, true) => bin.join(format!("{}.exe", kind.binary_name())),
            (kind, false) => bin.join(kind.binary_name()),
        }
    }
}

/// The internet, so that tests can do without.
trait Web {
    fn text(&self, url: &str, stop: &dyn Fn() -> bool) -> Result<String, NotInstalled>;
    fn file(&self, url: &str, to: &Path, stop: &dyn Fn() -> bool) -> Result<(), NotInstalled>;
}

struct Curl;

/// The system's own, whatever else is on the PATH.
fn system_tool(name: &str) -> PathBuf {
    if cfg!(windows) {
        let system = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
        return system.join("System32").join(format!("{name}.exe"));
    }
    Path::new("/usr/bin").join(name)
}

impl Curl {
    fn get(&self, args: &[&str], url: &str, stop: &dyn Fn() -> bool) -> Result<Vec<String>, NotInstalled> {
        let mut cmd = command(&system_tool("curl"));
        // `-q` first: ignore the person's own curl settings.
        cmd.args(["-q", "--silent", "--show-error", "--fail", "--location", "--max-redirs", "5", "--proto", "=https", "--proto-redir", "=https"])
            .args(["--connect-timeout", "15", "--speed-limit", "1000", "--speed-time", "60", "--user-agent", "video-editor/1.0"])
            .args(args)
            .args(["--url", url]);
        let mut lines = Vec::new();
        match listen(cmd, stop, &mut |line| lines.push(line.to_string())) {
            Ok(()) => Ok(lines),
            Err(_) if stop() => Err(NotInstalled::Stopped),
            Err(why) => Err(plain_reason(&why).into()),
        }
    }
}

impl Web for Curl {
    fn text(&self, url: &str, stop: &dyn Fn() -> bool) -> Result<String, NotInstalled> {
        self.get(&["--max-time", "60", "--max-filesize", "4000000"], url, stop).map(|lines| lines.join("\n"))
    }

    fn file(&self, url: &str, to: &Path, stop: &dyn Fn() -> bool) -> Result<(), NotInstalled> {
        self.get(&["--max-time", "7200", "--retry", "2", "--output", &to.to_string_lossy()], url, stop).map(drop)
    }
}

/// curl ends with "curl: (6) Could not resolve host".
fn plain_reason(said: &str) -> String {
    let number = said.rsplit_once("curl: (").and_then(|(_, rest)| rest.split(')').next()?.parse::<u32>().ok());
    match number {
        Some(6 | 7) => "no internet connection".into(),
        Some(22) => "the maker's site didn't give the file. Try again later".into(),
        Some(23) => "it couldn't be saved. Is the disk full?".into(),
        Some(18 | 28 | 52 | 55 | 56 | 92) => "the connection broke off".into(),
        Some(35 | 51 | 58 | 60) => "no safe connection to the maker's site".into(),
        Some(n) => format!("the download failed (curl {n})"),
        None => "the download failed".into(),
    }
}

/// A folder that is gone when this is, with everything in it.
struct Staging(PathBuf);

impl Staging {
    fn new(caches: &Path, kind: AgentKind) -> Result<Self, NotInstalled> {
        std::fs::create_dir_all(caches)?;
        // Left by an app that was quit in the middle. Another window may be busy with a newer one.
        let day = Duration::from_secs(24 * 3600);
        for entry in std::fs::read_dir(caches)?.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(STAGING)) {
            let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|at| SystemTime::now().duration_since(at).ok());
            if age.is_some_and(|age| age > day) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        let dir = caches.join(format!("{STAGING}{}-{}", kind.binary_name(), std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir)?;
        Ok(Self(dir))
    }

    fn folder(&self, name: &str) -> Result<PathBuf, NotInstalled> {
        let dir = self.0.join(name);
        std::fs::create_dir(&dir)?;
        Ok(dir)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// *Blocking*, for minutes. Gives the program's path. Installing one twice at once waits.
pub fn install(kind: AgentKind, stop: &dyn Fn() -> bool, tell: &dyn Fn(Step)) -> Result<PathBuf, NotInstalled> {
    let on = Computer::this().ok_or("there is none for this computer")?;
    let places = Places::real().ok_or("your home folder couldn't be found")?;
    Work { kind, on, places: &places, web: &Curl, stop, tell }.run()
}

struct Work<'a> {
    kind: AgentKind,
    on: Computer,
    places: &'a Places,
    web: &'a dyn Web,
    stop: &'a dyn Fn() -> bool,
    tell: &'a dyn Fn(Step),
}

impl Work<'_> {
    fn run(&self) -> Result<PathBuf, NotInstalled> {
        static BUSY: [Mutex<()>; AgentKind::ALL.len()] = [const { Mutex::new(()) }; AgentKind::ALL.len()];
        let at = AgentKind::ALL.iter().position(|k| *k == self.kind).unwrap_or(0);
        let _turn = BUSY[at].lock().unwrap_or_else(|e| e.into_inner());
        (self.tell)(Step::Starting);
        let program = self.places.program(self.kind, self.on);
        if self.is_whole(&program) {
            return Ok(program);
        }
        self.go_on()?;
        let empty = !program.exists();
        let staging = Staging::new(&self.places.caches, self.kind)?;
        match way(self.kind, self.on) {
            Way::Claude { platform } => self.claude(&staging, platform)?,
            Way::Codex { target } => self.codex(&staging, target, &program)?,
            Way::Release { base, file, sums, program: name } => {
                let list = self.web.text(&format!("{base}/{sums}"), self.stop)?;
                let sum = published_sum(&list, file).ok_or("its makers' list doesn't have it")?;
                let archive = self.fetch(&staging, &format!("{base}/{file}"), &Sum::Sha256(sum))?;
                self.place_from(&staging, &archive, name, &program)?;
            }
            Way::Antigravity { manifest } => self.antigravity(&staging, manifest, &program)?,
            Way::Script { url } => {
                let done = self.script(&staging, url);
                // Muse's puts a small launcher in place before it fetches the program itself.
                if empty && !self.is_whole(&program) {
                    let _ = std::fs::remove_file(&program);
                }
                done?;
            }
            Way::Npm { package } => self.npm(&staging, package, &program)?,
        }
        if !self.is_whole(&program) {
            return Err("its installer finished, but the program isn't there".into());
        }
        Ok(program)
    }

    /// Muse's launcher is nothing without the version it starts, which is named beside it.
    fn is_whole(&self, program: &Path) -> bool {
        is_executable(program) && (self.kind != AgentKind::Muse || program.with_file_name(".muse-version").is_file())
    }

    fn go_on(&self) -> Result<(), NotInstalled> {
        if (self.stop)() { Err(NotInstalled::Stopped) } else { Ok(()) }
    }

    /// Downloads a file, telling how far it is, and checks that it is the one its makers published.
    fn fetch(&self, staging: &Staging, url: &str, sum: &Sum) -> Result<PathBuf, NotInstalled> {
        let to = staging.0.join("download");
        let total = offer_for(self.kind, self.on).megabytes * MB;
        let told = RefCell::new(0);
        (self.tell)(Step::Downloading(0, total));
        let stop = || {
            let here = std::fs::metadata(&to).map_or(0, |m| m.len());
            if here / MB != *told.borrow() {
                *told.borrow_mut() = here / MB;
                (self.tell)(Step::Downloading(here, total.max(here)));
            }
            (self.stop)()
        };
        self.web.file(url, &to, &stop)?;
        (self.tell)(Step::Checking);
        self.go_on()?;
        if !sum.fits(&to)? {
            return Err("the file arrived damaged. Try again".into());
        }
        Ok(to)
    }

    fn unpack(&self, staging: &Staging, archive: &Path) -> Result<PathBuf, NotInstalled> {
        let dir = staging.folder("whole")?;
        // It also reads zips, here and on Windows.
        let mut tar = command(&system_tool("tar"));
        tar.arg("-xf").arg(archive).arg("-C").arg(&dir);
        let done = listen(tar, self.stop, &mut |_| {});
        self.go_on()?;
        done.map_err(|_| "the file couldn't be unpacked. Is the disk full?")?;
        Ok(dir)
    }

    /// A program that doesn't start must not take the place of anything.
    fn starts(&self, program: &Path) -> Result<(), NotInstalled> {
        (self.tell)(Step::Checking);
        let mut cmd = command(program);
        self.at_home(&mut cmd).arg("--version");
        let started = run_command(cmd, None, FIRST_START, |_| false).is_some_and(|(_, ok)| ok);
        self.go_on()?;
        if started { Ok(()) } else { Err("it doesn't start on this computer".into()) }
    }

    fn at_home<'c>(&self, cmd: &'c mut Command) -> &'c mut Command {
        cmd.env("HOME", &self.places.home).env("USERPROFILE", &self.places.home).env("LOCALAPPDATA", &self.places.local);
        cmd.current_dir(&self.places.home)
    }

    fn place_from(&self, staging: &Staging, archive: &Path, name: &str, to: &Path) -> Result<(), NotInstalled> {
        let whole = self.unpack(staging, archive)?;
        let name = if self.on.windows { format!("{name}.exe") } else { name.to_string() };
        let program = find_file(&whole, &name, 3).ok_or("the program isn't in the file")?;
        self.place(&program, to)
    }

    fn place(&self, program: &Path, to: &Path) -> Result<(), NotInstalled> {
        make_executable(program)?;
        self.starts(program)?;
        (self.tell)(Step::Finishing);
        std::fs::create_dir_all(to.parent().ok_or("there is no folder for it")?)?;
        Ok(std::fs::rename(program, to)?)
    }

    fn claude(&self, staging: &Staging, platform: &str) -> Result<(), NotInstalled> {
        const MAKERS: &str = "https://downloads.claude.ai/claude-code-releases";
        let strange = "the maker's site gave a strange answer. Claude may not be offered in your country";
        let version = self.web.text(&format!("{MAKERS}/latest"), self.stop)?.trim().to_string();
        if !is_version(&version) {
            return Err(strange.into());
        }
        let manifest = self.web.text(&format!("{MAKERS}/{version}/manifest.json"), self.stop)?;
        let manifest: Value = serde_json::from_str(&manifest).map_err(|_| strange)?;
        let file = &manifest["platforms"][platform];
        let sum = file["checksum"].as_str().filter(|s| is_sum(s, 64)).ok_or("there is none for this computer")?;
        let name = if self.on.windows { "claude.exe" } else { "claude" };
        let got = self.fetch(staging, &format!("{MAKERS}/{version}/{platform}/{name}"), &Sum::Sha256(sum.to_lowercase()))?;
        let program = staging.0.join(name);
        std::fs::rename(got, &program)?;
        make_executable(&program)?;
        self.starts(&program)?;
        // It copies itself to where its updates go, as it does for its makers' script.
        (self.tell)(Step::Finishing);
        let mut cmd = command(&program);
        self.at_home(&mut cmd).arg("install");
        match run_command(cmd, None, Duration::from_secs(300), |_| false) {
            Some((_, true)) => Ok(()),
            Some((said, false)) => Err(format!("its installer failed{}", last_line(&said)).into()),
            None => Err("its installer took too long".into()),
        }
    }

    fn antigravity(&self, staging: &Staging, platform: &str, to: &Path) -> Result<(), NotInstalled> {
        // The addresses in Google's own install script.
        const MAKERS: &str = "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests";
        const FILES: &str = "https://storage.googleapis.com/antigravity-public/";
        let manifest = self.web.text(&format!("{MAKERS}/{platform}.json"), self.stop)?;
        let manifest: Value = serde_json::from_str(&manifest).map_err(|_| "the maker's site gave a strange answer")?;
        let url = manifest["url"].as_str().filter(|u| u.starts_with(FILES)).ok_or("the maker's site gave a strange answer")?;
        let sum = manifest["sha512"].as_str().filter(|s| is_sum(s, 128)).ok_or("the maker's site gave a strange answer")?;
        let got = self.fetch(staging, url, &Sum::Sha512(sum.to_lowercase()))?;
        if url.ends_with(".tar.gz") {
            return self.place_from(staging, &got, "antigravity", to);
        }
        let program = staging.0.join(if self.on.windows { "agy.exe" } else { "agy" });
        std::fs::rename(got, &program)?;
        self.place(&program, to)
    }

    /// The folders and links OpenAI's script makes, so that Codex can go on to update itself.
    fn codex(&self, staging: &Staging, target: &str, to: &Path) -> Result<(), NotInstalled> {
        let newest = self.web.text("https://registry.npmjs.org/@openai/codex/latest", self.stop)?;
        let newest: Value = serde_json::from_str(&newest).unwrap_or_default();
        let version = newest["version"].as_str().filter(|v| is_version(v)).ok_or("the maker's site gave a strange answer")?;
        let base = format!("https://github.com/openai/codex/releases/download/rust-v{version}");
        let file = format!("codex-package-{target}.tar.gz");
        let list = self.web.text(&format!("{base}/codex-package_SHA256SUMS"), self.stop)?;
        let sum = published_sum(&list, &file).ok_or("its makers' list doesn't have it")?;
        let archive = self.fetch(staging, &format!("{base}/{file}"), &Sum::Sha256(sum))?;
        let whole = self.unpack(staging, &archive)?;
        self.starts(&whole.join("bin").join("codex"))?;
        link(Path::new("bin/codex"), &whole.join("codex"))?;

        (self.tell)(Step::Finishing);
        let root = self.places.codex.join("packages").join("standalone");
        let releases = root.join("releases");
        std::fs::create_dir_all(&releases)?;
        let release = releases.join(format!("{version}-{target}"));
        if release.exists() {
            // No program led to it, so it is what a broken installation left.
            std::fs::rename(&release, staging.0.join("old"))?;
        }
        std::fs::rename(&whole, &release)?;
        let current = root.join("current");
        let linked = (|| {
            link(&release, &current)?;
            let bin = to.parent().ok_or("there is no folder for it")?;
            std::fs::create_dir_all(bin)?;
            link(&current.join("bin/codex-code-mode-host"), &bin.join("codex-code-mode-host"))?;
            link(&current.join("bin/codex"), to)
        })();
        if linked.is_err() {
            let _ = std::fs::remove_dir_all(&release);
        }
        linked
    }

    fn script(&self, staging: &Staging, url: &str) -> Result<(), NotInstalled> {
        let file = staging.0.join(if self.on.windows { "install.ps1" } else { "install.sh" });
        self.web.file(url, &file, self.stop)?;
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        // A page that says sorry is not a script.
        if text.trim_start().starts_with('<') || text.lines().count() < 20 {
            return Err("the maker's site gave a strange answer".into());
        }
        if self.on.windows && !text.starts_with('\u{feff}') {
            // PowerShell takes a file without this mark for one in the old Windows alphabet.
            std::fs::write(&file, format!("\u{feff}{text}"))?;
        }
        let mut cmd = if self.on.windows {
            let mut cmd = command(&system_tool("WindowsPowerShell\\v1.0\\powershell"));
            cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]);
            cmd
        } else {
            command(Path::new("/bin/bash"))
        };
        self.at_home(cmd.arg(&file)).env("CODEX_NON_INTERACTIVE", "1").env("MUSE_LOGIN", "0").env("TMPDIR", &staging.0);
        (self.tell)(Step::Working);
        let began = std::time::Instant::now();
        let late = || began.elapsed() > SCRIPT_PATIENCE;
        let done = listen(cmd, &|| (self.stop)() || late(), &mut |_| {});
        self.go_on()?;
        done.map_err(|why| {
            let why = if late() { ": it took too long".into() } else { last_line(&why) };
            format!("its installer failed{why}").into()
        })
    }

    fn npm(&self, staging: &Staging, package: &str, to: &Path) -> Result<(), NotInstalled> {
        let dirs = crate::path::look_again();
        let Some(npm) = find_binary("npm", &dirs).filter(|_| find_binary("node", &dirs).is_some()) else {
            return Err(NotInstalled::NeedsNode);
        };
        self.npm_with(&npm, staging, package, to)
    }

    /// Into a folder of its own, which needs no administrator wherever Node is.
    fn npm_with(&self, npm: &Path, staging: &Staging, package: &str, to: &Path) -> Result<(), NotInstalled> {
        let whole = staging.folder("whole")?;
        let mut cmd = command(npm);
        cmd.args(["install", "--global", "--no-fund", "--no-audit", "--loglevel=error", "--registry=https://registry.npmjs.org/", "--prefix"])
            .arg(&whole)
            .arg(package);
        cmd.current_dir(&staging.0);
        (self.tell)(Step::Working);
        let done = listen(cmd, self.stop, &mut |_| {});
        self.go_on()?;
        done.map_err(|why| format!("npm couldn't install it{}", last_line(&why)))?;
        let name = self.kind.binary_name();
        let inside = if self.on.windows { PathBuf::from(format!("{name}.cmd")) } else { Path::new("bin").join(name) };
        self.starts(&whole.join(&inside))?;
        (self.tell)(Step::Finishing);
        let folder = if self.on.windows { self.places.local.join("gemini-cli") } else { self.places.home.join(".local/share/gemini-cli") };
        if folder.exists() {
            std::fs::rename(&folder, staging.0.join("old"))?;
        }
        std::fs::create_dir_all(folder.parent().ok_or("there is no folder for it")?)?;
        std::fs::rename(&whole, &folder)?;
        if self.on.windows {
            return Ok(());
        }
        std::fs::create_dir_all(to.parent().ok_or("there is no folder for it")?)?;
        link(&folder.join(inside), to)
    }
}

enum Sum {
    Sha256(String),
    Sha512(String),
}

impl Sum {
    fn fits(&self, file: &Path) -> std::io::Result<bool> {
        let mut file = std::fs::File::open(file)?;
        let (mut short, mut long) = (Sha256::new(), Sha512::new());
        let mut piece = vec![0; 1 << 20];
        loop {
            let n = match file.read(&mut piece) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            match self {
                Self::Sha256(_) => short.update(&piece[..n]),
                Self::Sha512(_) => long.update(&piece[..n]),
            }
        }
        Ok(match self {
            Self::Sha256(sum) => rune_sha::hex_lower(&short.finalize()) == *sum,
            Self::Sha512(sum) => rune_sha::hex_lower(&long.finalize()) == *sum,
        })
    }
}

fn is_sum(text: &str, long: usize) -> bool {
    text.len() == long && text.chars().all(|c| c.is_ascii_hexdigit())
}

/// It becomes part of an address, so nothing but a version will do.
fn is_version(text: &str) -> bool {
    text.len() < 40
        && text.split('.').count() >= 3
        && text.starts_with(|c: char| c.is_ascii_digit())
        && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
}

fn published_sum(list: &str, name: &str) -> Option<String> {
    list.lines().find_map(|line| {
        let (sum, file) = line.split_once(char::is_whitespace)?;
        (file.trim().trim_start_matches('*') == name && is_sum(sum, 64)).then(|| sum.to_lowercase())
    })
}

fn last_line(said: &str) -> String {
    let said = redact_secrets(said);
    let line = said.lines().map(str::trim).rfind(|l| !l.is_empty());
    line.map_or_else(String::new, |line| format!(": {}", line.chars().take(160).collect::<String>()))
}

fn find_file(dir: &Path, name: &str, deep: usize) -> Option<PathBuf> {
    let here = dir.join(name);
    if std::fs::symlink_metadata(&here).is_ok_and(|m| m.is_file()) {
        return Some(here);
    }
    let inside = std::fs::read_dir(dir).ok().filter(|_| deep > 0)?;
    inside.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).find_map(|e| find_file(&e.path(), name, deep - 1))
}

fn make_executable(_program: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    std::fs::set_permissions(_program, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    Ok(())
}

/// Takes the place of another link at once, and of nothing else.
#[cfg(unix)]
fn link(to: &Path, at: &Path) -> Result<(), NotInstalled> {
    let mut name = at.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}", std::process::id()));
    let beside = at.with_file_name(name);
    let _ = std::fs::remove_file(&beside);
    std::os::unix::fs::symlink(to, &beside)?;
    let placed = std::fs::rename(&beside, at);
    if placed.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    Ok(placed?)
}

/// Needs an administrator there, so nothing is installed that way.
#[cfg(not(unix))]
fn link(_to: &Path, _at: &Path) -> Result<(), NotInstalled> {
    Err("links can't be made on this computer".into())
}

#[cfg(test)]
mod tests;
