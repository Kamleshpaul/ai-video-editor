//! "Remember my style": how the person likes their videos, kept in a file of its own and used to
//! start the next one.

use crate::captioning::all_selected;
use crate::jobs::{self, JobEvent, JobSender};
use crate::projects::Screen;
use crate::state::AppState;
use genshorts_agent::ToolReply;
use genshorts_core::{EditCommand, MyStyle, StylePack, style_name};
use rune::{TextEdit, Tx};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

pub const NAME_KEY: &str = "my-style-name";

/// Far more than a style takes. Anything larger isn't one.
const MAX_BYTES: u64 = 256 * 1024;
const MAX_STYLES: usize = 50;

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

    fn wears(&self, style: &MyStyle) -> bool {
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
        let knows = self.conversation.as_ref().is_some_and(|(kind, _)| Some(*kind) == self.settings.agent);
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
        let first = self.messages.is_empty() && self.chosen_style().is_some_and(|s| self.wears(s));
        first.then(|| self.my_style_note()).flatten().unwrap_or_default()
    }
}
