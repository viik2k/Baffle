//! Menu entry and desktop icon on Linux. An AppImage has no installer, so Baffle makes its own.
//! On Windows the installer does this, and its shortcuts point at the .exe that updates replace.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use tauri::{AppHandle, Manager};

const ICON: &[u8] = include_bytes!("../icons/icon.png");

/// Runs at every start. An update restarts the app, so the icons always match the version that
/// is installed, and they follow the AppImage when it has been moved.
pub fn refresh(app: &AppHandle) -> io::Result<()> {
    let Some(image) = app.env().appimage else { return Ok(()) }; // built from source
    let data = app.path().data_dir().map_err(io::Error::other)?;
    let icon = data.join("icons/hicolor/512x512/apps/baffle.png");
    let menu = data.join("applications/baffle.desktop");
    let entry = entry(Path::new(&image), &icon, &app.package_info().version.to_string())
        .ok_or_else(|| io::Error::other("the AppImage's path can't go in a .desktop file"))?;

    write(&icon, ICON, 0o644)?;
    if let Ok(dir) = app.path().desktop_dir() {
        let desktop = dir.join("baffle.desktop");
        // Made once, then only kept up to date: if you delete it, it stays deleted.
        if desktop.exists() || (dir.is_dir() && !menu.exists()) {
            write(&desktop, entry.as_bytes(), 0o755)?; // executable, or the desktop won't trust it
        }
    }
    write(&menu, entry.as_bytes(), 0o755) // last, because it marks the first start as done
}

fn entry(image: &Path, icon: &Path, version: &str) -> Option<String> {
    let (image, icon) = (image.to_str()?, icon.to_str()?);
    if image.chars().chain(icon.chars()).any(char::is_control) {
        return None;
    }
    let plain = |s: &str| s.replace('\\', r"\\");
    // Through env, because GNOME and Plasma both refuse a program whose own path contains a %.
    // TryExec hides the menu entry once the AppImage has been deleted.
    Some(format!(
        "[Desktop Entry]\nType=Application\nName=Baffle\nComment=Mod manager for GP Bikes and MX Bikes\n\
         Exec=env {}\nTryExec={}\nIcon={}\nCategories=Game;\nKeywords=mods;gpbikes;mxbikes;\nStartupWMClass=baffle\n\
         X-AppImage-Version={version}\n",
        quote(image), plain(image), plain(icon),
    ))
}

/// Quotes a path for Exec=. Its value is unescaped twice: as a string, then as an argument.
fn quote(path: &str) -> String {
    let mut out = String::from('"');
    for c in path.chars() {
        match c {
            '"' | '`' | '$' => out.extend(['\\', '\\', c]),
            '\\' => out.push_str(r"\\\\"),
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out + "\""
}

/// Leaves a file that is already right alone, so the desktop doesn't reload it at every start.
fn write(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    if fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, bytes)?;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[test]
fn odd_paths() {
    assert_eq!(quote("/a b/100%.AppImage"), r#""/a b/100%%.AppImage""#);
    assert_eq!(quote(r#"/a$b"c\d"#), r#""/a\\$b\\"c\\\\d""#);
    assert!(entry(Path::new("/a%"), Path::new("/i"), "1").unwrap().contains("\nExec=env \"/a%%\"\nTryExec=/a%\n"));
    assert!(entry(Path::new("/a\nExec=evil"), Path::new("/i"), "1").is_none());
}
