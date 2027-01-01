//! Shows an agent the whole reel at a glance: up to 32 composited frames spread across a span
//! (including right after cuts), laid out as 4×2 contact sheets stamped with their time, plus
//! spoken lines and silences.
use crate::{CancelToken, MediaError, Result, ThumbImage, render_frame};
use genshorts_core::{AssetKind, ClipContent, Project, TrackKind, timeline_words};
use serde::Serialize;
use std::sync::Arc;

pub const WATCH_MAX_FRAMES: usize = 32;
pub const WATCH_SHEET_COLS: usize = 4;
pub const WATCH_SHEET_ROWS: usize = 2;
pub const WATCH_SHEET_CELLS: usize = WATCH_SHEET_COLS * WATCH_SHEET_ROWS;

/// One 4×2 contact sheet covering a batch of moments.
#[derive(Clone, Debug)]
pub struct WatchSheet {
    pub times: Vec<f64>,
    pub image: ThumbImage,
}

/// A line of speech heard inside the watched span.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SpokenLine {
    pub from: f64,
    pub to: f64,
    pub text: String,
}

/// Everything `watch_video` returns to the caller.
#[derive(Clone, Debug)]
pub struct WatchReport {
    pub from: f64,
    pub to: f64,
    pub duration: f64,
    pub times: Vec<f64>,
    pub sheets: Vec<WatchSheet>,
    pub transcript: Vec<SpokenLine>,
    pub silences: Vec<(f64, f64)>,
    pub has_transcript: bool,
}

/// Picks up to `max_frames` timeline timestamps in `[from, to]`, including right after cuts.
pub fn watch_times(project: &Project, from: f64, to: f64, max_frames: usize) -> Vec<f64> {
    let total_frames = project.duration();
    if total_frames <= 0 || max_frames == 0 {
        return Vec::new();
    }
    let fps = f64::from(project.canvas.fps.max(1));
    let total_s = total_frames as f64 / fps;
    let last_frame_s = ((total_frames - 1).max(0)) as f64 / fps;
    let start = from.clamp(0.0, last_frame_s);
    let end = to.clamp(start, total_s);
    let usable_end = end.min(last_frame_s);
    let span = usable_end - start;
    if span <= 1.0 / fps * 0.5 || total_frames == 1 {
        return vec![start];
    }

    let min_gap = (0.08_f64).max(span / (max_frames.max(1) as f64 * 4.0));
    let after_cut_offset = 2.0 / fps;

    // 1. Moments just after hard cuts on visible video tracks.
    let mut cuts: Vec<f64> = Vec::new();
    for track in &project.tracks {
        if track.hidden || track.kind != TrackKind::Video {
            continue;
        }
        for clip in &track.clips {
            let is_visual = matches!(&clip.content, ClipContent::Media { asset, .. }
                if project.asset(asset).is_some_and(|a| a.kind != AssetKind::Audio));
            if !is_visual {
                continue;
            }
            let t = (clip.start as f64 / fps + after_cut_offset)
                .min((clip.end().saturating_sub(1)) as f64 / fps);
            if t > start + min_gap && t < usable_end - min_gap {
                cuts.push(t);
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < min_gap);

    // 2. Even grid across the span.
    let want_grid = max_frames.min(((span / 0.25).ceil() as usize + 1).max(2));
    let mut chosen: Vec<(f64, bool)> = Vec::new();
    chosen.push((start, true));
    chosen.push((usable_end, true));
    for t in cuts {
        chosen.push((t, true));
    }
    for i in 1..want_grid.saturating_sub(1) {
        let t = start + span * i as f64 / (want_grid - 1) as f64;
        chosen.push((t, false));
    }

    chosen.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| b.1.cmp(&a.1)));

    // Deduplicate, keeping prioritized (edge/cut) timestamps over grid fillers.
    let mut deduped: Vec<(f64, bool)> = Vec::with_capacity(chosen.len());
    for item in chosen {
        if let Some(last) = deduped.last_mut()
            && (item.0 - last.0).abs() < min_gap
        {
            if item.1 && !last.1 {
                *last = item;
            }
            continue;
        }
        deduped.push(item);
    }

    // Thin down to `max_frames`, always preserving start & end and prioritizing cuts.
    if deduped.len() > max_frames {
        if max_frames == 1 {
            return vec![start];
        }
        if max_frames == 2 {
            return vec![start, usable_end];
        }
        let first = deduped[0].0;
        let last = deduped[deduped.len() - 1].0;
        let middle = &deduped[1..deduped.len() - 1];
        let keep_mid = max_frames - 2;
        let mut cuts_mid: Vec<f64> = middle.iter().filter(|m| m.1).map(|m| m.0).collect();
        let grid_mid: Vec<f64> = middle.iter().filter(|m| !m.1).map(|m| m.0).collect();

        let mut result = vec![first, last];
        if cuts_mid.len() >= keep_mid {
            let n = cuts_mid.len();
            for i in 0..keep_mid {
                result.push(cuts_mid[i * n / keep_mid]);
            }
        } else {
            result.append(&mut cuts_mid);
            let need = keep_mid - (result.len() - 2);
            let n = grid_mid.len();
            for i in 0..need.min(n) {
                result.push(grid_mid[i * n / need.min(n)]);
            }
        }
        result.sort_by(f64::total_cmp);
        result.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        return result;
    }

    deduped.into_iter().map(|(t, _)| t).collect()
}

