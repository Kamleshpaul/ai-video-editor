//! Builds `dist/T3 Video Editor.app`, generates an original geometric app icon, writes `Info.plist`,
//! and ad-hoc signs the bundle so macOS speech recognition and `.t3video` document opening work.

use anyhow::{Context, Result, bail};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const INFO_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>T3 Video Editor</string>
    <key>CFBundleExecutable</key>
    <string>t3-video-editor</string>
    <key>CFBundleIconFile</key>
    <string>T3 Video Editor</string>
    <key>CFBundleIdentifier</key>
    <string>app.t3videoeditor.editor</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>T3 Video Editor</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>0.1.0</string>
    <key>CFBundleVersion</key>
    <string>1</string>
    <key>LSMinimumSystemVersion</key>
    <string>14.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSSupportsAutomaticGraphicsSwitching</key>
    <true/>
    <key>NSSpeechRecognitionUsageDescription</key>
    <string>T3 Video Editor transcribes spoken words in your clips so captions follow every cut and you can edit video by editing text.</string>
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key>
            <string>T3 Video Editor Project</string>
            <key>CFBundleTypeRole</key>
            <string>Editor</string>
            <key>LSHandlerRank</key>
            <string>Owner</string>
            <key>CFBundleTypeExtensions</key>
            <array>
                <string>t3video</string>
            </array>
            <key>LSItemContentTypes</key>
            <array>
                <string>app.t3videoeditor.project</string>
            </array>
        </dict>
    </array>
    <key>UTExportedTypeDeclarations</key>
    <array>
        <dict>
            <key>UTTypeIdentifier</key>
            <string>app.t3videoeditor.project</string>
            <key>UTTypeDescription</key>
            <string>T3 Video Editor Project</string>
            <key>UTTypeConformsTo</key>
            <array>
                <string>public.json</string>
                <string>public.data</string>
            </array>
            <key>UTTypeTagSpecification</key>
            <dict>
                <key>public.filename-extension</key>
                <array>
                    <string>t3video</string>
                </array>
            </dict>
        </dict>
    </array>
</dict>
</plist>
"#;

pub fn build_app_bundle(out_dir: Option<&Path>) -> Result<PathBuf> {
    let exe = std::env::current_exe().context("locate current executable")?;
    let dist = out_dir
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("dist"));
    let app = dist.join("T3 Video Editor.app");
    let contents = app.join("Contents");
    let macos = contents.join("MacOS");
    let resources = contents.join("Resources");

    if app.exists() {
        fs::remove_dir_all(&app).with_context(|| format!("remove existing {}", app.display()))?;
    }
    fs::create_dir_all(&macos).context("create MacOS dir")?;
    fs::create_dir_all(&resources).context("create Resources dir")?;

    let dst_exe = macos.join("t3-video-editor");
    fs::copy(&exe, &dst_exe)
        .with_context(|| format!("copy {} to {}", exe.display(), dst_exe.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&dst_exe)?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&dst_exe, perms)?;
    }

    fs::write(contents.join("Info.plist"), INFO_PLIST).context("write Info.plist")?;

    let iconset = dist.join("T3 Video Editor.iconset");
    if iconset.exists() {
        let _ = fs::remove_dir_all(&iconset);
    }
    fs::create_dir_all(&iconset).context("create iconset dir")?;

    for (name, px) in [
        ("icon_16x16.png", 16u32),
        ("icon_16x16@2x.png", 32),
        ("icon_32x32.png", 32),
        ("icon_32x32@2x.png", 64),
        ("icon_128x128.png", 128),
        ("icon_128x128@2x.png", 256),
        ("icon_256x256.png", 256),
        ("icon_256x256@2x.png", 512),
        ("icon_512x512.png", 512),
        ("icon_512x512@2x.png", 1024),
    ] {
        let rgba = render_icon_rgba(px);
        let png = rune::image::encode_png_rgba8(px, px, &rgba)
            .map_err(|e| anyhow::anyhow!("encode icon PNG ({px}px): {e}"))?;
        fs::write(iconset.join(name), png).with_context(|| format!("write {name}"))?;
    }

    let icns = resources.join("T3 Video Editor.icns");
    let status = Command::new("iconutil")
        .args(["-c", "icns"])
        .arg(&iconset)
        .arg("-o")
        .arg(&icns)
        .status()
        .context("run iconutil")?;
    let _ = fs::remove_dir_all(&iconset);
    if !status.success() {
        bail!("iconutil failed with status {status}");
    }

    let sign = Command::new("codesign")
        .args(["--force", "--deep", "--sign", "-"])
        .arg(&app)
        .status()
        .context("run codesign")?;
    if !sign.success() {
        bail!("codesign failed with status {sign}");
    }

    Ok(app)
}

