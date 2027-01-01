//! Tests for finding moved files, earlier versions, copying a project for another computer, and
//! safe relative path resolution. Uses temporary folders only.

use crate::cli::{load_project_resolved, resolve_project_paths};
use crate::files::{
    Event, KeepPrevious, check_replacement, copy_project_for_another_computer, find_siblings,
    format_version_time, keep_previous_version_in, list_versions_in, project_key, prune_versions,
    read_previous_if_due_in, required_seconds, restore_version_in, safe_export_name,
    safe_resolve_relative, versions_dir_in,
};
use crate::jobs;
use crate::state::{AppState, ExportPhase};
use crate::tests::{poll_until, test_runtime, working_state};
use genshorts_core::{Asset, AssetKind, Clip, ClipContent, Fit, Project, StyleReference};
use genshorts_media::{CancelToken, MediaInfo};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("genshorts-files-test-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Clean(PathBuf);
impl Drop for Clean {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sample_asset(id: &str, path: PathBuf, kind: AssetKind, duration: f64) -> Asset {
    Asset {
        id: id.into(),
        name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        path,
        kind,
        duration,
        width: if kind == AssetKind::Audio { 0 } else { 1080 },
        height: if kind == AssetKind::Audio { 0 } else { 1920 },
        fps: if kind == AssetKind::Video { 30.0 } else { 0.0 },
        has_audio: kind != AssetKind::Image,
        transcript: None,
        credit: None,
    }
}

fn info(kind: AssetKind, duration: f64) -> MediaInfo {
    MediaInfo {
        kind,
        duration,
        width: if kind == AssetKind::Audio { 0 } else { 1080 },
        height: if kind == AssetKind::Audio { 0 } else { 1920 },
        fps: if kind == AssetKind::Video { 30.0 } else { 0.0 },
        has_audio: kind != AssetKind::Image,
    }
}

fn add_media_clip(project: &mut Project, id: &str, asset_id: &str, start: i64, duration: i64, source_in: f64, speed: f32) {
    let track = project.tracks.iter_mut().find(|t| t.id == "v1").unwrap();
    track.clips.push(Clip {
        id: id.into(),
        start,
        duration,
        content: ClipContent::Media { asset: asset_id.into(), source_in, speed, fit: Fit::Fill },
        transform: Default::default(),
        volume: 1.0,
        fade_in: 0,
        fade_out: 0,
        transition: None,
        motion: Default::default(),
        color: Default::default(),
        effects: Vec::new(),
        behind: false,
        duck: 0.0,
        glide: 0,
    });
}

// ---------------------------------------------------------------------------
// Feature A: Find moved files
// ---------------------------------------------------------------------------

#[test]
fn replacement_refuses_wrong_kind_and_too_short_in_plain_words() {
    let mut p = Project::default();
    let vid = sample_asset("a1", PathBuf::from("/old/clip.mp4"), AssetKind::Video, 10.0);
    p.assets.push(vid.clone());
    // Uses 2.0s to 8.0s at 1x -> requires 8.0s.
    add_media_clip(&mut p, "c1", "a1", 0, 180, 2.0, 1.0);
    let req = required_seconds(&p, "a1");
    assert!((req - 8.0).abs() < 0.01);

    let wrong_kind = check_replacement(&vid, req, &info(AssetKind::Audio, 12.0)).unwrap_err();
    assert!(wrong_kind.contains("sound") && wrong_kind.contains("video"), "{wrong_kind}");

    let too_short = check_replacement(&vid, req, &info(AssetKind::Video, 4.5)).unwrap_err();
    assert!(too_short.contains("4.5 s") && too_short.contains("8 s"), "{too_short}");

    // Same kind and long enough is accepted even if picked file has a different name.
    assert!(check_replacement(&vid, req, &info(AssetKind::Video, 8.0)).is_ok());
    assert!(check_replacement(&vid, req, &info(AssetKind::Video, 12.0)).is_ok());

    // Speed scales required source seconds.
    add_media_clip(&mut p, "c2", "a1", 180, 120, 4.0, 1.5);
    assert!((required_seconds(&p, "a1") - 10.0).abs() < 0.01);
}

#[test]
fn find_siblings_matches_same_folder_and_old_folder_structure() {
    let dir = temp_dir("siblings");
    let _clean = Clean(dir.clone());
    let new_root = dir.join("NewDrive");
    let day1 = new_root.join("Shoot").join("Day1");
    let day2 = new_root.join("Shoot").join("Day2");
    std::fs::create_dir_all(&day1).unwrap();
    std::fs::create_dir_all(&day2).unwrap();

    let picked = day1.join("a.mp4");
    let sib_same = day1.join("b.mp4");
    let sib_struct = day2.join("c.mp4");
    let sib_wrong_len = day1.join("d.mp4");
    for f in [&picked, &sib_same, &sib_struct, &sib_wrong_len] {
        std::fs::write(f, b"fake").unwrap();
    }

    let old_root = Path::new("/OldDrive");
    let old_a = old_root.join("Shoot/Day1/a.mp4");
    let others = vec![
        sample_asset("b", old_root.join("Shoot/Day1/b.mp4"), AssetKind::Video, 5.0),
        sample_asset("c", old_root.join("Shoot/Day2/c.mp4"), AssetKind::Video, 7.0),
        sample_asset("d", old_root.join("Shoot/Day1/d.mp4"), AssetKind::Video, 9.0),
    ];

    let found = find_siblings(
        &picked,
        &old_a,
        &others,
        &HashSet::new(),
        &Default::default(),
        &|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            match name.as_ref() {
                "b.mp4" => Ok(info(AssetKind::Video, 5.05)),
                "c.mp4" => Ok(info(AssetKind::Video, 7.0)),
                "d.mp4" => Ok(info(AssetKind::Video, 2.0)), // wrong duration
                _ => Err("unknown".into()),
            }
        },
    );

    let ids: Vec<_> = found.iter().map(|(id, _, _)| id.as_str()).collect();
    assert!(ids.contains(&"b"), "should find sibling in same folder: {ids:?}");
    assert!(ids.contains(&"c"), "should find sibling via matched folder structure: {ids:?}");
    assert!(!ids.contains(&"d"), "should skip file with mismatched duration: {ids:?}");
}

#[test]
fn opening_with_missing_files_and_exporting_both_open_the_dialog() {
    let mut rt = test_runtime(|s| {
        crate::scenes::populate_rich_project(s);
    });
    let id = rt.state.history.project().assets[0].id.clone();
    rt.state.report_missing(vec![id.clone()]);
    assert!(rt.state.files.missing_open);
    rt.state.close_missing_dialog();
    assert!(!rt.state.files.missing_open);


    let mut s = working_state();
    crate::scenes::populate_rich_project(&mut s);
    s.open_export();
    assert!(s.export.open);
    s.start_export();
    poll_until(&mut s, &|s| s.files.missing_open);
    assert!(!s.export.open, "the list of missing files is shown instead");
    assert!(s.export.phase != ExportPhase::Running && !s.missing.is_empty());
}

// ---------------------------------------------------------------------------
// Feature B: Earlier versions
// ---------------------------------------------------------------------------

#[test]
fn version_key_is_stable_and_interval_rules_hold() {
    let dir = temp_dir("versions-key");
    let _clean = Clean(dir.clone());
    let root = dir.join("support/Versions");
    let proj = dir.join("My reel.genshorts");
    std::fs::write(&proj, br#"{"name":"v1"}"#).unwrap();

    assert_eq!(project_key(&proj), project_key(&proj));
    assert_ne!(project_key(&proj), project_key(&dir.join("Other.genshorts")));

    let t0 = 1_700_000_000_000u128;
    // First save after opening forces a copy.
    let prev = read_previous_if_due_in(&root, &proj, KeepPrevious::Force, t0, Duration::from_secs(600), 10_000_000);
    assert!(prev.is_some());
    keep_previous_version_in(&root, &proj, &prev.unwrap(), t0, 20, 10_000_000).unwrap();

    // Within 10 minutes: no new automatic copy.
    assert!(read_previous_if_due_in(&root, &proj, KeepPrevious::IfDue, t0 + 300_000, Duration::from_secs(600), 10_000_000).is_none());

    // After 10 minutes: takes a copy.
    assert!(read_previous_if_due_in(&root, &proj, KeepPrevious::IfDue, t0 + 601_000, Duration::from_secs(600), 10_000_000).is_some());
}

#[test]
fn version_thinning_keeps_recent_closer_and_caps_total_size() {
    let dir = temp_dir("versions-prune");
    let _clean = Clean(dir.clone());
    let root = dir.join("Versions");
    let proj = dir.join("Film.genshorts");
    let vdir = versions_dir_in(&root, &proj);
    std::fs::create_dir_all(&vdir).unwrap();

    // 30 copies spaced 10 minutes apart.
    let base = 1_700_000_000_000u128;
    let payload = vec![b'x'; 100];
    for i in 0..30u128 {
        let ts = base + i * 600_000;
        std::fs::write(vdir.join(format!("{ts}.genshorts")), &payload).unwrap();
    }

    prune_versions(&vdir, 20, 1_000_000);
    let mut times: Vec<u128> = std::fs::read_dir(&vdir)
        .unwrap()
        .flatten()
        .filter_map(|e| e.path().file_stem()?.to_str()?.parse::<u128>().ok())
        .collect();
    times.sort_unstable();
    assert_eq!(times.len(), 20);
    // Average gap among oldest 5 should be strictly larger than among newest 5.
    let old_gap: u128 = times.windows(2).take(5).map(|w| w[1] - w[0]).sum();
    let new_gap: u128 = times.windows(2).rev().take(5).map(|w| w[1] - w[0]).sum();
    assert!(old_gap > new_gap, "older copies should thin more than recent ones: old={old_gap} new={new_gap}");

    // Total size cap trims oldest copies down to the limit.
    prune_versions(&vdir, 20, 500);
    let remaining: Vec<_> = std::fs::read_dir(&vdir).unwrap().flatten().collect();
    assert!(remaining.len() <= 5, "expected <= 5 files at 100B each under 500B cap, got {}", remaining.len());
}

#[test]
fn failing_version_copy_does_not_fail_save() {
    let dir = temp_dir("versions-fail");
    let _clean = Clean(dir.clone());
    let proj_path = dir.join("Safe.genshorts");
    let mut p = Project { name: "Before".into(), ..Default::default() };
    p.save(&proj_path).unwrap();

    // Put a regular file where the versions folder would be created, forcing copy to fail.
    let bad_root = dir.join("not-a-dir");
    std::fs::write(&bad_root, b"blocker").unwrap();
    assert!(keep_previous_version_in(&bad_root, &proj_path, br#"{"name":"Before"}"#, 1234, 20, 10_000).is_err());

    // Save itself still succeeds via AppState/spawn_save_project.
    p.name = "After".into();
    let bridge = jobs::JobBridge::new();
    let sender = bridge.sender.for_epoch(0);
    jobs::spawn_save_project(sender, std::sync::Arc::new(p), proj_path.clone(), false, KeepPrevious::Force);
    jobs::finish(Duration::from_secs(5));
    assert_eq!(Project::load(&proj_path).unwrap().name, "After");
}

#[test]
fn restoring_version_saves_current_so_you_can_go_back_and_forth() {
    let dir = temp_dir("versions-roundtrip");
    let _clean = Clean(dir.clone());
    let root = dir.join("Versions");
    let proj_path = dir.join("Story.genshorts");

    let mut v1 = Project { name: "First".into(), ..Default::default() };
    v1.assets.push(sample_asset("a1", PathBuf::from("Files/one.mp4"), AssetKind::Video, 3.0));
    let v1_bytes = serde_json::to_vec_pretty(&v1).unwrap();
    let files_dir = dir.join("Files");
    std::fs::create_dir_all(&files_dir).unwrap();
    std::fs::write(files_dir.join("one.mp4"), b"media").unwrap();

    let v1_path = keep_previous_version_in(&root, &proj_path, &v1_bytes, 1_700_000_000_000, 20, 10_000_000)
        .unwrap()
        .unwrap();

    let v2 = Project { name: "Second".into(), ..Default::default() };
    let v2_bytes = serde_json::to_vec_pretty(&v2).unwrap();

    // Go back from Second to First.
    let (restored, missing) = restore_version_in(&root, &proj_path, &v1_path, &v2_bytes, 1_700_000_600_000).unwrap();
    assert_eq!(restored.name, "First");
    assert!(missing.is_empty(), "relative paths should resolve against project dir, not versions dir");
    assert_eq!(restored.assets[0].path, crate::os::full_path(&files_dir.join("one.mp4")).unwrap());

    // Now Second must exist as a copy so we can go back forward to it.
    let list = list_versions_in(&root, &proj_path, 1_700_000_900, 0);
    assert_eq!(list.len(), 2);
    let newest = &list[0];
    let (forward, _) = restore_version_in(&root, &proj_path, &newest.path, &v1_bytes, 1_700_000_900_000).unwrap();
    assert_eq!(forward.name, "Second");
}

#[test]
fn version_times_read_in_plain_words() {
    // 2027-01-01 15:00:00 UTC
    let jan1 = 1_798_815_600i64;
    assert_eq!(format_version_time(jan1 - 2400, jan1, 0), "Today 14:20");
    assert_eq!(format_version_time(jan1 - 86_400 + 11_100, jan1, 0), "Yesterday 18:05");
    assert_eq!(format_version_time(jan1 - 4 * 86_400, jan1, 0), "28 Dec 2026 15:00");
    // Same year omits the year; positive offset shifts local clock (+05:30).
    let jan20 = jan1 + 19 * 86_400;
    assert_eq!(format_version_time(jan1 + 13 * 86_400, jan20, 0), "14 Jan 15:00");
    assert_eq!(format_version_time(jan1 - 2400, jan1, 5 * 3600 + 1800), "Today 19:50");
}

#[test]
fn versions_blocked_while_ai_or_export_is_running() {
    let mut s = AppState::new(Vec::new());
    assert!(s.version_block_reason().is_none());
    s.agent_busy = true;
    assert!(s.version_block_reason().unwrap().contains("AI"));
    s.agent_busy = false;
    s.export.phase = ExportPhase::Running;
    assert!(s.version_block_reason().unwrap().contains("export"));
}

// ---------------------------------------------------------------------------
// Feature C: Copy for another computer & safe relative paths
// ---------------------------------------------------------------------------

#[test]
fn windows_safe_names_and_case_insensitive_clashes() {
    let mut used = HashSet::new();
    assert_eq!(safe_export_name("clip.mp4", &mut used), "clip.mp4");
    assert_eq!(safe_export_name("Clip.mp4", &mut used), "Clip 2.mp4");
    assert_eq!(safe_export_name("clip.mp4", &mut used), "clip 3.mp4");
    assert_eq!(safe_export_name("CON.mp4", &mut used), "CON reel.mp4");
    assert_eq!(safe_export_name("bad:name*here?.png", &mut used), "bad-name-here-.png");
}

#[test]
fn copy_project_round_trips_after_renaming_parent_with_no_local_paths() {
    let dir = temp_dir("copy-roundtrip");
    let _clean = Clean(dir.clone());
    let src_dir = dir.join("source");
    let src_a = src_dir.join("one");
    let src_b = src_dir.join("two");
    let dest = dir.join("dest");
    std::fs::create_dir_all(&src_a).unwrap();
    std::fs::create_dir_all(&src_b).unwrap();
    std::fs::create_dir_all(&dest).unwrap();

    // Two distinct files with clashing case-insensitive names.
    let f1 = src_a.join("shot.mp4");
    let f2 = src_b.join("Shot.mp4");
    let font = src_a.join("Custom.ttf");
    let ref_img = src_a.join("look.png");
    std::fs::write(&f1, b"video-one").unwrap();
    std::fs::write(&f2, b"video-two").unwrap();
    std::fs::write(&font, b"font-bytes").unwrap();
    std::fs::write(&ref_img, b"img-bytes").unwrap();

    let mut project = Project { name: "My Trip".into(), ..Default::default() };
    project.assets.push(sample_asset("a1", f1.clone(), AssetKind::Video, 4.0));
    project.assets.push(sample_asset("a2", f2.clone(), AssetKind::Video, 5.0));
    project.style.font_files.push(font.clone());
    project.references.push(StyleReference { id: "r1".into(), path: Some(ref_img.clone()), note: String::new() });

    // Pre-create destination folder with the same name so copy picks "My Trip 2".
    let existing = dest.join("My Trip");
    std::fs::create_dir_all(&existing).unwrap();
    std::fs::write(existing.join("keep.txt"), b"untouched").unwrap();

    let cancel = CancelToken::default();
    let copied = copy_project_for_another_computer(&project, &dest, &cancel, &|_| Some(100 * 1024 * 1024), &|_, _| {}).unwrap();
    assert_eq!(copied.file_name().unwrap(), "My Trip 2");
    assert!(existing.join("keep.txt").exists(), "existing folder must never be overwritten");

    let raw_json = std::fs::read_to_string(copied.join("My Trip.genshorts")).unwrap();
    for secret in [src_dir.to_string_lossy().as_ref(), f1.to_string_lossy().as_ref(), f2.to_string_lossy().as_ref(), font.to_string_lossy().as_ref()] {
        assert!(!raw_json.contains(secret), "copied project leaked local path {secret}");
    }

    // Rename the copied folder (simulating moving to another computer) and open it.
    let moved = dir.join("OtherComputer");
    std::fs::rename(&copied, &moved).unwrap();
    let loaded = load_project_resolved(&moved.join("My Trip.genshorts")).unwrap();
    assert!(loaded.assets[0].path.exists());
    assert!(loaded.assets[1].path.exists());
    assert_ne!(loaded.assets[0].path, loaded.assets[1].path);
    assert_eq!(std::fs::read(&loaded.assets[0].path).unwrap(), b"video-one");
    assert_eq!(std::fs::read(&loaded.assets[1].path).unwrap(), b"video-two");
    assert!(loaded.style.font_files[0].exists());
    assert!(loaded.references[0].path.as_ref().unwrap().exists());
}

#[test]
fn copy_checks_free_space_and_cancel_cleans_up_only_its_own_folder() {
    let dir = temp_dir("copy-cancel");
    let _clean = Clean(dir.clone());
    let src = dir.join("clip.mp4");
    let dest = dir.join("dest");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(&src, vec![1u8; 4096]).unwrap();

    let preexisting = dest.join("bystander");
    std::fs::create_dir_all(&preexisting).unwrap();
    std::fs::write(preexisting.join("stay.txt"), b"ok").unwrap();

    let mut project = Project { name: "Demo".into(), ..Default::default() };
    project.assets.push(sample_asset("a1", src, AssetKind::Video, 3.0));

    // Too little free space fails before creating anything.
    let err = copy_project_for_another_computer(&project, &dest, &CancelToken::default(), &|_| Some(1024), &|_, _| {}).unwrap_err();
    assert!(err.contains("Not enough space"), "{err}");
    assert!(!dest.join("Demo").exists());

    // Cancel after copying starts cleans up only Demo/, leaving bystander/ untouched.
    let cancel = CancelToken::default();
    let c_ref = cancel.clone();
    let err = copy_project_for_another_computer(
        &project,
        &dest,
        &cancel,
        &|_| Some(100 * 1024 * 1024),
        &|_, _| c_ref.cancel(),
    )
    .unwrap_err();
    assert_eq!(err, "Cancelled");
    assert!(!dest.join("Demo").exists(), "cancelled copy folder should be removed");
    assert!(preexisting.join("stay.txt").exists(), "pre-existing folder must stay untouched");
}

#[test]
fn hostile_relative_paths_are_rejected_and_normal_paths_work() {
    let dir = temp_dir("safe-paths");
    let _clean = Clean(dir.clone());
    let base = dir.join("project");
    let files = base.join("Files");
    let outside = dir.join("outside.mp4");
    std::fs::create_dir_all(&files).unwrap();
    let inside = files.join("ok.mp4");
    std::fs::write(&inside, b"ok").unwrap();
    std::fs::write(&outside, b"secret").unwrap();

    assert!(safe_resolve_relative(&base, Path::new("../../outside.mp4")).is_none());
    assert!(safe_resolve_relative(&base, Path::new(r"..\..\outside.mp4")).is_none());
    assert!(safe_resolve_relative(&base, Path::new(r"C:\Windows\System32\x")).is_none());
    assert!(safe_resolve_relative(&base, Path::new(r"\root\x")).is_none());

    // Normal relative paths (both / and \) resolve inside base.
    assert!(safe_resolve_relative(&base, Path::new("Files/ok.mp4")).unwrap().ends_with("Files/ok.mp4"));
    assert!(safe_resolve_relative(&base, Path::new(r"Files\ok.mp4")).unwrap().ends_with("Files/ok.mp4"));

    #[cfg(unix)]
    {
        let link = files.join("escape.mp4");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert!(safe_resolve_relative(&base, Path::new("Files/escape.mp4")).is_none());
    }

    let mut project = Project::default();
    project.assets.push(sample_asset("bad", PathBuf::from("../../outside.mp4"), AssetKind::Video, 1.0));
    project.assets.push(sample_asset("good", PathBuf::from("Files/ok.mp4"), AssetKind::Video, 1.0));
    project.assets.push(sample_asset("abs", outside.clone(), AssetKind::Video, 1.0));
    project.style.font_files.push(PathBuf::from("../../evil.ttf"));
    project.references.push(StyleReference { id: "r1".into(), path: Some(PathBuf::from("../outside.mp4")), note: String::new() });

    resolve_project_paths(&mut project, &base);
    assert_eq!(project.assets[0].path, PathBuf::new(), "hostile asset path cleared");
    assert!(project.assets[1].path.exists(), "normal relative path resolved");
    assert_eq!(project.assets[2].path, outside, "absolute project path preserved");
    assert!(project.style.font_files.is_empty(), "hostile font path removed");
    assert!(project.references[0].path.is_none(), "hostile reference path cleared");
}

#[test]
fn ui_copy_avoids_jargon() {
    let view_src = include_str!("views/files.rs");
    for word in ["asset", "relink", "offline", "bundle"] {
        // Check string literals in UI text roughly by searching quoted strings.
        for chunk in view_src.split('"').skip(1).step_by(2) {
            assert!(
                !chunk.to_lowercase().contains(word),
                "UI text contains jargon '{word}': {chunk:?}"
            );
        }
    }
}

#[test]
fn maps_and_3d_scenes_take_their_pictures_along() {
    let dir = temp_dir("copy-graphics");
    let _clean = Clean(dir.clone());
    let (made, dest) = (dir.join("made"), dir.join("dest"));
    std::fs::create_dir_all(&made).unwrap();
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(dir.join("secret.png"), b"not beside it").unwrap();
    for name in ["trip ground.jpg", "phone picture.png"] {
        std::fs::write(made.join(name), name).unwrap();
    }
    let map = made.join("trip.geomap");
    std::fs::write(&map, r#"{"views":[],"pictures":[{"file":"trip ground.jpg","area":[0,0,1,1]},{"file":"../secret.png","area":[0,0,1,1]}]}"#).unwrap();
    let scene = made.join("phone.scene3d");
    std::fs::write(&scene, r#"{"things":[{"holds":[{"shape":"card","picture":"phone picture.png"}]}]}"#).unwrap();

    let mut project = Project { name: "Trip".into(), ..Default::default() };
    project.assets.push(sample_asset("m", map, AssetKind::Image, 0.0));
    project.assets.push(sample_asset("s", scene, AssetKind::Image, 0.0));
    let copied = copy_project_for_another_computer(&project, &dest, &CancelToken::default(), &|_| None, &|_, _| {}).unwrap();
    std::fs::remove_dir_all(&made).unwrap();

    let loaded = load_project_resolved(&copied.join("Trip.genshorts")).unwrap();
    let beside = |i: usize| genshorts_media::pictures_beside(&loaded.assets[i].path);
    assert_eq!(std::fs::read(&beside(0)[0]).unwrap(), b"trip ground.jpg");
    assert_eq!(std::fs::read(&beside(1)[0]).unwrap(), b"phone picture.png");
    assert_eq!(beside(0).len(), 1, "nothing from outside its folder comes along");
}

#[test]
fn an_earlier_version_only_goes_into_the_project_it_is_for() {
    let mut rt = test_runtime(crate::scenes::populate_rich_project);
    let s = &mut rt.state;
    let (mine, other) = (PathBuf::from("/nowhere/mine.genshorts"), PathBuf::from("/nowhere/other.genshorts"));
    let old = |s: &AppState, path: &Path, revision| {
        let _ = s;
        Event::VersionRestored { path: path.into(), revision, result: Ok((Box::new(Project { name: "Old".into(), ..Default::default() }), Vec::new(), "Today 10:00".into())) }
    };
    let before = s.history.project().name.clone();
    s.project_path = Some(other);
    s.files.versions_restoring = true;
    let now = s.history.revision();
    let late = old(s, &mine, now);
    s.files_event(late);
    assert_eq!(s.history.project().name, before, "another project was opened meanwhile");

    s.project_path = Some(mine.clone());
    let stale = old(s, &mine, now + 1);
    s.files_event(stale);
    assert_eq!(s.history.project().name, before, "it was changed meanwhile");
    assert!(s.files.versions_error.is_some());

    s.files.versions_restoring = true;
    let right = old(s, &mine, now);
    s.files_event(right);
    assert_eq!(s.history.project().name, "Old");
    assert!(s.undoable_message().is_none(), "what the AI did was done to the other version");
}

#[test]
fn a_cancelled_copy_does_not_end_the_next_one() {
    let mut s = working_state();
    s.files.copy_dest = Some(std::env::temp_dir().join("genshorts-not-there"));
    s.start_copy_project();
    s.cancel_copy_project();
    s.start_copy_project();
    s.files_event(Event::CopyDone(1, Err("Cancelled".into())));
    assert!(s.files.copy_running);
}
