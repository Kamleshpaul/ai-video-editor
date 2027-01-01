//! Speech from written words, made on this computer with Pokka (plain Rust). Its model is a folder
//! the app downloads when someone wants a voice. Also how far a mouth opens for a sound.

use crate::loudness::{Limiter, Meter};
use crate::{CancelToken, MediaError, Result};
use genshorts_core::Word;
use pokka_core::{
    ChunkAccumulator, DEFAULT_FADE_SAMPLES, DEFAULT_MAX_PAUSE_SAMPLES, GenParams, PokkaFrontend, Runtime, SAMPLE_RATE, SilenceStopMonitor,
    WordTimestamp, align::AttentionCapture, chunking, default_chunk_max_steps, filter_silence_stop, short_chunk_silence_samples,
};
use std::path::Path;

/// About four minutes of speech.
pub const MOST_LETTERS: usize = 4000;

/// Somebody who can speak.
#[derive(Debug, PartialEq, Eq)]
pub struct Voice {
    pub id: &'static str,
    /// Such as `hi-IN`.
    pub locale: &'static str,
    pub about: &'static str,
    /// Whose recordings it was made from, where their licence asks for the name.
    pub by: Option<&'static str>,
}

const fn voice(id: &'static str, locale: &'static str, about: &'static str, by: Option<&'static str>) -> Voice {
    Voice { id, locale, about, by }
}

const VCTK: Option<&str> = Some("CSTR VCTK Corpus, University of Edinburgh");
const FLEURS: Option<&str> = Some("Google FLEURS-R");
const SYSPIN: Option<&str> = Some("SYSPIN, SPIRE Lab, IISc Bangalore");

/// Japanese is left out: reading it needs a dictionary that isn't Rust.
pub const VOICES: &[Voice] = &[
    voice("hi", "hi-IN", "Hindi, woman", SYSPIN),
    voice("hi-m", "hi-IN", "Hindi, man", SYSPIN),
    voice("en-us-f", "en-US", "American English, woman", None),
    voice("en-us-f2", "en-US", "American English, another woman", VCTK),
    voice("en-us-m", "en-US", "American English, man", Some("LibriSpeech, enhanced by Kyutai")),
    voice("en-us-m2", "en-US", "American English, another man", VCTK),
    voice("en-gb-f", "en-GB", "British English, woman", VCTK),
    voice("en-gb-m", "en-GB", "British English, man", VCTK),
    voice("en-gb-m2", "en-GB", "British English, second man", None),
    voice("en-gb-m3", "en-GB", "British English, third man", Some("Hi-Fi TTS, NVIDIA")),
    voice("en-au-m", "en-AU", "Australian English, man", VCTK),
    voice("en-intl-f", "en-US", "international English, woman", None),
    voice("en-intl-m", "en-US", "international English, man", None),
    voice("es", "es-MX", "Spanish, woman", FLEURS),
    voice("es-m", "es-MX", "Spanish, man", FLEURS),
    voice("fr", "fr-FR", "French, woman", Some("SIWIS, Idiap Research Institute")),
    voice("de", "de-DE", "German, man", Some("Thorsten-Voice")),
    voice("it", "it-IT", "Italian, woman", FLEURS),
    voice("pt", "pt-BR", "Portuguese, man", FLEURS),
    voice("ru", "ru-RU", "Russian, man", FLEURS),
    voice("ru-f", "ru-RU", "Russian, woman", FLEURS),
    voice("ar", "ar-SA", "Arabic, woman", FLEURS),
    voice("zh", "zh-CN", "Mandarin, woman", None),
    voice("ko", "ko-KR", "Korean, man", FLEURS),
    voice("ko-f", "ko-KR", "Korean, woman", FLEURS),
    voice("cs", "cs-CZ", "Czech, woman", Some("Czech Speech Combined")),
    voice("uk", "uk-UA", "Ukrainian, woman", None),
    voice("fa", "fa-IR", "Persian, woman", None),
];

impl Voice {
    pub fn named(id: &str) -> Option<&'static Self> {
        VOICES.iter().find(|v| v.id == id)
    }

    fn language(&self) -> &'static str {
        self.locale.split('-').next().unwrap_or(self.locale)
    }

    /// What to put in a post's description.
    pub fn credit(&self) -> Option<String> {
        self.by.map(|by| format!("Voice made with Pokka from recordings by {by} (CC BY 4.0)"))
    }
}

