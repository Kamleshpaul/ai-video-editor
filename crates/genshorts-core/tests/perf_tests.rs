//! Performance measurements for big projects and correctness checks for optimizations.
use genshorts_core::{
    Asset, AssetKind, ClipContent, EditCommand, History, Motion, Project, TrackKind, Transcript,
    Word, caption_cues, speech_curve, timeline_words,
};
use std::path::PathBuf;
use std::time::Instant;

fn make_transcript(asset_idx: usize, count: usize) -> Transcript {
    let words = (0..count)
        .map(|i| {
            let start = i as f64 * 0.4;
            let text = if i % 12 == 11 {
                format!("word{asset_idx}_{i}.")
            } else {
                format!("word{asset_idx}_{i}")
            };
            Word { text, start, end: start + 0.35 }
        })
        .collect();
    Transcript { locale: "en-US".into(), words }
}

fn approx_word_bytes(w: &Word) -> usize {
    std::mem::size_of::<Word>() + w.text.capacity()
}

fn approx_project_bytes(p: &Project) -> usize {
    let mut total = std::mem::size_of::<Project>();
    total += p.name.capacity();
    total += p.assets.capacity() * std::mem::size_of::<Asset>();
    for a in &p.assets {
        total += a.id.capacity() + a.name.capacity() + a.path.as_os_str().len();
        if let Some(t) = &a.transcript {
            total += t.locale.capacity() + t.words.capacity() * std::mem::size_of::<Word>();
            total += t.words.iter().map(|w| w.text.capacity()).sum::<usize>();
        }
    }
    total += p.tracks.capacity() * std::mem::size_of::<genshorts_core::Track>();
    for t in &p.tracks {
        total += t.id.capacity() + t.name.capacity();
        total += t.clips.capacity() * std::mem::size_of::<genshorts_core::Clip>();
        for c in &t.clips {
            total += c.id.capacity();
            if let ClipContent::Media { asset, .. } = &c.content {
                total += asset.capacity();
            } else if let ClipContent::Text { text, .. } = &c.content {
                total += text.capacity();
            }
        }
    }
    total
}

fn build_big_project(clips: usize, assets: usize, words_per_asset: usize) -> Project {
    let mut p = Project::default();
    for a in 0..assets {
        let id = format!("m{}", a + 1);
        p.assets.push(Asset {
            id,
            path: PathBuf::from(format!("/fake/media/asset_{a}.mp4")),
            name: format!("asset_{a}.mp4"),
            kind: AssetKind::Video,
            duration: words_per_asset as f64 * 0.4 + 10.0,
            width: 1920,
            height: 1080,
            fps: 30.0,
            has_audio: true,
            transcript: Some(make_transcript(a, words_per_asset)),
            credit: None,
        });
    }
    let v1 = p.tracks.iter_mut().find(|t| t.id == "v1").unwrap();
    let fps = p.canvas.fps as f64;
    let mut at = 0i64;
    for i in 0..clips {
        let asset_idx = i % assets;
        let asset_id = format!("m{}", asset_idx + 1);
        let seg_start = (i / assets) as f64 * 36.0;
        let speed = if i % 5 == 0 { 1.25 } else { 1.0 };
        let dur_s = 10.0;
        let dur_f = (dur_s * fps / speed as f64).round() as i64;
        v1.clips.push(genshorts_core::Clip {
            id: format!("c{}", i + 1),
            start: at,
            duration: dur_f,
            content: ClipContent::Media {
                asset: asset_id,
                source_in: seg_start,
                speed,
                fit: genshorts_core::Fit::Fill,
            },
            transform: Default::default(),
            volume: 1.0,
            fade_in: 0,
            fade_out: 0,
            transition: None,
            motion: Motion::None,
            color: Default::default(),
            effects: Vec::new(),
            behind: false,
            duck: 0.0,
            glide: 0,
        });
        at += dur_f;
    }
    // Add one empty track check sanity
    assert!(p.tracks.iter().any(|t| t.kind == TrackKind::Audio));
    p.next_id = (clips + assets + 10) as u64;
    p
}

