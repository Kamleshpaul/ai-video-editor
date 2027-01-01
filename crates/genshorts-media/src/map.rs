//! Maps that move: the camera flies from place to place over satellite pictures or drawn land,
//! while countries light up, routes are drawn and pins drop. Written as JSON, drawn afresh for
//! each frame.
//!
//! Places are in metres on the flat map most websites use (Web Mercator), x east and y north.
use crate::graphic::{MOST_TEXT, rendered};
use crate::{MediaError, Result, ThumbImage};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::f64::consts::{PI, TAU};
use std::fmt::Write;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// The extension of a map's file.
pub const KIND: &str = "geomap";
/// How far it is round the earth.
const WORLD: f64 = 40_075_016.685_578_49;
/// The satellite pictures have about this many metres to a pixel at best.
const FINEST: f64 = 400.0;
/// The longer side of one of them, in pixels.
const PICTURE: f64 = 2048.0;
const MOST_PICTURES: usize = 9;
/// How much of a picture, on each side, runs into the one under it.
const EDGE: f64 = 0.06;
const MOST_MARKS: usize = 80;

type P2 = [f64; 2];
/// West, south, east and north.
type Area = [f64; 4];

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    #[serde(default = "upright")]
    size: [f64; 2],
    #[serde(default)]
    style: Look,
    #[serde(default)]
    borders: Borders,
    /// Lines between countries; drawn maps have them unless they are turned off.
    country_lines: Option<bool>,
    font: Option<String>,
    views: Vec<View>,
    #[serde(default)]
    marks: Vec<Mark>,
    #[serde(default)]
    pictures: Vec<Picture>,
}

fn upright() -> [f64; 2] {
    [1080.0, 1920.0]
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Look {
    #[default]
    Satellite,
    Dark,
    Light,
    Paper,
}

/// Whose borders are drawn where countries don't agree on them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Borders {
    #[default]
    Usual,
    India,
}

/// A name, a point as latitude and longitude, or several of these together.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum Place {
    Point([f64; 2]),
    Name(String),
    Many(Vec<Place>),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct View {
    place: Place,
    /// How many kilometres go across the picture.
    km: Option<f64>,
    #[serde(default)]
    start: f64,
    seconds: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum What {
    Country,
    Dim,
    Route,
    Pin,
    Dot,
    Label,
    Ring,
    Cross,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Ride {
    #[default]
    None,
    Plane,
    Ship,
    Car,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mark {
    mark: What,
    place: Option<Place>,
    #[serde(default)]
    places: Vec<Place>,
    text: Option<String>,
    color: Option<String>,
    #[serde(default)]
    start: f64,
    seconds: Option<f64>,
    until: Option<f64>,
    #[serde(default = "one")]
    size: f64,
    /// How far a route bends: 0 is straight.
    curve: Option<f64>,
    #[serde(default)]
    solid: bool,
    #[serde(default)]
    ride: Ride,
}

fn one() -> f64 {
    1.0
}

/// A satellite picture of `area`, in a file beside the map.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Picture {
    pub file: String,
    pub area: Area,
}

/// A satellite picture a map can't do without.
#[derive(Clone, Debug, PartialEq)]
pub struct Wanted {
    pub area: Area,
    pub width: u32,
    pub height: u32,
}

fn fail<T>(why: impl Into<String>) -> Result<T> {
    Err(MediaError::Message(why.into()))
}

fn flat([lat, lon]: [f64; 2]) -> P2 {
    let lat = lat.clamp(-85.0, 85.0).to_radians();
    [lon / 360.0 * WORLD, (PI / 4.0 + lat / 2.0).tan().ln() / TAU * WORLD]
}

/// How much longer than on the ground things are at this height on the map.
fn stretch(y: f64) -> f64 {
    (y / WORLD * TAU).cosh()
}

// The countries and cities, which are part of the program.

struct Country {
    name: &'static str,
    others: &'static str,
    /// 0 is for everyone, 1 the usual borders, 2 India's.
    whose: u8,
    rings: Vec<(Vec<P2>, Area)>,
    main: Area,
    middle: P2,
}

struct City {
    names: &'static str,
    country: &'static str,
    at: P2,
}

fn around<'a>(points: impl IntoIterator<Item = &'a P2>) -> Area {
    points.into_iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, p| [a[0].min(p[0]), a[1].min(p[1]), a[2].max(p[0]), a[3].max(p[1])])
}

fn joined(a: Area, b: Area) -> Area {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

fn meets(a: Area, b: Area) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// How large a ring is, and its middle.
fn measure(ring: &[P2]) -> (f64, P2) {
    let (mut area, mut mid) = (0.0, [0.0; 2]);
    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        let k = a[0] * b[1] - b[0] * a[1];
        area += k;
        mid = [mid[0] + (a[0] + b[0]) * k, mid[1] + (a[1] + b[1]) * k];
    }
    if area.abs() < 1.0 {
        return (0.0, ring.first().copied().unwrap_or_default());
    }
    let mid = [mid[0] / (3.0 * area), mid[1] / (3.0 * area)];
    (area.abs() / 2.0 / stretch(mid[1]).powi(2), mid)
}

fn countries() -> &'static [Country] {
    static ALL: OnceLock<Vec<Country>> = OnceLock::new();
    ALL.get_or_init(|| read_countries(include_bytes!("../data/countries.bin")).unwrap_or_default())
}

