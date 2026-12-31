//! Speech to text with word timings (SFSpeechRecognizer, on-device when the locale supports it).
use crate::analysis::{PcmAudioReader, create_pcm_audio_reader, probe, waveform_with_cancel};
use crate::{CancelToken, MediaError, Result};
use block2::RcBlock;
use objc2::rc::autoreleasepool;
use objc2::AnyThread;
use objc2_av_foundation::AVAssetReaderStatus;
use objc2_foundation::{NSBundle, NSError, NSLocale, NSOperationQueue, NSString};
use objc2_speech::{
    SFSpeechAudioBufferRecognitionRequest, SFSpeechRecognitionResult, SFSpeechRecognizer,
    SFSpeechRecognizerAuthorizationStatus,
};
use genshorts_core::{Transcript, Word};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const LEVEL_SLICES_PER_SECOND: u32 = 10;
/// Fine levels for finding where each word really starts and stops.
const EDGE_SLICES_PER_SECOND: u32 = 100;
const TARGET_CHUNK_SECS: f64 = 45.0;
const MAX_CHUNK_SECS: f64 = 55.0;
const SEARCH_WINDOW_BEFORE_TARGET_SECS: f64 = 10.0;
/// People may not see the prompt for a while; giving up early would lose their captions.
const AUTH_TIMEOUT: Duration = Duration::from_secs(3600);
static AWAITING_PERMISSION: AtomicBool = AtomicBool::new(false);
const CHUNK_TIMEOUT: Duration = Duration::from_secs(120);
const CHUNK_ATTEMPTS: usize = 3;
const CHUNK_RETRY_PAUSE: Duration = Duration::from_millis(500);
const CANCEL_POLL_STEP: Duration = Duration::from_millis(25);
const RECOGNITION_SAMPLE_RATE: u32 = 16_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ChunkRange {
    pub start: f64,
    pub end: f64,
}

/// Whether transcription can run in this process. macOS kills a process that asks for speech
/// access without an `NSSpeechRecognitionUsageDescription` in its bundle, so this checks the main
/// bundle's Info.plist first and returns a sentence the UI can show when it can't.
pub fn transcription_available() -> std::result::Result<(), String> {
    autoreleasepool(|_| {
        let bundle = NSBundle::mainBundle();
        let key = NSString::from_str("NSSpeechRecognitionUsageDescription");
        let Some(val) = bundle.objectForInfoDictionaryKey(&key) else {
            return Err(
                "Speech transcription requires an app bundle with NSSpeechRecognitionUsageDescription in its Info.plist."
                    .into(),
            );
        };
        let Ok(ns_str) = val.downcast::<NSString>() else {
            return Err(
                "Speech transcription is unavailable: NSSpeechRecognitionUsageDescription in Info.plist is not a string."
                    .into(),
            );
        };
        if ns_str.to_string().trim().is_empty() {
            return Err(
                "Speech transcription is unavailable: NSSpeechRecognitionUsageDescription in Info.plist is empty."
                    .into(),
            );
        }
        Ok(())
    })
}

/// True while macOS is asking the person to allow speech recognition.
pub fn awaiting_speech_permission() -> bool {
    AWAITING_PERMISSION.load(Ordering::Relaxed)
}

/// Requests speech recognition authorization at most once per process.
fn ensure_authorized(cancel: &CancelToken) -> Result<()> {
    static AUTH_STATE: OnceLock<Mutex<Option<SFSpeechRecognizerAuthorizationStatus>>> =
        OnceLock::new();
    let lock = AUTH_STATE.get_or_init(|| Mutex::new(None));
    let mut cached = lock
        .lock()
        .map_err(|_| MediaError::Message("Speech authorization state poisoned".into()))?;

    // SAFETY: Caller has already verified `transcription_available()` returned `Ok(())`.
    let current = unsafe { SFSpeechRecognizer::authorizationStatus() };
    let status = match current {
        SFSpeechRecognizerAuthorizationStatus::NotDetermined => {
            if let Some(prev) = *cached {
                prev
            } else {
                let (tx, rx) = mpsc::channel();
                let tx = Mutex::new(Some(tx));
                let block = RcBlock::new(move |s: SFSpeechRecognizerAuthorizationStatus| {
                    if let Ok(mut guard) = tx.lock()
                        && let Some(sender) = guard.take()
                    {
                        let _ = sender.send(s);
                    }
                });
                // SAFETY: `transcription_available()` passed (Info.plist has usage description),
                // and `block` is a valid completion handler retained until invoked.
                unsafe { SFSpeechRecognizer::requestAuthorization(&block) };
                AWAITING_PERMISSION.store(true, Ordering::Relaxed);
                struct Answered;
                impl Drop for Answered {
                    fn drop(&mut self) {
                        AWAITING_PERMISSION.store(false, Ordering::Relaxed);
                    }
                }
                let _answered = Answered;

                let deadline = Instant::now() + AUTH_TIMEOUT;
                let received = loop {
                    if cancel.is_cancelled() {
                        return Err(MediaError::Cancelled);
                    }
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(MediaError::Message(
                            "Timed out waiting for macOS speech recognition permission.".into(),
                        ));
                    }
                    match rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
                        Ok(s) => break s,
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            return Err(MediaError::Message(
                                "Speech recognition permission request did not complete.".into(),
                            ));
                        }
                    }
                };
                *cached = Some(received);
                received
            }
        }
        other => {
            *cached = Some(other);
            other
        }
    };

    match status {
        SFSpeechRecognizerAuthorizationStatus::Authorized => Ok(()),
        SFSpeechRecognizerAuthorizationStatus::Denied => Err(MediaError::Message(
            "Speech recognition permission was denied. Enable it in System Settings → Privacy & Security → Speech Recognition."
                .into(),
        )),
        SFSpeechRecognizerAuthorizationStatus::Restricted => Err(MediaError::Message(
            "Speech recognition is restricted on this Mac.".into(),
        )),
        SFSpeechRecognizerAuthorizationStatus::NotDetermined => Err(MediaError::Message(
            "Speech recognition permission has not been granted.".into(),
        )),
        _ => Err(MediaError::Message(
            "Speech recognition authorization failed with an unknown status.".into(),
        )),
    }
}

