//! Voices for the AI to speak with. The model that makes them is free, and big: it is fetched from
//! its makers once, when a voice is wanted for the first time and the person agrees.

use crate::jobs::{self, JobEvent};
use crate::state::AppState;
use crate::toolhost::{folder, keep_made};
use genshorts_agent::ToolReply;
use genshorts_core::{Asset, Transcript, Word};
use genshorts_media::{CancelToken, voice};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::Sender;
use std::time::Duration;

/// One published version of Pokka's small model, so nothing changes behind anyone's back.
const MAKERS: &str = "https://huggingface.co/bgub/pokka/resolve/1d01f1defb43f71f35869675f0dd00be3a366ed1/pokka-mini-web";
const FOLDER: &str = "pokka-mini-1.1";
/// SHA-256, size and name of every file in it.
const FILES: &str = include_str!("voices.txt");

/// What the person is told while the AI waits for voices.
#[derive(Default)]
pub struct Voices {
    /// The AI wants to speak and can't yet: the question is on screen.
    pub wanted: bool,
    /// How many bytes are here while they are being fetched.
    pub getting: Option<u64>,
    pub problem: Option<String>,
}

pub enum Event {
    Progress(u64),
    Done(Result<(), String>),
}

struct File {
    sum: &'static str,
    size: u64,
    name: &'static str,
}

fn files() -> impl Iterator<Item = File> {
    FILES.lines().filter_map(|line| {
        let mut parts = line.splitn(3, ' ');
        Some(File { sum: parts.next()?, size: parts.next()?.parse().ok()?, name: parts.next()? })
    })
}

/// Bytes to download in all.
pub fn size() -> u64 {
    files().map(|f| f.size).sum()
}

fn model() -> PathBuf {
    jobs::support_dir().join("Voices").join(FOLDER)
}

impl File {
    fn is_right(&self, path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|m| m.len() == self.size)
            && std::fs::read(path).is_ok_and(|bytes| rune_sha::hex_lower(&rune_sha::sha256(&bytes)) == self.sum)
    }
}

/// *Blocking.* Downloads the model and checks every file of it. What arrived before is kept, so a
/// broken connection doesn't mean starting over.
fn get_model(got: &dyn Fn(u64)) -> Result<(), String> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let to = model();
    if to.is_dir() {
        return Ok(());
    }
    let part = to.with_file_name(format!("{FOLDER}.part"));
    let mut args: Vec<String> = ["--max-time", "7200", "--retry", "3", "--continue-at", "-", "--parallel", "--parallel-max", "6"].map(String::from).into();
    let mut missing = Vec::new();
    for file in files() {
        let path = part.join(file.name);
        if file.is_right(&path) {
            continue;
        }
        if std::fs::metadata(&path).is_ok_and(|m| m.len() >= file.size) {
            std::fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
        std::fs::create_dir_all(path.parent().unwrap_or(&part)).map_err(|e| e.to_string())?;
        args.extend(["--output".into(), path.display().to_string(), "--url".into(), format!("{MAKERS}/{}", file.name)]);
        missing.push(file);
    }
    if !missing.is_empty() {
        std::thread::scope(|s| {
            let download = s.spawn(|| crate::sounds::curl(&args));
            while !download.is_finished() {
                std::thread::sleep(Duration::from_millis(250));
                got(files().map(|f| std::fs::metadata(part.join(f.name)).map_or(0, |m| m.len())).sum());
            }
            download.join().unwrap_or_else(|_| Err("it stopped".into()))
        })?;
        if let Some(bad) = missing.iter().find(|f| !f.is_right(&part.join(f.name))) {
            let _ = std::fs::remove_file(part.join(bad.name));
            return Err("it arrived damaged. Try again".into());
        }
    }
    std::fs::rename(&part, &to).map_err(|e| e.to_string())
}

