//! Finding free music and sound effects on the internet, and downloading them.
//!
//! Three public archives that need no account: Openverse (mostly Freesound and Jamendo),
//! Wikimedia Commons and the Internet Archive. Only sounds anyone may use in a video are offered:
//! public domain, CC0 and CC BY. A download has to name a result of an earlier search, so an agent
//! can't be talked into fetching some other address. Requests go through the system's `curl` and
//! carry nothing but the search words.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::thread;

const LARGEST: u64 = 40 << 20;
const PLAYABLE: [&str; 5] = ["mp3", "wav", "m4a", "aiff", "flac"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    Music,
    Effect,
}

/// One sound that can be downloaded.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub title: String,
    pub by: String,
    /// Short name: "CC0", "Public domain" or "CC BY 4.0".
    pub license: String,
    pub seconds: f64,
    pub url: String,
    pub page: String,
    pub format: String,
}

impl Found {
    /// The line to put in the post's description, when the licence asks for one.
    pub fn credit(&self) -> Option<String> {
        self.license.starts_with("CC BY").then(|| {
            let by = if self.by.is_empty() { "unknown" } else { &self.by };
            format!("\"{}\" by {by} ({}) {}", self.title, self.license, self.page)
        })
    }
}

/// Everything found since the app started; a result's id is its place here.
static FOUND: Mutex<Vec<Found>> = Mutex::new(Vec::new());

fn found() -> std::sync::MutexGuard<'static, Vec<Found>> {
    FOUND.lock().unwrap_or_else(|e| e.into_inner())
}

/// Searches the archives, best first, until there is enough to choose from.
pub fn search(query: &str, want: Want, longest: Option<f64>) -> Result<Value, String> {
    let words = plain_words(query);
    if words.is_empty() {
        return Err("Say what sound to look for, in a few English words.".into());
    }
    let longest = longest.filter(|s| *s > 0.0).unwrap_or(match want {
        Want::Music => 900.0,
        Want::Effect => 30.0,
    });
    let mut results: Vec<Found> = Vec::new();
    let mut problems = Vec::new();
    let mut take = |name: &str, answer: Result<Vec<Found>, String>| match answer {
        Ok(list) => {
            for f in list {
                if f.seconds > 0.0 && f.seconds <= longest && !results.iter().any(|r| r.url == f.url) {
                    results.push(f);
                }
            }
            results.len()
        }
        Err(why) => {
            problems.push(format!("{name}: {why}"));
            results.len()
        }
    };
    if take("Openverse", openverse(&words, want)) < 4 {
        let (commons, archive) = thread::scope(|s| {
            let archive = (want == Want::Music).then(|| s.spawn(|| internet_archive(&words)));
            let commons = wikimedia(&words);
            (commons, archive.map(|h| h.join().unwrap_or_else(|_| Err("stopped".into()))))
        });
        take("Wikimedia Commons", commons);
        if let Some(archive) = archive {
            take("Internet Archive", archive);
        }
    }
    results.truncate(12);
    if results.is_empty() {
        return Err(if problems.is_empty() {
            format!("Nothing free to use was found for \"{words}\". Try fewer or more common words, or make_sound.")
        } else {
            format!("The sound search didn't work just now ({}). Use make_sound instead.", problems.join("; "))
        });
    }
    let mut all = found();
    let list: Vec<Value> = results
        .into_iter()
        .map(|f| {
            let at = all.iter().position(|o| o.url == f.url).unwrap_or_else(|| {
                all.push(f.clone());
                all.len() - 1
            });
            json!({
                "id": format!("s{}", at + 1),
                "title": f.title,
                "by": f.by,
                "seconds": (f.seconds * 10.0).round() / 10.0,
                "license": f.license,
                "credit_needed": f.credit().is_some(),
            })
        })
        .collect();
    Ok(json!({ "results": list }))
}