#[test]
#[ignore]
fn measure_big_project() {
    let project = build_big_project(300, 3, 10_000);
    let one_project_bytes = approx_project_bytes(&project);
    let one_word_bytes = approx_word_bytes(&project.assets[0].transcript.as_ref().unwrap().words[0]);
    println!(
        "big project: {} clips, {} assets, {} words/asset, ~{:.2} MiB/snapshot (sample word ~{} B)",
        project.tracks.iter().map(|t| t.clips.len()).sum::<usize>(),
        project.assets.len(),
        project.assets[0].transcript.as_ref().unwrap().words.len(),
        one_project_bytes as f64 / (1024.0 * 1024.0),
        one_word_bytes,
    );

    let mut history = History::new(project);
    let t0 = Instant::now();
    for i in 0..100 {
        let clip = format!("c{}", (i % 300) + 1);
        history
            .apply(
                "tweak",
                &[EditCommand::UpdateClip {
                    clip,
                    volume: Some(0.5 + (i % 5) as f32 * 0.1),
                    fade_in: None,
                    fade_out: None,
                    transform: None,
                    fit: None,
                    motion: None,
                    color: None,
                    text: None,
                    style: None,
                    behind: None,
                    duck: None,
                    glide: None,
                }],
            )
            .unwrap();
    }
    let apply_100 = t0.elapsed();
    println!(
        "apply 100 clip edits: {:.2} ms ({:.2} ms/edit), unshared 101 snapshots would be ~{:.2} MiB",
        apply_100.as_secs_f64() * 1000.0,
        apply_100.as_secs_f64() * 10.0,
        (one_project_bytes * 101) as f64 / (1024.0 * 1024.0),
    );

    // Report actual RSS if readable on macOS/Linux via `ps`.
    if let Ok(out) = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        && let Ok(s) = std::str::from_utf8(&out.stdout)
        && let Ok(kb) = s.trim().parse::<f64>()
    {
        println!("process RSS after 100 undo steps: {:.2} MiB", kb / 1024.0);
    }

    let t0 = Instant::now();
    history
        .preview(&[EditCommand::Rename { name: "Previewed".into() }])
        .unwrap();
    println!("preview 1 edit: {:.2} ms", t0.elapsed().as_secs_f64() * 1000.0);

    let t0 = Instant::now();
    for i in 0..20 {
        history
            .apply_joined(&[EditCommand::Rename { name: format!("Name {i}") }])
            .unwrap();
    }
    println!(
        "apply_joined 20 renames: {:.2} ms ({:.2} ms/edit)",
        t0.elapsed().as_secs_f64() * 1000.0,
        t0.elapsed().as_secs_f64() * 50.0,
    );

    let t0 = Instant::now();
    history
        .learn(&EditCommand::RelinkAsset {
            asset: "m1".into(),
            path: PathBuf::from("/fake/media/asset_0_moved.mp4"),
        })
        .unwrap();
    println!("learn RelinkAsset (100 undo steps): {:.2} ms", t0.elapsed().as_secs_f64() * 1000.0);

    let new_transcript = make_transcript(0, 10_000);
    let t0 = Instant::now();
    history
        .learn(&EditCommand::SetTranscript {
            asset: "m1".into(),
            transcript: new_transcript,
        })
        .unwrap();
    println!("learn SetTranscript 10k words (100 undo steps): {:.2} ms", t0.elapsed().as_secs_f64() * 1000.0);

    let t0 = Instant::now();
    for _ in 0..100 {
        assert!(history.undo().is_some());
    }
    println!("undo 100 steps: {:.2} ms", t0.elapsed().as_secs_f64() * 1000.0);

    let t0 = Instant::now();
    for _ in 0..100 {
        assert!(history.redo().is_some());
    }
    println!("redo 100 steps: {:.2} ms", t0.elapsed().as_secs_f64() * 1000.0);

    if let Ok(out) = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        && let Ok(s) = std::str::from_utf8(&out.stdout)
        && let Ok(kb) = s.trim().parse::<f64>()
    {
        println!("process RSS after learn+undo+redo: {:.2} MiB", kb / 1024.0);
    }

    let proj = history.project();
    let t0 = Instant::now();
    let words = timeline_words(proj);
    println!(
        "timeline_words: {:.2} ms ({} words)",
        t0.elapsed().as_secs_f64() * 1000.0,
        words.len()
    );

    let t0 = Instant::now();
    let cues = caption_cues(proj);
    println!(
        "caption_cues: {:.2} ms ({} cues)",
        t0.elapsed().as_secs_f64() * 1000.0,
        cues.len()
    );

    let t0 = Instant::now();
    let curve = speech_curve(proj);
    println!(
        "speech_curve: {:.2} ms ({} points)",
        t0.elapsed().as_secs_f64() * 1000.0,
        curve.len()
    );
}