/// Renders an original minimal geometric T3 Video Editor icon: dark rounded squircle with a crisp
/// vertical reel frame and electric-blue play chevron.
fn render_icon_rgba(size: u32) -> Vec<u8> {
    let s = size as f32;
    let mut out = vec![0u8; (size * size * 4) as usize];

    let outer_pad = s * 0.095;
    let outer_r = s * 0.22;

    // Vertical 9:16 reel bar centered inside
    let reel_w = s * 0.34;
    let reel_h = s * 0.56;
    let reel_x0 = (s - reel_w) * 0.5;
    let reel_y0 = (s - reel_h) * 0.5;
    let reel_r = s * 0.055;

    // Play triangle inside reel
    let ax = s * 0.445;
    let ay = s * 0.405;
    let bx = s * 0.445;
    let by = s * 0.595;
    let cx = s * 0.605;
    let cy = s * 0.50;

    // Side frame notches suggesting filmstrip
    let notch_w = s * 0.07;
    let notch_h = s * 0.055;

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;

            let bg_d = rounded_rect_sdf(
                px - s * 0.5,
                py - s * 0.5,
                s * 0.5 - outer_pad,
                s * 0.5 - outer_pad,
                outer_r,
            );
            let bg_a = (0.5 - bg_d).clamp(0.0, 1.0);
            if bg_a <= 0.0 {
                continue;
            }

            // Subtle neutral vertical tone shift (near-monochrome obsidian)
            let t = ((py - outer_pad) / (s - 2.0 * outer_pad)).clamp(0.0, 1.0);
            let mut r = 24.0 * (1.0 - t) + 12.0 * t;
            let mut g = 25.0 * (1.0 - t) + 13.0 * t;
            let mut b = 30.0 * (1.0 - t) + 16.0 * t;

            // Hairline inner rim
            let rim = (1.0 - (bg_d + s * 0.012).abs() / (s * 0.012).max(0.8)).clamp(0.0, 1.0);
            r += rim * 26.0;
            g += rim * 28.0;
            b += rim * 34.0;

            // Centered reel outline
            let rd = rounded_rect_sdf(
                px - (reel_x0 + reel_w * 0.5),
                py - (reel_y0 + reel_h * 0.5),
                reel_w * 0.5,
                reel_h * 0.5,
                reel_r,
            );
            let reel_fill = (0.5 - rd).clamp(0.0, 1.0);
            if reel_fill > 0.0 {
                r = r * (1.0 - reel_fill) + 28.0 * reel_fill;
                g = g * (1.0 - reel_fill) + 32.0 * reel_fill;
                b = b * (1.0 - reel_fill) + 42.0 * reel_fill;
            }
            let stroke_w = (s * 0.022).max(0.8);
            let reel_stroke = (stroke_w * 0.5 - rd.abs()).clamp(0.0, 1.0);
            if reel_stroke > 0.0 {
                r = r * (1.0 - reel_stroke) + 232.0 * reel_stroke;
                g = g * (1.0 - reel_stroke) + 234.0 * reel_stroke;
                b = b * (1.0 - reel_stroke) + 240.0 * reel_stroke;
            }

            // Quiet side sprockets
            for side in [-1.0f32, 1.0] {
                let sx = s * 0.5 + side * (reel_w * 0.5 + s * 0.095);
                for row in [-1.0f32, 0.0, 1.0] {
                    let sy = s * 0.5 + row * (s * 0.14);
                    let nd = rounded_rect_sdf(px - sx, py - sy, notch_w * 0.5, notch_h * 0.5, s * 0.015);
                    let na = (0.5 - nd).clamp(0.0, 1.0) * 0.35;
                    if na > 0.0 {
                        r = r * (1.0 - na) + 220.0 * na;
                        g = g * (1.0 - na) + 224.0 * na;
                        b = b * (1.0 - na) + 235.0 * na;
                    }
                }
            }

            // Accent play triangle
            let td = triangle_sdf(px, py, ax, ay, bx, by, cx, cy);
            let ta = (0.5 - td).clamp(0.0, 1.0);
            if ta > 0.0 {
                r = r * (1.0 - ta) + 79.0 * ta;
                g = g * (1.0 - ta) + 140.0 * ta;
                b = b * (1.0 - ta) + 255.0 * ta;
            }

            let i = ((y * size + x) * 4) as usize;
            out[i] = r.clamp(0.0, 255.0) as u8;
            out[i + 1] = g.clamp(0.0, 255.0) as u8;
            out[i + 2] = b.clamp(0.0, 255.0) as u8;
            out[i + 3] = (bg_a * 255.0).clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn rounded_rect_sdf(px: f32, py: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = px.abs() - (hw - r);
    let qy = py.abs() - (hh - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - r
}

#[allow(clippy::too_many_arguments)]
fn triangle_sdf(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, cx: f32, cy: f32) -> f32 {
    let d1 = edge_dist(px, py, ax, ay, bx, by);
    let d2 = edge_dist(px, py, bx, by, cx, cy);
    let d3 = edge_dist(px, py, cx, cy, ax, ay);
    let inside = (d1 <= 0.0 && d2 <= 0.0 && d3 <= 0.0) || (d1 >= 0.0 && d2 >= 0.0 && d3 >= 0.0);
    let dist = d1.abs().min(d2.abs()).min(d3.abs());
    if inside { -dist } else { dist }
}

fn edge_dist(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len = (dx * dx + dy * dy).sqrt().max(1e-6);
    ((px - x0) * dy - (py - y0) * dx) / len
}