/// Something said: one channel of sound, and when each word comes.
#[derive(Debug)]
pub struct Spoken {
    samples: Vec<f32>,
    pub words: Vec<Word>,
}

impl Spoken {
    pub fn seconds(&self) -> f64 {
        self.samples.len() as f64 / SAMPLE_RATE as f64
    }

    /// As a 16-bit WAV file.
    pub fn wav(&self) -> Vec<u8> {
        let (rate, size) = (SAMPLE_RATE as u32, self.samples.len() as u32 * 2);
        let mut out = Vec::with_capacity(44 + size as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + size).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&size.to_le_bytes());
        for s in &self.samples {
            out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
        }
        out
    }
}

/// *Blocking*, for about a tenth of the time the speech lasts. Says `text` with the model in `model`.
pub fn speak(model: &Path, text: &str, voice: &Voice, stop: &CancelToken) -> Result<Spoken> {
    let fail = MediaError::Message;
    if !text.chars().any(char::is_alphanumeric) {
        return Err(fail("There are no words to say.".into()));
    }
    if text.chars().count() > MOST_LETTERS {
        return Err(fail(format!("That is too long to say at once. Keep it under {MOST_LETTERS} letters and make the rest separately.")));
    }
    let language = voice.language();
    // Which English it is.
    let variety = (language == "en").then_some(voice.locale);
    let front = PokkaFrontend::from_bundle_dir(model).map_err(fail)?;
    let pokka = Runtime::new(model, true, "cpu").map_err(fail)?;
    let (frames, sound_of) = pokka.resolve_voice(voice.id, None).map_err(fail)?;
    let most = chunking::default_max_tokens(language);
    let count = |s: &str| Ok::<_, MediaError>(front.encode(language, s, variety).len());
    let parts = chunking::split_chunks(text, most, true, 25, true, count)?;
    let mut all = ChunkAccumulator::new(DEFAULT_FADE_SAMPLES, Some(DEFAULT_MAX_PAUSE_SAMPLES));
    for (i, part) in parts.iter().enumerate() {
        let (tokens, words) = front.encode_with_spans(language, &part.text, variety);
        let words = part.words_in_source(text, &words);
        let params = GenParams { max_steps: default_chunk_max_steps(tokens.len()), seed: GenParams::default().seed + i as u64, ..GenParams::default() };
        let mut heard = AttentionCapture::for_arch(frames, tokens.len(), pokka.num_layers(), pokka.num_heads());
        let mut quiet = short_chunk_silence_samples(&part.text, tokens.len()).map(SilenceStopMonitor::new);
        let mut sound = Vec::new();
        pokka
            .stream_with_attn(&tokens, sound_of, &params, None, Some(&mut heard), |more| {
                let (keep, on) = filter_silence_stop(&mut quiet, more);
                sound.extend_from_slice(keep);
                on && !stop.is_cancelled()
            })
            .map_err(fail)?;
        if stop.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        all.push_chunk(&sound, Some(&heard), &words, part.paragraph_end, i + 1 == parts.len());
    }
    if all.pcm.is_empty() {
        return Err(fail("Nothing could be said of that.".into()));
    }
    let words = timed(text, &all.words, all.pcm.len() as f64 / SAMPLE_RATE as f64);
    Ok(Spoken { samples: loud_enough(&all.pcm), words })
}

/// The same sound at -16 LUFS. As it comes it is so quiet that turning its clip all the way up
/// isn't enough beside music.
fn loud_enough(samples: &[f32]) -> Vec<f32> {
    const WANT: f64 = -16.0;
    let rate = SAMPLE_RATE as u32;
    let both: Vec<[f32; 2]> = samples.iter().map(|s| [*s; 2]).collect();
    let mut meter = Meter::default();
    meter.hear(rate, &both);
    let Some(is) = meter.lufs() else { return samples.to_vec() };
    let gain = 10f64.powf((WANT - is) / 20.0).min(8.0) as f32;
    let mut limiter = Limiter::new(rate);
    // It answers a little late: what comes first is dropped, and some silence gets the end out.
    let late = (f64::from(rate) * Limiter::DELAY) as usize - 1;
    both.iter().map(|s| s.map(|v| v * gain)).chain(std::iter::repeat_n([0.0; 2], late)).map(|s| limiter.next(s)[0]).skip(late).collect()
}