/// Downloads an earlier result into `folder`. A sound already there isn't fetched again.
pub fn download(id: &str, folder: &Path) -> Result<(PathBuf, Found), String> {
    let sound = id
        .trim()
        .strip_prefix('s')
        .and_then(|n| n.parse::<usize>().ok())
        .and_then(|n| found().get(n.checked_sub(1)?).cloned())
        .ok_or_else(|| format!("There is no search result \"{id}\". Call search_sounds first and use an id it gives."))?;
    let path = folder.join(format!("{}.{}", file_name(&sound), sound.format));
    if path.is_file() {
        return Ok((path, sound));
    }
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let part = path.with_extension("part");
    let got = curl(&[
        "--max-time".into(),
        "120".into(),
        "--max-filesize".into(),
        LARGEST.to_string(),
        "--output".into(),
        part.display().to_string(),
        "--url".into(),
        sound.url.clone(),
    ])
    .and_then(|_| std::fs::rename(&part, &path).map_err(|e| e.to_string()));
    if let Err(why) = got {
        let _ = std::fs::remove_file(&part);
        return Err(format!("\"{}\" couldn't be downloaded: {why}. Try another result.", sound.title));
    }
    Ok((path, sound))
}

fn openverse(words: &str, want: Want) -> Result<Vec<Found>, String> {
    let mut fields = vec![("q", words), ("license", "cc0,pdm,by"), ("page_size", "12"), ("mature", "false")];
    if want == Want::Effect {
        fields.push(("length", "shortest,short"));
    }
    Ok(read_openverse(&get("https://api.openverse.org/v1/audio/", &fields)?))
}

fn read_openverse(answer: &Value) -> Vec<Found> {
    let mut list = Vec::new();
    for r in answer["results"].as_array().into_iter().flatten() {
        let text = |key: &str| r[key].as_str().unwrap_or("").trim().to_string();
        let license = match text("license").as_str() {
            "cc0" => "CC0".to_string(),
            "pdm" => "Public domain".to_string(),
            "by" => format!("CC BY {}", text("license_version")).trim().to_string(),
            _ => continue,
        };
        let format = if text("filetype").is_empty() { extension(&text("url")) } else { text("filetype").to_lowercase() };
        push(&mut list, Found {
            title: clean(&text("title")),
            by: clean(&text("creator")),
            license,
            seconds: r["duration"].as_f64().unwrap_or(0.0) / 1000.0,
            url: text("url"),
            page: text("foreign_landing_url"),
            format,
        });
    }
    list
}

fn wikimedia(words: &str) -> Result<Vec<Found>, String> {
    let search = format!("filetype:audio {words}");
    let fields = [
        ("action", "query"),
        ("format", "json"),
        ("formatversion", "2"),
        ("generator", "search"),
        ("gsrnamespace", "6"),
        ("gsrlimit", "12"),
        ("gsrsearch", search.as_str()),
        ("prop", "videoinfo"),
        ("viprop", "url|size|mime|extmetadata|derivatives"),
    ];
    twice(|| {
        let answer = get("https://commons.wikimedia.org/w/api.php", &fields)?;
        match answer["error"]["code"].as_str() {
            Some(code) => Err(code.to_string()),
            None => Ok(read_wikimedia(&answer)),
        }
    })
}

fn read_wikimedia(answer: &Value) -> Vec<Found> {
    let mut pages: Vec<&Value> = answer["query"]["pages"].as_array().into_iter().flatten().collect();
    pages.sort_by_key(|p| p["index"].as_u64().unwrap_or(u64::MAX));
    let mut list = Vec::new();
    for page in pages {
        let info = &page["videoinfo"][0];
        let about = |key: &str| info["extmetadata"][key]["value"].as_str().unwrap_or("").to_string();
        let Some(license) = short_license(&about("LicenseShortName")) else { continue };
        // The originals are mostly Ogg, which macOS can't read; Commons keeps an MP3 of each.
        let mp3 = info["derivatives"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|d| d["type"].as_str().is_some_and(|t| t.starts_with("audio/mpeg")))
            .and_then(|d| d["src"].as_str());
        let original = info["url"].as_str().unwrap_or("");
        let (url, format) = match mp3 {
            Some(url) => (url, "mp3".to_string()),
            None => (original, extension(original)),
        };
        let title = page["title"].as_str().unwrap_or("").trim_start_matches("File:");
        push(&mut list, Found {
            title: clean(title.rsplit_once('.').map_or(title, |(name, _)| name)),
            by: clean(&about("Artist")),
            license,
            seconds: info["duration"].as_f64().unwrap_or(0.0),
            url: url.to_string(),
            page: info["descriptionurl"].as_str().unwrap_or("").to_string(),
            format,
        });
    }
    list
}