/// *Blocking.* `locale` like "en-US"; None uses the system's. `progress` gets 0..=1.
/// Long files are split into chunks (recognition requests are limited to about a minute), cut at
/// quiet moments so no word is split, with times stitched back to file seconds.
pub fn transcribe(
    path: &Path,
    locale: Option<&str>,
    progress: &dyn Fn(f32),
    cancel: &CancelToken,
) -> Result<Transcript> {
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    // Check Info.plist BEFORE touching any Speech API (macOS kills processes without it).
    transcription_available().map_err(MediaError::Message)?;

    let info = probe(path)?;
    if !info.has_audio || info.duration <= 0.0 {
        progress(1.0);
        return Ok(Transcript {
            locale: locale.unwrap_or_default().to_string(),
            words: Vec::new(),
        });
    }

    ensure_authorized(cancel)?;

    let (recognizer, queue, resolved_locale) = autoreleasepool(|_| -> Result<_> {
        let rec = if let Some(loc_id) = locale {
            let ns_loc = NSString::from_str(loc_id);
            let ns_locale = NSLocale::localeWithLocaleIdentifier(&ns_loc);
            // SAFETY: `ns_locale` is a valid NSLocale.
            unsafe { SFSpeechRecognizer::initWithLocale(SFSpeechRecognizer::alloc(), &ns_locale) }
                .ok_or_else(|| {
                    MediaError::Message(format!("Unsupported speech recognition locale: {loc_id}"))
                })?
        } else {
            // SAFETY: Initializes a recognizer for the user's default locale.
            unsafe { SFSpeechRecognizer::init(SFSpeechRecognizer::alloc()) }.ok_or_else(|| {
                MediaError::Message(
                    "Speech recognition is not supported for the system locale.".into(),
                )
            })?
        };

        // Run result callbacks on a dedicated background operation queue so callers do not need
        // a running main run loop.
        let op_queue = NSOperationQueue::new();
        op_queue.setMaxConcurrentOperationCount(1);
        // SAFETY: `op_queue` is a valid NSOperationQueue; we keep it alive alongside `rec`.
        unsafe { rec.setQueue(&op_queue) };

        // SAFETY: `rec` is a valid SFSpeechRecognizer.
        if !unsafe { rec.isAvailable() } {
            return Err(MediaError::Message(
                "Speech recognizer is currently unavailable on this Mac.".into(),
            ));
        }

        // SAFETY: `rec` is a valid SFSpeechRecognizer.
        let loc_name = unsafe { rec.locale() }.localeIdentifier().to_string();
        Ok((rec, op_queue, loc_name))
    })?;

    // Compute coarse loudness envelope for choosing quiet chunk cut points on longer files.
    let chunks = if info.duration <= MAX_CHUNK_SECS {
        vec![ChunkRange {
            start: 0.0,
            end: info.duration,
        }]
    } else {
        let levels = waveform_with_cancel(path, LEVEL_SLICES_PER_SECOND, cancel)?;
        plan_chunks(
            &levels,
            LEVEL_SLICES_PER_SECOND,
            info.duration,
            TARGET_CHUNK_SECS,
            MAX_CHUNK_SECS,
            SEARCH_WINDOW_BEFORE_TARGET_SECS,
            0.0,
        )
    };

    let total_chunks = chunks.len().max(1);
    let mut chunk_results: Vec<(f64, Vec<Word>)> = Vec::with_capacity(chunks.len());
    let mut first_real_error: Option<MediaError> = None;

    for (idx, chunk) in chunks.iter().enumerate() {
        match recognize_chunk_with_retries(CHUNK_ATTEMPTS, CHUNK_RETRY_PAUSE, cancel, || {
            recognize_chunk(&recognizer, path, *chunk, cancel)
        }) {
            Ok(words) => chunk_results.push((chunk.start, words)),
            Err(MediaError::Cancelled) => return Err(MediaError::Cancelled),
            Err(err) => {
                first_real_error = Some(err);
                break;
            }
        }
        progress((idx + 1) as f32 / total_chunks as f32);
    }

    drop(queue);
    drop(recognizer);

    if let Some(err) = first_real_error {
        return Err(err);
    }

    let mut words = stitch_chunks(&chunk_results);
    // Pause removal relies on true gaps between words. If the levels can't be read, the
    // recognizer's own timings still make good captions.
    match waveform_with_cancel(path, EDGE_SLICES_PER_SECOND, cancel) {
        Ok(levels) => tighten_words(&mut words, &levels, EDGE_SLICES_PER_SECOND),
        Err(MediaError::Cancelled) => return Err(MediaError::Cancelled),
        Err(_) => {}
    }
    Ok(Transcript {
        locale: resolved_locale,
        words,
    })
}