/// The words of a text as they are written, each with the marks that belong to it, and where it is.
fn written(text: &str) -> Vec<(String, std::ops::Range<usize>)> {
    let mut words: Vec<(String, std::ops::Range<usize>)> = Vec::new();
    for word in text.split_whitespace() {
        let from = word.as_ptr() as usize - text.as_ptr() as usize;
        match words.last_mut() {
            // A dash standing alone is nobody's word.
            Some(last) if !word.chars().any(char::is_alphanumeric) => {
                last.0 = format!("{} {word}", last.0);
                last.1.end = from + word.len();
            }
            _ => words.push((word.to_string(), from..from + word.len())),
        }
    }
    words
}

/// When each written word is said. Where none was heard it gets a place between its neighbours.
fn timed(text: &str, heard: &[WordTimestamp], long: f64) -> Vec<Word> {
    let written = written(text);
    // Chinese has no spaces: there the words are those that were heard.
    if written.len() * 3 < heard.len() {
        return heard.iter().filter(|w| !w.word.trim().is_empty()).map(|w| Word { text: w.word.clone(), start: w.start_s, end: w.end_s.max(w.start_s) }).collect();
    }
    let mut words: Vec<Word> = Vec::with_capacity(written.len());
    for (text, at) in written {
        let said = heard.iter().filter(|w| w.char_start < at.end && w.char_end > at.start);
        let (start, end) = said.fold((f64::MAX, 0.0_f64), |(a, b), w| (a.min(w.start_s), b.max(w.end_s)));
        let before = words.last().map_or(0.0, |w| w.end);
        let start = if start == f64::MAX { before } else { start.max(before) };
        words.push(Word { text, start: start.min(long), end: end.max(start).min(long) });
    }
    words
}

/// The same words written another way, to be read: as many, in the same order.
pub fn rewritten(words: &[Word], captions: &str) -> std::result::Result<Vec<Word>, String> {
    let read = written(captions);
    if read.len() != words.len() {
        return Err(format!("\"captions\" has {} words and \"text\" has {}. They must match word for word.", read.len(), words.len()));
    }
    Ok(words.iter().zip(read).map(|(w, (text, _))| Word { text, ..*w }).collect())
}

/// How many times a second a mouth is given.
pub const MOUTHS: u32 = 20;