fn internet_archive(words: &str) -> Result<Vec<Found>, String> {
    let q = format!(
        "({words}) AND (title:music OR subject:music OR subject:instrumental) AND mediatype:audio \
         AND (licenseurl:*publicdomain* OR licenseurl:*licenses\\/by\\/*) \
         AND NOT collection:(librivoxaudio OR podcasts OR radioprograms)"
    );
    let fields = [("q", q.as_str()), ("fl[]", "identifier"), ("rows", "5"), ("output", "json")];
    let ids = twice(|| {
        let answer = get("https://archive.org/advancedsearch.php", &fields)?;
        let docs = answer["response"]["docs"].as_array().ok_or("busy")?;
        Ok(docs.iter().filter_map(|d| d["identifier"].as_str().map(str::to_string)).collect::<Vec<_>>())
    })?;
    Ok(thread::scope(|s| {
        let asks: Vec<_> = ids
            .iter()
            .filter(|id| id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)))
            .map(|id| s.spawn(move || get(&format!("https://archive.org/metadata/{id}"), &[]).map(|a| read_archive_item(id, &a))))
            .collect();
        asks.into_iter().filter_map(|h| h.join().ok()?.ok()).flatten().collect()
    }))
}

/// Up to three tracks of one item, which may be a whole album.
fn read_archive_item(id: &str, answer: &Value) -> Vec<Found> {
    let about = |key: &str| match &answer["metadata"][key] {
        Value::Array(many) => many.first().and_then(Value::as_str).unwrap_or("").to_string(),
        one => one.as_str().unwrap_or("").to_string(),
    };
    let Some(license) = license_of_url(&about("licenseurl")) else { return Vec::new() };
    let mut list = Vec::new();
    for file in answer["files"].as_array().into_iter().flatten() {
        let name = file["name"].as_str().unwrap_or("");
        if extension(name) != "mp3" || list.len() == 3 {
            continue;
        }
        let title = file["title"].as_str().map_or_else(|| name.trim_end_matches(".mp3").to_string(), str::to_string);
        push(&mut list, Found {
            title: clean(&title),
            by: clean(&about("creator")),
            license: license.clone(),
            seconds: length(file["length"].as_str().unwrap_or("")),
            url: format!("https://archive.org/download/{id}/{}", percent(name)),
            page: format!("https://archive.org/details/{id}"),
            format: "mp3".into(),
        });
    }
    list
}

/// Keeps a result only if it can really be downloaded and played.
fn push(list: &mut Vec<Found>, sound: Found) {
    if sound.url.starts_with("https://") && PLAYABLE.contains(&sound.format.as_str()) && !sound.title.is_empty() {
        list.push(sound);
    }
}

/// "CC BY 3.0" and the like. None for anything with more conditions, such as share-alike.
fn short_license(name: &str) -> Option<String> {
    let name = name.trim();
    let lower = name.to_lowercase();
    if lower.starts_with("cc0") {
        Some("CC0".into())
    } else if lower.starts_with("public domain") || lower == "pd" {
        Some("Public domain".into())
    } else if lower == "cc by" || lower.starts_with("cc by ") {
        Some(name.to_uppercase())
    } else {
        None
    }
}

