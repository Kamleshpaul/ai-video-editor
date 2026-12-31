//! Photos, opened once for as long as they are in use, no larger than they are shown, and a little
//! before they come into view: opening one from a phone takes longer than a frame may last.

use genshorts_core::{Asset, AssetKind, Clip, ClipContent, Fit, Frame, Project, TrackKind, Transform};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

/// A file as it was when it was last written, at a size.
#[derive(Clone, PartialEq)]
struct Key {
    path: PathBuf,
    changed: Option<SystemTime>,
    side: u32,
}

impl Key {
    fn of(path: &Path, side: u32) -> Option<Self> {
        let changed = std::fs::metadata(path).ok()?.modified().ok();
        Some(Self { path: path.into(), changed, side })
    }
}

struct Photo<P> {
    key: Key,
    /// None when it can't be opened, so that not every frame tries again.
    picture: Option<P>,
    bytes: usize,
    /// When it was last used, or found not to open.
    used: Instant,
}

struct Shelf<P> {
    /// The one used last is at the end.
    photos: VecDeque<Photo<P>>,
    /// Being opened right now, by whoever needs them.
    busy: Vec<Key>,
    /// To be opened before anyone needs them.
    soon: VecDeque<Key>,
    /// Whether someone is working through `soon`.
    helped: bool,
}

impl<P: Clone> Shelf<P> {
    /// None when it isn't here, or couldn't be opened longer than `again` ago.
    fn take(&mut self, key: &Key, again: Duration) -> Option<Option<P>> {
        let at = self.photos.iter().position(|p| p.key == *key)?;
        let mut photo = self.photos.remove(at)?;
        if photo.picture.is_some() {
            photo.used = Instant::now();
        } else if photo.used.elapsed() > again {
            return None;
        }
        let picture = photo.picture.clone();
        self.photos.push_back(photo);
        Some(picture)
    }
}

pub(crate) struct Photos<P> {
    shelf: Mutex<Shelf<P>>,
    /// Told whenever one has been opened.
    opened: Condvar,
    /// Opens a file, its longer side at most so many pixels, and says how many bytes that takes.
    open: fn(&Path, u32) -> Option<(P, usize)>,
    /// How many bytes to keep, but for those used within `recent`: the next frame may show them too.
    most: usize,
    recent: Duration,
    /// How long until one that couldn't be opened is tried again. It may be on its way from iCloud.
    again: Duration,
}

/// Lets the others know that nobody is opening this one any more, however that ended.
struct Busy<'a, P>(&'a Photos<P>, &'a Key);

impl<P> Drop for Busy<'_, P> {
    fn drop(&mut self) {
        let mut shelf = self.0.shelf();
        if let Some(at) = shelf.busy.iter().position(|k| k == self.1) {
            shelf.busy.swap_remove(at);
        }
        self.0.opened.notify_all();
    }
}

impl<P> Photos<P> {
    pub const fn new(open: fn(&Path, u32) -> Option<(P, usize)>) -> Self {
        Self {
            shelf: Mutex::new(Shelf { photos: VecDeque::new(), busy: Vec::new(), soon: VecDeque::new(), helped: false }),
            opened: Condvar::new(),
            open,
            most: 192 << 20,
            recent: Duration::from_secs(1),
            again: Duration::from_secs(3),
        }
    }