fn sleep_unless_cancelled(duration: Duration, cancel: &CancelToken) -> bool {
    let deadline = Instant::now() + duration;
    loop {
        if cancel.is_cancelled() {
            return false;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return true;
        }
        std::thread::sleep(remaining.min(CANCEL_POLL_STEP));
    }
}

fn recognize_chunk_with_retries(
    attempts: usize,
    retry_pause: Duration,
    cancel: &CancelToken,
    mut run: impl FnMut() -> Result<Vec<Word>>,
) -> Result<Vec<Word>> {
    let max_attempts = attempts.max(1);
    let mut attempt = 0;
    loop {
        if cancel.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        attempt += 1;
        match run() {
            Ok(words) => return Ok(words),
            Err(MediaError::Cancelled) => return Err(MediaError::Cancelled),
            Err(err) if is_no_speech_message(&err) => return Ok(Vec::new()),
            Err(err) if attempt >= max_attempts => return Err(err),
            Err(_) => {
                if !sleep_unless_cancelled(retry_pause, cancel) {
                    return Err(MediaError::Cancelled);
                }
            }
        }
    }
}

fn is_no_speech_message(err: &MediaError) -> bool {
    match err {
        MediaError::Message(m) => {
            let lower = m.to_ascii_lowercase();
            lower.contains("no speech detected") || lower.contains("code 1110")
        }
        MediaError::Cancelled => false,
    }
}

fn recognize_chunk(
    recognizer: &SFSpeechRecognizer,
    path: &Path,
    chunk: ChunkRange,
    cancel: &CancelToken,
) -> Result<Vec<Word>> {
    let duration = (chunk.end - chunk.start).max(0.0);
    if duration <= 0.05 {
        return Ok(Vec::new());
    }

    // SAFETY: `recognizer` is a valid SFSpeechRecognizer.
    let supports_on_device = unsafe { recognizer.supportsOnDeviceRecognition() };

    let request = autoreleasepool(|_| {
        // SAFETY: Allocates and initializes an audio buffer recognition request.
        let req = unsafe { SFSpeechAudioBufferRecognitionRequest::init(SFSpeechAudioBufferRecognitionRequest::alloc()) };
        // SAFETY: `req` is valid.
        unsafe {
            // Speech with pauses arrives as several utterances, and the final result can hold only
            // the last one. Partial results are what announce the earlier ones.
            req.setShouldReportPartialResults(true);
            req.setAddsPunctuation(true);
            req.setRequiresOnDeviceRecognition(supports_on_device);
        }
        req
    });

    type ChunkOutcome = std::result::Result<Vec<Word>, (i64, String)>;
    let (tx, rx) = mpsc::channel::<ChunkOutcome>();
    let tx = Mutex::new(Some(tx));
    let heard = Mutex::new(Vec::<Word>::new());

    let handler = RcBlock::new(
        move |result: *mut SFSpeechRecognitionResult, error: *mut NSError| {
            let mut finish: Option<ChunkOutcome> = None;
            let mut heard = heard.lock().unwrap_or_else(|e| e.into_inner());

            if !error.is_null() {
                // SAFETY: Non-null `error` pointer is valid for the duration of this callback.
                let err_ref = unsafe { &*error };
                let code = err_ref.code() as i64;
                let msg = err_ref.localizedDescription().to_string();
                // Silence after the last utterance ends in an error too; keep what was said.
                finish = Some(if heard.is_empty() { Err((code, msg)) } else { Ok(std::mem::take(&mut *heard)) });
            } else if !result.is_null() {
                // SAFETY: Non-null `result` pointer is valid for the duration of this callback.
                let res_ref = unsafe { &*result };
                // SAFETY: `res_ref` is a valid SFSpeechRecognitionResult.
                let is_final = unsafe { res_ref.isFinal() };
                // Metadata arrives with the last result of each utterance, once its timings are set.
                if is_final || unsafe { res_ref.speechRecognitionMetadata() }.is_some() {
                    let transcription = unsafe { res_ref.bestTranscription() };
                    let formatted = unsafe { transcription.formattedString() }.to_string();
                    let segments = unsafe { transcription.segments() };
                    let mut words = Vec::with_capacity(segments.count());
                    for i in 0..segments.count() {
                        let seg = segments.objectAtIndex(i);
                        // SAFETY: `seg` is a valid SFTranscriptionSegment.
                        let text = unsafe { seg.substring() }.to_string();
                        let start = unsafe { seg.timestamp() };
                        let dur = unsafe { seg.duration() };
                        let end = (start + dur.max(0.0)).max(start);
                        words.extend(split_segment_words(&text, start, end));
                    }
                    merge_formatted_punctuation(&mut words, &formatted);
                    add_utterance(&mut heard, words);
                    if is_final {
                        finish = Some(Ok(std::mem::take(&mut *heard)));
                    }
                }
            }

            if let Some(outcome) = finish
                && let Ok(mut guard) = tx.lock()
                && let Some(sender) = guard.take()
            {
                let _ = sender.send(outcome);
            }
        },
    );

    // SAFETY: `request` is a subclass of `SFSpeechRecognitionRequest` and `handler` stays alive
    // (retained by Speech framework via RcBlock) until completion.
    let task = unsafe {
        recognizer.recognitionTaskWithRequest_resultHandler(&request, &handler)
    };

    // Feed audio PCM sample buffers from AVAssetReader for this chunk's time range.
    let feed_res = autoreleasepool(|_| -> Result<()> {
        let Some(PcmAudioReader { reader, output }) =
            create_pcm_audio_reader(path, RECOGNITION_SAMPLE_RATE, 1, Some((chunk.start, chunk.end)))?
        else {
            return Ok(());
        };

        loop {
            if cancel.is_cancelled() {
                // SAFETY: `reader` is active.
                unsafe { reader.cancelReading() };
                return Err(MediaError::Cancelled);
            }
            let more = autoreleasepool(|_| -> bool {
                // SAFETY: `output` belongs to the started `reader`.
                let Some(sample_buf) = (unsafe { output.copyNextSampleBuffer() }) else {
                    return false;
                };
                // SAFETY: `sample_buf` is a valid Linear PCM CMSampleBuffer.
                unsafe { request.appendAudioSampleBuffer(&sample_buf) };
                true
            });
            if !more {
                break;
            }
        }

        // SAFETY: `reader` is valid.
        if unsafe { reader.status() } == AVAssetReaderStatus::Failed {
            let msg = unsafe { reader.error() }
                .map(|e| e.localizedDescription().to_string())
                .unwrap_or_else(|| "unknown AVAssetReader error".into());
            return Err(MediaError::Message(format!(
                "Failed reading audio chunk [{:.1}s..{:.1}s]: {msg}",
                chunk.start, chunk.end
            )));
        }
        Ok(())
    });

    if let Err(err) = feed_res {
        // SAFETY: `task` is valid.
        unsafe { task.cancel() };
        return Err(err);
    }

    // SAFETY: All sample buffers for this chunk have been appended.
    unsafe { request.endAudio() };

    let deadline = Instant::now() + CHUNK_TIMEOUT;
    let outcome = loop {
        if cancel.is_cancelled() {
            // SAFETY: `task` is valid.
            unsafe { task.cancel() };
            return Err(MediaError::Cancelled);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            // SAFETY: `task` is valid.
            unsafe { task.cancel() };
            return Err(MediaError::Message(format!(
                "Speech recognition timed out on chunk {:.1}s..{:.1}s",
                chunk.start, chunk.end
            )));
        }
        match rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
            Ok(res) => break res,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                // SAFETY: `task` is valid.
                unsafe { task.cancel() };
                return Err(MediaError::Message(
                    "Speech recognition task ended unexpectedly without a result.".into(),
                ));
            }
        }
    };

    drop(task);

    match outcome {
        Ok(words) => Ok(words),
        Err((code, msg)) => {
            if code == 1110 {
                Ok(Vec::new())
            } else {
                Err(MediaError::Message(format!(
                    "Speech recognition failed (code {code}): {msg}"
                )))
            }
        }
    }
}

