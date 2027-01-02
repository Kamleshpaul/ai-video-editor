//! "Remember my style": how the person likes their videos, kept in a file of its own and used to
//! start the next one.

use crate::captioning::all_selected;
use crate::jobs::{self, JobEvent, JobSender};
use crate::projects::Screen;
use crate::state::AppState;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use genshorts_agent::ToolReply;
use genshorts_core::{EditCommand, MAX_STYLE_NAME, MyStyle, StylePack, style_name};
use rune::{TextEdit, Tx};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

pub const NAME_KEY: &str = "my-style-name";
pub const STYLE_EXT: &str = "genshortsstyle";
const STYLE_FORMAT: &str = "genshorts-style";
const STYLE_VERSION: u32 = 1;

/// Far more than a style takes. Anything larger isn't one.
const MAX_BYTES: u64 = 256 * 1024;
const MAX_STYLES: usize = 50;
const MAX_FONTS: usize = 32;
const MAX_FONT_BYTES: usize = 16 * 1024 * 1024;
const MAX_TOTAL_FONT_BYTES: usize = 48 * 1024 * 1024;
const MAX_IMPORT_BYTES: u64 = 66 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontToAdd {
    pub display_name: String,
    pub families: Vec<String>,
    pub ext: String,
    pub hash: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PendingImport {
    pub style: MyStyle,
    pub fonts: Vec<FontToAdd>,
    pub missing_fonts: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct StyleFile {
    format: String,
    version: u32,
    style: MyStyle,
    #[serde(default)]
    fonts: Vec<BundledFont>,
}

#[derive(Serialize, Deserialize)]
struct BundledFont {
    name: String,
    data: String,
}

#[derive(Deserialize)]
struct StyleEnvelope {
    #[serde(default)]
    format: String,
    #[serde(default)]
    version: u32,
}

pub struct MyStyles {
    pub list: Vec<MyStyle>,
    /// Whether the files have been read. Before that, nothing may be written over them.
    pub loaded: bool,
    waiting: Vec<(MyStyle, Option<Sender<ToolReply>>)>,
    pub folder: PathBuf,
    /// The name being typed for the style of this project.
    pub naming: Option<TextEdit>,
    /// The one to delete, once the person has said they're sure.
    pub deleting: Option<String>,
    /// An imported `.genshortsstyle` file waiting for the person to confirm.
    pub importing: Option<PendingImport>,
}

impl Default for MyStyles {
    fn default() -> Self {
        Self {
            list: Vec::new(),
            loaded: false,
            waiting: Vec::new(),
            folder: jobs::support_dir().join("My styles"),
            naming: None,
            deleting: None,
            importing: None,
        }
    }
}

impl MyStyles {
    pub fn named(&self, name: &str) -> Option<&MyStyle> {
        let key = key(name);
        self.list.iter().find(|s| self::key(&s.name) == key)
    }
}

/// What a style's file is called. Names with the same one are the same style.
fn key(name: &str) -> String {
    let name = jobs::file_name(&style_name(name)).to_lowercase();
    if name.is_empty() { "my style".into() } else { name }
}

fn path_of(folder: &Path, name: &str) -> PathBuf {
    folder.join(format!("{}.json", key(name)))
}

pub fn fonts_dir(folder: &Path) -> PathBuf {
    folder.join("fonts")
}

pub fn is_style_file(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(STYLE_EXT))
}

pub fn suggested_export_name(name: &str) -> String {
    let base = jobs::file_name(&style_name(name));
    format!("{}.{STYLE_EXT}", if base.is_empty() { "My style" } else { &base })
}

pub fn with_style_ext(path: PathBuf) -> PathBuf {
    if is_style_file(&path) {
        return path;
    }
    let mut name = path.into_os_string();
    name.push(format!(".{STYLE_EXT}"));
    PathBuf::from(name)
}

/// `wanted`, or the first of `"{wanted} 2"`, `"{wanted} 3"`... that isn't taken, within `MAX_STYLE_NAME`.
pub fn free_style_name(existing: &[MyStyle], wanted: &str) -> String {
    let base = style_name(wanted);
    let taken = |candidate: &str| {
        let k = key(candidate);
        existing.iter().any(|s| key(&s.name) == k)
    };
    if !taken(&base) {
        return base;
    }
    for n in 2..10_000 {
        let suffix = format!(" {n}");
        let keep = MAX_STYLE_NAME.saturating_sub(suffix.chars().count());
        let prefix: String = base.chars().take(keep).collect();
        let candidate = format!("{}{suffix}", prefix.trim_end());
        if !taken(&candidate) {
            return candidate;
        }
    }
    base
}

fn short_label(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() { "font".into() } else { trimmed.to_string() }
}

/// Reduces a font file name from either OS to a safe plain file name and lowercase extension.
/// Refuses anything other than `.ttf`, `.otf`, or `.ttc`.
fn safe_font_name(raw: &str) -> Result<(String, String), String> {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let shown = short_label(base);
    let (raw_stem, raw_ext) = base
        .rsplit_once('.')
        .ok_or_else(|| format!("“{shown}” isn't a supported font file (.ttf, .otf, or .ttc)."))?;
    let ext = raw_ext.trim().to_ascii_lowercase();
    if !matches!(ext.as_str(), "ttf" | "otf" | "ttc") {
        return Err(format!("“{shown}” isn't a supported font file (.ttf, .otf, or .ttc)."));
    }
    let clean_stem = jobs::file_name(raw_stem);
    let stem = if clean_stem.is_empty() { "font" } else { &clean_stem };
    Ok((format!("{stem}.{ext}"), ext))
}

fn missing_font_families(style: &MyStyle, bundled: &[String], installed: &[genshorts_media::FontInfo]) -> Vec<String> {
    let mut missing: Vec<String> = Vec::new();
    for family in [&style.pack.caption.font, &style.pack.title.font] {
        let name = family.trim();
        if name.is_empty() {
            continue;
        }
        let in_bundled = bundled.iter().any(|f| f.eq_ignore_ascii_case(name));
        let in_system = installed.iter().any(|f| f.family.eq_ignore_ascii_case(name));
        if !in_bundled && !in_system && !missing.iter().any(|m| m.eq_ignore_ascii_case(name)) {
            missing.push(name.to_string());
        }
    }
    missing
}

/// *Blocking.* Writes a shareable `.genshortsstyle` file with no local paths. Returns the display
/// names of any font files that could not be included.
pub fn export_style_file(style: &MyStyle, dest: &Path) -> Result<Vec<String>, String> {
    let mut exported = style.clone();
    let source_fonts = std::mem::take(&mut exported.pack.font_files);
    exported = exported.checked().map_err(|e| format!("Couldn't export this style: {e}"))?;

    let mut bundled = Vec::new();
    let mut skipped = Vec::new();
    let mut seen_hashes = HashSet::new();
    let mut total_bytes = 0usize;

    for path in source_fonts {
        let raw_name = path.file_name().map_or_else(|| "font".to_string(), |n| n.to_string_lossy().into_owned());
        let (display_name, _) = match safe_font_name(&raw_name) {
            Ok(pair) => pair,
            Err(_) => {
                skipped.push(short_label(&raw_name));
                continue;
            }
        };
        if bundled.len() >= MAX_FONTS {
            skipped.push(display_name);
            continue;
        }
        let Ok(meta) = std::fs::metadata(&path) else {
            skipped.push(display_name);
            continue;
        };
        if !meta.is_file() || meta.len() > MAX_FONT_BYTES as u64 {
            skipped.push(display_name);
            continue;
        }
        let mut bytes = Vec::new();
        let read_ok = std::fs::File::open(&path)
            .and_then(|f| f.take(MAX_FONT_BYTES as u64 + 1).read_to_end(&mut bytes))
            .is_ok();
        if !read_ok || bytes.len() > MAX_FONT_BYTES {
            skipped.push(display_name);
            continue;
        }
        let Some(next_total) = total_bytes.checked_add(bytes.len()).filter(|n| *n <= MAX_TOTAL_FONT_BYTES) else {
            skipped.push(display_name);
            continue;
        };
        if genshorts_media::font_families_in(&bytes).is_err() {
            skipped.push(display_name);
            continue;
        }
        let hash = rune_sha::hex_lower(&rune_sha::sha256(&bytes));
        if !seen_hashes.insert(hash) {
            continue;
        }
        total_bytes = next_total;
        bundled.push(BundledFont { name: display_name, data: STANDARD.encode(&bytes) });
    }

    let file = StyleFile {
        format: STYLE_FORMAT.into(),
        version: STYLE_VERSION,
        style: exported,
        fonts: bundled,
    };
    let json = serde_json::to_vec(&file).map_err(|e| format!("Couldn't prepare the style file: {e}"))?;
    jobs::write_whole(dest, &json).map_err(|e| format!("Couldn't write the style file: {e}"))?;
    Ok(skipped)
}

#[derive(Clone, Copy)]
struct ImportLimits {
    max_file_bytes: u64,
    max_fonts: usize,
    max_font_bytes: usize,
    max_total_font_bytes: usize,
}

impl Default for ImportLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: MAX_IMPORT_BYTES,
            max_fonts: MAX_FONTS,
            max_font_bytes: MAX_FONT_BYTES,
            max_total_font_bytes: MAX_TOTAL_FONT_BYTES,
        }
    }
}