/// Reference implementation of the original linear `said` scan for exact equivalence testing.
fn old_said(project: &Project) -> Vec<genshorts_core::CaptionWord> {
    use genshorts_core::{CaptionWord, Frame};
    use std::collections::HashMap;
    let fps = f64::from(project.canvas.fps);
    if fps <= 0.0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for track in &project.tracks {
        if track.muted || !matches!(track.kind, TrackKind::Video | TrackKind::Audio) {
            continue;
        }
        for clip in &track.clips {
            let ClipContent::Media { asset: asset_id, source_in, speed, .. } = &clip.content else {
                continue;
            };
            if clip.volume <= 0.0 {
                continue;
            }
            let speed_f64 = f64::from(*speed);
            if !speed_f64.is_finite() || speed_f64 <= 0.0 || !source_in.is_finite() {
                continue;
            }
            let Some(asset) = project.asset(asset_id) else {
                continue;
            };
            let Some(transcript) = &asset.transcript else {
                continue;
            };
            let clip_end = clip.end();
            let src_start = *source_in;
            let src_end = src_start + (clip.duration as f64 / fps) * speed_f64;

            for (index, word) in transcript.words.iter().enumerate() {
                if !word.start.is_finite() || !word.end.is_finite() {
                    continue;
                }
                let mid = 0.5 * (word.start + word.end);
                if mid < src_start || mid >= src_end {
                    continue;
                }
                let map = |t: f64| -> Frame {
                    clip.start + (((t - src_start) / speed_f64) * fps).round() as Frame
                };
                let max_start = (clip_end - 1).max(clip.start);
                let start = map(word.start).clamp(clip.start, max_start);
                let mut end = map(word.end).clamp(clip.start, clip_end);
                if end <= start {
                    end = (start + 1).min(clip_end);
                }
                out.push(CaptionWord {
                    text: word.text.clone(),
                    start,
                    end,
                    asset: asset_id.clone(),
                    index,
                    clip: clip.id.clone(),
                });
            }
        }
    }
    out.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then_with(|| a.end.cmp(&b.end))
            .then_with(|| a.asset.cmp(&b.asset))
            .then_with(|| a.index.cmp(&b.index))
            .then_with(|| a.clip.cmp(&b.clip))
    });
    let mut heard: HashMap<(genshorts_core::Id, usize), Frame> = HashMap::new();
    out.retain(|w| {
        let until = heard.entry((w.asset.clone(), w.index)).or_insert(Frame::MIN);
        let again = w.start < *until;
        *until = (*until).max(w.end);
        !again
    });
    out
}

fn old_timeline_words(project: &Project) -> Vec<genshorts_core::CaptionWord> {
    let mut words = old_said(project);
    words.retain(|w| !w.text.trim().is_empty());
    words
}

fn old_speech_curve(project: &Project) -> Vec<(f64, f64)> {
    const BREATH: f64 = 0.6;
    const RISE: f64 = 0.15;
    const FALL: f64 = 0.35;
    let fps = f64::from(project.canvas.fps.max(1));
    let mut spans: Vec<(f64, f64)> = Vec::new();
    for word in old_said(project) {
        if project.clip(&word.clip).is_some_and(|(_, c)| c.duck > 0.0) {
            continue;
        }
        let (from, to) = (word.start as f64 / fps, word.end as f64 / fps);
        match spans.last_mut() {
            Some(last) if from - last.1 < BREATH => last.1 = last.1.max(to),
            _ => spans.push((from, to)),
        }
    }
    spans.iter().flat_map(|&(from, to)| [(from - RISE, 0.0), (from, 1.0), (to, 1.0), (to + FALL, 0.0)]).collect()
}

fn make_clip(id: &str, asset: &str, start: i64, duration: i64, source_in: f64, speed: f32) -> genshorts_core::Clip {
    genshorts_core::Clip {
        id: id.into(),
        start,
        duration,
        content: ClipContent::Media { asset: asset.into(), source_in, speed, fit: genshorts_core::Fit::Fill },
        transform: Default::default(),
        volume: 1.0,
        fade_in: 0,
        fade_out: 0,
        transition: None,
        motion: Motion::None,
        color: Default::default(),
        effects: Vec::new(),
        behind: false,
        duck: 0.0,
        glide: 0,
    }
}

fn make_asset(id: &str, words: Vec<Word>) -> Asset {
    Asset {
        id: id.into(),
        path: PathBuf::from(format!("/fake/{id}.mp4")),
        name: format!("{id}.mp4"),
        kind: AssetKind::Video,
        duration: 100.0,
        width: 1920,
        height: 1080,
        fps: 30.0,
        has_audio: true,
        transcript: Some(Transcript { locale: "en-US".into(), words }),
        credit: None,
    }
}

