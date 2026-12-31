use genshorts_core::AssetKind;
use genshorts_media::{CancelToken, load_image, probe, thumbnails, transcribe, transcription_available, waveform};
use std::path::{Path, PathBuf};

fn sample(name: &str) -> Option<PathBuf> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples").join(name);
    if p.is_file() {
        Some(p)
    } else {
        eprintln!("skipping {name}: missing at {}", p.display());
        None
    }
}

#[test]
fn probe_samples() {
    if let Some(p) = sample("talk.mp4") {
        let info = probe(&p).expect("probe talk.mp4");
        assert_eq!(info.kind, AssetKind::Video);
        assert_eq!((info.width, info.height), (1920, 1080));
        assert!((info.duration - 15.45).abs() < 0.2, "duration={}", info.duration);
        assert!((info.fps - 30.0).abs() < 0.5, "fps={}", info.fps);
        assert!(info.has_audio);
    }

    if let Some(p) = sample("outro.mov") {
        let info = probe(&p).expect("probe outro.mov");
        assert_eq!(info.kind, AssetKind::Video);
        assert_eq!((info.width, info.height), (1080, 1920));
        assert!((info.duration - 3.73).abs() < 0.2, "duration={}", info.duration);
        assert!((info.fps - 30.0).abs() < 0.5, "fps={}", info.fps);
        assert!(info.has_audio);
    }

    if let Some(p) = sample("broll.mp4") {
        let info = probe(&p).expect("probe broll.mp4");
        assert_eq!(info.kind, AssetKind::Video);
        assert_eq!((info.width, info.height), (1920, 1080));
        assert!((info.duration - 4.0).abs() < 0.2, "duration={}", info.duration);
        assert!(!info.has_audio);
    }

    if let Some(p) = sample("rotated.mp4") {
        let info = probe(&p).expect("probe rotated.mp4");
        assert_eq!(info.kind, AssetKind::Video);
        // 1920x1080 with 90° rotation metadata must report upright 1080x1920.
        assert_eq!((info.width, info.height), (1080, 1920));
        assert!((info.duration - 4.0).abs() < 0.2, "duration={}", info.duration);
        assert!(!info.has_audio);
    }

    if let Some(p) = sample("music.m4a") {
        let info = probe(&p).expect("probe music.m4a");
        assert_eq!(info.kind, AssetKind::Audio);
        assert_eq!((info.width, info.height), (0, 0));
        assert_eq!(info.fps, 0.0);
        assert!((info.duration - 30.0).abs() < 0.5, "duration={}", info.duration);
        assert!(info.has_audio);
    }

    if let Some(p) = sample("still.png") {
        let info = probe(&p).expect("probe still.png");
        assert_eq!(info.kind, AssetKind::Image);
        assert_eq!((info.width, info.height), (1200, 1500));
        assert_eq!(info.duration, 0.0);
        assert_eq!(info.fps, 0.0);
        assert!(!info.has_audio);
    }
}