/// Adds a finished utterance to the words heard so far. A result can also repeat or extend earlier
/// ones, so it replaces everything from its first word on.
fn add_utterance(heard: &mut Vec<Word>, words: Vec<Word>) {
    let Some(first) = words.first() else { return };
    let from = first.start - 0.01;
    heard.retain(|w| w.start < from);
    heard.extend(words);
}

/// Splits a multi-word `SFTranscriptionSegment` proportionally across `[start, end]` so every
/// `Word` holds a single token (macOS on-device Speech occasionally merges a short phrase into
/// one segment).
pub(crate) fn split_segment_words(text: &str, start: f64, end: f64) -> Vec<Word> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.is_empty() {
        return Vec::new();
    }
    let safe_start = start.max(0.0);
    let safe_end = end.max(safe_start);
    if parts.len() == 1 {
        return vec![Word {
            text: parts[0].to_string(),
            start: safe_start,
            end: safe_end,
        }];
    }

    let weights: Vec<usize> = parts.iter().map(|p| p.chars().count().max(1)).collect();
    let total_weight: usize = weights.iter().sum();
    let span = safe_end - safe_start;
    let mut cursor = safe_start;
    let mut out = Vec::with_capacity(parts.len());
    for (idx, (part, weight)) in parts.iter().zip(weights.iter()).enumerate() {
        let w_end = if idx + 1 == parts.len() {
            safe_end
        } else {
            cursor + span * (*weight as f64 / total_weight as f64)
        };
        out.push(Word {
            text: (*part).to_string(),
            start: cursor,
            end: w_end.max(cursor),
        });
        cursor = w_end;
    }
    out
}