#[test]
fn binary_search_captions_match_linear_scan() {
    let mut p = Project::default();

    // 1. Clean sorted transcript with boundary-aligned words and hidden whitespace word.
    let clean_words: Vec<Word> = (0..100)
        .map(|i| {
            let start = i as f64 * 0.5;
            let text = if i % 7 == 0 {
                "   ".into()
            } else if i % 5 == 0 {
                format!("end{i}.")
            } else {
                format!("w{i}")
            };
            Word { text, start, end: start + 0.4 }
        })
        .collect();
    p.assets.push(make_asset("clean", clean_words));

    // 2. Sorted by start, NOT sorted by mid (long overlapping word starting early).
    let overlap_words = vec![
        Word { text: "long".into(), start: 0.0, end: 20.0 }, // mid = 10.0
        Word { text: "short1".into(), start: 2.0, end: 2.4 }, // mid = 2.2
        Word { text: "short2".into(), start: 5.0, end: 5.4 }, // mid = 5.2
        Word { text: "mid_at_10".into(), start: 9.8, end: 10.2 }, // mid = 10.0
        Word { text: "after".into(), start: 12.0, end: 12.4 },
    ];
    p.assets.push(make_asset("overlap", overlap_words));

    // 3. Damaged file: unsorted words, inverted end < start, and non-finite times.
    let damaged_words = vec![
        Word { text: "late".into(), start: 8.0, end: 8.5 },
        Word { text: "nan".into(), start: f64::NAN, end: 1.0 },
        Word { text: "inf".into(), start: 1.0, end: f64::INFINITY },
        Word { text: "early".into(), start: 1.0, end: 1.4 },
        Word { text: "inverted".into(), start: 4.0, end: 3.0 }, // mid = 3.5
        Word { text: "middle".into(), start: 2.5, end: 2.9 },
    ];
    p.assets.push(make_asset("damaged", damaged_words));

    // Varied clips: trims, split boundary right on word mid (2.2), speeds, overlaps, ducking, zero volume.
    let mut silent = make_clip("c7", "clean", 990, 60, 0.0, 1.0);
    silent.volume = 0.0;
    p.tracks[0].clips = vec![
        // Split boundary at source_in = 10.0 / 10.0
        make_clip("c1", "clean", 0, 150, 0.0, 1.0),
        make_clip("c2", "clean", 150, 150, 5.0, 2.0), // 2x speed
        make_clip("c3", "clean", 300, 120, 15.0, 0.5), // 0.5x speed
        make_clip("c4", "overlap", 420, 120, 8.0, 1.0), // catches "long" (mid 10.0)!
        make_clip("c5", "overlap", 540, 150, 0.0, 1.0),
        make_clip("c6", "damaged", 690, 300, 0.0, 1.0),
        silent, // zero volume
        make_clip("c8", "clean", 1050, 60, 0.0, 0.0), // invalid speed
    ];
    // Overlapping clip on overlay track (v2), including a ducked clip overlapping a non-ducked clip.
    let mut ov2 = make_clip("ov2", "overlap", 415, 60, 9.5, 1.0);
    ov2.duck = 12.0; // ducked & starts earlier
    let mut ov3 = make_clip("ov3", "clean", 100, 90, 3.0, 1.5);
    ov3.duck = 6.0;
    p.tracks[1].clips = vec![
        make_clip("ov1", "clean", 30, 120, 1.0, 1.0),
        ov2,
        ov3,
    ];

    assert_eq!(timeline_words(&p), old_timeline_words(&p));
    assert_eq!(speech_curve(&p), old_speech_curve(&p));

    // Also confirm muted track and big project match exactly.
    p.tracks[1].muted = true;
    assert_eq!(timeline_words(&p), old_timeline_words(&p));
    assert_eq!(speech_curve(&p), old_speech_curve(&p));

    let big = build_big_project(300, 3, 10_000);
    assert_eq!(timeline_words(&big), old_timeline_words(&big));
    assert_eq!(speech_curve(&big), old_speech_curve(&big));
}