fn license_of_url(url: &str) -> Option<String> {
    if url.contains("/publicdomain/zero/") {
        Some("CC0".into())
    } else if url.contains("/publicdomain") {
        Some("Public domain".into())
    } else {
        let rest = url.split_once("/licenses/by/")?.1;
        Some(format!("CC BY {}", rest.split('/').next().unwrap_or("")).trim().to_string())
    }
}

/// Seconds from "191.01" or "3:11".
fn length(text: &str) -> f64 {
    text.split(':').try_fold(0.0, |sum, part| part.trim().parse::<f64>().ok().map(|n| sum * 60.0 + n)).unwrap_or(0.0)
}

fn extension(name: &str) -> String {
    let name = name.split(['?', '#']).next().unwrap_or("");
    name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default()
}

/// Text without HTML tags, entities or runs of spaces.
fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in text.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            _ if tag => {}
            c => out.push(if c.is_control() { ' ' } else { c }),
        }
    }
    let out = out.replace("&amp;", "&").replace("&quot;", "\"").replace("&#039;", "'").replace("&nbsp;", " ");
    out.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect()
}

/// Letters, digits and single spaces, so nothing in it is read as a search operator.
fn plain_words(query: &str) -> String {
    let spaced: String = query.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let words = spaced.split_whitespace().filter(|w| !matches!(*w, "AND" | "OR" | "NOT"));
    words.take(8).collect::<Vec<_>>().join(" ")
}

fn percent(name: &str) -> String {
    name.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// A short, safe file name that tells two sounds with the same title apart.
fn file_name(sound: &Found) -> String {
    let title = sound.title.trim_end_matches(&format!(".{}", sound.format));
    let safe: String = title.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { ' ' }).collect();
    let safe: String = safe.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
    let mark = sound.url.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    format!("{} {:04x}", if safe.is_empty() { "Sound" } else { safe.trim() }, mark & 0xffff)
}

fn twice<T>(ask: impl Fn() -> Result<T, String>) -> Result<T, String> {
    ask().or_else(|_| {
        thread::sleep(std::time::Duration::from_millis(1200));
        ask()
    })
}

fn get(url: &str, fields: &[(&str, &str)]) -> Result<Value, String> {
    let mut args: Vec<String> = vec!["--max-time".into(), "20".into(), "--max-filesize".into(), "8000000".into(), "--get".into()];
    for (name, value) in fields {
        args.extend(["--data-urlencode".into(), format!("{name}={value}")]);
    }
    args.extend(["--url".into(), url.into()]);
    serde_json::from_slice(&curl(&args)?).map_err(|_| "an answer that couldn't be read".to_string())
}

