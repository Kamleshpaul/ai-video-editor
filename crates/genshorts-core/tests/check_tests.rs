use genshorts_core::{
    Asset, AssetKind, Canvas, Clip, ClipContent, FindingKind, FindingSeverity, Fit, Motion,
    Project, Rgba, StylePack, TextStyle, Transcript, Transform, Transition,
    TransitionKind, Word, check_project,
};
use std::path::PathBuf;

fn asset(id: &str, kind: AssetKind, duration: f64, has_audio: bool) -> Asset {
    Asset {
        id: id.into(),
        path: PathBuf::from(format!("/tmp/{id}")),
        name: id.into(),
        kind,
        duration,
        width: if kind == AssetKind::Audio { 0 } else { 1080 },
        height: if kind == AssetKind::Audio { 0 } else { 1920 },
        fps: if kind == AssetKind::Video { 30.0 } else { 0.0 },
        has_audio,
        transcript: None,
        credit: None,
    }
}

fn media_clip(id: &str, asset: &str, start: i64, duration: i64, source_in: f64) -> Clip {
    Clip {
        id: id.into(),
        start,
        duration,
        content: ClipContent::Media {
            asset: asset.into(),
            source_in,
            speed: 1.0,
            fit: Fit::Fill,
        },
        transform: Transform::default(),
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

fn text_clip(id: &str, text: &str, start: i64, duration: i64, y: f32) -> Clip {
    Clip {
        id: id.into(),
        start,
        duration,
        content: ClipContent::Text {
            text: text.into(),
            style: TextStyle { y, ..TextStyle::default() },
        },
        transform: Transform::default(),
        volume: 0.0,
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

fn clean_reel() -> Project {
    let mut p = Project {
        canvas: Canvas { width: 1080, height: 1920, fps: 30, background: Rgba::BLACK },
        assets: vec![
            asset("talk", AssetKind::Video, 15.0, true),
            asset("broll", AssetKind::Video, 8.0, false),
            asset("music", AssetKind::Audio, 30.0, true),
        ],
        style: StylePack::default(),
        ..Project::default()
    };
    p.tracks[0].clips = vec![
        media_clip("c1", "talk", 0, 150, 0.0),
        media_clip("c2", "broll", 150, 90, 1.0),
        media_clip("c3", "talk", 240, 120, 6.0),
    ];
    p.tracks[2].clips = vec![text_clip("t1", "Hello", 0, 90, 0.22)];
    p.tracks[3].clips = vec![media_clip("m1", "music", 0, 360, 0.0)];
    p
}

#[test]
fn empty_and_clean_projects_have_no_findings() {
    assert!(check_project(&Project::default()).is_empty());
    assert!(check_project(&clean_reel()).is_empty());
}

#[test]
fn hole_on_main_track_catches_real_gap_and_ignores_covered_or_faded() {
    // Bad: uncovered hole between c1 (ends 150) and c2 (starts 180).
    let mut bad = clean_reel();
    bad.tracks[0].clips[1].start = 180;
    bad.tracks[0].clips[2].start = 270;
    let holes: Vec<_> = check_project(&bad).into_iter().filter(|f| f.kind == FindingKind::Hole).collect();
    assert_eq!(holes.len(), 1);
    assert_eq!(holes[0].severity, FindingSeverity::MustFix);
    assert!((holes[0].time - 5.0).abs() < 0.05);

    // Good: covered by overlay clip on v2.
    let mut covered_video = bad.clone();
    covered_video.tracks[1].clips = vec![media_clip("ov", "broll", 150, 30, 0.0)];
    assert!(check_project(&covered_video).iter().all(|f| f.kind != FindingKind::Hole));

    // Good: covered by a title on a background.
    let mut covered_title = bad.clone();
    covered_title.tracks[2].clips.push(text_clip("t2", "Chapter 2", 150, 30, 0.5));
    assert!(check_project(&covered_title).iter().all(|f| f.kind != FindingKind::Hole));

    // Good: deliberate fade between clips.
    let mut faded = bad.clone();
    faded.tracks[0].clips[0].fade_out = 10;
    assert!(check_project(&faded).iter().all(|f| f.kind != FindingKind::Hole));

    // Good: DipToBlack transition into next clip.
    let mut dipped = bad;
    dipped.tracks[0].clips[1].transition = Some(Transition { kind: TransitionKind::DipToBlack, frames: 12 });
    assert!(check_project(&dipped).iter().all(|f| f.kind != FindingKind::Hole));
}

#[test]
fn leading_hole_flagged_unless_faded_in() {
    let mut bad = clean_reel();
    bad.tracks[0].clips[0].start = 20;
    bad.tracks[2].clips.clear();
    assert!(check_project(&bad).iter().any(|f| f.kind == FindingKind::Hole));

    bad.tracks[0].clips[0].fade_in = 10;
    assert!(check_project(&bad).iter().all(|f| f.kind != FindingKind::Hole));
}

#[test]
fn flash_frame_between_cuts() {
    // Bad: 2-frame clip sandwiched between touching clips.
    let mut bad = clean_reel();
    bad.tracks[0].clips = vec![
        media_clip("c1", "talk", 0, 90, 0.0),
        media_clip("sliver", "broll", 90, 2, 0.0),
        media_clip("c3", "talk", 92, 120, 4.0),
    ];
    let flashes: Vec<_> = check_project(&bad).into_iter().filter(|f| f.kind == FindingKind::FlashFrame).collect();
    assert_eq!(flashes.len(), 1);
    assert_eq!(flashes[0].clip.as_deref(), Some("sliver"));
    assert_eq!(flashes[0].severity, FindingSeverity::WorthALook);

    // Good: 4-frame clip stays quiet.
    let mut ok = bad;
    ok.tracks[0].clips[1].duration = 4;
    ok.tracks[0].clips[2].start = 94;
    assert!(check_project(&ok).iter().all(|f| f.kind != FindingKind::FlashFrame));

    // Good: standalone 2-frame clip on overlay track (not between cuts).
    let mut alone = clean_reel();
    alone.tracks[1].clips = vec![media_clip("pop", "broll", 60, 2, 0.0)];
    assert!(check_project(&alone).iter().all(|f| f.kind != FindingKind::FlashFrame));
}

#[test]
fn clip_past_end_flags_video_and_ignores_images() {
    // Bad: broll is 8 s long, clip uses 1..10 s.
    let mut bad = clean_reel();
    bad.tracks[0].clips[1].duration = 270;
    bad.tracks[0].clips[2].start = 420;
    let found: Vec<_> = check_project(&bad).into_iter().filter(|f| f.kind == FindingKind::PastEnd).collect();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].severity, FindingSeverity::MustFix);
    assert_eq!(found[0].clip.as_deref(), Some("c2"));

    // Good: still image has duration 0 and can last as long as needed.
    let mut img = clean_reel();
    img.assets.push(asset("photo", AssetKind::Image, 0.0, false));
    img.tracks[1].clips = vec![media_clip("pic", "photo", 0, 360, 0.0)];
    assert!(check_project(&img).iter().all(|f| f.kind != FindingKind::PastEnd));
}

#[test]
fn safe_area_flags_upright_captions_and_titles_only() {
    let mut bad = clean_reel();
    bad.assets[0].transcript = Some(Transcript {
        locale: "en-US".into(),
        words: vec![Word { text: "Hello".into(), start: 0.5, end: 1.0 }],
    });
    bad.style.caption.y = 0.90;
    bad.tracks[2].clips = vec![text_clip("low", "Low title", 0, 60, 0.88)];

    let safe: Vec<_> = check_project(&bad).into_iter().filter(|f| f.kind == FindingKind::SafeArea).collect();
    assert_eq!(safe.len(), 2, "expected one caption and one title finding: {safe:?}");

    // Good: Minimal preset caption y == 0.80 stays quiet.
    let mut minimal = bad.clone();
    minimal.style.caption.y = 0.80;
    minimal.tracks[2].clips[0].content = ClipContent::Text {
        text: "Fine".into(),
        style: TextStyle { y: 0.22, ..TextStyle::default() },
    };
    assert!(check_project(&minimal).iter().all(|f| f.kind != FindingKind::SafeArea));

    // Good: wide 16:9 canvas ignores phone button zones.
    let mut wide = bad;
    wide.canvas.width = 1920;
    wide.canvas.height = 1080;
    assert!(check_project(&wide).iter().all(|f| f.kind != FindingKind::SafeArea));
}

#[test]
fn jump_cuts_grouped_into_one_worth_a_look_and_ignored_when_covered_or_punched() {
    let mut bad = clean_reel();
    bad.tracks[0].clips = vec![
        media_clip("c1", "talk", 0, 90, 0.0),     // 0..3 s
        media_clip("c2", "talk", 90, 90, 3.8),    // skips 0.8 s
        media_clip("c3", "talk", 180, 90, 7.5),   // skips 0.7 s
    ];
    let jumps: Vec<_> = check_project(&bad).into_iter().filter(|f| f.kind == FindingKind::JumpCut).collect();
    assert_eq!(jumps.len(), 1, "many jump cuts should produce one finding");
    assert_eq!(jumps[0].severity, FindingSeverity::WorthALook);
    assert!(jumps[0].message.contains('2'), "{}", jumps[0].message);

    // Good: covered by b-roll on v2.
    let mut covered = bad.clone();
    covered.tracks[1].clips = vec![
        media_clip("ov1", "broll", 75, 40, 0.0),
        media_clip("ov2", "broll", 165, 40, 1.0),
    ];
    assert!(check_project(&covered).iter().all(|f| f.kind != FindingKind::JumpCut));

    // Good: punch-in motion hides the jump.
    let mut punched = bad.clone();
    punched.tracks[0].clips[1].motion = Motion::PunchIn;
    punched.tracks[0].clips[2].transform.scale = 1.15;
    assert!(check_project(&punched).iter().all(|f| f.kind != FindingKind::JumpCut));

    // Good: continuous split (0 s skip).
    let mut continuous = bad;
    continuous.tracks[0].clips = vec![
        media_clip("c1", "talk", 0, 90, 0.0),
        media_clip("c2", "talk", 90, 90, 3.0),
    ];
    assert!(check_project(&continuous).iter().all(|f| f.kind != FindingKind::JumpCut));
}

#[test]
fn sound_checks_no_sound_and_audio_past_end() {
    // Bad: silent video.
    let mut silent = clean_reel();
    silent.assets[0].has_audio = false;
    silent.tracks[3].clips.clear();
    let no_sound: Vec<_> = check_project(&silent).into_iter().filter(|f| f.kind == FindingKind::NoSound).collect();
    assert_eq!(no_sound.len(), 1);
    assert_eq!(no_sound[0].severity, FindingSeverity::WorthALook);

    // Bad: music runs 4 s past picture end (360 -> 480).
    let mut long_music = clean_reel();
    long_music.tracks[3].clips[0].duration = 480;
    let tail: Vec<_> = check_project(&long_music).into_iter().filter(|f| f.kind == FindingKind::AudioPastEnd).collect();
    assert_eq!(tail.len(), 1);
    assert_eq!(tail[0].severity, FindingSeverity::MustFix);

    // Good: music ends 0.5 s after picture.
    let mut small_tail = clean_reel();
    small_tail.tracks[3].clips[0].duration = 375;
    assert!(check_project(&small_tail).iter().all(|f| f.kind != FindingKind::AudioPastEnd));
}