/// *Blocking.* Reads and validates an untrusted `.genshortsstyle` file without writing anything.
pub fn read_style_file(path: &Path) -> Result<PendingImport, String> {
    let installed = genshorts_media::families();
    read_style_file_with(path, ImportLimits::default(), &installed)
}

fn read_style_file_with(
    path: &Path,
    limits: ImportLimits,
    installed: &[genshorts_media::FontInfo],
) -> Result<PendingImport, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("Couldn't open that style file: {e}"))?;
    if !meta.is_file() {
        return Err("That isn't a style file.".into());
    }
    if meta.len() > limits.max_file_bytes {
        return Err("That style file is too large to open.".into());
    }
    let mut raw = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(limits.max_file_bytes + 1).read_to_end(&mut raw))
        .map_err(|e| format!("Couldn't read that style file: {e}"))?;
    if raw.len() as u64 > limits.max_file_bytes {
        return Err("That style file is too large to open.".into());
    }
    let envelope: StyleEnvelope = serde_json::from_slice(&raw)
        .map_err(|_| "That isn't a Genshorts style file.".to_string())?;
    if envelope.format != STYLE_FORMAT || envelope.version == 0 {
        return Err("That isn't a Genshorts style file.".into());
    }
    if envelope.version > STYLE_VERSION {
        return Err("This style was made with a newer version of Genshorts. Update Genshorts to open it.".into());
    }
    let file: StyleFile = serde_json::from_slice(&raw)
        .map_err(|_| "That style file looks damaged and couldn't be opened.".to_string())?;
    if file.fonts.len() > limits.max_fonts {
        return Err(format!("That style has too many fonts (at most {}).", limits.max_fonts));
    }

    let mut style = file.style;
    // Never trust paths stored inside an imported style file.
    style.pack.font_files.clear();
    let style = style.checked().map_err(|e| format!("That style can't be used: {e}"))?;

    let max_b64 = limits.max_font_bytes.div_ceil(3).saturating_mul(4);
    let mut fonts = Vec::new();
    let mut bundled_families = Vec::new();
    let mut seen_hashes = HashSet::new();
    let mut total_bytes = 0usize;

    for font in file.fonts {
        let (display_name, ext) = safe_font_name(&font.name)?;
        if font.data.len() > max_b64 {
            return Err(format!("The font “{display_name}” is too large."));
        }
        let bytes = STANDARD
            .decode(font.data.as_bytes())
            .map_err(|_| format!("The font “{display_name}” looks damaged."))?;
        if bytes.len() > limits.max_font_bytes {
            return Err(format!("The font “{display_name}” is too large."));
        }
        let Some(next_total) = total_bytes.checked_add(bytes.len()).filter(|n| *n <= limits.max_total_font_bytes) else {
            return Err("The fonts in that style are too large together.".into());
        };
        let families = genshorts_media::font_families_in(&bytes)
            .map_err(|_| format!("“{display_name}” isn't a valid font file."))?;
        let hash = rune_sha::hex_lower(&rune_sha::sha256(&bytes));
        if !seen_hashes.insert(hash.clone()) {
            continue;
        }
        total_bytes = next_total;
        bundled_families.extend(families.iter().cloned());
        fonts.push(FontToAdd { display_name, families, ext, hash, bytes });
    }

    let missing_fonts = missing_font_families(&style, &bundled_families, installed);
    Ok(PendingImport { style, fonts, missing_fonts })
}

