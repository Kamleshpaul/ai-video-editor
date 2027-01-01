//! What the AI is asked to make: the footage, videos to edit it like, and a few words. Filled in on the start screen, then sent as one message.

use crate::jobs::{self, Sorted, Zone};
use crate::projects::Screen;
use crate::state::AppState;
use rune::TextEdit;
use std::path::PathBuf;
use genshorts_core::{AssetKind, EditCommand};

pub const LENGTHS: [Option<u32>; 5] = [None, Some(15), Some(30), Some(60), Some(90)];

#[derive(Default)]
pub struct Brief {
    /// The start screen stays up while things are added to it.
    pub open: bool,
    /// Seconds; None lets the AI judge.
    pub length: Option<u32>,
    pub about: TextEdit,
    /// Footage to cut away to, not the main story.
    pub broll: Vec<PathBuf>,
    /// Files and folders still being looked at.
    pub reading: usize,
    pub hover: Option<Zone>,
}

impl AppState {
    /// Whether the start screen shows instead of the timeline.
    pub fn starting(&self) -> bool {
        !self.settings.by_hand && (self.brief.open || (self.is_empty() && self.messages.is_empty()))
    }

    /// Files or folders dropped on part of the start screen, or anywhere else.
    pub fn add_files(&mut self, paths: &[PathBuf], zone: Zone) {
        if paths.is_empty() {
            return;
        }
        if self.screen != Screen::Editor {
            self.new_project();
        }
        self.youtube.dialog = false;
        let Some(sender) = self.jobs_sender() else { return };
        if self.starting() {
            self.brief.open = true;
        }
        self.brief.reading += 1;
        jobs::spawn_sort_files(sender, paths.to_vec(), zone);
    }

    pub fn files_sorted(&mut self, sorted: Sorted) {
        self.brief.reading = self.brief.reading.saturating_sub(1);
        let Some(sender) = self.jobs_sender() else { return };
        if let [first, rest @ ..] = sorted.unreadable.as_slice() {
            let name = first.file_name().unwrap_or_default().to_string_lossy();
            let what = if rest.is_empty() { name.into_owned() } else { format!("{name} and {} more", rest.len()) };
            self.push_toast(format!("Can't read {what}. Use MP4 or MOV for video, JPG or PNG for pictures, MP3 or WAV for sound."), true);
        } else if sorted.is_empty() {
            self.push_toast("No videos, pictures, audio or fonts in there", true);
        }
        if sorted.left_out > 0 {
            self.push_toast(format!("That's a lot of files. Left out {}", sorted.left_out), true);
        }
        let place = self.brief.open || self.is_empty();
        for path in sorted.fonts {
            jobs::spawn_register_font(sender.clone(), path);
        }
        self.add_references(&sorted.references);
        self.probe(sorted.footage, place);
        self.brief.broll.extend(sorted.broll.iter().cloned());
        self.probe(sorted.broll, false);
    }

    /// Reads media into the library, and onto the timeline if `place`.
    pub fn probe(&mut self, mut paths: Vec<PathBuf>, place: bool) {
        let Some(sender) = self.jobs_sender() else { return };
        if self.brief.open {
            let assets = &self.history.project().assets;
            paths.retain(|p| !assets.iter().any(|a| a.path == *p));
        }
        if !paths.is_empty() {
            self.brief.reading += paths.len();
            jobs::spawn_probe(sender, paths, place);
        }
    }

    pub fn add_references(&mut self, paths: &[PathBuf]) {
        for path in paths {
            if self.history.project().references.iter().any(|r| r.path.as_ref() == Some(path)) {
                continue;
            }
            let add = EditCommand::AddReference { path: Some(path.clone()), note: String::new() };
            let added = self.apply_edit("Add style reference", &[add]);
            if let Ok(Some(id)) = added.map(|out| out.first().and_then(|o| o.created.first()).cloned())
                && let Some(sender) = self.jobs_sender()
            {
                jobs::spawn_poster(sender, id, path.clone());
            }
        }
    }

    pub fn has_footage(&self) -> bool {
        self.history.project().assets.iter().any(|a| a.kind != AssetKind::Audio)
    }

    fn is_broll(&self, path: &PathBuf) -> bool {
        self.brief.broll.contains(path)
    }

