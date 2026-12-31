//! Plays a project in the preview player without a window and prints when frames arrive, then how
//! soon the picture follows a slider and a scrub:
//! `cargo run -p genshorts-media --example play -- PROJECT [SECONDS]`.
use genshorts_media::render::PreviewPlayer;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(path), seconds) = (args.next(), args.next().and_then(|s| s.parse().ok()).unwrap_or(5.0)) else {
        eprintln!("usage: play PROJECT [SECONDS]");
        return;
    };
    let project = match genshorts_core::Project::load(std::path::Path::new(&path)) {
        Ok(p) => Arc::new(p),
        Err(e) => return eprintln!("{e}"),
    };
    let frames = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&frames);
    let player = PreviewPlayer::new(Arc::new(move |f| {
        if let Ok(mut frames) = sink.lock() {
            frames.push((Instant::now(), f.frame));
        }
    }));
    player.set_project(Arc::clone(&project));
    std::thread::sleep(Duration::from_millis(800));
    for round in 1..=2 {
        if let Ok(mut frames) = frames.lock() {
            frames.clear();
        }
        let start = Instant::now();
        player.play();
        while start.elapsed().as_secs_f64() < seconds {
            std::thread::sleep(Duration::from_millis(20));
        }
        let at = player.position();
        player.pause();
        let frames = frames.lock().map(|f| f.clone()).unwrap_or_default();
        let gap = frames.windows(2).map(|w| w[1].0 - w[0].0).max().unwrap_or_default();
        let missed: i64 = frames.windows(2).map(|w| (w[1].1 - w[0].1 - 1).max(0)).sum();
        println!(
            "press {round}: first frame after {:.0?}, {} frames, {missed} missed, longest gap {gap:.0?}, at frame {at}, error {:?}",
            frames.first().map(|(t, _)| t.duration_since(start)),
            frames.len(),
            player.error()
        );
        std::thread::sleep(Duration::from_millis(400));
    }
    // A slider and a scrub, each moved 90 times at 60 a second.
    player.seek(100);
    std::thread::sleep(Duration::from_millis(800));
    for what in ["slider", "scrub"] {
        if let Ok(mut frames) = frames.lock() {
            frames.clear();
        }
        for i in 0..90i64 {
            if what == "slider" {
                let mut next = genshorts_core::Project::clone(&project);
                next.style.grade.exposure = i as f32 / 200.0;
                player.set_project(Arc::new(next));
            } else {
                player.seek(100 + i * 2);
            }
            std::thread::sleep(Duration::from_millis(16));
        }
        let let_go = Instant::now();
        std::thread::sleep(Duration::from_secs(4));
        let frames = frames.lock().map(|f| f.clone()).unwrap_or_default();
        let during = frames.iter().filter(|(t, _)| *t <= let_go).count();
        let late = frames.last().map(|(t, _)| t.saturating_duration_since(let_go)).unwrap_or_default();
        println!("{what}: {during} pictures while moving, the last {late:.0?} after letting go");
    }
}