fn read_countries(mut data: &'static [u8]) -> Option<Vec<Country>> {
    fn take<'a>(data: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (a, b) = data.split_at_checked(n)?;
        *data = b;
        Some(a)
    }
    fn two(data: &mut &[u8]) -> Option<u16> {
        take(data, 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    let mut all = Vec::new();
    while !data.is_empty() {
        let mut text = || {
            let long = usize::from(*take(&mut data, 1)?.first()?);
            std::str::from_utf8(take(&mut data, long)?).ok()
        };
        let (name, others) = (text()?, text()?);
        let whose = *take(&mut data, 1)?.first()?;
        let mut rings = Vec::new();
        for _ in 0..two(&mut data)? {
            let mut ring = Vec::new();
            for _ in 0..two(&mut data)? {
                let (x, y) = (f64::from(two(&mut data)?) / 65535.0, f64::from(two(&mut data)?) / 65535.0);
                ring.push(flat([y * 180.0 - 90.0, x * 360.0 - 180.0]));
            }
            let area = around(&ring);
            rings.push((ring, area));
        }
        let sizes: Vec<(f64, P2)> = rings.iter().map(|r| measure(&r.0)).collect();
        let largest = sizes.iter().map(|s| s.0).fold(0.0, f64::max);
        // Islands and lands far off don't make a country look larger than people think of it.
        let main = rings.iter().zip(&sizes).filter(|(_, s)| s.0 >= largest * 0.25).map(|(r, _)| r.1).reduce(joined)?;
        let middle = sizes.iter().find(|s| s.0 == largest)?.1;
        all.push(Country { name, others, whose, rings, main, middle });
    }
    Some(all)
}

fn cities() -> &'static [City] {
    static ALL: OnceLock<Vec<City>> = OnceLock::new();
    ALL.get_or_init(|| {
        include_str!("../data/cities.txt")
            .lines()
            .filter_map(|l| {
                let mut parts = l.split('\t');
                let (names, country) = (parts.next()?, parts.next()?);
                Some(City { names, country, at: flat([parts.next()?.parse().ok()?, parts.next()?.parse().ok()?]) })
            })
            .collect()
    })
}

/// Small letters without marks, so that "Sao Paulo" and "são paulo" are the same.
fn plain(text: &str) -> String {
    text.trim()
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à'..='å' | 'ā' | 'ă' => 'a',
            'ç' | 'č' | 'ć' => 'c',
            'è'..='ë' | 'ē' | 'ė' => 'e',
            'ì'..='ï' | 'ī' | 'ı' => 'i',
            'ñ' | 'ń' => 'n',
            'ò'..='ö' | 'ø' | 'ō' => 'o',
            'ù'..='ü' | 'ū' => 'u',
            'š' | 'ş' | 'ś' => 's',
            'ž' | 'ż' => 'z',
            c => c,
        })
        .collect()
}

impl Country {
    fn is(&self, name: &str) -> bool {
        std::iter::once(self.name).chain(self.others.split('|')).any(|n| plain(n) == name)
    }

    fn drawn_by(&self, borders: Borders) -> bool {
        self.whose == 0 || (self.whose == 2) == (borders == Borders::India)
    }
}

fn country(name: &str, borders: Borders) -> Option<&'static Country> {
    let name = match plain(name).trim_start_matches("the ") {
        "usa" | "us" | "america" | "united states" => "united states of america".to_string(),
        "uk" | "britain" | "great britain" | "england" => "united kingdom".into(),
        "uae" => "united arab emirates".into(),
        "turkey" => "tur".into(),
        other => other.to_string(),
    };
    countries().iter().filter(|c| c.drawn_by(borders)).find(|c| c.is(&name))
}

/// Cities are in order of how many people live there, so the first is the one that is meant.
fn city(name: &str) -> Option<&'static City> {
    let (name, land) = match name.split_once(',') {
        Some((n, l)) => (plain(n), Some(plain(l))),
        None => (plain(name), None),
    };
    let name = match name.as_str() {
        "bangalore" => "bengaluru",
        "bombay" => "mumbai",
        "calcutta" => "kolkata",
        "madras" => "chennai",
        "new delhi" => "delhi",
        "benares" | "banaras" => "varanasi",
        n => n,
    };
    cities().iter().find(|c| {
        c.names.split('|').any(|n| plain(n) == name) && land.as_ref().is_none_or(|l| plain(c.country) == *l || country(l, Borders::Usual).is_some_and(|k| k.name == c.country))
    })
}

impl Place {
    /// What of the map it takes up, and where a mark on it goes.
    fn find(&self, borders: Borders) -> Result<(Area, P2)> {
        match self {
            Self::Point(p) => {
                if !p[0].is_finite() || !p[1].is_finite() || p[0].abs() > 90.0 || p[1].abs() > 180.0 {
                    return fail(format!("{p:?} isn't a place: write [latitude, longitude], such as [28.6, 77.2]."));
                }
                let at = flat(*p);
                Ok(([at[0], at[1], at[0], at[1]], at))
            }
            Self::Name(name) if plain(name) == "world" => {
                let (a, b) = (flat([-56.0, -170.0]), flat([76.0, 180.0]));
                Ok(([a[0], a[1], b[0], b[1]], [0.0; 2]))
            }
            Self::Name(name) => {
                if let Some(c) = country(name, borders) {
                    return Ok((c.main, c.middle));
                }
                let Some(c) = city(name) else {
                    return fail(format!("The map doesn't know {name:?}. Countries and large cities go by name; give anything else as [latitude, longitude]."));
                };
                Ok(([c.at[0], c.at[1], c.at[0], c.at[1]], c.at))
            }
            Self::Many(all) => {
                let mut area: Option<Area> = None;
                for p in all {
                    let (own, _) = p.find(borders)?;
                    area = Some(area.map_or(own, |a| joined(a, own)));
                }
                let Some(a) = area else { return fail("A list of places can't be empty.") };
                Ok((a, [(a[0] + a[2]) / 2.0, (a[1] + a[3]) / 2.0]))
            }
        }
    }

    fn lands(&self, borders: Borders, out: &mut Vec<&'static Country>) -> Result<()> {
        match self {
            Self::Name(n) => match country(n, borders) {
                Some(c) => out.push(c),
                None => return fail(format!("The map doesn't know a country called {n:?}.")),
            },
            Self::Many(all) => all.iter().try_for_each(|p| p.lands(borders, out))?,
            Self::Point(_) => return fail("A country goes by its name."),
        }
        Ok(())
    }
}

/// What the camera sees: the middle, and how wide it is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Eye {
    at: P2,
    wide: f64,
}

impl Eye {
    fn area(&self, shape: f64) -> Area {
        let (w, h) = (self.wide / 2.0, self.wide / shape / 2.0);
        [self.at[0] - w, self.at[1] - h, self.at[0] + w, self.at[1] + h]
    }

    /// Kept on the map.
    fn held(mut self, shape: f64) -> Self {
        self.wide = self.wide.clamp(120_000.0, WORLD.min(WORLD * 0.82 * shape));
        for (v, half) in self.at.iter_mut().zip([self.wide / 2.0, self.wide / shape / 2.0]) {
            let most = (WORLD / 2.0 - half).max(0.0);
            *v = v.clamp(-most, most);
        }
        self
    }

