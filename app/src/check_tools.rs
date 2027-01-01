//! MCP tool handlers for `check_video` and `watch_video`.
use crate::jobs::panic_message;
use crate::state::AppState;
use genshorts_agent::{ToolContent, ToolReply};
use genshorts_core::{Finding, FindingSeverity};
use genshorts_media::CancelToken;
use genshorts_media::check::{MediaCheckOptions, check_media};
use genshorts_media::watch::watch_video;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread;

/// Checks the open project snapshot using both pure core rules and real pixels/sound.
pub fn tool_check_video(state: &AppState, reply_tx: Sender<ToolReply>) {
    let project = Arc::clone(state.history.project());
    thread::spawn(move || {
        let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut findings: Vec<Finding> = genshorts_core::check_project(&project);
            let opts = MediaCheckOptions {
                max_seconds: 15.0,
                cancel: CancelToken::default(),
            };
            let (mut lufs, mut true_peak_db, mut timed_out, mut frames_checked, mut media_note) =
                (None, None, false, 0usize, None);
            match check_media(&project, &opts) {
                Ok(report) => {
                    findings.extend(report.findings);
                    lufs = report.lufs;
                    true_peak_db = report.true_peak_db;
                    timed_out = report.timed_out;
                    frames_checked = report.frames_checked;
                }
                Err(e) => {
                    media_note = Some(format!("Media check stopped early: {e}"));
                }
            }
            findings.sort_by(|a, b| {
                a.severity
                    .cmp(&b.severity)
                    .then_with(|| a.time.total_cmp(&b.time))
            });
            let must_fix = findings
                .iter()
                .filter(|f| f.severity == FindingSeverity::MustFix)
                .count();
            let worth_a_look = findings.len() - must_fix;
            let mut payload = json!({
                "must_fix": must_fix,
                "worth_a_look": worth_a_look,
                "findings": findings,
                "frames_checked": frames_checked,
            });
            if let Some(v) = lufs {
                payload["lufs"] = json!((v * 10.0).round() / 10.0);
            }
            if let Some(v) = true_peak_db {
                payload["true_peak_db"] = json!((v * 10.0).round() / 10.0);
            }
            if timed_out {
                payload["timed_out"] = json!(true);
            }
            if let Some(note) = media_note {
                payload["note"] = json!(note);
            }
            ToolReply::text(payload.to_string())
        }))
        .unwrap_or_else(|e| ToolReply::error(format!("check_video failed: {}", panic_message(e))));
        let _ = reply_tx.send(reply);
    });
}

/// Renders up to 32 frames across `from..to` as 4×2 time-stamped contact sheets plus speech & silences.
pub fn tool_watch_video(state: &AppState, args: &Value, reply_tx: Sender<ToolReply>) {
    let project = Arc::clone(state.history.project());
    let from = args
        .get("from")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0);
    let to = args
        .get("to")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0);
    thread::spawn(move || {
        let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let report = match watch_video(&project, from, to, &CancelToken::default()) {
                Ok(r) => r,
                Err(e) => return ToolReply::error(format!("watch_video failed: {e}")),
            };
            if report.times.is_empty() {
                return ToolReply::text("The timeline is empty.");
            }
            let summary = json!({
                "from": (report.from * 10.0).round() / 10.0,
                "to": (report.to * 10.0).round() / 10.0,
                "duration": (report.duration * 10.0).round() / 10.0,
                "frame_times": report.times.iter().map(|t| (*t * 10.0).round() / 10.0).collect::<Vec<_>>(),
                "sheets": report.sheets.len(),
                "has_transcript": report.has_transcript,
                "transcript": report.transcript,
                "silences": report.silences.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
            });
            let mut content = vec![ToolContent::Text(summary.to_string())];
            for (i, sheet) in report.sheets.iter().enumerate() {
                let stamps: Vec<String> = sheet.times.iter().map(|t| format!("{t:.1}s")).collect();
                match rune::image::encode_png_rgba8(
                    sheet.image.width,
                    sheet.image.height,
                    &sheet.image.rgba,
                ) {
                    Ok(bytes) => {
                        content.push(ToolContent::Text(format!(
                            "Sheet {} of {} ({})",
                            i + 1,
                            report.sheets.len(),
                            stamps.join(", ")
                        )));
                        content.push(ToolContent::Image {
                            mime: "image/png",
                            data: bytes,
                        });
                    }
                    Err(e) => {
                        return ToolReply::error(format!("watch_video encode failed: {e}"));
                    }
                }
            }
            ToolReply {
                content,
                is_error: false,
            }
        }))
        .unwrap_or_else(|e| ToolReply::error(format!("watch_video failed: {}", panic_message(e))));
        let _ = reply_tx.send(reply);
    });
}