    fn shelf(&self) -> MutexGuard<'_, Shelf<P>> {
        self.shelf.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl<P: Clone + Send> Photos<P> {
    /// *Blocking* the first time. The photo at `path`, its longer side at most `side` pixels.
    pub fn get(&self, path: &Path, side: u32) -> Option<P> {
        let key = Key::of(path, side)?;
        let mut shelf = self.shelf();
        loop {
            if let Some(there) = shelf.take(&key, self.again) {
                return there;
            }
            if !shelf.busy.contains(&key) {
                break;
            }
            shelf = self.opened.wait(shelf).unwrap_or_else(|e| e.into_inner());
        }
        shelf.soon.retain(|k| *k != key);
        shelf.busy.push(key.clone());
        drop(shelf);
        self.fetch(&key)
    }

    /// Opens one that has been marked as busy.
    fn fetch(&self, key: &Key) -> Option<P> {
        let busy = Busy(self, key);
        let (picture, bytes) = (self.open)(&key.path, key.side).map_or((None, 0), |(p, n)| (Some(p), n));
        let mut shelf = self.shelf();
        shelf.photos.push_back(Photo { key: key.clone(), picture: picture.clone(), bytes, used: Instant::now() });
        let mut held: usize = shelf.photos.iter().map(|p| p.bytes).sum();
        while (held > self.most || shelf.photos.len() > 256) && shelf.photos.front().is_some_and(|p| p.used.elapsed() > self.recent) {
            held -= shelf.photos.pop_front().map_or(0, |p| p.bytes);
        }
        drop(shelf);
        drop(busy);
        picture
    }

    /// Opens what comes into view within two seconds of `frame`, on another thread. For frames
    /// that are drawn one after the other.
    pub fn look_ahead(&'static self, project: &Project, frame: Frame, canvas: (f64, f64)) {
        let end = frame + 2 * i64::from(project.canvas.fps.max(1));
        let tracks = project.tracks.iter().filter(|t| t.kind == TrackKind::Video && !t.hidden);
        let mut soon = Vec::new();
        for clip in tracks.flat_map(|t| &t.clips).filter(|c| c.start > frame && c.start <= end) {
            let ClipContent::Media { asset, fit, .. } = &clip.content else { continue };
            let Some(asset) = project.asset(asset).filter(|a| a.kind == AssetKind::Image) else { continue };
            if crate::drawn::is_drawn(&asset.path) {
                crate::drawn::get_ready(&asset.path, &project.style.font_files);
            } else {
                soon.extend(Key::of(&asset.path, side(project, asset, clip, *fit, canvas)));
            }
        }
        if soon.is_empty() {
            return;
        }
        let mut shelf = self.shelf();
        for key in soon {
            if shelf.take(&key, self.again).is_none() && !shelf.busy.contains(&key) && !shelf.soon.contains(&key) {
                shelf.soon.push_back(key);
            }
        }
        // Whoever jumps about leaves some behind that are no longer about to be seen.
        while shelf.soon.len() > 12 {
            shelf.soon.pop_front();
        }
        if !shelf.soon.is_empty() && !shelf.helped {
            shelf.helped = std::thread::Builder::new().name("genshorts-photos".into()).spawn(|| self.help()).is_ok();
        }
    }

    fn help(&self) {
        loop {
            let mut shelf = self.shelf();
            let Some(key) = shelf.soon.pop_front() else {
                shelf.helped = false;
                return;
            };
            shelf.busy.push(key.clone());
            drop(shelf);
            self.fetch(&key);
        }
    }
}

/// How many pixels long the longer side of `clip`'s photo has to be to look sharp wherever the
/// clip takes it, on a canvas of this size. In steps, so that a slider doesn't open it all the time.
pub(crate) fn side(project: &Project, asset: &Asset, clip: &Clip, fit: Fit, canvas: (f64, f64)) -> u32 {
    let shown = |t: &Transform| crate::look::shown(asset, t, fit, canvas);
    let mut want = shown(&clip.transform);
    if clip.glide > 0 {
        want = want.max(shown(&project.transform_at(clip, clip.start)));
    }
    // Half as large again: with less it comes out soft, and moves and effects bring it closer still.
    let steps = (want * 1.5).max(64.0).log2() * 2.0;
    // At most as many pixels as a photo 8192 long has, about 200 MB. A long screenshot may be
    // longer then, up to what graphics cards take, or there would be too few across.
    let (w, h) = (f64::from(asset.width.max(1)), f64::from(asset.height.max(1)));
    let most = (8192.0 * 6144.0 * w.max(h) / w.min(h)).sqrt().clamp(8192.0, 16384.0);
    2_f64.powf(steps.ceil() / 2.0).ceil().min(most) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    fn file(name: &str, text: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("genshorts-photos-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    /// The text of the file stands for its picture.
    fn read(path: &Path, side: u32) -> Option<(String, usize)> {
        let text = std::fs::read_to_string(path).ok()?;
        (text != "broken").then(|| (format!("{text} at {side}"), text.len()))
    }

    fn reel(paths: &[PathBuf], each: Frame) -> Project {
        let mut p: Project = serde_json::from_value(serde_json::json!({ "name": "t", "canvas": { "width": 1080, "height": 1920, "fps": 30, "background": "#000000" } })).unwrap();
        let mut clips = Vec::new();
        for (i, path) in paths.iter().enumerate() {
            let id = format!("p{i}");
            p.assets.push(serde_json::from_value(serde_json::json!({ "id": id, "path": path, "name": id, "kind": "image", "duration": 0, "width": 3024, "height": 4032, "fps": 0, "has_audio": false })).unwrap());
            clips.push(serde_json::json!({ "id": format!("c{i}"), "start": i as Frame * each, "duration": each, "content": { "type": "media", "asset": id, "fit": "fill" } }));
        }
        p.tracks = vec![serde_json::from_value(serde_json::json!({ "id": "v", "name": "v", "kind": "video", "clips": clips })).unwrap()];
        p
    }

    #[test]
    fn a_photo_is_opened_once_and_again_when_it_changes() {
        static OPENED: AtomicUsize = AtomicUsize::new(0);
        let photos = Photos::new(|path, side| {
            OPENED.fetch_add(1, SeqCst);
            read(path, side)
        });
        let path = file("once.jpg", "sea");
        for _ in 0..30 {
            assert_eq!(photos.get(&path, 512).as_deref(), Some("sea at 512"));
        }
        assert_eq!(OPENED.load(SeqCst), 1);
        assert_eq!(photos.get(&path, 1024).as_deref(), Some("sea at 1024"), "larger when it is shown larger");
        std::fs::write(&path, "hills").unwrap();
        let later = SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options().append(true).open(&path).unwrap().set_modified(later).unwrap();
        assert_eq!(photos.get(&path, 512).as_deref(), Some("hills at 512"));
        assert_eq!(OPENED.load(SeqCst), 3);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(photos.get(&path, 512), None, "a file that is gone isn't shown");
    }

    #[test]
    fn one_that_cannot_be_opened_is_not_tried_on_every_frame() {
        static OPENED: AtomicUsize = AtomicUsize::new(0);
        let photos = Photos::new(|path, side| {
            OPENED.fetch_add(1, SeqCst);
            read(path, side)
        });
        let path = file("broken.jpg", "broken");
        for _ in 0..5 {
            assert_eq!(photos.get(&path, 512), None);
        }
        assert_eq!(OPENED.load(SeqCst), 1);
    }

    #[test]
    fn one_that_could_not_be_opened_is_tried_again_later() {
        let mut photos = Photos::new(read);
        let path = file("cloud.jpg", "broken");
        let written = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(photos.get(&path, 512), None);
        // It has arrived, and says it is as old as ever.
        std::fs::write(&path, "sea").unwrap();
        std::fs::File::options().append(true).open(&path).unwrap().set_modified(written).unwrap();
        assert_eq!(photos.get(&path, 512), None, "not on the next frame");
        photos.again = Duration::ZERO;
        assert_eq!(photos.get(&path, 512).as_deref(), Some("sea at 512"));
    }

    #[test]
    fn the_next_ones_are_opened_ahead_and_only_once() {
        static OPENED: AtomicUsize = AtomicUsize::new(0);
        static PHOTOS: Photos<String> = Photos::new(|path, side| {
            OPENED.fetch_add(1, SeqCst);
            std::thread::sleep(Duration::from_millis(30));
            read(path, side)
        });
        let paths: Vec<PathBuf> = (0..5).map(|i| file(&format!("ahead{i}.jpg"), &format!("photo {i}"))).collect();
        // One second each, so two more come into view within two seconds.
        let project = reel(&paths, 30);
        let side = side(&project, &project.assets[0], &project.tracks[0].clips[0], Fit::Fill, (1080.0, 1920.0));
        for frame in 0..5 {
            PHOTOS.look_ahead(&project, frame, (1080.0, 1920.0));
        }
        // Needed while it is being opened: this waits for it, and doesn't open it as well.
        assert_eq!(PHOTOS.get(&paths[1], side), Some(format!("photo 1 at {side}")));
        assert_eq!(PHOTOS.get(&paths[2], side), Some(format!("photo 2 at {side}")));
        assert_eq!(OPENED.load(SeqCst), 2);
        PHOTOS.look_ahead(&project, 5, (1080.0, 1920.0));
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(OPENED.load(SeqCst), 2, "nothing new comes into view");
    }

    #[test]
    fn the_longest_unused_go_when_there_are_too_many() {
        static OPENED: AtomicUsize = AtomicUsize::new(0);
        let mut photos = Photos::new(|path, side| {
            OPENED.fetch_add(1, SeqCst);
            read(path, side)
        });
        (photos.most, photos.recent) = (12, Duration::ZERO);
        let [a, b, c] = ["aaaaa", "bbbbb", "ccccc"].map(|t| file(&format!("many-{t}.jpg"), t));
        for path in [&a, &b, &a, &c, &a] {
            assert!(photos.get(path, 512).is_some());
        }
        assert_eq!(OPENED.load(SeqCst), 3, "the one in use stays");
        photos.get(&b, 512);
        assert_eq!(OPENED.load(SeqCst), 4, "the other had to go");
        // A frame that shows them all may not open them again and again.
        photos.recent = Duration::from_secs(60);
        for _ in 0..3 {
            for path in [&a, &b, &c] {
                photos.get(path, 512);
            }
        }
        assert!(OPENED.load(SeqCst) <= 6, "{}", OPENED.load(SeqCst));
    }

    #[test]
    fn it_is_as_large_as_it_is_shown() {
        let mut project = reel(&["a.jpg".into(), "b.jpg".into()], 30);
        let of = |p: &Project, i: usize, w: f64, h: f64| f64::from(side(p, &p.assets[i], &p.tracks[0].clips[i], Fit::Fill, (w, h)));
        // 3024x4032 fills 1080x1920 when it is 1920 high.
        let usual = of(&project, 0, 1080.0, 1920.0);
        assert!((1920.0 * 1.5..1920.0 * 2.2).contains(&usual), "{usual}");
        assert!((of(&project, 0, 540.0, 960.0) * 2.0 - usual).abs() <= 2.0, "half of that on half the canvas");
        project.tracks[0].clips[0].transform.scale = 2.0;
        assert!((of(&project, 0, 1080.0, 1920.0) - usual * 2.0).abs() <= 2.0);
        // On its way from the place of the one before it, which is larger.
        project.tracks[0].clips[1].glide = 10;
        assert!((of(&project, 1, 1080.0, 1920.0) - usual * 2.0).abs() <= 2.0);
        // A slider opens it a few times on its way, not at every step.
        let mut sizes: Vec<u32> = (10..=100)
            .map(|k| {
                project.tracks[0].clips[0].transform.scale = k as f32 / 50.0;
                of(&project, 0, 1080.0, 1920.0) as u32
            })
            .collect();
        sizes.dedup();
        assert!(sizes.len() <= 8, "{sizes:?}");
        project.tracks[0].clips[0].transform.scale = 5.0;
        assert!(of(&project, 0, 2160.0, 3840.0) <= 8192.0, "no larger than the memory allows");
        // A long screenshot as wide as the canvas: 1290x20000 has to have about 1080 across.
        project.tracks[0].clips[0].transform.scale = 1.0;
        (project.assets[0].width, project.assets[0].height) = (1290, 20000);
        let long = of(&project, 0, 1080.0, 1920.0);
        assert!(long / 20000.0 * 1290.0 > 1080.0 * 0.95, "{long}");
        assert!(long <= 16384.0, "no longer than graphics cards take");
    }
}