    /// On the way to another view. `k` is how far: 0 is still here.
    fn toward(&self, to: &Self, k: f64, shape: f64) -> Self {
        if k <= 0.0 {
            return *self;
        }
        if k >= 1.0 {
            return *to;
        }
        let far = (to.at[0] - self.at[0]).hypot((to.at[1] - self.at[1]) * shape);
        let widest = self.wide.max(to.wide);
        let mut wide = self.wide * (to.wide / self.wide).powf(k);
        let mut along = k;
        if far > widest * 0.9 {
            // Too far to see both: up, over and down again.
            wide *= 1.0 + (far * 1.25 / widest - 1.0).max(0.2) * (k * PI).sin().powi(2);
        } else if (to.wide / self.wide).ln().abs() > 0.05 {
            // One point of the map stays where it is, as when zooming by hand.
            along = (wide - self.wide) / (to.wide - self.wide);
        }
        Self { at: std::array::from_fn(|i| self.at[i] + (to.at[i] - self.at[i]) * along), wide }.held(shape)
    }
}

struct Leg {
    to: Eye,
    start: f64,
    lasts: f64,
}

/// A mark with its places found.
struct Put {
    what: What,
    lands: Vec<&'static Country>,
    points: Vec<P2>,
    text: String,
    colour: String,
    start: f64,
    lasts: f64,
    until: Option<f64>,
    size: f64,
    curve: f64,
    solid: bool,
    ride: Ride,
}

/// A satellite picture in ever smaller sizes.
struct Ground {
    sizes: Vec<(usize, usize, Vec<[u8; 3]>)>,
}

pub(crate) struct Map {
    size: (f64, f64),
    look: Look,
    borders: Borders,
    lines: bool,
    font: String,
    first: Eye,
    legs: Vec<Leg>,
    marks: Vec<Put>,
    /// From the one that shows most to the finest.
    pictures: Vec<(PathBuf, Area)>,
    fonts: Vec<PathBuf>,
    pub settled: f64,
    open: Mutex<VecDeque<(usize, Arc<Ground>)>>,
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn springy(t: f64) -> f64 {
    let u = t.clamp(0.0, 1.0) - 1.0;
    1.0 + 2.4 * u.powi(3) + 1.4 * u.powi(2)
}

fn safe(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;")
}

fn seconds(what: &str, v: f64) -> Result<f64> {
    if (0.0..=3600.0).contains(&v) { Ok(v) } else { fail(format!("{what} must be between 0 and 3600 seconds.")) }
}

/// Which satellite pictures the map in `json` needs, or what is wrong with it. None for a map
/// that is drawn.
pub fn wanted(json: &str) -> Result<Vec<Wanted>> {
    let map = Map::read(json, Path::new(""), &[])?;
    Ok(if map.look == Look::Satellite { map.wanted() } else { Vec::new() })
}

impl Map {
    /// `folder` is where its pictures are.
    pub fn read(text: &str, folder: &Path, fonts: &[PathBuf]) -> Result<Self> {
        if text.len() > MOST_TEXT {
            return fail("That map is too long.");
        }
        let w: Written = match serde_json::from_str(text) {
            Ok(w) => w,
            Err(e) => return fail(format!("That map can't be read: {e}")),
        };
        if w.size.iter().any(|s| !(16.0..=3840.0).contains(s)) {
            return fail("The map's size must be between 16 and 3840 pixels.");
        }
        if w.marks.len() > MOST_MARKS || w.views.len() > 40 {
            return fail(format!("That is too much for one map: at most {MOST_MARKS} marks and 40 views."));
        }
        let shape = w.size[0] / w.size[1];
        let mut eyes = Vec::new();
        for v in &w.views {
            let (area, mid) = v.place.find(w.borders)?;
            let tight = (area[2] - area[0]).max((area[3] - area[1]) * shape);
            let middle = if tight > 0.0 { [(area[0] + area[2]) / 2.0, (area[1] + area[3]) / 2.0] } else { mid };
            let wide = match v.km {
                Some(km) if (1.0..=41_000.0).contains(&km) => km * 1000.0 * stretch(middle[1]),
                Some(_) => return fail("km is how many kilometres go across the picture, 1 to 41000."),
                // A point by itself is seen with the land around it.
                None => (tight * 1.3).max(500_000.0 * stretch(middle[1])),
            };
            let eye = Eye { at: middle, wide }.held(shape);
            eyes.push((eye, seconds("start", v.start)?, seconds("seconds", v.seconds.unwrap_or(2.0))?));
        }
        let Some(((first, ..), rest)) = eyes.split_first() else { return fail("A map needs at least one view: where it looks.") };
        let legs: Vec<Leg> = rest.iter().map(|(to, start, lasts)| Leg { to: *to, start: *start, lasts: lasts.max(0.01) }).collect();
        let marks = w.marks.iter().map(|m| Put::read(m, w.borders)).collect::<Result<Vec<_>>>()?;
        let mut pictures = Vec::new();
        for p in &w.pictures {
            // Only what lies beside the map: it can't reach for other files.
            let Some(name) = Path::new(&p.file).file_name().filter(|n| *n == p.file.as_str()) else { return fail(format!("{:?} is not the name of a picture beside the map.", p.file)) };
            if p.area.iter().any(|v| !v.is_finite()) || p.area[0] >= p.area[2] || p.area[1] >= p.area[3] {
                return fail(format!("{:?} has no area.", p.file));
            }
            pictures.push((folder.join(name), p.area));
        }
        pictures.sort_by(|a, b| (b.1[2] - b.1[0]).total_cmp(&(a.1[2] - a.1[0])));
        let settled = legs.iter().map(|l| l.start + l.lasts).chain(marks.iter().map(|m| m.until.map_or(m.start + m.lasts, |u| u + FADE))).fold(0.0, f64::max);
        Ok(Self {
            size: (w.size[0], w.size[1]),
            look: w.style,
            borders: w.borders,
            lines: w.country_lines.unwrap_or(w.style != Look::Satellite),
            font: w.font.unwrap_or_default(),
            first: *first,
            legs,
            marks,
            pictures,
            fonts: fonts.to_vec(),
            settled,
            open: Mutex::default(),
        })
    }

