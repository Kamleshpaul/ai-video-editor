//! Writing down what is said in the files: which are being listened to, and who waits for the words.

use crate::jobs;
use crate::state::AppState;
use genshorts_agent::ToolReply;
use genshorts_core::{Asset, AssetKind, EditCommand, Id, Project, Transcript, captions};
use genshorts_media::CancelToken;
use rune::{TextEdit, Tx};
use serde_json::{Value, json};
use std::sync::mpsc::Sender;

/// The field a word is typed over in.
pub const WORD_KEY: &str = "word-edit";

/// A file whose words are being written down, or that waits for its turn.
pub struct Listening {
    asset: Id,
    language: Option<String>,
    /// Someone wants the words, even if they turn out to be sung.
    asked: bool,
    progress: f32,
    cancel: CancelToken,
    /// The AI's calls that the words are the answer to.
    waiting: Vec<Sender<ToolReply>>,
}

fn answer(waiting: Vec<Sender<ToolReply>>, reply: &ToolReply) {
    for tx in waiting {
        let _ = tx.send(reply.clone());
    }
}

impl AppState {
    /// Makes captions ready for a file that has none yet, in case someone speaks in it.
    pub fn write_captions_for(&mut self, asset: &str) {
        let new = self.history.project().asset(asset).is_some_and(|a| a.has_audio && a.transcript.is_none());
        if new && self.transcription_unavailable.is_none() {
            self.start_transcribing(asset, false);
        }
    }

    /// Writes the captions that are missing, or all of them again when none is.
    pub fn write_captions(&mut self) {
        let files = self.history.project().assets.iter().filter(|a| a.has_audio);
        let (written, missing): (Vec<_>, Vec<_>) = files.map(|a| (a.id.clone(), has_words(a))).partition(|f| f.1);
        let files = if missing.is_empty() { written } else { missing };
        if files.is_empty() {
            self.push_toast("There is no sound to write captions for", false);
        }
        for (asset, _) in files {
            self.start_transcribing(&asset, true);
        }
    }

    /// Listens to a file in the language the person speaks. `asked` when someone wants its words.
    pub fn start_transcribing(&mut self, asset: &str, asked: bool) {
        self.listen_to(asset, self.settings.spoken.clone(), asked, None);
    }

    pub fn listen_to(&mut self, asset: &str, language: Option<String>, asked: bool, reply_tx: Option<Sender<ToolReply>>) {
        let waiting = Vec::from_iter(reply_tx);
        let Some(sender) = self.jobs_sender() else {
            return answer(waiting, &ToolReply::error("Background jobs unavailable."));
        };
        let Some(file) = self.history.project().asset(asset) else {
            return answer(waiting, &ToolReply::error(format!("Unknown asset '{asset}'")));
        };
        if !file.has_audio {
            return answer(waiting, &ToolReply::error(format!("Asset '{asset}' has no sound.")));
        }
        let (path, sound_only) = (file.path.clone(), file.kind == AssetKind::Audio);
        let mut new = Listening { asset: asset.to_string(), language, asked, progress: 0.0, cancel: CancelToken::default(), waiting };
        if let Some(at) = self.listening.iter().position(|l| l.asset == asset) {
            let now = &mut self.listening[at];
            now.asked |= asked;
            if now.language == new.language {
                now.waiting.append(&mut new.waiting);
                return;
            }
            // It is being listened to in the wrong language.
            let old = self.listening.remove(at);
            old.cancel.cancel();
            new.asked = old.asked;
            new.waiting.extend(old.waiting);
        }
        jobs::spawn_transcribe(sender, new.asset.clone(), path, sound_only, new.language.clone(), new.cancel.clone());
        self.listening.push(new);
    }

    /// Those for the project that is being left.
    pub fn stop_listening(&mut self) {
        for l in self.listening.drain(..) {
            l.cancel.cancel();
        }
    }

    pub fn listened(&mut self, asset: &str, progress: f32) {
        if let Some(l) = self.listening.iter_mut().find(|l| l.asset == asset) {
            l.progress = progress;
        }
    }