#[test]
fn history_shares_transcripts_and_preserves_exact_semantics() {
    let mut p = Project::default();
    let asset = Asset {
        id: "m1".into(),
        path: PathBuf::from("/fake/m1.mp4"),
        name: "m1.mp4".into(),
        kind: AssetKind::Video,
        duration: 30.0,
        width: 1920,
        height: 1080,
        fps: 30.0,
        has_audio: true,
        transcript: None,
        credit: None,
    };
    let mut h = History::new(p.clone());

    // Step 1: before m1 exists.
    h.apply("Rename before", &[EditCommand::Rename { name: "Step 1".into() }]).unwrap();
    // Step 2: add m1 without transcript.
    h.apply("Add m1", &[EditCommand::AddAsset { asset: asset.clone() }]).unwrap();
    // Step 3: rename while an external Arc clone is alive.
    let pinned_before = std::sync::Arc::clone(h.project());
    h.apply("Rename with pin", &[EditCommand::Rename { name: "Step 3".into() }]).unwrap();
    assert_eq!(pinned_before.name, "Step 1");
    assert_eq!(h.project().name, "Step 3");
    drop(pinned_before);

    // No-op does not bump revision or push undo.
    let rev = h.revision();
    let depth = h.depth();
    h.apply("Noop", &[EditCommand::Rename { name: "Step 3".into() }]).unwrap();
    assert_eq!((h.revision(), h.depth()), (rev, depth));

    // Failing edit leaves state untouched.
    assert!(h.apply("Bad", &[EditCommand::Rename { name: "".into() }]).is_err());
    assert_eq!(h.project().name, "Step 3");

    // Step 4: rename joined.
    h.apply_joined(&[EditCommand::Rename { name: "Step 3b".into() }]).unwrap();
    assert_eq!(h.project().name, "Step 3b");
    assert_eq!(h.depth(), depth);

    // Learn transcript: updates current & step 2, NOT step 0/1 (before m1 existed).
    let t = make_transcript(0, 50);
    let pinned_mid = std::sync::Arc::clone(h.project());
    h.learn(&EditCommand::SetTranscript { asset: "m1".into(), transcript: t.clone() }).unwrap();
    assert!(pinned_mid.asset("m1").unwrap().transcript.is_none());
    drop(pinned_mid);
    assert_eq!(h.project().asset("m1").unwrap().transcript.as_ref().unwrap().words.len(), 50);

    // Learn relink: updates current & step 2, NOT step 0/1.
    let moved = PathBuf::from("/fake/m1_moved.mp4");
    h.learn(&EditCommand::RelinkAsset { asset: "m1".into(), path: moved.clone() }).unwrap();
    assert_eq!(h.project().asset("m1").unwrap().path, moved);

    // Undo back to Step 2: m1 still has transcript & moved path.
    assert_eq!(h.undo().as_deref(), Some("Rename with pin"));
    assert_eq!(h.project().name, "Step 1");
    assert_eq!(h.project().asset("m1").unwrap().path, moved);
    assert_eq!(h.project().asset("m1").unwrap().transcript.as_ref().unwrap().words.len(), 50);

    // Undo back to Step 1: m1 doesn't exist.
    assert_eq!(h.undo().as_deref(), Some("Add m1"));
    assert!(h.project().asset("m1").is_none());

    // Redo back to Step 3b: transcript & moved path preserved.
    assert_eq!(h.redo().as_deref(), Some("Add m1"));
    assert_eq!(h.redo().as_deref(), Some("Rename with pin"));
    assert_eq!(h.project().name, "Step 3b");
    assert_eq!(h.project().asset("m1").unwrap().path, moved);
    assert_eq!(h.project().asset("m1").unwrap().transcript.as_ref().unwrap().words.len(), 50);

    // EditWord and undo/redo only changes transcript for that step.
    h.apply("Fix word", &[EditCommand::EditWord { asset: "m1".into(), index: 0, text: "fixed".into() }]).unwrap();
    assert_eq!(h.project().asset("m1").unwrap().transcript.as_ref().unwrap().words[0].text, "fixed");
    h.undo();
    assert_eq!(h.project().asset("m1").unwrap().transcript.as_ref().unwrap().words[0].text, "word0_0");
    h.redo();
    assert_eq!(h.project().asset("m1").unwrap().transcript.as_ref().unwrap().words[0].text, "fixed");

    // Batch replacing an asset id with a transcript-less asset must not inherit old transcript.
    let mut replacement = asset.clone();
    replacement.path = PathBuf::from("/fake/m1_new.mp4");
    h.apply(
        "Replace m1",
        &[EditCommand::RemoveAsset { asset: "m1".into() }, EditCommand::AddAsset { asset: replacement }],
    )
    .unwrap();
    assert!(h.project().asset("m1").unwrap().transcript.is_none());
    h.undo();
    assert_eq!(h.project().asset("m1").unwrap().transcript.as_ref().unwrap().words[0].text, "fixed");
    h.redo();
    assert!(h.project().asset("m1").unwrap().transcript.is_none());

    // Undo cap > 200.
    p = h.project().as_ref().clone();
    let mut h2 = History::new(p);
    for i in 0..210 {
        h2.apply("r", &[EditCommand::Rename { name: format!("N{i}") }]).unwrap();
    }
    assert_eq!(h2.depth(), 210);
    let mut undone = 0;
    while h2.undo().is_some() {
        undone += 1;
    }
    assert_eq!(undone, 200);
}