/// *Blocking.* Renders up to 32 frames across `[from, to]` into 4×2 time-stamped contact sheets
/// and summarizes the spoken words and silences in that span.
pub fn watch_video(
    project: &Arc<Project>,
    from: Option<f64>,
    to: Option<f64>,
    cancel: &CancelToken,
) -> Result<WatchReport> {
    let total_frames = project.duration();
    let total_s = project.seconds(total_frames);
    let start = from.unwrap_or(0.0).max(0.0).min(total_s);
    let end = to.unwrap_or(total_s).max(start).min(total_s);
    let (transcript, silences, has_transcript) = speech_and_silences(project, start, end);

    let times = watch_times(project, start, end, WATCH_MAX_FRAMES);
    if times.is_empty() {
        return Ok(WatchReport {
            from: start,
            to: end,
            duration: total_s,
            times,
            sheets: Vec::new(),
            transcript,
            silences,
            has_transcript,
        });
    }

    let cw = project.canvas.width.max(2) as f64;
    let ch = project.canvas.height.max(2) as f64;
    // Keep contact sheets compact enough for MCP image payloads while staying clearly legible.
    let cell_w = if ch > cw { 200.0 } else if cw > ch { 280.0 } else { 200.0 };
    let cell_max_side = (cell_w * cw.max(ch) / cw).round().max(32.0) as u32;

    let mut rendered: Vec<(f64, ThumbImage)> = Vec::with_capacity(times.len());
    for &t in &times {
        if cancel.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        let frame = project.frames(t).clamp(0, (total_frames - 1).max(0));
        let mut cell = render_frame(project, frame, cell_max_side)?;
        stamp_timecode(&mut cell, t);
        rendered.push((t, cell));
    }

    let mut sheets = Vec::new();
    for chunk in rendered.chunks(WATCH_SHEET_CELLS) {
        if let Some(sheet) = pack_sheet(chunk, WATCH_SHEET_COLS) {
            sheets.push(sheet);
        }
    }

    Ok(WatchReport {
        from: start,
        to: end,
        duration: total_s,
        times,
        sheets,
        transcript,
        silences,
        has_transcript,
    })
}

fn pack_sheet(cells: &[(f64, ThumbImage)], max_cols: usize) -> Option<WatchSheet> {
    let first = &cells.first()?.1;
    let (cw, ch) = (first.width as usize, first.height as usize);
    if cw == 0 || ch == 0 {
        return None;
    }
    let gap = 4usize;
    let cols = cells.len().min(max_cols.max(1));
    let rows = cells.len().div_ceil(cols);
    let width = cw * cols + gap * cols.saturating_sub(1);
    let height = ch * rows + gap * rows.saturating_sub(1);
    let mut rgba = [18u8, 18, 22, 255].repeat(width * height);
    let mut times = Vec::with_capacity(cells.len());

    for (i, (t, cell)) in cells.iter().enumerate() {
        times.push(*t);
        let left = (i % cols) * (cw + gap);
        let top = (i / cols) * (ch + gap);
        let src_row = cell.width as usize * 4;
        let copy_bytes = src_row.min(cw * 4);
        for (y, line) in cell.rgba.chunks_exact(src_row).take(ch).enumerate() {
            let at = ((top + y) * width + left) * 4;
            if at + copy_bytes <= rgba.len() {
                rgba[at..at + copy_bytes].copy_from_slice(&line[..copy_bytes]);
            }
        }
    }

    Some(WatchSheet {
        times,
        image: ThumbImage {
            width: width as u32,
            height: height as u32,
            rgba,
        },
    })
}