    pub fn size(&self) -> (f64, f64) {
        self.size
    }

    fn shape(&self) -> f64 {
        self.size.0 / self.size.1
    }

    fn eye(&self, t: f64) -> Eye {
        self.legs.iter().fold(self.first, |eye, l| eye.toward(&l.to, smooth((t - l.start) / l.lasts), self.shape()))
    }

    /// The same number again only when nothing looks different.
    pub fn looks(&self, t: f64) -> u64 {
        let mut hash = DefaultHasher::new();
        let eye = self.eye(t);
        [eye.at[0], eye.at[1], eye.wide].map(f64::to_bits).hash(&mut hash);
        self.over(t).hash(&mut hash);
        hash.finish()
    }

    fn wanted(&self) -> Vec<Wanted> {
        let shape = self.shape();
        let mut seen = vec![self.first];
        for l in &self.legs {
            seen.extend((1..=24).map(|i| self.eye(l.start + l.lasts * f64::from(i) / 24.0)));
        }
        seen.sort_by(|a, b| b.wide.total_cmp(&a.wide));
        let mut out: Vec<Wanted> = Vec::new();
        // Pixels for each metre of a picture, and of what is seen.
        let (longest, half) = (self.size.0.max(self.size.1), WORLD / 2.0);
        for eye in &seen {
            let a = eye.area(shape);
            let need = (self.size.0 / eye.wide).min(1.0 / FINEST) * 0.5;
            let has = |w: &Wanted| f64::from(w.width) / (w.area[2] - w.area[0]) >= need && w.area[0] <= a[0] + 1.0 && w.area[1] <= a[1] + 1.0 && w.area[2] >= a[2] - 1.0 && w.area[3] >= a[3] - 1.0;
            if out.iter().any(has) || out.len() >= MOST_PICTURES {
                continue;
            }
            // A little more than is seen, for what comes next.
            let more = (PICTURE / longest / 1.15).clamp(1.0, 1.5);
            let b = Eye { at: eye.at, wide: eye.wide * more }.area(shape).map(|v| v.clamp(-half, half));
            let (w, h) = (b[2] - b[0], b[3] - b[1]);
            let k = (PICTURE / w.max(h)).min(1.0 / FINEST);
            out.push(Wanted { area: b, width: (w * k).round().max(64.0) as u32, height: (h * k).round().max(64.0) as u32 });
        }
        out
    }

    /// *Blocking.* Its longer side `side` pixels.
    pub fn draw(&self, t: f64, side: u32) -> Result<ThumbImage> {
        let k = f64::from(side.clamp(16, 3840)) / self.size.0.max(self.size.1);
        let over = rendered(&self.over(t), side, &self.fonts)?;
        let (w, h) = (over.width() as usize, over.height() as usize);
        let mut rgba = over.take();
        if self.look == Look::Satellite {
            let mut ground = vec![[6_u8, 20, 48]; w * h];
            self.ground(&self.eye(t), self.size.0 * k, (w, h), &mut ground);
            for (px, g) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(&ground) {
                // What lies over it is already darkened where it is see-through.
                let rest = 255 - u16::from(px[3]);
                for i in 0..3 {
                    px[i] = (u16::from(px[i]) + (u16::from(g[i]) * rest + 127) / 255).min(255) as u8;
                }
                px[3] = 255;
            }
        }
        Ok(ThumbImage { width: w as u32, height: h as u32, rgba })
    }

    /// Puts the satellite pictures that are fine enough under each other.
    fn ground(&self, eye: &Eye, across: f64, (w, h): (usize, usize), out: &mut [[u8; 3]]) {
        let seen = eye.area(self.shape());
        let per = eye.wide / across;
        for (i, (path, area)) in self.pictures.iter().enumerate() {
            if !meets(*area, seen) {
                continue;
            }
            // A later one is finer. One that has all of it and pixels enough makes this one needless.
            let covered = |a: &Area| {
                // Its soft edges need something under them.
                let (x, y) = ((a[2] - a[0]) * EDGE, (a[3] - a[1]) * EDGE);
                a[0] + x <= seen[0] && a[1] + y <= seen[1] && a[2] - x >= seen[2] && a[3] - y >= seen[3]
            };
            if self.pictures[i + 1..].iter().any(|(_, a)| covered(a)) {
                continue;
            }
            let Some(picture) = self.picture(i, path) else { continue };
            picture.put(*area, seen, per, (w, h), i > 0, out);
        }
    }

    fn picture(&self, i: usize, path: &Path) -> Option<Arc<Ground>> {
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = open.iter().position(|o| o.0 == i) {
            let found = open.remove(n)?;
            let picture = found.1.clone();
            open.push_back(found);
            return Some(picture);
        }
        let made = Arc::new(Ground::new(&crate::load_image(path, PICTURE as u32).ok()?));
        open.push_back((i, made.clone()));
        // They are large; those of a view or two are enough.
        while open.len() > 4 {
            open.pop_front();
        }
        Some(made)
    }

    /// Everything but the satellite pictures, as an SVG.
    fn over(&self, t: f64) -> String {
        let (w, h) = self.size;
        let eye = self.eye(t);
        let on = Screen { eye, k: w / eye.wide, half: [w / 2.0, h / 2.0], unit: w.min(h) / 1080.0, seen: eye.area(self.shape()) };
        let mut out = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}">"#);
        let (sea, land, line) = match self.look {
            Look::Satellite => ("", "none", "#FFFFFF"),
            Look::Dark => ("#0B1220", "#22304A", "#4A5D80"),
            Look::Light => ("#BFDDF2", "#F4F1E8", "#B9B4A4"),
            Look::Paper => ("#A9C4C0", "#EAD9B0", "#9C7F52"),
        };
        if !sea.is_empty() {
            let _ = write!(out, r#"<rect width="{w}" height="{h}" fill="{sea}"/>"#);
        }
        if self.lines || land != "none" {
            let mut path = String::new();
            countries().iter().filter(|c| c.drawn_by(self.borders)).for_each(|c| on.outline(c, &mut path));
            let (wide, seen) = if self.look == Look::Satellite { (1.6, 0.5) } else { (1.8, 1.0) };
            let wide = if self.lines { wide * on.unit } else { 0.0 };
            let _ = write!(out, r#"<path d="{path}" fill="{land}" fill-rule="evenodd" stroke="{line}" stroke-width="{wide:.2}" stroke-opacity="{seen}" stroke-linejoin="round"/>"#);
        }
        // Names and pins over lines, and those over lands.
        let layer = |w: What| match w {
            What::Dim => 0,
            What::Country => 1,
            What::Route => 2,
            What::Ring | What::Dot | What::Cross => 3,
            What::Pin | What::Label => 4,
        };
        for wanted in 0..5 {
            for m in self.marks.iter().filter(|m| layer(m.what) == wanted) {
                m.draw(t, &on, &self.font, &mut out);
            }
        }
        out + "</svg>"
    }
}

/// From the map to the picture.
struct Screen {
    eye: Eye,
    k: f64,
    half: P2,
    /// How much larger than usual everything is.
    unit: f64,
    seen: Area,
}

impl Screen {
    fn at(&self, p: P2) -> P2 {
        [self.half[0] + (p[0] - self.eye.at[0]) * self.k, self.half[1] - (p[1] - self.eye.at[1]) * self.k]
    }