/// How far a mouth opens for a sound whose loudest moments are `loud`, [`MOUTHS`] times a second:
/// a digit each, 0 shut and 9 wide open.
pub fn mouth(loud: &[f32]) -> String {
    let mut order: Vec<f32> = loud.iter().copied().filter(|l| l.is_finite() && *l > 0.004).collect();
    order.sort_by(f32::total_cmp);
    let Some(strong) = order.get(order.len() * 9 / 10).copied() else { return "0".repeat(loud.len()) };
    loud.iter()
        .map(|l| {
            let open = ((l / strong - 0.1) / 0.9).clamp(0.0, 1.0).powf(0.8);
            char::from(b'0' + (open * 9.0).round() as u8)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(text: &str, word: &str, start_s: f64, end_s: f64) -> WordTimestamp {
        let char_start = text.find(word).unwrap();
        WordTimestamp { word: word.into(), start_s, end_s, char_start, char_end: char_start + word.len() }
    }

    #[test]
    fn written_words_keep_their_marks_and_get_their_times() {
        let text = "दोस्तों, आज — 500 लोग आए!";
        let times = [heard(text, "दोस्तों", 0.1, 0.6), heard(text, "आज", 0.7, 0.9), heard(text, "500", 1.0, 1.5), heard(text, "आए", 2.0, 2.4)];
        let words = timed(text, &times, 2.3);
        let all: Vec<(&str, f64, f64)> = words.iter().map(|w| (w.text.as_str(), w.start, w.end)).collect();
        assert_eq!(all, [("दोस्तों,", 0.1, 0.6), ("आज —", 0.7, 0.9), ("500", 1.0, 1.5), ("लोग", 1.5, 1.5), ("आए!", 2.0, 2.3)]);

        let read = rewritten(&words, "Doston, aaj 500 log aaye!").unwrap();
        assert_eq!((read[0].text.as_str(), read[4].text.as_str(), read[4].start), ("Doston,", "aaye!", 2.0));
        assert!(rewritten(&words, "Doston aaj").unwrap_err().contains("2 words"));
    }

    #[test]
    fn words_without_spaces_are_those_that_were_heard() {
        let text = "今天天气真不错。";
        let times = ["今天", "天气", "真", "不错"].map(|w| heard(text, w, 0.0, 0.5));
        assert_eq!(timed(text, &times, 2.0).len(), 4);
    }

    #[test]
    fn a_quiet_voice_is_made_loud_without_moving_it() {
        let quiet: Vec<f32> = (0..48_000).map(|i| if i < 24_000 { 0.0 } else { (i as f32 * 0.1).sin() * 0.05 }).collect();
        let loud = loud_enough(&quiet);
        assert_eq!(loud.len(), quiet.len());
        let mut meter = Meter::default();
        meter.hear(SAMPLE_RATE as u32, &loud.iter().map(|s| [*s; 2]).collect::<Vec<_>>());
        assert!((meter.lufs().unwrap() + 16.0).abs() < 0.5, "{:?}", meter.lufs());
        assert!(loud[..23_990].iter().all(|s| s.abs() < 1e-6) && loud[24_010..24_060].iter().any(|s| s.abs() > 0.1));
        assert_eq!(loud_enough(&[0.0; 30_000]), vec![0.0; 30_000]);
    }

    #[test]
    fn a_mouth_is_shut_in_silence_and_open_when_loud() {
        assert_eq!(mouth(&[0.0, 0.0]), "00");
        let open = mouth(&[0.0, 0.2, 0.5, 0.01, 0.5, 0.25]);
        let n: Vec<u8> = open.bytes().map(|b| b - b'0').collect();
        assert_eq!((n[0], n[2], n[3], n[4]), (0, 9, 0, 9));
        assert!(n[1] > 1 && n[1] < n[5] && n[5] < 9, "{open}");
    }

    #[test]
    fn voices_have_names_of_their_own_and_mistakes_are_told() {
        let mut ids: Vec<&str> = VOICES.iter().map(|v| v.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), VOICES.len());
        let hindi = Voice::named("hi-m").unwrap();
        assert!(hindi.credit().unwrap().contains("IISc") && Voice::named("en-us-f").unwrap().credit().is_none());
        let nowhere = Path::new("/nowhere");
        let stop = CancelToken::default();
        assert!(speak(nowhere, " ... ", hindi, &stop).unwrap_err().to_string().contains("no words"));
        assert!(speak(nowhere, &"अ ".repeat(MOST_LETTERS), hindi, &stop).unwrap_err().to_string().contains("too long"));
        assert!(speak(nowhere, "नमस्ते", hindi, &stop).is_err());
    }

    /// `VOICE_MODEL=folder cargo test -p genshorts-media --lib says_it -- --ignored --nocapture`
    #[test]
    #[ignore = "needs the downloaded model"]
    fn live_says_it_and_knows_when() {
        let model = std::env::var_os("VOICE_MODEL").unwrap();
        let text = "जयपुर की एक छोटी सी गली में, राजू ने अपनी चाय की दुकान खोली। पहले दिन सिर्फ़ तीन ग्राहक आए।";
        let began = std::time::Instant::now();
        let said = speak(Path::new(&model), text, Voice::named("hi-m").unwrap(), &CancelToken::default()).unwrap();
        println!("{:.2} s of speech in {:.2} s", said.seconds(), began.elapsed().as_secs_f64());
        if let Some(out) = std::env::var_os("VOICE_OUT") {
            std::fs::write(out, said.wav()).unwrap();
        }
        assert_eq!(said.words.len(), text.split_whitespace().count());
        assert!(said.words.windows(2).all(|w| w[0].start <= w[0].end && w[0].end <= w[1].start + 1e-9), "{:?}", said.words);
        assert!(said.words.last().unwrap().end > said.seconds() - 0.6);
    }
}