/// Groups spoken words inside `[from, to]` and lists pauses of 0.5 s or longer.
pub fn speech_and_silences(
    project: &Project,
    from: f64,
    to: f64,
) -> (Vec<SpokenLine>, Vec<(f64, f64)>, bool) {
    let has_transcript = project.assets.iter().any(|a| a.transcript.is_some());
    if !has_transcript || to <= from {
        return (Vec::new(), Vec::new(), has_transcript);
    }
    let fps = f64::from(project.canvas.fps.max(1));
    let words: Vec<(f64, f64, String)> = timeline_words(project)
        .into_iter()
        .map(|w| (w.start as f64 / fps, w.end as f64 / fps, w.text))
        .filter(|(s, e, _)| *e > from && *s < to)
        .collect();

    let mut lines: Vec<SpokenLine> = Vec::new();
    let mut silences: Vec<(f64, f64)> = Vec::new();
    let mut prev_end = from;

    for (ws, we, text) in words {
        let clamped_s = ws.max(from);
        let clamped_e = we.min(to).max(clamped_s);
        let gap = clamped_s - prev_end;
        if gap >= 0.5 {
            silences.push((round_tenth(prev_end), round_tenth(clamped_s)));
        }
        if let Some(last) = lines.last_mut()
            && gap < 0.4
            && last.text.len() + text.len() < 120
        {
            last.to = round_tenth(clamped_e);
            last.text.push(' ');
            last.text.push_str(&text);
        } else {
            lines.push(SpokenLine {
                from: round_tenth(clamped_s),
                to: round_tenth(clamped_e),
                text,
            });
        }
        prev_end = prev_end.max(clamped_e);
    }

    if to - prev_end >= 0.5 {
        silences.push((round_tenth(prev_end), round_tenth(to)));
    }

    (lines, silences, true)
}

fn round_tenth(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Stamps `M:SS.s` onto the top-left corner of `img` with a dark translucent pill.
pub fn stamp_timecode(img: &mut ThumbImage, time_s: f64) {
    let label = format_stamp(time_s);
    let scale = if img.width >= 240 { 2usize } else { 1usize };
    let gh = 7usize * scale;
    let step = 6usize * scale;
    let pad_x = 4usize * scale.max(1);
    let pad_y = 3usize * scale.max(1);
    let text_w = label.len().saturating_mul(step).saturating_sub(scale);
    let box_w = text_w + pad_x * 2;
    let box_h = gh + pad_y * 2;
    let ox = 6usize;
    let oy = 6usize;
    let (w, h) = (img.width as usize, img.height as usize);
    if ox + box_w > w || oy + box_h > h {
        return;
    }

    // Dark translucent background pill.
    for y in oy..(oy + box_h) {
        for x in ox..(ox + box_w) {
            let idx = (y * w + x) * 4;
            if idx + 3 < img.rgba.len() {
                img.rgba[idx] = (u16::from(img.rgba[idx]) / 4) as u8;
                img.rgba[idx + 1] = (u16::from(img.rgba[idx + 1]) / 4) as u8;
                img.rgba[idx + 2] = (u16::from(img.rgba[idx + 2]) / 4) as u8;
                img.rgba[idx + 3] = 255;
            }
        }
    }

    // White bitmap characters.
    for (ci, ch) in label.chars().enumerate() {
        let rows = glyph_5x7(ch);
        let gx = ox + pad_x + ci * step;
        let gy = oy + pad_y;
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5usize {
                if (bits >> (4 - rx)) & 1 == 0 {
                    continue;
                }
                for sy in 0..scale {
                    for sx in 0..scale {
                        let px = gx + rx * scale + sx;
                        let py = gy + ry * scale + sy;
                        let idx = (py * w + px) * 4;
                        if px < w && py < h && idx + 3 < img.rgba.len() {
                            img.rgba[idx] = 255;
                            img.rgba[idx + 1] = 255;
                            img.rgba[idx + 2] = 255;
                            img.rgba[idx + 3] = 255;
                        }
                    }
                }
            }
        }
    }
}

fn format_stamp(seconds: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0).round() as u64;
    let mins = tenths / 600;
    let secs = (tenths % 600) / 10;
    let d = tenths % 10;
    format!("{mins}:{secs:02}.{d}")
}

fn glyph_5x7(c: char) -> [u8; 7] {
    match c {
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        ':' => [0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        _ => [0; 7],
    }
}