pub(crate) fn curl(args: &[String]) -> Result<Vec<u8>, String> {
    let out = crate::os::command("curl")
        // `-q` first: ignore the person's own curl settings.
        .args(["-q", "--silent", "--fail", "--location", "--max-redirs", "5", "--proto", "=https", "--proto-redir", "=https"])
        .args(["--connect-timeout", "10", "--user-agent", "video-editor/1.0"])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("curl couldn't start: {e}"))?;
    match out.status.code() {
        Some(0) => Ok(out.stdout),
        Some(6 | 7) => Err("no internet connection".into()),
        Some(22) => Err("the site refused, perhaps its daily limit is used up".into()),
        Some(28) => Err("it took too long".into()),
        Some(63) => Err("the file is too large".into()),
        code => Err(format!("curl error {}", code.unwrap_or(-1))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_sounds_anyone_may_use_are_offered() {
        let answer = json!({ "results": [
            { "title": "Whoosh.mp3", "creator": "ana", "license": "by", "license_version": "4.0", "duration": 1500, "filetype": "mp3", "url": "https://x.org/w.mp3", "foreign_landing_url": "https://x.org/w" },
            { "title": "Not for sale", "license": "by-nc", "duration": 1500, "filetype": "mp3", "url": "https://x.org/n.mp3" },
            { "title": "Plain address", "license": "cc0", "duration": 1500, "filetype": "mp3", "url": "http://x.org/p.mp3" },
            { "title": "Unreadable", "license": "cc0", "duration": 1500, "filetype": "ogg", "url": "https://x.org/o.ogg" },
        ]});
        let list = read_openverse(&answer);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].seconds, 1.5);
        assert_eq!(list[0].credit().as_deref(), Some("\"Whoosh.mp3\" by ana (CC BY 4.0) https://x.org/w"));

        assert_eq!(short_license("CC BY-SA 4.0"), None);
        assert_eq!(short_license("cc by 3.0").as_deref(), Some("CC BY 3.0"));
        assert_eq!(license_of_url("http://creativecommons.org/licenses/by-nc-nd/3.0/"), None);
        assert_eq!(license_of_url("http://creativecommons.org/licenses/by/3.0/").as_deref(), Some("CC BY 3.0"));
    }

    #[test]
    fn commons_gives_the_mp3_and_a_name_without_markup() {
        let answer = json!({ "query": { "pages": [{ "title": "File:Applause-2.ogg", "index": 1, "videoinfo": [{
            "url": "https://u.org/a.ogg", "duration": 25.1, "descriptionurl": "https://c.org/a",
            "derivatives": [{ "type": "audio/mpeg", "src": "https://u.org/a.ogg.mp3" }],
            "extmetadata": { "Artist": { "value": "<a href=\"x\">R &amp; H</a>" }, "LicenseShortName": { "value": "CC0" }, "CommonsMetadataExtension": { "value": 1.2 } }
        }]}]}});
        let list = read_wikimedia(&answer);
        assert_eq!((list[0].title.as_str(), list[0].by.as_str(), list[0].format.as_str()), ("Applause-2", "R & H", "mp3"));
        assert_eq!(list[0].credit(), None);
    }

    #[test]
    fn an_archive_album_gives_a_few_tracks() {
        let track = |n: u32| json!({ "name": format!("0{n} my song.mp3"), "length": "3:11" });
        let files: Vec<Value> = (1..6).map(track).chain([json!({ "name": "cover.jpg" })]).collect();
        let list = read_archive_item("album", &json!({ "metadata": { "licenseurl": "https://creativecommons.org/publicdomain/zero/1.0/", "creator": ["Me", "You"] }, "files": files }));
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].seconds, 191.0);
        assert_eq!(list[0].url, "https://archive.org/download/album/01%20my%20song.mp3");
        assert_eq!(list[0].by, "Me");
    }

    #[test]
    fn a_download_must_come_from_a_search_and_its_name_is_safe() {
        let folder = std::env::temp_dir();
        assert!(download("https://evil.example/x.mp3", &folder).is_err());
        assert!(download("s0", &folder).is_err());
        assert!(download("s99999", &folder).is_err());
        let sound = Found { title: "../../etc/pass: wd.mp3".into(), by: String::new(), license: "CC0".into(), seconds: 1.0, url: "https://x.org/1".into(), page: String::new(), format: "mp3".into() };
        assert!(file_name(&sound).starts_with("etc pass wd "));
        assert_eq!(plain_words("whoosh (fast) AND -\"x\"*"), "whoosh fast x");
    }

    /// Uses the real internet: `cargo test -p genshorts real_search -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_search_and_download() {
        let folder = std::env::temp_dir().join("genshorts-sounds-test");
        let _ = std::fs::remove_dir_all(&folder);
        for (words, want) in [("whoosh", Want::Effect), ("romantic piano", Want::Music)] {
            let answer = search(words, want, None).expect("search");
            println!("{answer:#}");
            let id = answer["results"][0]["id"].as_str().expect("an id").to_string();
            let (path, sound) = download(&id, &folder).expect("download");
            let info = genshorts_media::probe(&path).expect("playable");
            println!("{} {} {:?}", path.display(), info.duration, sound.credit());
            assert!((info.duration - sound.seconds).abs() < 1.0);
        }
        println!("commons {:?}", wikimedia("applause"));
        println!("archive {:?}", internet_archive("happy background"));
    }
}