impl AppState {
    pub fn get_voices(&mut self) {
        let Some(sender) = self.jobs_sender().filter(|_| self.voices.getting.is_none()) else { return };
        self.voices.getting = Some(0);
        self.voices.problem = None;
        jobs::spawn_guarded(sender, "Getting voices", |s| {
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| get_model(&|bytes| s.send(JobEvent::Voices(Event::Progress(bytes))))))
                .unwrap_or_else(|e| Err(jobs::panic_message(e)));
            s.send(JobEvent::Voices(Event::Done(done)));
        });
    }

    pub fn no_voices(&mut self) {
        self.voices.wanted = false;
        self.voices.problem = None;
        self.reply_to_ai("Go on without a voice.".into());
    }

    pub fn voices_event(&mut self, event: Event) {
        match event {
            Event::Progress(bytes) => {
                if let Some(got) = &mut self.voices.getting {
                    *got = bytes;
                }
            }
            Event::Done(Ok(())) => {
                self.voices.getting = None;
                let mut asked = false;
                self.each_desk(|s| {
                    if std::mem::take(&mut s.voices.wanted) {
                        asked = true;
                        s.reply_to_ai("The voices are here now. Go on.".into());
                    }
                });
                if !asked {
                    self.push_toast("Voices are ready", false);
                }
            }
            Event::Done(Err(why)) => {
                self.voices.getting = None;
                let said = format!("The voices couldn't be downloaded: {why}.");
                if self.voices.wanted {
                    self.voices.problem = Some(said);
                } else {
                    self.push_toast(said, true);
                }
            }
        }
    }
}

/// What the tool was asked to say, checked.
struct Wanted {
    text: String,
    captions: Option<String>,
    voice: &'static voice::Voice,
}

fn wanted(args: &Value) -> Result<Wanted, String> {
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let id = text("voice");
    let voice = voice::Voice::named(&id).ok_or_else(|| {
        let all: Vec<&str> = voice::VOICES.iter().map(|v| v.id).collect();
        format!("There is no voice {id:?}. There are: {}.", all.join(", "))
    })?;
    Ok(Wanted { text: text("text"), captions: Some(text("captions")).filter(|c| !c.is_empty()), voice })
}

pub fn tool_make_voice(state: &AppState, args: &Value, reply_tx: Sender<ToolReply>) {
    let name = args.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    let (wanted, sender) = match (wanted(args), state.jobs_sender()) {
        (Ok(wanted), Some(sender)) => (wanted, sender),
        (Err(why), _) => {
            let _ = reply_tx.send(ToolReply::error(why));
            return;
        }
        (_, None) => {
            let _ = reply_tx.send(ToolReply::error("Background jobs unavailable."));
            return;
        }
    };
    let folder = folder(state, "Sounds");
    std::thread::spawn(move || {
        if !model().is_dir() {
            sender.send(JobEvent::VoicesWanted { reply_tx });
            return;
        }
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<_, String> {
            /// Each takes some 200 MB while it speaks.
            static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
            let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
            let said = voice::speak(&model(), &wanted.text, wanted.voice, &CancelToken::default()).map_err(|e| e.to_string())?;
            let words = match &wanted.captions {
                Some(captions) => voice::rewritten(&said.words, captions)?,
                None => said.words.clone(),
            };
            let path = keep_made(&folder, &crate::toolhost::file_name(if name.trim().is_empty() { "voice" } else { &name }), "wav", &said.wav())?;
            Ok((path, said.seconds(), words))
        }))
        .unwrap_or_else(|e| Err(format!("make_voice failed: {}", jobs::panic_message(e))));
        match made {
            Err(why) => {
                let _ = reply_tx.send(ToolReply::error(why));
            }
            Ok((path, seconds, words)) => {
                let credit = wanted.voice.credit();
                let mut about = json!({ "seconds": hundredths(seconds), "sentences": sentences(&words) });
                if let Some(credit) = &credit {
                    about["credit"] = json!(credit);
                }
                let transcript = Some(Transcript { locale: wanted.voice.locale.into(), words });
                sender.send(JobEvent::SoundMade { path, seconds, credit, transcript, about, reply_tx });
            }
        }
    });
}