/// *Blocking.* Writes bundled fonts by content hash and writes the style JSON into `folder`.
pub fn write_imported_style(folder: &Path, style: &MyStyle, fonts: &[FontToAdd]) -> Result<MyStyle, String> {
    let mut saved = style.clone();
    saved.pack.font_files.clear();
    let fdir = fonts_dir(folder);
    for font in fonts {
        let target = fdir.join(format!("{}.{}", font.hash, font.ext));
        if !target.is_file() {
            jobs::write_whole(&target, &font.bytes)
                .map_err(|e| format!("Couldn't save the font “{}”: {e}", font.display_name))?;
        }
        saved.pack.font_files.push(target);
    }
    let json = serde_json::to_vec_pretty(&saved).map_err(|e| format!("Couldn't prepare the style: {e}"))?;
    jobs::write_whole(&path_of(folder, &saved.name), &json)
        .map_err(|e| format!("Couldn't save the style: {e}"))?;
    Ok(saved)
}

/// *Blocking.* Every style in `folder` that can be used. A damaged one doesn't stop the others.
pub fn read_all(folder: &Path) -> Vec<MyStyle> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")));
    files.sort();
    files.iter().filter_map(|p| read_one(p)).take(MAX_STYLES).collect()
}

fn read_one(path: &Path) -> Option<MyStyle> {
    let stem = path.file_stem()?.to_str()?;
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let mut style = serde_json::from_slice::<MyStyle>(&bytes).ok()?;
    // A copy made by hand still has the name of the first; its file tells them apart.
    if key(&style.name) != stem.to_lowercase() {
        style.name = stem.into();
    }
    let style = style.checked().ok()?;
    (key(&style.name) == stem.to_lowercase()).then_some(style)
}