    pub fn heard(&mut self, asset: &str, result: Result<Transcript, String>, song: bool) {
        let Some(at) = self.listening.iter().position(|l| l.asset == asset) else { return };
        let Listening { asked, waiting, .. } = self.listening.remove(at);
        match result {
            Ok(mut transcript) => {
                self.transcription_unavailable = None;
                // Nobody asked for a song's lyrics. No words are kept rather than nothing, or it
                // would be listened to again each time the project is opened.
                if song && !asked {
                    transcript.words.clear();
                }
                self.learn(&EditCommand::SetTranscript { asset: asset.to_string(), transcript });
                answer(waiting, &transcript_reply(self.history.project(), Some(asset), &Value::Null));
            }
            Err(why) => {
                let name = self.history.project().asset(asset).map_or("this file", |a| a.name.as_str());
                self.push_toast(format!("Couldn't write captions for {name}: {why}"), asked);
                answer(waiting, &ToolReply::error(format!("transcribe failed: {why}")));
            }
        }
    }

    /// This computer can't do it, for any file.
    pub fn cannot_listen(&mut self, why: String) {
        let mut asked = false;
        for l in std::mem::take(&mut self.listening) {
            l.cancel.cancel();
            asked |= l.asked && l.waiting.is_empty();
            answer(l.waiting, &ToolReply::error(why.clone()));
        }
        let news = self.transcription_unavailable.replace(why.clone()).is_none();
        if news || asked {
            self.push_toast(why, false);
        }
    }

    /// Captions already written, or being written, in another language are written again.
    pub fn choose_language(&mut self, language: Option<&str>) {
        if self.settings.spoken.as_deref() == language {
            return;
        }
        self.settings.spoken = language.map(str::to_string);
        self.save_settings();
        if self.transcription_unavailable.is_some() {
            return;
        }
        let files = self.history.project().assets.iter().filter(|a| a.has_audio);
        let again: Vec<(Id, bool)> = files.map(|a| (a.id.clone(), has_words(a))).collect();
        for (asset, had_words) in again {
            self.start_transcribing(&asset, had_words);
        }
    }

    /// Opens a word of a transcript to be typed over.
    pub fn edit_word(&mut self, asset: &str, index: usize, tx: &mut Tx) {
        let words = self.history.project().asset(asset).and_then(|a| a.transcript.as_ref()).map(|t| &t.words);
        let Some(word) = words.and_then(|w| w.get(index)) else { return };
        self.word_edit = all_selected(&word.text);
        self.word_edit_target = Some((asset.to_string(), index));
        tx.focus(WORD_KEY, false);
    }

    /// Takes over what was typed for the word. Nothing hides it from the captions.
    pub fn finish_word(&mut self) {
        let Some((asset, index)) = self.word_edit_target.take() else { return };
        let text = self.word_edit.text.trim().to_string();
        let words = self.history.project().asset(&asset).and_then(|a| a.transcript.as_ref()).map(|t| &t.words);
        if words.and_then(|w| w.get(index)).is_some_and(|w| w.text.trim() != text) {
            let _ = self.apply_edit("Fix word", &[EditCommand::EditWord { asset, index, text }]);
        }
    }

    /// What is being done about captions right now, in words, or None when nothing is.
    pub fn transcription_status(&self) -> Option<String> {
        if self.listening.is_empty() {
            return None;
        }
        if genshorts_media::awaiting_speech_permission() {
            return Some("Allow speech recognition to get captions".into());
        }
        // One at a time is listened to.
        let done = self.listening.iter().map(|l| l.progress).fold(0.0, f32::max);
        Some(match self.listening.len() {
            1 if done > 0.0 => format!("Writing captions… {:.0}%", done * 100.0),
            1 => "Writing captions…".into(),
            left => format!("Writing captions for {left} clips…"),
        })
    }
}

/// Text to type over in a field that just opened.
pub fn all_selected(text: &str) -> TextEdit {
    let mut edit = TextEdit::new(text);
    (edit.anchor, edit.focus) = (0, text.len());
    edit
}

pub fn has_words(asset: &Asset) -> bool {
    asset.transcript.as_ref().is_some_and(|t| !t.words.is_empty())
}