/// Chooses chunk boundaries across `[0.0, duration]`, preferring quiet moments near `target_chunk`
/// and never exceeding `max_chunk` seconds.
pub(crate) fn plan_chunks(
    levels: &[f32],
    levels_per_second: u32,
    duration: f64,
    target_chunk: f64,
    max_chunk: f64,
    search_back: f64,
    overlap: f64,
) -> Vec<ChunkRange> {
    if duration <= 0.0 || !duration.is_finite() {
        return Vec::new();
    }
    let max_c = max_chunk.max(1.0);
    let target_c = target_chunk.clamp(0.5, max_c);
    let overlap_c = overlap.clamp(0.0, target_c * 0.25);

    if duration <= max_c {
        return vec![ChunkRange {
            start: 0.0,
            end: duration,
        }];
    }

    let mut chunks = Vec::new();
    let mut start = 0.0;

    while start < duration {
        let remaining = duration - start;
        if remaining <= max_c {
            chunks.push(ChunkRange {
                start,
                end: duration,
            });
            break;
        }

        let search_start = (start + (target_c - search_back).max(1.0)).min(start + max_c);
        let search_end = (start + max_c).min(duration);
        let cut = find_quietest_time(levels, levels_per_second, search_start, search_end)
            .unwrap_or((start + target_c).min(search_end));
        let end = cut.clamp(start + 0.1, duration);
        chunks.push(ChunkRange { start, end });

        let next_start = (end - overlap_c).max(start + 0.1);
        if next_start >= duration - 1e-6 {
            break;
        }
        start = next_start;
    }

    chunks
}

/// Finds the time of the quietest smoothed window within `[window_start, window_end]`.
fn find_quietest_time(
    levels: &[f32],
    levels_per_second: u32,
    window_start: f64,
    window_end: f64,
) -> Option<f64> {
    if levels.is_empty() || levels_per_second == 0 || window_end <= window_start {
        return None;
    }
    let rate = f64::from(levels_per_second);
    let lo = ((window_start * rate).floor() as usize).min(levels.len() - 1);
    let hi = ((window_end * rate).ceil() as usize).min(levels.len() - 1);
    if lo > hi {
        return None;
    }

    // Average over a 3-slice neighborhood so a single zero sample inside speech doesn't win over
    // a real pause between words.
    let mut best_idx = lo;
    let mut best_score = f32::INFINITY;
    for i in lo..=hi {
        let a = i.saturating_sub(1);
        let b = (i + 1).min(levels.len() - 1);
        let slice = &levels[a..=b];
        let score: f32 = slice.iter().copied().sum::<f32>() / slice.len() as f32;
        if score < best_score {
            best_score = score;
            best_idx = i;
        }
    }

    Some((best_idx as f64 + 0.5) / rate)
}

/// Normalizes a word token for overlap comparison: lowercase alphanumeric core only.
/// Shrinks words to the sound they cover. The recognizer stretches words over the pauses (and
/// unrecognized "um"s) beside them, which would leave pause removal nothing to cut: a word whose
/// span contains real silence keeps only its longest stretch of sound.
pub(crate) fn tighten_words(words: &mut [Word], levels: &[f32], per_second: u32) {
    /// Shorter dips are consonants ("cut", "stop"), not pauses.
    const MIN_SILENCE_SECS: f64 = 0.15;
    const MIN_WORD_SECS: f64 = 0.06;
    if levels.is_empty() || per_second == 0 {
        return;
    }
    let mut sorted = levels.to_vec();
    sorted.sort_by(f32::total_cmp);
    let percentile = |q: f64| sorted[((sorted.len() - 1) as f64 * q) as usize];
    let (floor, speech) = (percentile(0.05), percentile(0.9));
    // Constant loud audio (music under the voice) has no silence to find.
    if speech <= 0.0 || floor > speech * 0.5 {
        return;
    }
    let threshold = (floor + (speech - floor) * 0.08).max(0.004);
    let rate = f64::from(per_second);
    let min_silence = (MIN_SILENCE_SECS * rate).round().max(1.0) as usize;

    for word in words {
        let first = ((word.start * rate).floor().max(0.0) as usize).min(levels.len());
        let last = ((word.end * rate).ceil().max(0.0) as usize).min(levels.len());
        if last <= first {
            continue;
        }
        // Stretches of sound, joined across dips too short to be a pause.
        let mut best: Option<(usize, usize)> = None;
        let mut run: Option<(usize, usize)> = None;
        for (i, level) in levels.iter().enumerate().take(last).skip(first) {
            if *level < threshold {
                continue;
            }
            run = match run {
                Some((a, b)) if i - b <= min_silence => Some((a, i + 1)),
                _ => Some((i, i + 1)),
            };
            if let Some((a, b)) = run
                && best.is_none_or(|(x, y)| b - a > y - x || a == x)
            {
                best = run;
            }
        }
        let Some((a, b)) = best else { continue };
        let start = (a as f64 / rate).max(word.start);
        let end = (b as f64 / rate).min(word.end);
        if end - start >= MIN_WORD_SECS {
            word.start = start;
            word.end = end;
        }
    }
}