pub fn spawn_load(sender: JobSender, folder: PathBuf) {
    jobs::spawn_guarded(sender, "Reading your styles", move |s| s.send(JobEvent::MyStyles(read_all(&folder))));
}

/// Writes a style, and tells the AI that asked for it, or the person.
fn spawn_keep(sender: JobSender, folder: &Path, style: MyStyle, reply: Option<Sender<ToolReply>>) {
    jobs::spawn_write(sender, "Saving your style", path_of(folder, &style.name), move |s, path| {
        let saved = serde_json::to_vec_pretty(&style).map_err(std::io::Error::other).and_then(|json| jobs::write_whole(path, &json));
        let name = &style.name;
        match (saved, reply) {
            (Ok(()), Some(reply)) => {
                let _ = reply.send(ToolReply::text(format!("Saved “{name}” with {} lessons. New videos start from it.", style.lessons.len())));
            }
            (Ok(()), None) => s.send(JobEvent::Toast { message: format!("Saved “{name}”. Your next video starts with it."), error: false }),
            (Err(e), Some(reply)) => {
                let _ = reply.send(ToolReply::error(format!("Couldn't save the style: {e}")));
            }
            (Err(e), None) => s.send(JobEvent::Toast { message: format!("Couldn't save your style: {e}"), error: true }),
        }
    });
}

fn spawn_forget(sender: JobSender, folder: &Path, name: &str) {
    jobs::spawn_write(sender, "Deleting your style", path_of(folder, name), |s, path| {
        if let Err(e) = std::fs::remove_file(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            s.send(JobEvent::Toast { message: format!("Couldn't delete your style: {e}"), error: true });
        }
    });
}

fn spawn_export_style(sender: JobSender, style: MyStyle, dest: PathBuf) {
    jobs::spawn_guarded(sender, "Exporting style", move |s| {
        let dest = with_style_ext(dest);
        match export_style_file(&style, &dest) {
            Ok(skipped) => {
                let message = if skipped.is_empty() {
                    format!("Exported “{}”.", style.name)
                } else {
                    format!("Exported “{}”. Not included: {}.", style.name, skipped.join(", "))
                };
                s.send(JobEvent::Toast { message, error: false });
            }
            Err(message) => s.send(JobEvent::Toast { message, error: true }),
        }
    });
}

fn spawn_read_style(sender: JobSender, path: PathBuf) {
    jobs::spawn_guarded(sender, "Reading style", move |s| {
        s.send(JobEvent::StyleImported(read_style_file(&path)));
    });
}

fn spawn_install_style(
    sender: JobSender,
    folder: PathBuf,
    style: MyStyle,
    fonts: Vec<FontToAdd>,
    missing_fonts: Vec<String>,
) {
    jobs::spawn_guarded(sender, "Adding style", move |s| {
        match write_imported_style(&folder, &style, &fonts) {
            Ok(saved) => s.send(JobEvent::StyleAdded { style: saved, missing_fonts }),
            Err(message) => s.send(JobEvent::Toast { message, error: true }),
        }
    });
}

impl AppState {
    pub fn my_styles_loaded(&mut self, list: Vec<MyStyle>) {
        self.my_styles.list = list;
        self.my_styles.loaded = true;
        for (style, reply) in std::mem::take(&mut self.my_styles.waiting) {
            self.keep_style(style, reply);
        }
        // Videos opened together with the app are here before the styles are.
        self.start_with_my_style();
    }

    /// The one that is switched on for new videos.
    pub fn chosen_style(&self) -> Option<&MyStyle> {
        self.my_styles.named(self.settings.my_style.as_deref()?)
    }

    pub fn wears(&self, style: &MyStyle) -> bool {
        self.history.project().style.name == style.name
    }

    /// Asks what to call it.
    pub fn name_my_style(&mut self, tx: &mut Tx) {
        self.my_styles.naming = Some(all_selected(&style_name(self.settings.style_name.as_deref().unwrap_or_default())));
        tx.focus(NAME_KEY, false);
    }