#[test]
fn probe_rejects_unsupported_and_invalid_files() {
    assert!(probe(Path::new("/nonexistent/video.mp4")).is_err());

    let tmp_dir = std::env::temp_dir().join(format!("genshorts-probe-test-{}", std::process::id()));
    std::fs::create_dir_all(&tmp_dir).unwrap();

    // Directory
    assert!(probe(&tmp_dir).is_err());

    // Fake WebM file (EBML magic + "webm" docType)
    let webm = tmp_dir.join("clip.webm");
    std::fs::write(&webm, b"\x1a\x45\xdf\xa3\x9f\x42\x86\x81\x01\x42\x82\x84webm").unwrap();
    let err = probe(&webm).expect_err("WebM must be rejected").to_string();
    assert!(err.contains("WebM"), "unexpected error: {err}");
    assert!(err.contains("MP4"), "unexpected error: {err}");

    // Random garbage with .mp4 extension
    let garbage = tmp_dir.join("broken.mp4");
    std::fs::write(&garbage, b"this is definitely not a valid media file at all").unwrap();
    assert!(probe(&garbage).is_err());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn thumbnails_video_rotated_image_and_early_stop() {
    if let Some(p) = sample("talk.mp4") {
        let mut seen = Vec::new();
        thumbnails(&p, &[0.2, 2.0, 6.0], 180, &mut |idx, img| {
            assert_eq!(idx, seen.len());
            assert!(img.height <= 180 && img.height > 0);
            assert!(img.width > img.height, "talk.mp4 should be landscape, got {}x{}", img.width, img.height);
            assert_eq!(img.rgba.len(), (img.width * img.height * 4) as usize);
            seen.push(img);
            true
        })
        .expect("thumbnails talk.mp4");
        assert_eq!(seen.len(), 3);
        // Verify early stop.
        let mut count = 0usize;
        thumbnails(&p, &[0.2, 1.0, 2.0, 3.0], 120, &mut |_, _| {
            count += 1;
            count < 2
        })
        .expect("thumbnails early stop");
        assert_eq!(count, 2);
    }

    if let Some(p) = sample("rotated.mp4") {
        let mut count = 0usize;
        thumbnails(&p, &[0.5], 240, &mut |idx, img| {
            assert_eq!(idx, 0);
            assert!(img.height <= 240 && img.height > 0);
            assert!(img.height > img.width, "rotated.mp4 thumb should be upright portrait, got {}x{}", img.width, img.height);
            assert_eq!(img.rgba.len(), (img.width * img.height * 4) as usize);
            count += 1;
            true
        })
        .expect("thumbnails rotated.mp4");
        assert_eq!(count, 1);
    }

    if let Some(p) = sample("still.png") {
        let mut count = 0usize;
        thumbnails(&p, &[0.0, 1.0], 200, &mut |idx, img| {
            assert_eq!(idx, count);
            assert!(img.height <= 200 && img.height > 0);
            assert!(img.height > img.width);
            assert_eq!(img.rgba.len(), (img.width * img.height * 4) as usize);
            count += 1;
            true
        })
        .expect("thumbnails still.png");
        assert_eq!(count, 2);
    }

    if let Some(p) = sample("music.m4a") {
        assert!(thumbnails(&p, &[0.0], 120, &mut |_, _| true).is_err());
    }
}

#[test]
fn load_image_scales_and_does_not_upscale() {
    if let Some(p) = sample("still.png") {
        let small = load_image(&p, 300).expect("load_image 300");
        assert_eq!(small.width.max(small.height), 300);
        assert_eq!((small.width, small.height), (240, 300));
        assert_eq!(small.rgba.len(), (small.width * small.height * 4) as usize);
        assert!(small.rgba.iter().any(|&b| b != 0));

        let full = load_image(&p, 5000).expect("load_image 5000");
        assert_eq!((full.width, full.height), (1200, 1500));
    }
}

#[test]
fn exif_rotated_image_reports_and_decodes_upright() {
    use objc2_core_foundation::{CFDictionary, CFNumber, CFString, CFType, CFURL};
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGImageAlphaInfo,
    };
    use objc2_image_io::{CGImageDestination, kCGImagePropertyOrientation};

    let tmp_dir = std::env::temp_dir().join(format!("genshorts-exif-test-{}", std::process::id()));
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let jpg_path = tmp_dir.join("rotated.jpg");

    // Draw an 80x40 solid-red image and write it with EXIF orientation 6 (90° CW -> upright 40x80).
    let (w, h) = (80usize, 40usize);
    let mut pixels = vec![0u8; w * h * 4];
    for px in pixels.as_chunks_mut::<4>().0 {
        px[0] = 255;
        px[3] = 255;
    }
    let cs = CGColorSpace::new_device_rgb().unwrap();
    let ctx = unsafe {
        CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            w,
            h,
            8,
            w * 4,
            Some(&cs),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }
    .unwrap();
    let cg_img = CGBitmapContextCreateImage(Some(&ctx)).unwrap();

    let url = CFURL::from_file_path(&jpg_path).unwrap();
    let uti = CFString::from_str("public.jpeg");
    let dst = unsafe { CGImageDestination::with_url(&url, &uti, 1, None) }.unwrap();
    let orient_key: &CFString = unsafe { kCGImagePropertyOrientation };
    let orient_val = CFNumber::new_i32(6);
    let props = CFDictionary::from_slices(&[orient_key], &[orient_val.as_ref() as &CFType]);
    unsafe { dst.add_image(&cg_img, Some(props.as_opaque())) };
    assert!(unsafe { dst.finalize() });

    let info = probe(&jpg_path).expect("probe rotated.jpg");
    assert_eq!(info.kind, AssetKind::Image);
    assert_eq!((info.width, info.height), (40, 80));

    let img = load_image(&jpg_path, 200).expect("load_image rotated.jpg");
    assert_eq!((img.width, img.height), (40, 80));
    assert_eq!(img.rgba.len(), 40 * 80 * 4);
    // Verify RGBA byte order is red, opaque (not swapped to BGRA).
    assert!(img.rgba[0] > 200 && img.rgba[1] < 40 && img.rgba[2] < 40 && img.rgba[3] == 255);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn waveform_handles_audio_silent_video_and_images() {
    if let Some(p) = sample("talk.mp4") {
        let wf = waveform(&p, 20).expect("waveform talk.mp4");
        assert!(!wf.is_empty());
        let expected_len = (15.45 * 20.0) as usize;
        assert!(
            wf.len().abs_diff(expected_len) <= 15,
            "waveform len {} far from expected {expected_len}",
            wf.len()
        );
        assert!(wf.iter().all(|&v| v.is_finite() && (0.0..=1.0).contains(&v)));
        let peak = wf.iter().copied().fold(0.0f32, f32::max);
        assert!(peak > 0.05, "expected audible speech peak, got {peak}");
    }

    if let Some(p) = sample("music.m4a") {
        let wf = waveform(&p, 10).expect("waveform music.m4a");
        assert!(wf.len().abs_diff(300) <= 15, "music waveform len={}", wf.len());
        assert!(wf.iter().all(|&v| v.is_finite() && (0.0..=1.0).contains(&v)));
        let peak = wf.iter().copied().fold(0.0f32, f32::max);
        assert!(peak > 0.05, "expected audible music peak, got {peak}");
    }

    if let Some(p) = sample("broll.mp4") {
        let wf = waveform(&p, 10).expect("waveform broll.mp4");
        assert!(wf.is_empty(), "silent video should have empty waveform");
        assert!(waveform(&p, 0).is_err());
    }

    if let Some(p) = sample("still.png") {
        let wf = waveform(&p, 10).expect("waveform still.png");
        assert!(wf.is_empty(), "image should have empty waveform");
    }
}

#[test]
fn transcribe_guards_missing_usage_description() {
    assert!(transcription_available().is_err());
    if let Some(p) = sample("talk.mp4") {
        let err = transcribe(&p, Some("en-US"), &|_| {}, &CancelToken::default())
            .expect_err("must not crash or succeed without Info.plist")
            .to_string();
        assert!(err.contains("NSSpeechRecognitionUsageDescription"), "unexpected err: {err}");
    }
}

/// Three shots of 1.0, 0.5 and 1.5 seconds with movement in each, written by our own exporter.
#[test]
fn pace_finds_the_cuts_and_nothing_else() {
    use genshorts_core::{Asset, EditCommand, History, Motion, Project};
    let shots = ["still_a.png", "still_b.png", "still_c.png"];
    let dir = std::env::temp_dir().join(format!("genshorts-pace-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = History::new(Project::default());
    let canvas = EditCommand::SetCanvas { width: Some(360), height: Some(640), fps: Some(30), background: None };
    h.apply("Canvas", &[canvas]).unwrap();
    for (i, (name, seconds)) in shots.iter().zip([1.0, 0.5, 1.5]).enumerate() {
        let path = dir.join(name);
        write_checks(&path, i as u8);
        let asset: Asset = probe(&path).unwrap().into_asset(&path);
        let id = h.apply("Add", &[EditCommand::AddAsset { asset }]).unwrap()[0].created[0].clone();
        let clip = h.apply("Place", &[EditCommand::AddClip {
            asset: id, track: Some("v1".into()), at: None, source_in: 0.0, source_out: Some(seconds), fit: None,
        }]).unwrap()[0].created[0].clone();
        h.apply("Move", &[EditCommand::UpdateClip {
            clip, volume: None, fade_in: None, fade_out: None, transform: None, fit: None,
            motion: Some(Motion::ZoomIn), color: None, text: None, style: None,
            behind: None,
            duck: None,
            glide: None,
        }]).unwrap();
    }
    let video = dir.join("cut.mp4");
    let settings = genshorts_media::ExportSettings {
        short_side: 360, fps: 30, codec: genshorts_media::ExportCodec::H264, bitrate: None,
    };
    genshorts_media::export(h.project(), &video, &settings, &|_| {}, &CancelToken::default()).unwrap();

    let pace = genshorts_media::pace(&video, 60.0).unwrap();
    assert_eq!(pace.cuts.len(), 2, "{pace:?}");
    assert!((pace.cuts[0] - 1.0).abs() < 0.05 && (pace.cuts[1] - 1.5).abs() < 0.05, "{pace:?}");
    assert!((pace.average_shot() - 1.0).abs() < 0.05);
    assert_eq!(pace.shot_middles(2).len(), 2);

    let sheet = genshorts_media::contact_sheet(&video, &pace.shot_middles(8)).unwrap();
    assert_eq!(sheet.rgba.len(), (sheet.width * sheet.height * 4) as usize);
    assert!(sheet.width > sheet.height, "four upright pictures in a row: {}x{}", sheet.width, sheet.height);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A checkerboard in one of three colours, as a BMP under any name ImageIO will sniff.
fn write_checks(path: &Path, which: u8) {
    let (w, h) = (360u32, 640u32);
    let mut bytes = b"BM".to_vec();
    for v in [54 + w * h * 4, 0, 54, 40, w, h, 1 | 32 << 16, 0, w * h * 4, 2835, 2835, 0, 0] {
        bytes.extend(v.to_le_bytes());
    }
    for y in 0..h {
        for x in 0..w {
            let on = (x / 60 + y / 60) % 2 == 0;
            let level = if on { 220 } else { 60 };
            let mut pixel = [20, 20, 20, 255];
            pixel[which as usize % 3] = level;
            bytes.extend(pixel);
        }
    }
    std::fs::write(path, bytes).unwrap();
}