    pub fn is_broll_asset(&self, id: &str) -> bool {
        self.history.project().asset(id).is_some_and(|a| self.is_broll(&a.path))
    }

    /// Footage or a few words are enough: without footage the AI makes the pictures itself.
    pub fn may_start(&self) -> bool {
        (self.has_footage() || !self.brief.about.text.trim().is_empty()) && self.brief.reading == 0 && !self.agent_busy
    }

    /// "Edit my video".
    pub fn start_ai_edit(&mut self) {
        if !self.may_start() || !self.agent_ready() {
            return;
        }
        let (asked, details) = self.brief_message();
        self.brief.open = false;
        // Without footage nothing has been edited yet, and what the AI makes and says is kept beside the project's file.
        if self.project_path.is_none() {
            self.save_now();
        }
        self.send_message(&asked, &details);
    }

    /// What the thread shows, and what the agent is told besides.
    pub fn brief_message(&self) -> (String, String) {
        let p = self.history.project();
        let footage = self.has_footage();
        let what = if footage { "Edit my footage into" } else { "Make" };
        let mut asked = match self.brief.length {
            Some(seconds) => format!("{what} a finished {seconds}-second video"),
            None => format!("{what} a finished video"),
        };
        match p.references.len() {
            0 => {}
            1 => asked.push_str(", edited like my reference"),
            n => asked.push_str(&format!(", edited like my {n} references")),
        }
        let own = self.my_style_note();
        if own.is_some() {
            asked.push_str(", in my style");
        }
        asked.push('.');
        let about = self.brief.about.text.trim();
        if !about.is_empty() {
            asked.push_str(&format!("\n\n{about}"));
        }

        let mut details = vec![if footage {
            "Footage given as the main story is on the timeline in the order it was added. Look at what each clip is with `view_asset` and its transcript, then choose, reorder and cut freely.".to_string()
        } else {
            "There is no footage, and that is on purpose: don't wait for any or ask for it. Make every picture yourself with `make_3d`, `make_map` and `make_graphic`, one scene after another so the frame is never empty, with titles that tell the story, or a voice if they want one, and music and sounds under them. They may add footage later.".to_string()
        }];
        if !footage && !p.assets.is_empty() {
            details.push("Sound they added is on the timeline. Build the video on it.".to_string());
        }
        if p.references.is_empty() && own.is_none() {
            details.push("No style was chosen. Take the feeling from the person's words and from any footage, decide how such a video is usually cut at its best, and set fonts, title colours and captions to match with `set_style`.".to_string());
        }
        if !p.references.is_empty() {
            let ids: Vec<&str> = p.references.iter().map(|r| r.id.as_str()).collect();
            details.push(format!(
                "Style references: {}. Call `view_reference` on each before cutting. Match what they have in common: how long shots last, how captions and titles look and where they sit, colour, how often it cuts away. Copy the way they are edited, never their words or subject.",
                ids.join(", ")
            ));
        }
        if let Some(own) = own {
            details.push(own);
            if !p.references.is_empty() {
                details.push("Where the references and their own style differ, follow the references: they were chosen for this video.".to_string());
            }
        }
        let broll: Vec<String> =
            p.assets.iter().filter(|a| self.is_broll(&a.path)).map(|a| format!("{} ({})", a.id, a.name)).collect();
        if !broll.is_empty() {
            details.push(format!("B-roll, not on the timeline yet: {}.", broll.join(", ")));
        }
        details.push(match self.brief.length {
            Some(seconds) if footage => format!("The finished video must be within 2 seconds of {seconds} s, unless there isn't enough good footage."),
            Some(seconds) => format!("The finished video must be within 2 seconds of {seconds} s."),
            None if !footage => "Use the length they name in their words, or else the length the story deserves.".to_string(),
            None => "Choose the length the material deserves.".to_string(),
        });
        details.push(if footage {
            "Look at the footage first. If something that shapes the whole video is still open after that, such as which of several subjects it should be about, ask with `ask_user` before cutting."
        } else {
            "If their words leave open something that shapes the whole video, ask with `ask_user` before making it. Otherwise decide yourself."
        }.to_string());
        (asked, details.join("\n"))
    }
}
