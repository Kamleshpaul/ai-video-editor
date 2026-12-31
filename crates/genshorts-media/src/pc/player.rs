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
use std::sync::mpsc::{Receiver, Sender, channel};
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

struct Stage {
    shared: Arc<Shared>,
    on_frame: Arc<dyn Fn(PlayerFrame) + Send + Sync>,
    project: Arc<Project>,
    cues: Vec<genshorts_core::CaptionCue>,
    max_side: u32,
    reels: Reels,
    painter: Painter,
    speakers: Option<Speakers>,
    clock: Option<Clock>,
    drawn: Frame,
}

/// Where playing began, and how to tell the time since.
struct Clock {
    from: Frame,
    since: Instant,
    /// Set when the speakers keep the time.
    sound: Option<Feeder>,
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
                (None, false) => asked.recv().ok(),
                (None, true) => asked.try_recv().ok(),
                (Some(_), _) => asked.recv_timeout(Duration::from_millis(2)).ok(),
            };
            if first.is_none() && self.clock.is_none() && !stale {
                return;
            }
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
                    self.start();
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

    fn start(&mut self) {
        let from = self.shared.position.load(Ordering::SeqCst).clamp(0, self.shared.last());
        // Everything on this frame is opened before the clock starts.
        self.show(from);
        let mut sound = None;
        if !segments(&self.project).is_empty() {
            if self.speakers.is_none() {
                match Speakers::open() {
                    Ok(s) => self.speakers = Some(s),
                    Err(why) => {
                        if let Ok(mut e) = self.shared.error.lock() {
                            *e = Some(format!("No sound: {why}"));
                        }
                    }
                }
            }
            if let Some(speakers) = &self.speakers {
                sound = Some(Feeder::start(&self.project, from, speakers));
            }
        }
        self.clock = Some(Clock { from, since: Instant::now(), sound });
    }

    fn advance(&mut self) {
        let Some(clock) = &self.clock else { return };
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

struct Speakers {
    _stream: cpal::Stream,
    rate: u32,
    /// What the speakers play from; replaced at each start.
    from: Arc<Mutex<Option<Arc<Queue>>>>,
}

impl Speakers {
    fn open() -> Result<Self, String> {
        let device = cpal::default_host().default_output_device().ok_or("there are no speakers")?;
        let config = device.default_output_config().map_err(|e| e.to_string())?;
        let from: Arc<Mutex<Option<Arc<Queue>>>> = Arc::default();
        let rate = config.sample_rate();
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => play_to::<f32>(&device, config.into(), from.clone()),
            cpal::SampleFormat::I16 => play_to::<i16>(&device, config.into(), from.clone()),
            cpal::SampleFormat::I32 => play_to::<i32>(&device, config.into(), from.clone()),
            other => return Err(format!("the speakers want {other} samples")),
        }?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self { _stream: stream, rate, from })
    }
}

fn play_to<T: cpal::SizedSample + cpal::FromSample<f32>>(device: &cpal::Device, config: cpal::StreamConfig, from: Arc<Mutex<Option<Arc<Queue>>>>) -> Result<cpal::Stream, String> {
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
            |_| {},
            None,
        )
        .map_err(|e| e.to_string())
}

/// Keeps the speakers' queue full until dropped.
struct Feeder {
    queue: Arc<Queue>,
    rate: u32,
    stop: Arc<AtomicBool>,
    speakers: Arc<Mutex<Option<Arc<Queue>>>>,
}

impl Feeder {
    fn start(project: &Arc<Project>, from: Frame, speakers: &Speakers) -> Self {
        let (queue, stop) = (Arc::new(Queue::default()), Arc::new(AtomicBool::new(false)));
        let rate = speakers.rate;
        let (project, q, stopped) = (project.clone(), queue.clone(), stop.clone());
        let output = speakers.from.clone();
        std::thread::spawn(move || {
            let mut mixer = Mixer::new(&project, rate);
            let mut limiter = Limiter::new(rate);
            let mut at = (project.seconds(from) * f64::from(rate)).round() as i64;
            let mut part = vec![[0.0; 2]; rate as usize / 20];
            let mut heard = false;
            while !stopped.load(Ordering::SeqCst) {
                let waiting = q.samples.lock().map_or(0, |s| s.len());
                if waiting > rate as usize / 4 {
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
        Self { queue, rate, stop, speakers: speakers.from.clone() }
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
