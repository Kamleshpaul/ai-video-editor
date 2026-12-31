//! Playing a project: one thread draws, another mixes sound, and the speakers keep the time.
use super::draw::Painter;
use super::export::cues;
use super::reels::Reels;
use super::sound::{Mixer, Stereo, segments};
use crate::loudness::Limiter;
use super::words::ensure_fonts;
use super::{PlayerFrame, SharedPixelBuffer};
use crate::common::output_dimensions_from_max_side;
use genshorts_core::{Frame, Project};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

enum Ask {
    Project(Arc<Project>),
    Size(u32),
    Play,
    Pause,
    Seek,
    Quit,
}

#[derive(Default)]
struct Shared {
    playing: AtomicBool,
    position: AtomicI64,
    duration: AtomicI64,
    error: Mutex<Option<String>>,
}

impl Shared {
    fn last(&self) -> Frame {
        (self.duration.load(Ordering::SeqCst) - 1).max(0)
    }
}

/// Realtime playback of a project with sound. All methods return at once and may be called from
/// the UI thread; work happens on the player's own threads.
pub struct PreviewPlayer {
    ask: Sender<Ask>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl PreviewPlayer {
    /// `on_frame` runs on a background thread for each new composited frame (while playing, after
    /// each seek, and after each project change).
    pub fn new(on_frame: Arc<dyn Fn(PlayerFrame) + Send + Sync>) -> Self {
        let (ask, asked) = channel();
        let shared = Arc::new(Shared::default());
        let mine = shared.clone();
        let thread = std::thread::Builder::new().name("genshorts-preview".into()).spawn(move || Stage::new(mine, on_frame).run(&asked)).ok();
        Self { ask, shared, thread }
    }

    fn ask(&self, what: Ask) {
        let _ = self.ask.send(what);
    }

    /// Shows an edited project, keeping the playhead and play state.
    pub fn set_project(&self, project: Arc<Project>) {
        self.shared.duration.store(project.duration(), Ordering::SeqCst);
        self.ask(Ask::Project(project));
    }

    /// Longest side of preview frames in pixels (default 960).
    pub fn set_preview_size(&self, max_side: u32) {
        self.ask(Ask::Size(max_side.clamp(64, 3840)));
    }

    pub fn play(&self) {
        if self.position() >= self.shared.last() {
            self.shared.position.store(0, Ordering::SeqCst);
        }
        self.shared.playing.store(true, Ordering::SeqCst);
        self.ask(Ask::Play);
    }

    pub fn pause(&self) {
        self.shared.playing.store(false, Ordering::SeqCst);
        self.ask(Ask::Pause);
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::SeqCst)
    }

    /// Exact. Rapid calls while scrubbing coalesce to the latest.
    pub fn seek(&self, frame: Frame) {
        self.shared.position.store(frame.clamp(0, self.shared.last()), Ordering::SeqCst);
        self.ask(Ask::Seek);
    }

    /// Current playhead; clamped to the project. Playback stops by itself at the end.
    pub fn position(&self) -> Frame {
        self.shared.position.load(Ordering::SeqCst).clamp(0, self.shared.last())
    }

    /// Last playback error, for the UI to show.
    pub fn error(&self) -> Option<String> {
        self.shared.error.lock().ok().and_then(|e| e.clone())
    }
}

