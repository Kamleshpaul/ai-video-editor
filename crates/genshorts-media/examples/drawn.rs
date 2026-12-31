//! Draws an SVG or a 3D scene at some moments, to look at: `drawn FILE OUT.png SIDE SECONDS...`
//! They come out side by side on grey, and how long each took is printed.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, out, side, times @ ..] = args.as_slice() else { return Err("drawn FILE OUT.png SIDE SECONDS...".into()) };
    let times = times.iter().map(|t| t.parse()).collect::<Result<Vec<f64>, _>>()?;
    let mut shots = Vec::new();
    let mut last = std::time::Instant::now();
    genshorts_media::thumbnails(std::path::Path::new(file), &times, side.parse()?, &mut |_, img: genshorts_media::ThumbImage| {
        println!("{}x{} in {:.1} ms", img.width, img.height, last.elapsed().as_secs_f64() * 1000.0);
        last = std::time::Instant::now();
        shots.push(img);
        true
    })?;
    let first = shots.first().ok_or("no moments")?;
    let (w, h) = (first.width, first.height);
    let mut sheet = image::RgbaImage::from_pixel(w * shots.len() as u32, h, image::Rgba([70, 74, 84, 255]));
    for (i, s) in shots.iter().enumerate() {
        for (n, p) in s.rgba.as_chunks::<4>().0.iter().enumerate() {
            let to = sheet.get_pixel_mut(i as u32 * w + n as u32 % w, n as u32 / w);
            for k in 0..3 {
                to[k] = (u32::from(p[k]) + u32::from(to[k]) * (255 - u32::from(p[3])) / 255).min(255) as u8;
            }
        }
    }
    sheet.save(out)?;
    Ok(())
}