    /// Adds what can be seen of a country to a path, with no more corners than make a difference.
    fn outline(&self, c: &Country, out: &mut String) {
        for (ring, area) in &c.rings {
            if !meets(*area, self.seen) || ((area[2] - area[0]).max(area[3] - area[1])) * self.k < 1.5 * self.unit {
                continue;
            }
            let (mut last, mut letter) = ([f64::MAX; 2], 'M');
            for p in ring {
                let p = self.at(*p);
                if (p[0] - last[0]).abs().max((p[1] - last[1]).abs()) < 0.9 * self.unit {
                    continue;
                }
                let _ = write!(out, "{letter}{:.1} {:.1}", p[0], p[1]);
                (last, letter) = (p, 'L');
            }
            if letter == 'L' {
                out.push('Z');
            }
        }
    }
}

/// How long a mark takes to go.
const FADE: f64 = 0.35;

impl Put {
    fn read(m: &Mark, borders: Borders) -> Result<Self> {
        let all: Vec<&Place> = m.place.iter().chain(&m.places).collect();
        if all.is_empty() {
            return fail(format!("A mark ({:?}) needs its \"place\", or \"places\".", m.mark));
        }
        let (mut lands, mut points) = (Vec::new(), Vec::new());
        if matches!(m.mark, What::Country | What::Dim) {
            all.iter().try_for_each(|p| p.lands(borders, &mut lands))?;
        } else {
            for p in &all {
                points.push(p.find(borders)?.1);
            }
        }
        if m.mark == What::Route && points.len() < 2 {
            return fail("A route needs two \"places\" or more.");
        }
        let usual = match m.mark {
            What::Country => "#3DFF7C",
            What::Dim => "#000000",
            What::Route => "#FFE14A",
            What::Pin | What::Cross | What::Ring => "#FF3B3B",
            What::Dot | What::Label => "#FFFFFF",
        };
        let colour = m.color.as_deref().unwrap_or(usual);
        if genshorts_core::Rgba::parse(colour).is_none() {
            return fail(format!("{colour:?} is not a colour; write it like \"#FFD60A\"."));
        }
        if !(0.1..=10.0).contains(&m.size) || m.curve.is_some_and(|c| !(-2.0..=2.0).contains(&c)) {
            return fail("size must be between 0.1 and 10, and curve between -2 and 2.");
        }
        let text = match (&m.text, m.mark, all.first()) {
            (Some(t), ..) => t.clone(),
            (None, What::Label, Some(Place::Name(n))) => n.clone(),
            (None, What::Label, _) => return fail("A label needs its \"text\"."),
            _ => String::new(),
        };
        let usual = if m.mark == What::Route { 1.5 } else { 0.5 };
        Ok(Self {
            what: m.mark,
            lands,
            points,
            text,
            colour: safe(colour),
            start: seconds("start", m.start)?,
            lasts: seconds("seconds", m.seconds.unwrap_or(usual))?.max(0.01),
            until: m.until.map(|u| seconds("until", u)).transpose()?,
            size: m.size,
            curve: m.curve.unwrap_or(0.22),
            solid: m.solid,
            ride: m.ride,
        })
    }