/// The spoken words of a file, or of the timeline, from second `from` to `to`. Agents cut off long
/// replies, so what every word has in common is said once, and a long talk comes in parts.
pub fn transcript_reply(project: &Project, asset: Option<&str>, args: &Value) -> ToolReply {
    const MOST: usize = 800;
    let second = |key: &str| args.get(key).and_then(Value::as_f64);
    let (from, to) = (second("from").unwrap_or(0.0), second("to").unwrap_or(f64::MAX));
    let thousandths = |s: f64| (s * 1000.0).round() / 1000.0;
    let mut about;
    let next;
    if let Some(id) = asset {
        let Some(file) = project.asset(id) else {
            return ToolReply::error(format!("Unknown asset '{id}'"));
        };
        let Some(transcript) = &file.transcript else {
            return ToolReply::error(format!("Asset '{id}' has no transcript yet. Call transcribe first."));
        };
        let mut wanted = transcript.words.iter().enumerate().filter(|(_, w)| w.end > from && w.start < to);
        let words: Vec<Value> = wanted.by_ref().take(MOST).map(|(i, w)| json!([i, w.text, thousandths(w.start), thousandths(w.end)])).collect();
        next = wanted.next().map(|(_, w)| w.start);
        about = json!({ "asset": id, "language": transcript.locale, "each_word": ["index", "text", "start_s", "end_s"], "words": words });
        if transcript.words.is_empty() {
            about["note"] = json!("Nobody speaks, or it is a song. `transcribe` writes down the words of a song too.");
        }
    } else {
        let all = captions::timeline_words(project);
        let mut wanted = all.iter().filter(|w| project.seconds(w.end) > from && project.seconds(w.start) < to);
        let mut clips: Vec<(&str, &str, Vec<Value>)> = Vec::new();
        for w in wanted.by_ref().take(MOST) {
            if clips.last().is_none_or(|(clip, ..)| *clip != w.clip) {
                clips.push((&w.clip, &w.asset, Vec::new()));
            }
            if let Some((.., words)) = clips.last_mut() {
                words.push(json!([w.index, w.text, w.start, w.end]));
            }
        }
        next = wanted.next().map(|w| project.seconds(w.start));
        let clips: Vec<Value> = clips.into_iter().map(|(clip, asset, words)| json!({ "clip": clip, "asset": asset, "words": words })).collect();
        about = json!({ "fps": project.canvas.fps, "each_word": ["index in its asset", "text", "start frame", "end frame"], "clips": clips });
    }
    if let Some(next) = next {
        about["more_from"] = json!(thousandths(next));
    }
    ToolReply::text(about.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use genshorts_agent::ToolContent;
    use genshorts_core::{History, Word};
    use std::path::PathBuf;
    use std::sync::mpsc::channel;

    fn spoken(count: usize) -> Transcript {
        let words = (0..count).map(|i| Word { text: format!("word{i}"), start: i as f64 * 0.5, end: i as f64 * 0.5 + 0.4 }).collect();
        Transcript { locale: "en-US".into(), words }
    }

    /// Files with sound and no transcript. The job that would listen to them says it can't here,
    /// but nobody hears it unless the state is polled.
    fn files(names: &[&str]) -> AppState {
        let mut s = AppState::new(Vec::new());
        s.jobs = Some(crate::jobs::JobBridge::new());
        let mut p = Project::default();
        p.assets.extend(names.iter().map(|name| Asset {
            id: name.to_string(),
            path: PathBuf::from(format!("/nowhere/{name}.m4a")),
            name: name.to_string(),
            kind: AssetKind::Audio,
            duration: 2000.0,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            transcript: None,
            credit: None,
        }));
        s.history = History::new(p);
        s
    }

    fn words(s: &AppState, asset: &str) -> Option<usize> {
        s.history.project().asset(asset)?.transcript.as_ref().map(|t| t.words.len())
    }

    fn said(reply: &ToolReply) -> Value {
        let Some(ToolContent::Text(text)) = reply.content.first() else { return Value::Null };
        serde_json::from_str(text).unwrap_or_else(|_| text.clone().into())
    }

    #[test]
    fn a_file_is_listened_to_once_for_everyone_who_asks() {
        let mut s = files(&["talk"]);
        s.write_captions_for("talk");
        let (one, first) = channel();
        let (two, second) = channel();
        s.listen_to("talk", None, true, Some(one));
        s.listen_to("talk", None, true, Some(two));
        assert_eq!(s.listening.len(), 1);
        s.listened("talk", 0.45);
        assert_eq!(s.transcription_status().as_deref(), Some("Writing captions… 45%"));

        s.heard("talk", Ok(spoken(3)), false);
        for reply in [first.try_recv().unwrap(), second.try_recv().unwrap()] {
            assert_eq!(said(&reply)["words"][2], json!([2, "word2", 1.0, 1.4]));
        }
        assert_eq!(s.transcription_status(), None);
        // What is written already isn't written again when the project is opened.
        s.write_captions_for("talk");
        assert!(s.listening.is_empty());
    }

    #[test]
    fn another_language_starts_over_and_still_answers() {
        let mut s = files(&["talk"]);
        let (tx, reply) = channel();
        s.listen_to("talk", None, true, Some(tx));
        let old = s.listening[0].cancel.clone();
        s.choose_language(Some("hi-IN"));
        assert!(old.is_cancelled(), "captions in the old language must not arrive later");
        assert_eq!(s.listening.len(), 1);
        assert_eq!(s.listening[0].language.as_deref(), Some("hi-IN"));
        let now = s.listening[0].cancel.clone();
        s.choose_language(Some("hi-IN"));
        assert!(!now.is_cancelled(), "the same language again changes nothing");
        assert!(reply.try_recv().is_err());
        s.heard("talk", Ok(spoken(1)), false);
        assert!(!reply.try_recv().unwrap().is_error);
    }

    #[test]
    fn a_songs_words_are_only_kept_when_someone_wants_them() {
        let mut s = files(&["song"]);
        s.write_captions_for("song");
        s.heard("song", Ok(spoken(40)), true);
        assert_eq!(words(&s, "song"), Some(0), "no lyrics over the video nobody asked for");
        s.write_captions();
        s.heard("song", Ok(spoken(40)), true);
        assert_eq!(words(&s, "song"), Some(40));
    }

    #[test]
    fn a_computer_that_cannot_do_it_says_so_once() {
        let mut s = files(&["a", "b"]);
        s.write_captions_for("a");
        s.write_captions_for("b");
        let (tx, reply) = channel();
        s.listen_to("b", None, true, Some(tx));
        s.cannot_listen("Not on this computer".into());
        assert_eq!(s.transcription_status(), None, "nothing is being written, so nothing says it is");
        assert!(reply.try_recv().unwrap().is_error);
        assert_eq!(s.toasts.len(), 1);
        s.write_captions_for("a");
        assert!(s.listening.is_empty());
        // Whoever presses the button is told why nothing happens.
        s.write_captions();
        s.cannot_listen("Not on this computer".into());
        assert_eq!(s.toasts.len(), 2);
    }

    #[test]
    fn a_failure_is_told_and_leaves_the_file_as_it_was() {
        let mut s = files(&["talk"]);
        let (tx, reply) = channel();
        s.listen_to("talk", None, true, Some(tx));
        s.heard("talk", Err("the disk is gone".into()), false);
        assert!(reply.try_recv().unwrap().is_error);
        assert_eq!(words(&s, "talk"), None);
        assert!(s.listening.is_empty());
        let (tx, reply) = channel();
        s.listen_to("nothing", None, true, Some(tx));
        assert!(reply.try_recv().unwrap().is_error);
    }

    #[test]
    fn a_long_talk_comes_in_parts() {
        let mut s = files(&["talk"]);
        s.learn(&EditCommand::SetTranscript { asset: "talk".into(), transcript: spoken(2000) });
        s.apply_edit("Place", &[EditCommand::AddClip { asset: "talk".into(), track: None, at: None, source_in: 10.0, source_out: None, fit: None }]).unwrap();
        for asset in [Some("talk"), None] {
            let count = |reply: &Value| match asset {
                Some(_) => reply["words"].as_array().unwrap().len(),
                None => reply["clips"].as_array().unwrap().iter().map(|c| c["words"].as_array().unwrap().len()).sum(),
            };
            let (mut from, mut got, mut parts) = (json!(0.0), 0, 0);
            while !from.is_null() {
                let reply = said(&transcript_reply(s.history.project(), asset, &json!({ "from": from })));
                assert!(reply.to_string().len() < 40_000, "small enough to be read whole");
                got += count(&reply);
                parts += 1;
                from = reply["more_from"].clone();
            }
            assert_eq!((got, parts), (if asset.is_some() { 2000 } else { 1980 }, 3));
        }
        let some = said(&transcript_reply(s.history.project(), Some("talk"), &json!({ "from": 100.0, "to": 101.0 })));
        assert_eq!(some["words"], json!([[200, "word200", 100.0, 100.4], [201, "word201", 100.5, 100.9]]));
    }
}