fn normalize_token(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Counts trailing/leading punctuation and uppercase letters to prefer richer formatted tokens.
fn punctuation_score(s: &str) -> (usize, usize, usize) {
    let trailing_punct = s
        .chars()
        .rev()
        .take_while(|c| !c.is_alphanumeric())
        .count();
    let total_punct = s.chars().filter(|c| !c.is_alphanumeric()).count();
    let uppers = s.chars().filter(|c| c.is_uppercase()).count();
    (trailing_punct, total_punct, uppers)
}

/// Merges capitalization and punctuation between two copies of the same word.
pub(crate) fn merge_punctuation(prev: &str, curr: &str) -> String {
    let prev_t = prev.trim();
    let curr_t = curr.trim();
    if prev_t.is_empty() {
        return curr_t.to_string();
    }
    if curr_t.is_empty() {
        return prev_t.to_string();
    }
    if punctuation_score(curr_t) > punctuation_score(prev_t) {
        curr_t.to_string()
    } else {
        prev_t.to_string()
    }
}

/// Transfers punctuation and capitalization from `SFTranscription::formattedString` onto segment
/// words without disturbing word timings.
pub(crate) fn merge_formatted_punctuation(words: &mut [Word], formatted: &str) {
    let tokens: Vec<&str> = formatted.split_whitespace().collect();
    if tokens.is_empty() || words.is_empty() {
        return;
    }

    let mut ti = 0usize;
    for word in words.iter_mut() {
        let norm_w = normalize_token(&word.text);
        if norm_w.is_empty() {
            continue;
        }
        // Look ahead a few tokens in case formatting split/joined punctuation.
        let search_end = (ti + 4).min(tokens.len());
        if let Some(rel) = tokens[ti..search_end]
            .iter()
            .position(|tok| normalize_token(tok) == norm_w)
        {
            let matched = tokens[ti + rel];
            word.text = merge_punctuation(&word.text, matched);
            ti += rel + 1;
        }
    }
}

/// Stitches per-chunk word lists (times relative to each chunk start) back into file seconds,
/// deduplicating overlapping boundary words while keeping the best punctuation.
pub(crate) fn stitch_chunks(chunks: &[(f64, Vec<Word>)]) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    const OVERLAP_WINDOW_SECS: f64 = 1.5;

    for (offset, words) in chunks {
        if words.is_empty() {
            continue;
        }
        let shifted: Vec<Word> = words
            .iter()
            .filter(|w| !w.text.trim().is_empty())
            .map(|w| {
                let start = (w.start + offset).max(0.0);
                let end = (w.end + offset).max(start);
                Word {
                    text: w.text.trim().to_string(),
                    start,
                    end,
                }
            })
            .collect();

        if out.is_empty() {
            out.extend(shifted);
            continue;
        }

        // Find the longest matching suffix of `out` that matches a prefix of `shifted` within
        // the overlap time tolerance.
        let max_k = out.len().min(shifted.len()).min(12);
        let mut overlap_len = 0usize;
        for k in (1..=max_k).rev() {
            let tail = &out[out.len() - k..];
            let head = &shifted[..k];
            let all_match = tail.iter().zip(head.iter()).all(|(a, b)| {
                let na = normalize_token(&a.text);
                let nb = normalize_token(&b.text);
                !na.is_empty()
                    && na == nb
                    && (a.start - b.start).abs() <= OVERLAP_WINDOW_SECS
            });
            if all_match {
                overlap_len = k;
                break;
            }
        }

        if overlap_len > 0 {
            let tail_start = out.len() - overlap_len;
            for (dst, src) in out[tail_start..].iter_mut().zip(shifted.iter().take(overlap_len)) {
                dst.text = merge_punctuation(&dst.text, &src.text);
                dst.end = dst.end.max(src.end);
            }
            out.extend(shifted.into_iter().skip(overlap_len));
        } else {
            // Also guard against a single duplicate word right at the seam.
            let skip = match (out.last(), shifted.first()) {
                (Some(prev), Some(next))
                    if !normalize_token(&prev.text).is_empty()
                        && normalize_token(&prev.text) == normalize_token(&next.text)
                        && (next.start - prev.start).abs() <= 0.75 =>
                {
                    let merged = merge_punctuation(&prev.text, &next.text);
                    if let Some(last) = out.last_mut() {
                        last.text = merged;
                        last.end = last.end.max(next.end);
                    }
                    1
                }
                _ => 0,
            };
            out.extend(shifted.into_iter().skip(skip));
        }
    }

    out.sort_by(|a, b| a.start.total_cmp(&b.start).then_with(|| a.end.total_cmp(&b.end)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(text: &str, start: f64, end: f64) -> Word {
        Word {
            text: text.into(),
            start,
            end,
        }
    }

    #[test]
    fn every_utterance_is_kept_and_a_full_result_replaces_them() {
        let say = |text: &str, start: f64| Word { text: text.into(), start, end: start + 0.3 };
        let texts = |w: &[Word]| w.iter().map(|w| w.text.clone()).collect::<Vec<_>>();
        let mut heard = Vec::new();
        add_utterance(&mut heard, vec![say("hello", 0.5), say("there", 1.0)]);
        add_utterance(&mut heard, vec![say("second", 6.0)]);
        add_utterance(&mut heard, Vec::new());
        assert_eq!(texts(&heard), ["hello", "there", "second"]);

        // The final result repeats the last utterance with a correction.
        add_utterance(&mut heard, vec![say("seconds", 6.0), say("later", 6.4)]);
        assert_eq!(texts(&heard), ["hello", "there", "seconds", "later"]);

        // Some languages finish with the whole text again.
        add_utterance(&mut heard, vec![say("Hello", 0.5), say("all", 1.0)]);
        assert_eq!(texts(&heard), ["Hello", "all"]);
    }

    #[test]
    fn transcription_available_rejects_unbundled_test_binary() {
        // Test runner binary has no Info.plist NSSpeechRecognitionUsageDescription.
        let res = transcription_available();
        assert!(res.is_err(), "expected Err without Info.plist, got {res:?}");
        let msg = res.unwrap_err();
        assert!(msg.contains("NSSpeechRecognitionUsageDescription"), "unexpected msg: {msg}");
    }

    #[test]
    fn plan_chunks_short_file_is_single_chunk() {
        let chunks = plan_chunks(&[0.5; 100], 10, 30.0, 45.0, 55.0, 10.0, 0.0);
        assert_eq!(chunks, vec![ChunkRange { start: 0.0, end: 30.0 }]);
    }

    #[test]
    fn plan_chunks_cuts_at_quietest_moment_in_window() {
        // 120 seconds at 10 slices/sec = 1200 slices, all loud (0.8) except a quiet pause at 41.0s.
        let mut levels = vec![0.8f32; 1200];
        levels[408..413].fill(0.01);
        // Second pause at 82.0s.
        levels[818..823].fill(0.02);

        let chunks = plan_chunks(&levels, 10, 120.0, 45.0, 55.0, 10.0, 0.0);
        assert!(chunks.len() >= 3, "expected >=3 chunks, got {chunks:?}");
        assert_eq!(chunks[0].start, 0.0);
        assert!((chunks[0].end - 41.0).abs() <= 0.3, "expected cut near 41.0s, got {}", chunks[0].end);
        assert!((chunks[1].end - 82.0).abs() <= 0.3, "expected cut near 82.0s, got {}", chunks[1].end);
        assert_eq!(chunks.last().unwrap().end, 120.0);
        for c in &chunks {
            assert!(c.end - c.start <= 55.0 + 1e-6, "chunk exceeded max length: {c:?}");
        }
    }

    #[test]
    fn plan_chunks_never_exceeds_max_without_levels() {
        let chunks = plan_chunks(&[], 10, 130.0, 45.0, 55.0, 10.0, 0.5);
        assert!(chunks.len() >= 3);
        assert_eq!(chunks[0].start, 0.0);
        assert_eq!(chunks.last().unwrap().end, 130.0);
        for c in &chunks {
            assert!(c.end - c.start <= 55.0 + 1e-6);
        }
    }

    #[test]
    fn stitch_chunks_offsets_deduplicates_and_merges_punctuation() {
        let c1 = (
            0.0,
            vec![w("hello", 0.0, 0.4), w("world", 0.5, 0.9), w("this", 9.6, 9.9), w("is", 9.95, 10.1)],
        );
        let c2 = (
            9.5,
            vec![w("This", 0.1, 0.4), w("is,", 0.45, 0.65), w("a", 0.7, 0.8), w("test.", 0.9, 1.3)],
        );
        let stitched = stitch_chunks(&[c1, c2]);
        let texts: Vec<&str> = stitched.iter().map(|x| x.text.as_str()).collect();
        assert_eq!(texts, vec!["hello", "world", "This", "is,", "a", "test."]);
        assert!((stitched[2].start - 9.6).abs() < 1e-6);
        assert!((stitched[5].start - 10.4).abs() < 1e-6);
        assert!(stitched.windows(2).all(|pair| pair[0].start <= pair[1].start));
    }

    #[test]
    fn merge_punctuation_prefers_richer_form() {
        assert_eq!(merge_punctuation("hello", "Hello,"), "Hello,");
        assert_eq!(merge_punctuation("world.", "world"), "world.");
        assert_eq!(merge_punctuation("rust", "Rust"), "Rust");
        assert_eq!(merge_punctuation("", "ok"), "ok");
    }

    #[test]
    fn merge_formatted_punctuation_updates_words_in_place() {
        let mut words = vec![w("hello", 0.0, 0.3), w("world", 0.4, 0.7), w("great", 0.8, 1.1)];
        merge_formatted_punctuation(&mut words, "Hello, world. Great!");
        let texts: Vec<&str> = words.iter().map(|x| x.text.as_str()).collect();
        assert_eq!(texts, vec!["Hello,", "world.", "Great!"]);
        assert_eq!(words[0].start, 0.0);
        assert_eq!(words[2].end, 1.1);
    }

    #[test]
    fn split_segment_words_distributes_multi_word_segments() {
        let single = split_segment_words("Hello", 1.0, 1.5);
        assert_eq!(single, vec![w("Hello", 1.0, 1.5)]);

        let multi = split_segment_words("and third always add captions", 11.13, 13.20);
        let texts: Vec<&str> = multi.iter().map(|x| x.text.as_str()).collect();
        assert_eq!(texts, vec!["and", "third", "always", "add", "captions"]);
        assert!((multi.first().unwrap().start - 11.13).abs() < 1e-6);
        assert!((multi.last().unwrap().end - 13.20).abs() < 1e-6);
        for pair in multi.windows(2) {
            assert!((pair[0].end - pair[1].start).abs() < 1e-6);
            assert!(pair[0].start < pair[0].end);
        }

        assert!(split_segment_words("   ", 0.0, 1.0).is_empty());
    }

    #[test]
    fn stitch_chunks_single_seam_duplicate() {
        let c1 = (0.0, vec![w("one", 0.0, 0.3), w("two", 1.0, 1.4)]);
        let c2 = (1.2, vec![w("two,", 0.0, 0.3), w("three", 0.4, 0.8)]);
        let stitched = stitch_chunks(&[c1, c2]);
        let texts: Vec<&str> = stitched.iter().map(|x| x.text.as_str()).collect();
        assert_eq!(texts, vec!["one", "two,", "three"]);
    }

    #[test]
    fn tighten_words_uncovers_pauses_and_unrecognized_ums() {
        let w = |text: &str, start, end| Word { text: text.into(), start, end };
        // Sound 0..0.3, silence, an "um" 0.55..0.7, silence, sound 1.0..1.4 with a 50 ms dip.
        let levels: Vec<f32> = (0..160)
            .map(|i| match i {
                0..30 | 55..70 | 100..120 | 125..140 => 0.5,
                _ => 0.001,
            })
            .collect();
        let mut words = vec![w("hook", 0.0, 0.75), w("cut", 0.75, 1.6)];
        tighten_words(&mut words, &levels, 100);
        assert!((words[0].start - 0.0).abs() < 0.011 && (words[0].end - 0.3).abs() < 0.011, "{words:?}");
        assert!((words[1].start - 1.0).abs() < 0.011 && (words[1].end - 1.4).abs() < 0.011, "{words:?}");

        let mut loud = vec![w("song", 0.0, 1.0)];
        tighten_words(&mut loud, &[0.5; 100], 100);
        assert_eq!(loud[0].end, 1.0, "no silence, no change");
    }

    #[test]
    fn tighten_words_finds_the_real_pauses_in_the_sample() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/talk.mp4");
        if !path.exists() {
            eprintln!("skipped: no samples/talk.mp4");
            return;
        }
        // As macOS reported them.
        let mut words: Vec<Word> = [
            ("videos", 2.79, 3.42), ("first", 3.51, 4.17), ("start", 4.26, 4.68),
            ("hook", 4.98, 5.73), ("not", 6.0, 6.3), ("name", 6.48, 6.93), ("second", 6.99, 7.71),
        ]
        .into_iter()
        .map(|(t, start, end)| Word { text: t.into(), start, end })
        .collect();
        let levels = crate::waveform(&path, EDGE_SLICES_PER_SECOND).unwrap();
        tighten_words(&mut words, &levels, EDGE_SLICES_PER_SECOND);
        let gap = |i: usize| words[i + 1].start - words[i].end;
        assert!(gap(0) > 0.2 && gap(1) > 0.2 && gap(5) > 0.2, "{words:?}");
        assert!(gap(3) > 0.6, "the um after \"hook\" is outside both words: {words:?}");
    }

    #[test]
    fn recognize_chunk_with_retries_recovers_from_transient_failure() {
        let cancel = CancelToken::default();
        let mut calls = 0;
        let words = recognize_chunk_with_retries(3, Duration::from_millis(5), &cancel, || {
            calls += 1;
            if calls < 3 {
                Err(MediaError::Message(format!("transient failure {calls}")))
            } else {
                Ok(vec![w("ok", 0.0, 0.5)])
            }
        })
        .unwrap();
        assert_eq!(calls, 3);
        assert_eq!(words, vec![w("ok", 0.0, 0.5)]);
    }

    #[test]
    fn recognize_chunk_with_retries_fails_after_three_attempts_without_hole() {
        let cancel = CancelToken::default();
        let mut calls = 0;
        let err = recognize_chunk_with_retries(3, Duration::from_millis(5), &cancel, || {
            calls += 1;
            Err(MediaError::Message(format!("boom {calls}")))
        })
        .unwrap_err();
        assert_eq!(calls, 3);
        match err {
            MediaError::Message(msg) => assert_eq!(msg, "boom 3"),
            MediaError::Cancelled => panic!("unexpected cancel"),
        }
    }

    #[test]
    fn recognize_chunk_with_retries_treats_no_speech_as_empty_without_retry() {
        let cancel = CancelToken::default();
        let mut calls = 0;
        let words = recognize_chunk_with_retries(3, Duration::from_millis(50), &cancel, || {
            calls += 1;
            Err(MediaError::Message("Speech recognition failed (code 1110): No speech detected".into()))
        })
        .unwrap();
        assert_eq!(calls, 1);
        assert!(words.is_empty());
    }

    #[test]
    fn recognize_chunk_with_retries_cancels_during_pause() {
        let cancel = CancelToken::default();
        let cancel_bg = cancel.clone();
        let mut calls = 0;
        let started = Instant::now();
        let err = recognize_chunk_with_retries(3, Duration::from_secs(5), &cancel, || {
            calls += 1;
            let c = cancel_bg.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(40));
                c.cancel();
            });
            Err(MediaError::Message("transient".into()))
        })
        .unwrap_err();
        assert!(matches!(err, MediaError::Cancelled));
        assert_eq!(calls, 1);
        assert!(started.elapsed() < Duration::from_secs(1), "cancel should interrupt retry pause promptly");
    }

    #[test]
    fn recognize_chunk_with_retries_does_not_retry_cancelled_attempt() {
        let cancel = CancelToken::default();
        let mut calls = 0;
        let err = recognize_chunk_with_retries(3, Duration::from_secs(5), &cancel, || {
            calls += 1;
            Err(MediaError::Cancelled)
        })
        .unwrap_err();
        assert!(matches!(err, MediaError::Cancelled));
        assert_eq!(calls, 1);
    }
}