    fn draw(&self, t: f64, on: &Screen, font: &str, out: &mut String) {
        let k = (t - self.start) / self.lasts;
        let gone = self.until.map_or(1.0, |u| 1.0 - smooth((t - u) / FADE));
        // At the very start of the map it is there already when it takes no time to come.
        if k < 0.0 || gone <= 0.0 || (k == 0.0 && self.start > 0.0) {
            return;
        }
        let u = on.unit * self.size;
        let (c, pop) = (&self.colour, springy(k).max(0.001));
        let _ = write!(out, r#"<g opacity="{:.3}">"#, gone * smooth(k * 4.0).max(if matches!(self.what, What::Route) { 1.0 } else { 0.0 }));
        match self.what {
            What::Country => {
                let mut path = String::new();
                self.lands.iter().for_each(|l| on.outline(l, &mut path));
                let seen = smooth(k);
                // Lines laid over each other, ever thinner, make it glow.
                let glow = 0.8 + 0.2 * ((t - self.start) * 2.6).sin();
                for (wide, a) in [(34.0, 0.07), (24.0, 0.10), (15.0, 0.16), (9.0, 0.26)] {
                    let _ = write!(out, r#"<path d="{path}" fill="none" stroke="{c}" stroke-width="{:.1}" stroke-opacity="{:.3}" stroke-linejoin="round"/>"#, wide * u, a * seen * glow);
                }
                let _ = write!(out, r#"<path d="{path}" fill="{c}" fill-opacity="{:.3}" fill-rule="evenodd" stroke="{c}" stroke-width="{:.1}" stroke-opacity="{seen:.3}" stroke-linejoin="round"/>"#, 0.3 * seen, 4.5 * u);
            }
            What::Dim => {
                let mut path = format!("M-9 -9H{}V{}H-9Z", on.half[0] * 2.0 + 9.0, on.half[1] * 2.0 + 9.0);
                self.lands.iter().for_each(|l| on.outline(l, &mut path));
                let _ = write!(out, r#"<path d="{path}" fill="{c}" fill-opacity="{:.3}" fill-rule="evenodd"/>"#, 0.58 * smooth(k));
            }
            What::Route => self.route(smooth(k), on, u, out),
            What::Ring => {
                for p in &self.points {
                    let [x, y] = on.at(*p);
                    for late in [0.0, 0.5] {
                        let r = ((t - self.start) / 1.6 + late).fract();
                        let _ = write!(out, r#"<circle cx="{x:.1}" cy="{y:.1}" r="{:.1}" fill="none" stroke="{c}" stroke-width="{:.1}" stroke-opacity="{:.3}"/>"#, (20.0 + 90.0 * r) * u, 7.0 * u, (1.0 - r) * smooth(k));
                    }
                }
            }
            What::Dot => self.each(on, pop * u, out, &format!(r##"<circle r="17" fill="{c}" stroke="#101014" stroke-width="5"/>"##)),
            What::Cross => self.each(on, pop * u, out, &format!(r##"<path d="M-34 -34L34 34M34 -34L-34 34" stroke="#FFFFFF" stroke-width="28" stroke-linecap="round"/><path d="M-34 -34L34 34M34 -34L-34 34" stroke="{c}" stroke-width="17" stroke-linecap="round"/>"##)),
            What::Pin => {
                let fall = (1.0 - smooth(k * 1.4)) * -160.0;
                self.each(on, u, out, &format!(
                    r##"<ellipse rx="{:.1}" ry="7" fill="#000000" fill-opacity="0.35"/><g transform="translate(0 {fall:.1}) scale({:.3})"><path d="M0 0C-9 -26 -38 -44 -38 -76A38 38 0 0 1 38 -76C38 -44 9 -26 0 0Z" fill="{c}" stroke="#FFFFFF" stroke-width="6"/><circle cy="-76" r="14" fill="#FFFFFF"/></g>"##,
                    20.0 * smooth(k), 0.7 + 0.3 * pop
                ));
            }
            What::Label => {}
        }
        if !self.text.is_empty() {
            let high = match self.what {
                What::Pin => -138.0,
                What::Dot | What::Ring | What::Cross => -58.0,
                _ => 16.0,
            };
            let places: Vec<P2> = if self.points.is_empty() { self.lands.first().map(|l| l.middle).into_iter().collect() } else { self.points.iter().take(1).copied().collect() };
            let ink = if self.what == What::Label { c } else { "#FFFFFF" };
            let family = if font.is_empty() { "Avenir Next, Segoe UI, Helvetica Neue, sans-serif" } else { font };
            let lines: Vec<&str> = self.text.split('\n').collect();
            for p in places {
                let [x, y] = on.at(p);
                let _ = write!(out, r#"<g transform="translate({x:.1} {y:.1}) scale({:.4})" font-family="{}" font-weight="800" font-size="52" text-anchor="middle">"#, u * (0.6 + 0.4 * pop), safe(family));
                for (i, line) in lines.iter().enumerate() {
                    let up = high - if high < 0.0 { (lines.len() - 1 - i) as f64 * 56.0 } else { ((lines.len() - 1) as f64 / 2.0 - i as f64) * 56.0 };
                    for around in [r##"fill="none" stroke="#0A0C12" stroke-width="13" stroke-linejoin="round""##.to_string(), format!(r#"fill="{ink}""#)] {
                        let _ = write!(out, r#"<text y="{up:.0}" {around}>{}</text>"#, safe(line));
                    }
                }
                out.push_str("</g>");
            }
        }
        out.push_str("</g>");
    }

    fn each(&self, on: &Screen, k: f64, out: &mut String, what: &str) {
        for p in &self.points {
            let [x, y] = on.at(*p);
            let _ = write!(out, r#"<g transform="translate({x:.1} {y:.1}) scale({k:.4})">{what}</g>"#);
        }
    }

    fn route(&self, k: f64, on: &Screen, u: f64, out: &mut String) {
        const STEPS: usize = 48;
        let mut line: Vec<P2> = Vec::new();
        for two in self.points.windows(2) {
            let (a, b) = (two[0], two[1]);
            // Bent to the side that is up.
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let side = if dx >= 0.0 { 1.0 } else { -1.0 };
            let bend = [(a[0] + b[0]) / 2.0 - dy * self.curve * side, (a[1] + b[1]) / 2.0 + dx * self.curve * side];
            for i in usize::from(!line.is_empty())..=STEPS {
                let t = i as f64 / STEPS as f64;
                line.push(on.at(std::array::from_fn(|n| a[n] * (1.0 - t).powi(2) + bend[n] * 2.0 * t * (1.0 - t) + b[n] * t * t)));
            }
        }
        let far = |a: P2, b: P2| (b[0] - a[0]).hypot(b[1] - a[1]);
        let long: f64 = line.windows(2).map(|s| far(s[0], s[1])).sum();
        let (mut left, mut head, mut way) = (long * k, line[0], [1.0, 0.0]);
        let mut path = format!("M{:.1} {:.1}", head[0], head[1]);
        for s in line.windows(2) {
            let d = far(s[0], s[1]);
            if d > 1e-6 {
                way = [(s[1][0] - s[0][0]) / d, (s[1][1] - s[0][1]) / d];
            }
            let part = (left / d.max(1e-6)).min(1.0);
            head = [s[0][0] + (s[1][0] - s[0][0]) * part, s[0][1] + (s[1][1] - s[0][1]) * part];
            let _ = write!(&mut path, "L{:.1} {:.1}", head[0], head[1]);
            left -= d;
            if left <= 0.0 {
                break;
            }
        }
        if k > 0.0 {
            let dashes = if self.solid { String::new() } else { format!(r#" stroke-dasharray="{:.1} {:.1}""#, 26.0 * u, 20.0 * u) };
            for (ink, wide) in [("#14110A", 17.0), (self.colour.as_str(), 10.0)] {
                let seen = if wide > 12.0 { 0.55 } else { 1.0 };
                let _ = write!(out, r#"<path d="{path}" fill="none" stroke="{ink}" stroke-opacity="{seen}" stroke-width="{:.1}"{dashes}/>"#, wide * u);
            }
        }
        let shape = match self.ride {
            Ride::None => return,
            Ride::Plane => "M44 0C38 -7 22 -8 12 -8L-10 -38H-20L-9 -8L-28 -7L-37 -19H-44L-38 0L-44 19H-37L-28 7L-9 8L-20 38H-10L12 8C22 8 38 7 44 0Z",
            Ride::Ship => "M-44 6H44L32 26H-30ZM-24 2V-14H18V2ZM-8 -18V-34H6V-18Z",
            Ride::Car => "M-42 12V-4L-26 -8L-14 -24H14L28 -8L42 -3V12ZM-32 12A10 10 0 0 0 -12 12ZM12 12A10 10 0 0 0 32 12Z",
        };
        // Planes point where they fly; ships and cars stay upright, and face that way.
        let turned = if self.ride == Ride::Plane { format!("rotate({:.1})", way[1].atan2(way[0]).to_degrees()) } else { format!("scale({} 1)", if way[0] < 0.0 { -1 } else { 1 }) };
        let _ = write!(out, r##"<g transform="translate({:.1} {:.1}) scale({:.3}) {turned}"><path d="{shape}" fill="#FFFFFF" stroke="#14110A" stroke-width="5" stroke-linejoin="round"/></g>"##, head[0], head[1], u * 1.25);
    }
}

impl Ground {
    fn new(img: &ThumbImage) -> Self {
        // Seen on a phone they are too dark as they come.
        let bright: [f64; 256] = std::array::from_fn(|v| (v as f64 / 255.0).powf(0.78) * 255.0 * 1.06);
        let first = img.rgba.as_chunks::<4>().0.iter().map(|p| {
            let [r, g, b] = [p[0], p[1], p[2]].map(|v| bright[v as usize]);
            let grey = r * 0.3 + g * 0.59 + b * 0.11;
            [r, g, b].map(|v| (grey + (v - grey) * 1.22).clamp(0.0, 255.0) as u8)
        });
        let mut sizes = vec![(img.width.max(1) as usize, img.height.max(1) as usize, first.collect::<Vec<_>>())];
        while let Some((w, h, big)) = sizes.last().filter(|(w, h, _)| w.min(h) > &64) {
            let (nw, nh) = (w / 2, h / 2);
            let mut small = Vec::with_capacity(nw * nh);
            for y in 0..nh {
                for x in 0..nw {
                    let at = |dx: usize, dy: usize| big[(y * 2 + dy) * w + x * 2 + dx];
                    let four = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
                    small.push(std::array::from_fn(|i| (four.iter().map(|p| u16::from(p[i])).sum::<u16>() / 4) as u8));
                }
            }
            sizes.push((nw, nh, small));
        }
        Self { sizes }
    }

    /// Draws it where it belongs. `per` is how many metres there are to a pixel; with `soft` its
    /// edges run into what is already there.
    fn put(&self, own: Area, seen: Area, per: f64, (w, h): (usize, usize), soft: bool, out: &mut [[u8; 3]]) {
        let (wide, tall) = (own[2] - own[0], own[3] - own[1]);
        // The smallest size that still has a pixel for each of ours.
        let level = self.sizes.iter().rposition(|s| wide / s.0 as f64 <= per * 1.05).unwrap_or(0);
        let (pw, ph, pixels) = &self.sizes[level];
        struct Spot {
            a: usize,
            b: usize,
            k: u32,
            /// How much of it is seen here, of 256.
            seen: u32,
        }
        let spots = |n: usize, side: usize, place: &dyn Fn(f64) -> f64| -> Vec<Option<Spot>> {
            (0..n)
                .map(|i| {
                    let v = place(i as f64 + 0.5);
                    if !(0.0..=1.0).contains(&v) {
                        return None;
                    }
                    let p = (v * side as f64 - 0.5).clamp(0.0, side as f64 - 1.0);
                    let edge = if soft { (v.min(1.0 - v) / EDGE).min(1.0) } else { 1.0 };
                    Some(Spot { a: p as usize, b: (p as usize + 1).min(side - 1), k: (p.fract() * 256.0) as u32, seen: (edge * 256.0) as u32 })
                })
                .collect()
        };
        let columns = spots(w, *pw, &|x| (seen[0] + x * per - own[0]) / wide);
        let rows = spots(h, *ph, &|y| (own[3] - (seen[3] - y * per)) / tall);
        let hands = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
        let each = h.div_ceil(hands).max(1);
        std::thread::scope(|s| {
            for (out, rows) in out.chunks_mut(each * w).zip(rows.chunks(each)) {
                let columns = &columns;
                s.spawn(move || {
                    for (out, row) in out.chunks_mut(w).zip(rows) {
                        let Some(r) = row else { continue };
                        let (up, down) = (&pixels[r.a * pw..][..*pw], &pixels[r.b * pw..][..*pw]);
                        for (px, c) in out.iter_mut().zip(columns) {
                            let Some(c) = c else { continue };
                            let share = c.seen * r.seen / 256;
                            let (p, q, x, y) = (up[c.a], up[c.b], down[c.a], down[c.b]);
                            for i in 0..3 {
                                let top = u32::from(p[i]) * (256 - c.k) + u32::from(q[i]) * c.k;
                                let low = u32::from(x[i]) * (256 - c.k) + u32::from(y[i]) * c.k;
                                let v = (top * (256 - r.k) + low * r.k) >> 16;
                                px[i] = ((u32::from(px[i]) * (256 - share) + v * share) >> 8) as u8;
                            }
                        }
                    }
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(rest: &str) -> Result<Map> {
        Map::read(&format!(r#"{{"size":[540,960],"style":"dark",{rest}}}"#), Path::new(""), &[])
    }

    fn find(name: &str, borders: Borders) -> Result<(Area, P2)> {
        Place::Name(name.into()).find(borders)
    }

    /// Latitude and longitude again.
    fn round_again([x, y]: P2) -> [f64; 2] {
        [(2.0 * (y / WORLD * TAU).exp().atan() - PI / 2.0).to_degrees(), x / WORLD * 360.0]
    }

    fn pixel(img: &ThumbImage, [x, y]: P2) -> [u8; 3] {
        let i = (y as usize * img.width as usize + x as usize) * 4;
        [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2]]
    }

    #[test]
    fn places_are_found_by_the_names_people_use() {
        for (name, lat, lon) in [("Mumbai", 19.0, 72.9), ("bangalore", 13.0, 77.6), ("sao paulo", -23.6, -46.6), ("London, Canada", 43.0, -81.3), ("London", 51.5, -0.1), ("USA", 40.0, -98.0), ("the UK", 53.0, -2.0), ("DE", 51.0, 10.0), ("Turkey", 39.0, 35.0)] {
            let [a, b] = round_again(find(name, Borders::Usual).unwrap().1);
            assert!((a - lat).abs() < 3.5 && (b - lon).abs() < 6.5, "{name}: {a}, {b}");
        }
        assert!(find("Atlantis", Borders::Usual).unwrap_err().to_string().contains("latitude"));
        assert!(Place::Point([200.0, 0.0]).find(Borders::Usual).is_err());
        // Alaska doesn't make the United States twice as wide.
        let (usa, _) = find("USA", Borders::Usual).unwrap();
        assert!(round_again([usa[0], usa[1]])[1] > -130.0);
    }

    #[test]
    fn india_has_its_own_borders_on_its_own_maps() {
        let top = |b| round_again([0.0, find("India", b).unwrap().0[3]])[0];
        assert!(top(Borders::India) > 36.9 && top(Borders::Usual) < 35.7);
        for b in [Borders::India, Borders::Usual] {
            assert_eq!(countries().iter().filter(|c| c.drawn_by(b) && c.is("india")).count(), 1);
        }
    }

    #[test]
    fn the_camera_gets_where_it_should_and_sees_both_ends_of_a_long_way() {
        let m = map(r#""views":[{"place":"Delhi","km":600},{"place":"Paris","km":600,"start":1,"seconds":2}]"#).unwrap();
        assert_eq!(m.settled, 3.0);
        let (from, mid, to) = (m.eye(0.5), m.eye(2.0), m.eye(3.0));
        assert_eq!(from, m.eye(0.0));
        assert!(mid.wide > from.wide * 4.0 && (round_again(to.at)[1] - 2.3).abs() < 0.5);
        // On the way in, the place it goes to never leaves the picture.
        let m = map(r#""views":[{"place":"world"},{"place":"Jaipur","start":0,"seconds":2}]"#).unwrap();
        let jaipur = find("Jaipur", Borders::Usual).unwrap().1;
        for i in 0..=20 {
            let a = m.eye(f64::from(i) * 0.1).area(m.shape());
            assert!(a[0] <= jaipur[0] && a[2] >= jaipur[0] && a[1] <= jaipur[1] && a[3] >= jaipur[1], "{i}");
        }
    }

    #[test]
    fn a_country_lights_up_and_a_route_grows() {
        let m = map(r##""views":[{"place":"India"}],"marks":[{"mark":"country","place":"India","color":"#FF0000","start":1,"until":3},{"mark":"route","places":["Mumbai","Kolkata"],"curve":0,"solid":true,"color":"#00FF00","start":1,"seconds":1}]"##).unwrap();
        let eye = m.eye(0.0);
        let on = Screen { eye, k: 540.0 / eye.wide, half: [270.0, 480.0], unit: 0.5, seen: eye.area(m.shape()) };
        let [nagpur, mumbai, kolkata] = [[24.5, 77.5], [19.02, 72.86], [22.5, 88.32]].map(|p| on.at(flat(p)));
        let near = |from: P2, to: P2, k: f64| [from[0] + (to[0] - from[0]) * k, from[1] + (to[1] - from[1]) * k];
        let (before, half, all, after) = (m.draw(0.5, 960).unwrap(), m.draw(1.5, 960).unwrap(), m.draw(2.5, 960).unwrap(), m.draw(4.0, 960).unwrap());
        assert!(pixel(&all, nagpur)[0] > pixel(&before, nagpur)[0] + 40);
        assert_eq!(pixel(&after, nagpur), pixel(&before, nagpur));
        let green = |img: &ThumbImage, k: f64| pixel(img, near(mumbai, kolkata, k))[1] > 200;
        assert!(green(&half, 0.25) && !green(&half, 0.75) && green(&all, 0.75));
        assert_ne!(m.looks(1.2), m.looks(1.3));
    }

    #[test]
    fn satellite_pictures_cover_all_that_is_seen_and_lie_where_they_belong() {
        let text = |pictures: &str| format!(r#"{{"size":[540,960],"views":[{{"place":"world"}},{{"place":"Goa","start":0,"seconds":1}}],"pictures":[{pictures}]}}"#).replace("\"Goa\"", "[15.5,73.8]");
        let want = wanted(&text("")).unwrap();
        let m = Map::read(&text(""), Path::new(""), &[]).unwrap();
        for i in 0..=30 {
            let a = m.eye(f64::from(i) / 30.0).area(m.shape());
            assert!(want.iter().any(|w| w.area[0] <= a[0] + 1e4 && w.area[1] <= a[1] + 1e4 && w.area[2] >= a[2] - 1e4 && w.area[3] >= a[3] - 1e4), "{i}");
        }
        // Left half red, right half blue.
        let (w, h) = (128_u32, 128_u32);
        let rgba = (0..w * h).flat_map(|i| if i % w < w / 2 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }).collect();
        let ground = Ground::new(&ThumbImage { width: w, height: h, rgba });
        let mut out = vec![[0_u8; 3]; 100 * 100];
        ground.put([0.0, 0.0, 100.0, 100.0], [25.0, 25.0, 75.0, 75.0], 0.5, (100, 100), false, &mut out);
        assert!(out[50 * 100 + 40][0] > 200 && out[50 * 100 + 60][2] > 200);
        assert!(Map::read(&text(r#"{"file":"../secret.jpg","area":[0,0,1,1]}"#), Path::new(""), &[]).is_err());
    }

    #[test]
    fn mistakes_are_explained() {
        for (bad, why) in [
            (r#""views":[]"#, "view"),
            (r#""views":[{"place":"India"}],"marks":[{"mark":"route","places":["Delhi"]}]"#, "two"),
            (r#""views":[{"place":"India"}],"marks":[{"mark":"country","place":"Mumbai"}]"#, "Mumbai"),
            (r#""views":[{"place":"India"}],"marks":[{"mark":"pin","place":"Delhi","color":"reddish"}]"#, "colour"),
            (r#""views":[{"place":"India","zoom":3}]"#, "zoom"),
        ] {
            let said = map(bad).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(said.contains(why), "{bad}: {said}");
        }
    }
}
