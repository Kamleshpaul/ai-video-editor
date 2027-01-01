//! Maps for videos: which satellite pictures one needs, and getting them from NASA, which gives
//! them to anyone for free. Only the area that is wanted is sent.
use genshorts_media::map::{self, Picture, Wanted};
use serde_json::{Value, json};
use std::path::Path;

/// What the export window says about where the pictures are from.
pub const CREDIT: &str = "Satellite pictures: NASA Blue Marble, from NASA's Global Imagery Browse Services (GIBS), part of EOSDIS";
const SERVER: &str = "https://gibs.earthdata.nasa.gov/wms/epsg3857/best/wms.cgi";

fn address(w: &Wanted) -> String {
    let [west, south, east, north] = w.area.map(|v| v.round());
    format!(
        "{SERVER}?SERVICE=WMS&REQUEST=GetMap&VERSION=1.3.0&LAYERS=BlueMarble_ShadedRelief_Bathymetry&STYLES=&CRS=EPSG:3857&BBOX={west},{south},{east},{north}&WIDTH={}&HEIGHT={}&FORMAT=image/jpeg",
        w.width, w.height
    )
}

/// *Blocking.* One picture, as a JPEG.
pub fn fetch(w: &Wanted) -> Result<Vec<u8>, String> {
    let args = ["--max-time", "60", "--max-filesize", "12000000", "--retry", "1", "--url"].map(String::from);
    let got = crate::sounds::curl(&[&args[..], &[address(w)]].concat())?;
    // What is wrong is told in words instead of a picture.
    if got.starts_with(&[0xFF, 0xD8]) { Ok(got) } else { Err("the map server didn't send a picture".into()) }
}

/// *Blocking.* Gets every picture `scene` needs with `fetch` and puts it into the scene. `keep`
/// writes one beside the map and says what it is called.
pub fn put_pictures(scene: &mut Value, fetch: &(dyn Fn(&Wanted) -> Result<Vec<u8>, String> + Sync), keep: &dyn Fn(&[u8]) -> Result<String, String>) -> Result<bool, String> {
    if let Some(map) = scene.as_object_mut() {
        map.remove("pictures");
    }
    let wanted = map::wanted(&scene.to_string()).map_err(|e| e.to_string())?;
    let mut pictures = Vec::new();
    // A few at a time, so as not to trouble the server.
    for some in wanted.chunks(3) {
        let got: Vec<_> = std::thread::scope(|s| {
            let asked: Vec<_> = some.iter().map(|w| s.spawn(|| fetch(w))).collect();
            asked.into_iter().map(|a| a.join().unwrap_or_else(|_| Err("it stopped".into()))).collect()
        });
        for (w, bytes) in some.iter().zip(got) {
            let bytes = bytes.map_err(|e| format!("The satellite pictures couldn't be downloaded: {e}. Try once more, or use \"style\": \"dark\", \"light\" or \"paper\", which need no internet."))?;
            pictures.push(Picture { file: keep(&bytes)?, area: w.area });
        }
    }
    if !pictures.is_empty() {
        scene["pictures"] = json!(pictures);
    }
    Ok(!pictures.is_empty())
}

/// Countries don't all draw their borders alike, and in India a map must show India's own.
pub fn set_borders(scene: &mut Value, in_india: bool) {
    if let Some(map) = scene.as_object_mut()
        && in_india
    {
        map.entry("borders").or_insert(json!("india"));
    }
}

/// *Blocking.* A file beside the map, named after what is in it.
pub fn keep_beside(folder: &Path, name: &str, bytes: &[u8]) -> Result<String, String> {
    let path = crate::toolhost::keep_made(folder, &format!("{name} ground"), "jpg", bytes)?;
    Ok(path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_gets_only_the_pictures_it_needs() {
        let mut scene = json!({ "size": [540, 960], "views": [{ "place": "world" }, { "place": "Jaipur", "start": 1, "seconds": 2 }], "pictures": [{ "file": "/etc/passwd", "area": [0, 0, 1, 1] }] });
        let n = std::sync::atomic::AtomicUsize::new(0);
        let kept = std::cell::Cell::new(0);
        let fetch = |w: &Wanted| {
            n.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let link = address(w);
            assert!(link.starts_with("https://") && link.contains("CRS=EPSG:3857") && w.width <= 2048 && w.height <= 2048, "{link}");
            Ok(vec![0xFF, 0xD8])
        };
        let keep = |_: &[u8]| {
            kept.set(kept.get() + 1);
            Ok(format!("{}.jpg", kept.get()))
        };
        assert_eq!(put_pictures(&mut scene, &fetch, &keep), Ok(true));
        let count = n.into_inner();
        assert!((2..=9).contains(&count), "{count}");
        assert_eq!((scene["pictures"].as_array().unwrap().len(), &scene["pictures"][0]["file"]), (count, &json!("1.jpg")));
        // A drawn one needs none, and without the internet the AI is told what else to do.
        let mut drawn = json!({ "style": "dark", "views": [{ "place": "India" }] });
        assert_eq!(put_pictures(&mut drawn, &|_| panic!("asked for"), &keep), Ok(false));
        let why = put_pictures(&mut scene, &|_| Err("no internet connection".into()), &keep).unwrap_err();
        assert!(why.contains("no internet connection") && why.contains("dark"), "{why}");
    }

    #[test]
    fn in_india_maps_have_indias_borders_unless_told_otherwise() {
        let mut scene = json!({ "views": [] });
        set_borders(&mut scene, false);
        assert!(scene.get("borders").is_none());
        set_borders(&mut scene, true);
        assert_eq!(scene["borders"], "india");
        let mut told = json!({ "borders": "usual" });
        set_borders(&mut told, true);
        assert_eq!(told["borders"], "usual");
    }

    #[test]
    #[ignore = "goes to NASA"]
    fn live_a_satellite_map() {
        let folder = std::env::temp_dir().join("genshorts-live-map");
        let mut scene = json!({ "views": [{ "place": ["India", "Sri Lanka"] }, { "place": "Mumbai", "start": 1, "seconds": 2 }], "marks": [{ "mark": "country", "place": "India" }] });
        put_pictures(&mut scene, &fetch, &|b| keep_beside(&folder, "live", b)).unwrap();
        let made = genshorts_media::drawn::check_map(&scene.to_string(), &folder, &[]).unwrap();
        let px = &made.shown.last().unwrap().1.rgba;
        let colours: std::collections::HashSet<[u8; 3]> = px.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]).collect();
        assert!(colours.len() > 2000, "a real picture, not {} colours", colours.len());
        let _ = std::fs::remove_dir_all(folder);
    }
}