    /// "Save" in that dialog.
    pub fn remember_my_style(&mut self) {
        let Some(typed) = self.my_styles.naming.take() else { return };
        self.sync_title();
        match MyStyle::of(&typed.text, self.history.project(), &[]) {
            Ok(style) => {
                let name = style.name.clone();
                self.keep_style(style, None);
                self.ask_for_lessons(&name);
            }
            Err(e) => self.push_toast(format!("Couldn't save your style: {e}"), true),
        }
    }

    /// Saves a style, over the one by its name, and switches it on.
    pub fn keep_style(&mut self, style: MyStyle, reply: Option<Sender<ToolReply>>) {
        if !self.my_styles.loaded {
            self.my_styles.waiting.push((style, reply));
            return;
        }
        let at = self.my_styles.list.iter().position(|s| key(&s.name) == key(&style.name));
        if at.is_none() && self.my_styles.list.len() >= MAX_STYLES {
            let why = "You have saved as many styles as fit. Delete one first, or save over one by using its name.";
            match reply {
                Some(reply) => drop(reply.send(ToolReply::error(why))),
                None => self.push_toast(why, true),
            }
            return;
        }
        let style = match at {
            Some(at) => style.replacing(&self.my_styles.list[at]),
            None => style,
        };
        match at {
            Some(at) => self.my_styles.list[at] = style.clone(),
            None => self.my_styles.list.push(style.clone()),
        }
        self.settings.my_style = Some(style.name.clone());
        self.settings.style_name = Some(style.name.clone());
        self.save_settings();
        if let Some(sender) = self.jobs_sender() {
            spawn_keep(sender, &self.my_styles.folder, style, reply);
        }
    }

    /// The AI knows what was asked for along the way. Without one, or while it works, the look and
    /// the pace are saved all the same.
    fn ask_for_lessons(&mut self, name: &str) {
        // Another AI than the one it was said to is told of it.
        let knows = self.conversation.is_some();
        let free = !self.agent_busy && self.questions.is_empty() && !self.settings.by_hand;
        if !knows || !free || (self.session.is_none() && self.current_agent().is_none()) {
            return;
        }
        let details = format!(
            "The look and the pace of this video were just saved as “{name}”. Call `save_style` with that name and, as lessons, what I asked for or corrected in this conversation that would hold for my next videos too. Change nothing in the video. If there is nothing like that, don't call it. Answer in one short sentence."
        );
        // Files waiting beside the words being typed are for the next message, not this one.
        let attached = std::mem::take(&mut self.attachments);
        self.send_message("Remember how I like my videos.", &details);
        self.attachments = attached;
    }

    /// A press on a style's name on the start screen.
    pub fn switch_my_style(&mut self, name: &str) {
        let on = self.chosen_style().is_some_and(|s| key(&s.name) == key(name));
        self.without_a_file(|s| {
            if on {
                s.take_off_my_style();
                s.settings.my_style = None;
            } else {
                s.settings.my_style = Some(name.to_string());
                s.put_on_my_style();
            }
        });
        self.save_settings();
    }

    /// Gives a project nothing has been done to yet the look that is switched on.
    pub fn start_with_my_style(&mut self) {
        let fresh = self.screen == Screen::Editor && self.project_path.is_none() && self.messages.is_empty();
        if fresh && self.history.project().style == StylePack::default() {
            self.without_a_file(Self::put_on_my_style);
        }
    }

    /// Changes the look. A new project isn't worth a file until there is something in it.
    fn without_a_file(&mut self, change: impl FnOnce(&mut Self)) {
        let waiting = self.autosave_dirty || self.project_path.is_some();
        change(self);
        if self.is_empty() && !waiting {
            self.autosave_dirty = false;
            self.autosave_due = None;
        }
    }

    fn put_on_my_style(&mut self) {
        let Some(style) = self.chosen_style() else { return };
        let pack = style.pack_for(self.history.project());
        self.wear("Use my style", pack);
    }

    fn take_off_my_style(&mut self) {
        if self.chosen_style().is_some_and(|s| self.wears(s)) {
            let font_files = self.history.project().style.font_files.clone();
            self.wear("Leave my style", StylePack { font_files, ..StylePack::default() });
        }
    }

    fn wear(&mut self, label: &str, pack: StylePack) {
        if self.history.project().style != pack {
            let _ = self.apply_edit(label, &[EditCommand::SetStyle { style: Box::new(pack) }]);
        }
    }