impl Drop for PreviewPlayer {
    fn drop(&mut self) {
        self.ask(Ask::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// How often speakers are looked for again after they stop, before the rest plays without sound.
const TRIES: u32 = 3;

struct Stage {
    shared: Arc<Shared>,
    on_frame: Arc<dyn Fn(PlayerFrame) + Send + Sync>,
    project: Arc<Project>,
    cues: Vec<genshorts_core::CaptionCue>,
    max_side: u32,
    reels: Reels,
    painter: Painter,
    speakers: Option<Speakers>,
    find_speakers: Box<dyn FnMut() -> Result<Speakers, String>>,
    /// The speakers are let go after this long without playing: open ones keep a PC from sleeping,
    /// and the next time others may be plugged in.
    idle: Duration,
    clock: Option<Clock>,
    drawn: Frame,
}

/// Where playing began, and how to tell the time since.
struct Clock {
    from: Frame,
    since: Instant,
    /// Set when the speakers keep the time.
    sound: Option<Feeder>,
    /// When to look for speakers again, and how often that may still be done.
    look: Option<Instant>,
    tries: u32,
}

impl Stage {
    fn new(shared: Arc<Shared>, on_frame: Arc<dyn Fn(PlayerFrame) + Send + Sync>) -> Self {
        Self {
            shared,
            on_frame,
            project: Arc::new(Project::default()),
            cues: Vec::new(),
            max_side: 960,
            reels: Reels::new((0, 0)),
            painter: Painter::new(),
            speakers: None,
            find_speakers: Box::new(Speakers::open),
            idle: Duration::from_secs(5),
            clock: None,
            drawn: -1,
        }
    }

    fn run(mut self, asked: &Receiver<Ask>) {
        let mut stale = false;
        loop {
            // Waits for something to do, then takes everything asked so far, so scrubbing and
            // fast edits draw only the latest.
            let first = match (&self.clock, stale) {
                (None, false) => {
                    let wait = if self.speakers.is_some() { self.idle } else { Duration::MAX };
                    match asked.recv_timeout(wait) {
                        Ok(ask) => Some(ask),
                        Err(RecvTimeoutError::Timeout) => {
                            self.speakers = None;
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                (None, true) => asked.try_recv().ok(),
                (Some(_), _) => asked.recv_timeout(Duration::from_millis(2)).ok(),
            };
            let (mut restart, mut any) = (false, false);
            for ask in first.into_iter().chain(std::iter::from_fn(|| asked.try_recv().ok())) {
                any = true;
                match ask {
                    Ask::Quit => return,
                    Ask::Project(p) => {
                        restart |= segments(&p) != segments(&self.project) || p.canvas.fps != self.project.canvas.fps;
                        ensure_fonts(&p.style.font_files);
                        self.cues = cues(&p);
                        self.project = p;
                    }
                    Ask::Size(side) => self.max_side = side,
                    Ask::Play | Ask::Pause | Ask::Seek => restart = true,
                }
            }
            let playing = self.shared.playing.load(Ordering::SeqCst);
            if restart || playing != self.clock.is_some() {
                self.clock = None;
                self.reels.running = playing;
                if playing {
                    self.start(TRIES);
                }
            }
            stale |= any;
            if self.clock.is_some() {
                self.advance();
                stale = false;
            } else if stale {
                stale = false;
                let at = self.shared.position.load(Ordering::SeqCst).clamp(0, self.shared.last());
                self.show(at);
            }
        }
    }

    /// Plays on from the playhead. Speakers that aren't there, or stop, are looked for again
    /// `tries` times.
    fn start(&mut self, tries: u32) {
        let from = self.shared.position.load(Ordering::SeqCst).clamp(0, self.shared.last());
        // Everything on this frame is opened before the clock starts.
        self.show(from);
        let (mut sound, mut look) = (None, None);
        if !segments(&self.project).is_empty() {
            if self.speakers.as_ref().is_none_or(|s| s.lost.load(Ordering::SeqCst)) {
                self.speakers = None;
                let found = (self.find_speakers)();
                self.say(found.as_ref().err().map(|why| format!("No sound: {why}")));
                self.speakers = found.ok();
            }
            match &self.speakers {
                Some(speakers) => sound = Some(Feeder::start(&self.project, from, speakers)),
                None => look = (tries > 0).then(|| Instant::now() + Duration::from_secs(2)),
            }
        }
        self.clock = Some(Clock { from, since: Instant::now(), sound, look, tries });
    }

    fn say(&self, problem: Option<String>) {
        if let Ok(mut e) = self.shared.error.lock() {
            *e = problem;
        }
    }

    /// The speakers were unplugged: the picture plays on, and the sound does as soon as there are
    /// others.
    fn go_on_silently(&mut self) {
        let Some(clock) = self.clock.take() else { return };
        self.speakers = None;
        let tries = if clock.since.elapsed() > Duration::from_secs(5) { TRIES } else { clock.tries };
        if tries == 0 {
            self.say(Some("No sound: the speakers don't answer".into()));
        }
        // Windows takes a moment to turn to other ones.
        let look = (tries > 0).then(|| Instant::now() + Duration::from_millis(500));
        self.clock = Some(Clock { from: self.drawn.max(0), since: Instant::now(), sound: None, look, tries });
    }

    fn advance(&mut self) {
        let lost = self.speakers.as_ref().is_some_and(|s| s.lost.load(Ordering::SeqCst));
        let Some(clock) = &mut self.clock else { return };
        if clock.sound.as_mut().is_some_and(|sound| lost || sound.is_stuck()) {
            return self.go_on_silently();
        }
        if clock.look.is_some_and(|when| when <= Instant::now()) {
            let tries = clock.tries.saturating_sub(1);
            return self.start(tries);
        }
        let fps = f64::from(self.project.canvas.fps.max(1));
        let passed = clock.sound.as_ref().map_or_else(|| clock.since.elapsed().as_secs_f64(), Feeder::heard);
        let at = clock.from + (passed * fps) as Frame;
        let end = self.shared.last();
        if at >= end {
            self.clock = None;
            self.reels.running = false;
            self.shared.position.store(end, Ordering::SeqCst);
            self.shared.playing.store(false, Ordering::SeqCst);
            self.show(end);
        } else if at != self.drawn {
            // A seek may have come in since: then it is that frame that counts.
            let _ = self.shared.position.compare_exchange(self.drawn, at, Ordering::SeqCst, Ordering::SeqCst);
            self.show(at);
        }
    }

    fn show(&mut self, frame: Frame) {
        let size = output_dimensions_from_max_side(self.project.canvas.width, self.project.canvas.height, self.max_side);
        self.reels.resize(size);
        self.reels.look_ahead(&self.project, frame);
        let picture = self.painter.frame(&self.project, frame, size, &self.cues, &mut self.reels);
        self.drawn = frame;
        (self.on_frame)(PlayerFrame { buffer: SharedPixelBuffer(Arc::new(picture)), frame });
    }
}

/// Mixed sound waiting to be played.
#[derive(Default)]
struct Queue {
    samples: Mutex<VecDeque<Stereo>>,
    played: AtomicU64,
}

/// What the speakers play from; replaced at each start.
type Playing = Arc<Mutex<Option<Arc<Queue>>>>;

struct Speakers {
    /// None only in tests.
    _stream: Option<cpal::Stream>,
    rate: u32,
    from: Playing,
    /// They were unplugged, or the person chose others.
    lost: Arc<AtomicBool>,
}

impl Speakers {
    fn open() -> Result<Self, String> {
        let device = cpal::default_host().default_output_device().ok_or("there are no speakers")?;
        let config = device.default_output_config().map_err(|e| e.to_string())?;
        let (from, lost) = (Playing::default(), Arc::new(AtomicBool::new(false)));
        let rate = config.sample_rate();
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => play_to::<f32>(&device, config.into(), from.clone(), lost.clone()),
            cpal::SampleFormat::I16 => play_to::<i16>(&device, config.into(), from.clone(), lost.clone()),
            cpal::SampleFormat::I32 => play_to::<i32>(&device, config.into(), from.clone(), lost.clone()),
            other => return Err(format!("the speakers want {other} samples")),
        }?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self { _stream: Some(stream), rate, from, lost })
    }
}

fn play_to<T: cpal::SizedSample + cpal::FromSample<f32>>(device: &cpal::Device, config: cpal::StreamConfig, from: Playing, lost: Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    let channels = usize::from(config.channels).max(1);
    device
        .build_output_stream(
            config,
            move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
                let queue = from.lock().ok().and_then(|q| q.clone());
                let mut samples = queue.as_ref().and_then(|q| q.samples.lock().ok());
                let mut played = 0;
                for frame in out.chunks_mut(channels) {
                    let next = samples.as_mut().and_then(|s| s.pop_front());
                    played += u64::from(next.is_some());
                    let s = next.unwrap_or([0.0; 2]);
                    for (c, o) in frame.iter_mut().enumerate() {
                        let v = if channels == 1 { (s[0] + s[1]) * 0.5 } else { s.get(c).copied().unwrap_or(0.0) };
                        *o = T::from_sample(v);
                    }
                }
                if let Some(queue) = &queue {
                    queue.played.fetch_add(played, Ordering::SeqCst);
                }
            },
            move |e| {
                use cpal::ErrorKind::{DeviceChanged, RealtimeDenied, Xrun};
                // After any other it plays nothing more, or keeps playing where nobody listens.
                if !matches!(e.kind(), DeviceChanged | RealtimeDenied | Xrun) {
                    lost.store(true, Ordering::SeqCst);
                }
            },
            None,
        )
        .map_err(|e| e.to_string())
}

/// Keeps the speakers' queue full until dropped.
struct Feeder {
    queue: Arc<Queue>,
    rate: u32,
    stop: Arc<AtomicBool>,
    speakers: Playing,
    /// Fills the queue until told to stop.
    thread: JoinHandle<()>,
    /// How much was played when that last changed, and when.
    moved: (u64, Instant),
}

impl Feeder {
    fn start(project: &Arc<Project>, from: Frame, speakers: &Speakers) -> Self {
        let (queue, stop) = (Arc::new(Queue::default()), Arc::new(AtomicBool::new(false)));
        let rate = speakers.rate;
        let (project, q, stopped) = (project.clone(), queue.clone(), stop.clone());
        let output = speakers.from.clone();
        let thread = std::thread::spawn(move || {
            let mut mixer = Mixer::new(&project, rate);
            let mut limiter = Limiter::new(rate);
            let mut at = (project.seconds(from) * f64::from(rate)).round() as i64;
            let mut part = vec![[0.0; 2]; rate as usize / 20];
            let mut heard = false;
            while !stopped.load(Ordering::SeqCst) {
                let waiting = q.samples.lock().map_or(0, |s| s.len());
                // A second ahead: a long clip that is sped up takes a moment to get ready.
                if waiting > rate as usize {
                    std::thread::sleep(Duration::from_millis(15));
                    continue;
                }
                mixer.fill(at, &mut part);
                part.iter_mut().for_each(|s| *s = limiter.next(*s));
                at += part.len() as i64;
                if let Ok(mut s) = q.samples.lock() {
                    s.extend(&part);
                }
                if !heard && let Ok(mut out) = output.lock() && !stopped.load(Ordering::SeqCst) {
                    heard = true;
                    *out = Some(q.clone());
                }
            }
        });
        Self { queue, rate, stop, speakers: speakers.from.clone(), thread, moved: (0, Instant::now()) }
    }

    /// Whether sound has been waiting for a while and none of it gets played, or no more is coming
    /// because a file made the mixing panic.
    fn is_stuck(&mut self) -> bool {
        let played = self.queue.played.load(Ordering::SeqCst);
        let waiting = self.queue.samples.lock().is_ok_and(|s| !s.is_empty());
        if played != self.moved.0 || !waiting {
            self.moved = (played, Instant::now());
        }
        self.moved.1.elapsed() > Duration::from_secs(2) || (!waiting && self.thread.is_finished())
    }

    /// Seconds played since the start.
    fn heard(&self) -> f64 {
        self.queue.played.load(Ordering::SeqCst) as f64 / f64::from(self.rate)
    }
}

impl Drop for Feeder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Ok(mut from) = self.speakers.lock() {
            *from = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Weak;

    /// A minute with a sound whose file is gone: that plays as silence, and keeps the time.
    fn project() -> Arc<Project> {
        let mut p: Project = serde_json::from_value(serde_json::json!({ "name": "t", "canvas": { "width": 64, "height": 64, "fps": 30, "background": "#000000" } })).unwrap();
        p.assets.push(serde_json::from_value(serde_json::json!({ "id": "a", "path": "/nowhere/a.wav", "name": "a", "kind": "audio", "duration": 60, "width": 0, "height": 0, "fps": 0, "has_audio": true })).unwrap());
        let clip = serde_json::json!({ "id": "c", "start": 0, "duration": 1800, "content": { "type": "media", "asset": "a", "fit": "fit" } });
        p.tracks = vec![serde_json::from_value(serde_json::json!({ "id": "m", "name": "m", "kind": "audio", "clips": [clip] })).unwrap()];
        Arc::new(p)
    }

    /// Speakers that take what they are given for a while, then are unplugged.
    fn speakers(last: Duration) -> Speakers {
        let (from, lost) = (Playing::default(), Arc::new(AtomicBool::new(false)));
        let (playing, gone): (Weak<Mutex<Option<Arc<Queue>>>>, _) = (Arc::downgrade(&from), Arc::downgrade(&lost));
        std::thread::spawn(move || {
            let start = Instant::now();
            let mut done = 0;
            while let Some(playing) = playing.upgrade().filter(|_| start.elapsed() < last) {
                let due = (start.elapsed().as_secs_f64() * 8000.0) as usize;
                if let Some(queue) = &*playing.lock().unwrap() {
                    let mut samples = queue.samples.lock().unwrap();
                    let n = (due - done).min(samples.len());
                    samples.drain(..n);
                    queue.played.fetch_add(n as u64, Ordering::SeqCst);
                }
                done = due;
                drop(playing);
                std::thread::sleep(Duration::from_millis(5));
            }
            if let Some(gone) = gone.upgrade() {
                gone.store(true, Ordering::SeqCst);
            }
        });
        Speakers { _stream: None, rate: 8000, from, lost }
    }

    fn stage(find: impl FnMut() -> Result<Speakers, String> + 'static) -> Stage {
        let shared = Arc::new(Shared::default());
        let project = project();
        shared.duration.store(project.duration(), Ordering::SeqCst);
        shared.playing.store(true, Ordering::SeqCst);
        let mut stage = Stage::new(shared, Arc::new(|_| {}));
        (stage.project, stage.max_side, stage.painter) = (project, 64, Painter::on_cpu());
        stage.find_speakers = Box::new(find);
        stage
    }

    fn play_for(stage: &mut Stage, time: Duration) -> Frame {
        let (start, before) = (Instant::now(), stage.drawn);
        while start.elapsed() < time {
            stage.advance();
            std::thread::sleep(Duration::from_millis(2));
        }
        stage.drawn - before
    }

    fn problem(stage: &Stage) -> Option<String> {
        stage.shared.error.lock().unwrap().clone()
    }

    #[test]
    fn it_plays_on_when_the_speakers_are_unplugged() {
        let mut found = 0;
        let mut stage = stage(move || {
            found += 1;
            Ok(speakers(Duration::from_millis(if found == 1 { 300 } else { 60_000 })))
        });
        stage.start(TRIES);
        assert!(stage.clock.as_ref().unwrap().sound.is_some());
        // Unplugged after 0.3 s, silent for half a second, and then on others.
        let moved = play_for(&mut stage, Duration::from_millis(1500));
        assert!((30..=46).contains(&moved), "{moved} frames in 1.5 s");
        assert!(stage.clock.as_ref().unwrap().sound.as_ref().unwrap().heard() > 0.2, "the other speakers play");
        assert_eq!(problem(&stage), None);
    }

    #[test]
    fn it_plays_on_when_the_sound_cannot_be_mixed() {
        let mut stage = stage(|| Ok(speakers(Duration::from_secs(60))));
        stage.start(0);
        let sound = stage.clock.as_mut().unwrap().sound.as_mut().unwrap();
        // As if it had panicked: nothing fills the queue any more.
        sound.stop.store(true, Ordering::SeqCst);
        let moved = play_for(&mut stage, Duration::from_millis(1800));
        assert!(stage.clock.as_ref().unwrap().sound.is_none());
        assert!(moved > 40, "{moved} frames in 1.8 s");
        assert!(problem(&stage).is_some());
    }

    #[test]
    fn speakers_that_come_later_are_found() {
        let mut found = 0;
        let mut stage = stage(move || {
            found += 1;
            if found == 1 { Err("there are no speakers".into()) } else { Ok(speakers(Duration::from_secs(60))) }
        });
        stage.start(TRIES);
        assert_eq!(problem(&stage).as_deref(), Some("No sound: there are no speakers"));
        assert!(play_for(&mut stage, Duration::from_millis(200)) >= 4, "the picture doesn't wait for them");
        let clock = stage.clock.as_mut().unwrap();
        assert!(clock.sound.is_none());
        clock.look = Some(Instant::now());
        stage.advance();
        assert!(stage.clock.as_ref().unwrap().sound.is_some());
        assert_eq!(problem(&stage), None);
    }

    #[test]
    fn speakers_that_never_answer_are_given_up() {
        let silent = || Ok(Speakers { _stream: None, rate: 8000, from: Playing::default(), lost: Arc::default() });
        let mut stage = stage(silent);
        stage.start(1);
        for tries in [1, 0] {
            assert_eq!(play_for(&mut stage, Duration::from_millis(100)), 0);
            let clock = stage.clock.as_mut().unwrap();
            assert_eq!(clock.tries, tries);
            clock.sound.as_mut().unwrap().moved.1 -= Duration::from_secs(3);
            stage.advance();
            let clock = stage.clock.as_mut().unwrap();
            assert!(clock.sound.is_none());
            assert_eq!(clock.look.is_some(), tries > 0);
            if tries > 0 {
                clock.look = Some(Instant::now());
                stage.advance();
            }
        }
        assert!(problem(&stage).is_some());
        assert!(play_for(&mut stage, Duration::from_millis(200)) >= 4, "the rest plays without them");
    }

    #[test]
    fn speakers_are_let_go_when_nothing_plays() {
        let (ask, asked) = channel();
        let (tell, told) = channel();
        let mut stage = stage(move || {
            let speakers = speakers(Duration::from_secs(60));
            tell.send(Arc::downgrade(&speakers.lost)).unwrap();
            Ok(speakers)
        });
        stage.idle = Duration::from_millis(60);
        let shared = stage.shared.clone();
        let person = std::thread::spawn(move || {
            for _ in 0..2 {
                shared.playing.store(true, Ordering::SeqCst);
                ask.send(Ask::Play).unwrap();
                let open = told.recv().unwrap();
                std::thread::sleep(Duration::from_millis(200));
                assert!(open.upgrade().is_some(), "they are kept while it plays");
                shared.playing.store(false, Ordering::SeqCst);
                ask.send(Ask::Pause).unwrap();
                std::thread::sleep(Duration::from_millis(400));
                assert!(open.upgrade().is_none());
            }
        });
        stage.run(&asked);
        person.join().unwrap();
    }
}
