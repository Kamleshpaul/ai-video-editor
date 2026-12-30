//! Plays a project in the preview player without a window and prints when frames arrive:
//! `cargo run -p ai-video-media --example play -- PROJECT [SECONDS]`.
use ai_video_media::render::PreviewPlayer;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(path), seconds) = (args.next(), args.next().and_then(|s| s.parse().ok()).unwrap_or(5.0)) else {
        eprintln!("usage: play PROJECT [SECONDS]");
        return;
    };
    let project = match ai_video_core::Project::load(std::path::Path::new(&path)) {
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
    player.set_project(project);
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
        println!(
            "press {round}: first frame after {:?}, {} frames, longest gap {gap:.0?}, at frame {at}, error {:?}",
            frames.first().map(|(t, _)| t.duration_since(start)),
            frames.len(),
            player.error()
        );
        std::thread::sleep(Duration::from_millis(400));
    }
}