    /// Deletes a style for good. Videos made with it keep their look.
    pub fn forget_my_style(&mut self, name: &str) {
        self.my_styles.deleting = None;
        if self.chosen_style().is_some_and(|s| key(&s.name) == key(name)) {
            if self.messages.is_empty() {
                self.take_off_my_style();
            }
            self.settings.my_style = None;
            self.save_settings();
        }
        self.my_styles.list.retain(|s| key(&s.name) != key(name));
        if let Some(sender) = self.jobs_sender() {
            spawn_forget(sender, &self.my_styles.folder, name);
        }
    }

    pub fn export_my_style(&mut self, name: &str, dest: PathBuf) {
        let Some(style) = self.my_styles.named(name).cloned() else {
            self.push_toast("That style is no longer saved.", true);
            return;
        };
        if let Some(sender) = self.jobs_sender() {
            spawn_export_style(sender, style, dest);
        }
    }

    pub fn begin_import_style(&mut self, path: PathBuf) {
        if let Some(sender) = self.jobs_sender() {
            spawn_read_style(sender, path);
        }
    }

    pub fn style_import_read(&mut self, result: Result<PendingImport, String>) {
        match result {
            Ok(pending) => {
                if self.my_styles.loaded && self.my_styles.list.len() >= MAX_STYLES {
                    self.push_toast("You have saved as many styles as fit. Delete one first.", true);
                    return;
                }
                self.my_styles.importing = Some(pending);
            }
            Err(message) => self.push_toast(message, true),
        }
    }

    pub fn confirm_import_style(&mut self) {
        let Some(pending) = self.my_styles.importing.take() else { return };
        if !self.my_styles.loaded {
            self.push_toast("Still reading your styles. Try again in a moment.", true);
            return;
        }
        if self.my_styles.list.len() >= MAX_STYLES {
            self.push_toast("You have saved as many styles as fit. Delete one first.", true);
            return;
        }
        let name = free_style_name(&self.my_styles.list, &pending.style.name);
        let mut style = pending.style;
        style.name = name.clone();
        style.pack.name = name;
        if let Some(sender) = self.jobs_sender() {
            spawn_install_style(sender, self.my_styles.folder.clone(), style, pending.fonts, pending.missing_fonts);
        }
    }

    pub fn cancel_import_style(&mut self) {
        self.my_styles.importing = None;
    }

    pub fn style_added(&mut self, style: MyStyle, missing_fonts: Vec<String>) {
        if !self.my_styles.list.iter().any(|s| key(&s.name) == key(&style.name)) {
            self.my_styles.list.push(style.clone());
        }
        let message = if missing_fonts.is_empty() {
            format!("Added “{}”. Choose it to use it on your next video.", style.name)
        } else {
            format!(
                "Added “{}”. Not on this computer: {}. Another font will be used instead.",
                style.name,
                missing_fonts.join(", ")
            )
        };
        self.push_toast(message, false);
    }

    /// What the AI is told of the style that is switched on.
    pub fn my_style_note(&self) -> Option<String> {
        let style = self.chosen_style()?;
        let look = if self.wears(style) {
            "Its fonts, colours, captions and titles are on the project already.".to_string()
        } else {
            format!("Put its look on with `apply_style` and the name “{}”.", style.name)
        };
        let mut note = format!(
            "The person wants this video in their own style, “{}”, saved from an earlier one. {look} Cut it the same way, before following your own taste. {}",
            style.name,
            style.summary()
        );
        if !style.lessons.is_empty() {
            note.push_str(" What they asked for before, where a later one counts more:");
            for lesson in &style.lessons {
                note.push_str(&format!("\n- {lesson}"));
            }
        }
        Some(note)
    }