/// The AI wants to speak, and there is nothing to speak with.
pub fn ask_for_voices(state: &mut AppState, reply_tx: &Sender<ToolReply>) {
    let reply = if state.unattended {
        ToolReply::error("There are no voices on this computer, and nobody is there to add them. Go on without one.")
    } else {
        state.voices.wanted = true;
        ToolReply::text(
            "No voice yet: speaking needs a free download, and the person is being asked on screen whether to get it. End your turn now, without asking them yourself; the next message says whether the voices are here.",
        )
    };
    let _ = reply_tx.send(reply);
}

fn hundredths(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// When each sentence is said, to time pictures by.
fn sentences(words: &[Word]) -> Vec<Value> {
    let ends = |w: &Word| w.text.trim_end_matches(['"', '\'', ')', '”', '’']).ends_with(['.', '!', '?', '।', '…', '。', '！', '？', '؟']);
    words
        .split_inclusive(ends)
        .filter_map(|s| {
            let text = s.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
            Some(json!({ "text": text, "start": hundredths(s.first()?.start), "end": hundredths(s.last()?.end) }))
        })
        .collect()
}

/// *Blocking.* Every "voice" in a scene's acts names a sound the mouth follows. How far it opens is
/// written into the scene, so it stays whole without the sound.
pub fn follow_voices(scene: &mut Value, assets: &[Asset]) -> Result<(), String> {
    follow(scene, assets, &mut HashMap::new())
}

fn follow(scene: &mut Value, assets: &[Asset], mouths: &mut HashMap<String, String>) -> Result<(), String> {
    match scene {
        Value::Array(all) => all.iter_mut().try_for_each(|v| follow(v, assets, mouths)),
        Value::Object(thing) => {
            for act in thing.get_mut("acts").and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_object_mut) {
                let from = act.remove("voice_from").and_then(|v| v.as_f64()).unwrap_or(0.0).max(0.0);
                let Some(id) = act.remove("voice") else { continue };
                let id = id.as_str().unwrap_or("").to_string();
                let asset = assets.iter().find(|a| a.id == id && a.has_audio).ok_or_else(|| format!("No sound {id:?} for \"voice\" to follow."))?;
                if !mouths.contains_key(&id) {
                    let loud = genshorts_media::waveform(&asset.path, voice::MOUTHS).map_err(|e| e.to_string())?;
                    mouths.insert(id.clone(), voice::mouth(&loud));
                }
                let all = mouths.get(&id).map_or("", String::as_str);
                let per_second = f64::from(voice::MOUTHS);
                let start = (from * per_second).round() as usize;
                let long = act.get("seconds").and_then(Value::as_f64).map_or(usize::MAX, |s| (s.max(0.0) * per_second).ceil() as usize);
                let mouth: String = all.chars().skip(start).take(long).collect();
                if mouth.is_empty() {
                    return Err(format!("{} is only {:.1} s long, so nothing is said from {from} s.", asset.name, asset.duration));
                }
                act.insert("mouth".into(), json!(mouth));
            }
            thing.iter_mut().filter(|(key, _)| matches!(key.as_str(), "things" | "holds")).try_for_each(|(_, v)| follow(v, assets, mouths))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_of_the_model_is_known() {
        let all: Vec<File> = files().collect();
        assert_eq!(all.len(), FILES.lines().count());
        assert!(all.iter().all(|f| f.sum.len() == 64 && f.size > 0 && !f.name.starts_with('/') && !f.name.contains("..")));
        assert!(all.iter().any(|f| f.name == "model.safetensors"));
        for v in voice::VOICES {
            assert!(all.iter().any(|f| f.name == format!("voices/presets/{}.safetensors", v.id)), "{}", v.id);
        }
    }

    #[test]
    fn sentences_have_times() {
        let word = |text: &str, start: f64| Word { text: text.into(), start, end: start + 0.404 };
        let all = sentences(&[word("नमस्ते", 0.0), word("दोस्तों।", 0.5), word("Chalo!", 1.5), word("bye", 2.0)]);
        assert_eq!(all[0], json!({ "text": "नमस्ते दोस्तों।", "start": 0.0, "end": 0.9 }));
        assert_eq!((all.len(), &all[2]["text"]), (3, &json!("bye")));
    }
}
