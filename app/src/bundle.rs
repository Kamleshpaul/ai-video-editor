//! Builds `dist/Genshorts.app`, makes its icon from `assets/icon.png`, writes `Info.plist`,
//! and ad-hoc signs the bundle so macOS speech recognition and `.genshorts` document opening work.

use anyhow::{Context, Result, bail};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The app icon at 1024 px, exported from `assets/icon.svg`.
const ICON: &[u8] = include_bytes!("../../assets/icon.png");
/// The same with less in it, for 32 px and less, exported from `assets/icon-small.svg`.
const SMALL_ICON: &[u8] = include_bytes!("../../assets/icon-small.png");

const INFO_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>Genshorts</string>
    <key>CFBundleExecutable</key>
    <string>genshorts</string>
    <key>CFBundleIconFile</key>
    <string>Genshorts</string>
    <key>CFBundleIdentifier</key>
    <string>app.genshorts.editor</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Genshorts</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>{VERSION}</string>
    <key>CFBundleVersion</key>
    <string>{VERSION}</string>
    <key>LSMinimumSystemVersion</key>
    <string>14.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSSupportsAutomaticGraphicsSwitching</key>
    <true/>
    <key>NSSpeechRecognitionUsageDescription</key>
    <string>Genshorts transcribes spoken words in your clips so captions follow every cut and you can edit video by editing text.</string>
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key>
            <string>Genshorts Project</string>
            <key>CFBundleTypeRole</key>
            <string>Editor</string>
            <key>LSHandlerRank</key>
            <string>Owner</string>
            <key>CFBundleTypeExtensions</key>
            <array>
                <string>genshorts</string>
                <string>aivideo</string>
            </array>
            <key>LSItemContentTypes</key>
            <array>
                <string>app.genshorts.project</string>
            </array>
        </dict>
    </array>
    <key>UTExportedTypeDeclarations</key>
    <array>
        <dict>
            <key>UTTypeIdentifier</key>
            <string>app.genshorts.project</string>
            <key>UTTypeDescription</key>
            <string>Genshorts Project</string>
            <key>UTTypeConformsTo</key>
            <array>
                <string>public.json</string>
                <string>public.data</string>
            </array>
            <key>UTTypeTagSpecification</key>
            <dict>
                <key>public.filename-extension</key>
                <array>
                    <string>genshorts</string>
                </array>
            </dict>
        </dict>
    </array>
</dict>
</plist>
"#;

/// `Info.plist` for a version. macOS wants plain numbers there, so `1.2.0-beta.1` becomes `1.2.0`.
fn info_plist(version: &str) -> String {
    let numbers = version.split(['-', '+']).next().unwrap_or(version);
    INFO_PLIST.replace("{VERSION}", numbers)
}

pub fn build_app_bundle(out_dir: Option<&Path>) -> Result<PathBuf> {
    let exe = std::env::current_exe().context("locate current executable")?;
    let dist = out_dir
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("dist"));
    let app = dist.join("Genshorts.app");
    let contents = app.join("Contents");
    let macos = contents.join("MacOS");
    let resources = contents.join("Resources");

    if app.exists() {
        fs::remove_dir_all(&app).with_context(|| format!("remove existing {}", app.display()))?;
    }
    fs::create_dir_all(&macos).context("create MacOS dir")?;
    fs::create_dir_all(&resources).context("create Resources dir")?;

    let dst_exe = macos.join("genshorts");
    fs::copy(&exe, &dst_exe)
        .with_context(|| format!("copy {} to {}", exe.display(), dst_exe.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&dst_exe)?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&dst_exe, perms)?;
    }

    fs::write(
        contents.join("Info.plist"),
        info_plist(env!("CARGO_PKG_VERSION")),
    )
    .context("write Info.plist")?;

    let iconset = dist.join("Genshorts.iconset");
    if iconset.exists() {
        let _ = fs::remove_dir_all(&iconset);
    }
    fs::create_dir_all(&iconset).context("create iconset dir")?;

    let source = dist.join("icon-source.png");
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
        fs::write(&source, if px <= 32 { SMALL_ICON } else { ICON }).context("write icon")?;
        let size = px.to_string();
        let scaled = Command::new("sips")
            .args(["-z", &size, &size])
            .arg(&source)
            .arg("--out")
            .arg(iconset.join(name))
            .output()
            .context("run sips")?;
        if !scaled.status.success() {
            bail!(
                "sips could not make {name}: {}",
                String::from_utf8_lossy(&scaled.stderr).trim()
            );
        }
    }
    let _ = fs::remove_file(&source);

    let icns = resources.join("Genshorts.icns");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plist_carries_the_release_version_as_plain_numbers() {
        let plist = info_plist("1.2.0-beta.1");
        assert_eq!(plist.matches("<string>1.2.0</string>").count(), 2);
        assert!(!plist.contains("{VERSION}"));
        assert!(!plist.contains("beta"));
    }
}