    /// The same, for a first message written in the chat instead of on the start screen.
    pub fn first_message_note(&self) -> String {
        let first = !self.in_library && self.messages.is_empty() && self.chosen_style().is_some_and(|s| self.wears(s));
        first.then(|| self.my_style_note()).flatten().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use genshorts_core::Project;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("genshorts-style-share-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_font_bytes() -> Option<(Vec<u8>, String)> {
        let candidates = [
            "/System/Library/Fonts/Supplemental/Andale Mono.ttf",
            "/Library/Fonts/FiraCode-Regular.ttf",
        ];
        for path in candidates {
            if let Ok(bytes) = std::fs::read(path)
                && let Ok(fams) = genshorts_media::font_families_in(&bytes)
            {
                return Some((bytes, fams[0].clone()));
            }
        }
        None
    }

    fn second_font_bytes() -> Option<Vec<u8>> {
        let candidates = [
            "/System/Library/Fonts/Supplemental/Courier New.ttf",
            "/Library/Fonts/AnonymousPro-Regular.ttf",
        ];
        for path in candidates {
            if let Ok(bytes) = std::fs::read(path)
                && genshorts_media::font_families_in(&bytes).is_ok()
            {
                return Some(bytes);
            }
        }
        None
    }

    #[test]
    fn export_and_import_round_trip_with_real_font_and_no_local_paths() {
        let Some((font_bytes, family)) = sample_font_bytes() else { return };
        let dir = temp_dir("round-trip");
        let font_path = dir.join("Secret User Font.ttf");
        std::fs::write(&font_path, &font_bytes).unwrap();
        let missing_path = dir.join("gone.ttf");
        let mut project = Project::default();
        project.style.caption.font = family.clone();
        project.style.title.font = "Definitely Missing Family XYZ".into();
        project.style.font_files = vec![font_path.clone(), missing_path];
        let style = MyStyle::of("Travel", &project, &["Keep music quieter".into()]).unwrap();

        let exported_path = dir.join("travel.genshortsstyle");
        let skipped = export_style_file(&style, &exported_path).unwrap();
        assert_eq!(skipped, ["gone.ttf"]);

        let raw = std::fs::read_to_string(&exported_path).unwrap();
        assert!(!raw.contains(&dir.to_string_lossy().to_string()), "local path leaked into export");
        if let Some(home) = crate::os::home() {
            let h = home.to_string_lossy();
            if h.len() > 2 {
                assert!(!raw.contains(h.as_ref()), "home directory leaked into export");
            }
        }

        let imported = read_style_file_with(&exported_path, ImportLimits::default(), &[]).unwrap();
        assert_eq!(imported.style.name, "Travel");
        assert!(imported.style.pack.font_files.is_empty());
        assert_eq!(imported.style.lessons, ["Keep music quieter"]);
        assert_eq!(imported.fonts.len(), 1);
        assert_eq!(imported.fonts[0].display_name, "Secret User Font.ttf");
        assert_eq!(imported.fonts[0].bytes, font_bytes);
        assert_eq!(imported.missing_fonts, ["Definitely Missing Family XYZ"]);

        let store = dir.join("store");
        let saved = write_imported_style(&store, &imported.style, &imported.fonts).unwrap();
        assert_eq!(saved.pack.font_files.len(), 1);
        assert!(saved.pack.font_files[0].starts_with(fonts_dir(&store)));
        assert_eq!(std::fs::read(&saved.pack.font_files[0]).unwrap(), font_bytes);
        assert_eq!(read_all(&store).len(), 1, "fonts subfolder must not confuse read_all");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn hostile_and_damaged_style_files_are_refused_or_made_safe() {
        let dir = temp_dir("hostile");
        let base_style = MyStyle::of("Mine", &Project::default(), &[]).unwrap();

        // Damaged JSON.
        let bad = dir.join("bad.genshortsstyle");
        std::fs::write(&bad, "{not json").unwrap();
        assert!(read_style_file_with(&bad, ImportLimits::default(), &[]).is_err());

        // Wrong format marker.
        let wrong_fmt = dir.join("fmt.genshortsstyle");
        std::fs::write(&wrong_fmt, r#"{"format":"other","version":1}"#).unwrap();
        assert!(read_style_file_with(&wrong_fmt, ImportLimits::default(), &[]).is_err());

        // Unknown newer version -> friendly update message even with unknown style shape.
        let newer = dir.join("newer.genshortsstyle");
        std::fs::write(&newer, r#"{"format":"genshorts-style","version":2,"style":{}}"#).unwrap();
        let err = read_style_file_with(&newer, ImportLimits::default(), &[]).unwrap_err();
        assert!(err.contains("newer version"), "{err}");

        // Version 0 refused.
        let v0 = dir.join("v0.genshortsstyle");
        std::fs::write(&v0, r#"{"format":"genshorts-style","version":0,"style":{}}"#).unwrap();
        assert!(read_style_file_with(&v0, ImportLimits::default(), &[]).is_err());

        // Oversized file refused before reading all bytes.
        let big = dir.join("big.genshortsstyle");
        std::fs::write(&big, " ".repeat(2048)).unwrap();
        let tiny = ImportLimits { max_file_bytes: 1024, ..ImportLimits::default() };
        let err = read_style_file_with(&big, tiny, &[]).unwrap_err();
        assert!(err.contains("too large"), "{err}");

        // Non-font bytes with .ttf extension refused.
        let fake_font = StyleFile {
            format: STYLE_FORMAT.into(),
            version: STYLE_VERSION,
            style: base_style.clone(),
            fonts: vec![BundledFont { name: "evil.ttf".into(), data: STANDARD.encode(b"not a real font") }],
        };
        let fake_path = dir.join("fake-font.genshortsstyle");
        std::fs::write(&fake_path, serde_json::to_vec(&fake_font).unwrap()).unwrap();
        assert!(read_style_file_with(&fake_path, ImportLimits::default(), &[]).is_err());

        // Bad extension refused.
        let exe_font = StyleFile {
            format: STYLE_FORMAT.into(),
            version: STYLE_VERSION,
            style: base_style.clone(),
            fonts: vec![BundledFont { name: "run.exe".into(), data: STANDARD.encode(b"MZ") }],
        };
        let exe_path = dir.join("exe.genshortsstyle");
        std::fs::write(&exe_path, serde_json::to_vec(&exe_font).unwrap()).unwrap();
        assert!(read_style_file_with(&exe_path, ImportLimits::default(), &[]).is_err());

        // Path traversal and Windows reserved names are sanitized.
        assert_eq!(safe_font_name("../../etc/passwd.TTF").unwrap(), ("passwd.ttf".into(), "ttf".into()));
        assert_eq!(safe_font_name(r"..\..\CON.ttf").unwrap(), ("CON reel.ttf".into(), "ttf".into()));
        assert_eq!(safe_font_name("..ttf").unwrap(), ("font.ttf".into(), "ttf".into()));

        // A valid font with "../" name and injected local path in font_files is made safe.
        if let Some((bytes, _)) = sample_font_bytes() {
            let mut dirty = base_style;
            dirty.pack.font_files = vec!["/Users/someone/secret.ttf".into()];
            let traversal = StyleFile {
                format: STYLE_FORMAT.into(),
                version: STYLE_VERSION,
                style: dirty,
                fonts: vec![BundledFont { name: "../evil/MyFont.ttf".into(), data: STANDARD.encode(&bytes) }],
            };
            let trav_path = dir.join("trav.genshortsstyle");
            std::fs::write(&trav_path, serde_json::to_vec(&traversal).unwrap()).unwrap();
            let got = read_style_file_with(&trav_path, ImportLimits::default(), &[]).unwrap();
            assert!(got.style.pack.font_files.is_empty());
            assert_eq!(got.fonts[0].display_name, "MyFont.ttf");

            // Oversized font refused.
            let tiny_font = ImportLimits { max_font_bytes: 16, ..ImportLimits::default() };
            let err = read_style_file_with(&trav_path, tiny_font, &[]).unwrap_err();
            assert!(err.contains("too large"), "{err}");

            // Too many fonts refused.
            let no_fonts = ImportLimits { max_fonts: 0, ..ImportLimits::default() };
            let err = read_style_file_with(&trav_path, no_fonts, &[]).unwrap_err();
            assert!(err.contains("too many fonts"), "{err}");
        }

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn different_fonts_with_same_display_name_do_not_overwrite_each_other() {
        let (Some((font_a, _)), Some(font_b)) = (sample_font_bytes(), second_font_bytes()) else { return };
        if font_a == font_b {
            return;
        }
        let dir = temp_dir("same-font-name");
        let a = FontToAdd {
            display_name: "Display.ttf".into(),
            families: vec!["A".into()],
            ext: "ttf".into(),
            hash: rune_sha::hex_lower(&rune_sha::sha256(&font_a)),
            bytes: font_a.clone(),
        };
        let b = FontToAdd {
            display_name: "Display.ttf".into(),
            families: vec!["B".into()],
            ext: "ttf".into(),
            hash: rune_sha::hex_lower(&rune_sha::sha256(&font_b)),
            bytes: font_b.clone(),
        };
        let s1 = MyStyle::of("One", &Project::default(), &[]).unwrap();
        let s2 = MyStyle::of("Two", &Project::default(), &[]).unwrap();
        let saved1 = write_imported_style(&dir, &s1, &[a]).unwrap();
        let saved2 = write_imported_style(&dir, &s2, &[b]).unwrap();
        assert_ne!(saved1.pack.font_files[0], saved2.pack.font_files[0]);
        assert_eq!(std::fs::read(&saved1.pack.font_files[0]).unwrap(), font_a);
        assert_eq!(std::fs::read(&saved2.pack.font_files[0]).unwrap(), font_b);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn free_style_name_adds_numbers_within_limit() {
        let style = |name: &str| MyStyle::of(name, &Project::default(), &[]).unwrap();
        assert_eq!(free_style_name(&[], "Cool"), "Cool");
        assert_eq!(free_style_name(&[style("Cool")], "cool"), "cool 2");
        assert_eq!(free_style_name(&[style("Cool"), style("Cool 2")], "Cool"), "Cool 3");
        let long = "a".repeat(MAX_STYLE_NAME);
        let renamed = free_style_name(&[style(&long)], &long);
        assert_eq!(renamed.chars().count(), MAX_STYLE_NAME);
        assert!(renamed.ends_with(" 2"), "{renamed}");
    }
}
