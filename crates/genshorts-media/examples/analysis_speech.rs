//! Throwaway CLI/app helper for verifying real SFSpeechRecognizer transcription inside a signed
//! `.app` bundle with `NSSpeechRecognitionUsageDescription` in its Info.plist.
use genshorts_media::{CancelToken, transcribe, transcription_available};
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out_path = args
        .get(2)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp/genshorts-speech-test.txt"));
    let input_path = match args.get(1) {
        Some(p) => PathBuf::from(p),
        None => {
            let _ = std::fs::write(&out_path, "ERROR: missing input media path arg\n");
            std::process::exit(2);
        }
    };
    let locale = args.get(3).map(String::as_str);

    let mut log = String::new();
    log.push_str(&format!("input: {}\n", input_path.display()));
    log.push_str(&format!("locale_arg: {:?}\n", locale));

    match transcription_available() {
        Ok(()) => log.push_str("transcription_available: Ok\n"),
        Err(msg) => {
            log.push_str(&format!("transcription_available: Err({msg})\n"));
            let _ = std::fs::write(&out_path, log);
            std::process::exit(1);
        }
    }

    let start = Instant::now();
    let res = transcribe(
        &input_path,
        locale,
        &|p| {
            eprintln!("progress: {:.0}%", p * 100.0);
        },
        &CancelToken::default(),
    );
    let elapsed = start.elapsed();
    log.push_str(&format!("elapsed_ms: {}\n", elapsed.as_millis()));

    match res {
        Ok(transcript) => {
            log.push_str(&format!("status: Ok\nlocale: {}\nword_count: {}\n", transcript.locale, transcript.words.len()));
            let full: String = transcript
                .words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            log.push_str(&format!("text: {full}\n"));
            match serde_json::to_string_pretty(&transcript) {
                Ok(json) => log.push_str(&format!("json:\n{json}\n")),
                Err(e) => log.push_str(&format!("json_error: {e}\n")),
            }
            let _ = std::fs::write(&out_path, log);
        }
        Err(err) => {
            log.push_str(&format!("status: Err({err})\n"));
            let _ = std::fs::write(&out_path, log);
            std::process::exit(1);
        }
    }
}
