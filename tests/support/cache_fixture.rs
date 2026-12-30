//! A disposable editor declaration that reaches the production cache rule.
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
pub(super) fn editor(h: &Path) -> (PathBuf, &'static str) {
    let contents = h.join("Apps/Renamed.app/Contents");
    fs::create_dir_all(contents.join("MacOS")).unwrap();
    fs::write(contents.join("MacOS/editor"), vec![8; 16384]).unwrap();
    fs::write(
        contents.join("Info.plist"),
        "<plist><dict>\
        <key>CFBundlePackageType</key><string>APPL</string>\
        <key>CFBundleIdentifier</key><string>org.godotengine.godot</string>\
        <key>CFBundleExecutable</key><string>editor</string>\
        </dict></plist>",
    )
    .unwrap();
    (h.join("Library/Caches"), "Godot")
}

#[cfg(target_os = "linux")]
pub(super) fn editor(h: &Path) -> (PathBuf, &'static str) {
    fs::create_dir_all(h.join("Apps")).unwrap();
    fs::write(
        h.join("Apps/org.godotengine.Godot.desktop"),
        "[Desktop Entry]\nType=Application\nName=Editor\nExec=godot %f\n",
    )
    .unwrap();
    fs::create_dir_all(h.join(".cache/godot")).unwrap();
    fs::write(h.join(".cache/godot/decoy"), b"other").unwrap();
    (h.join("redirected"), "godot")
}

/// A long directory may wrap between its final slash and its name.
pub(super) fn proposed(screen: &str, home: &Path, root: &Path) -> bool {
    let role = if cfg!(target_os = "macos") {
        "Bundles"
    } else {
        "Desktop"
    };

    let text = screen.lines().map(str::trim).collect::<String>();
    text.contains("[x] Include caches")
        && text.contains("[Scan]")
        && text.contains(&format!("1. {role} · {}/Apps", home.display()))
        && text.contains(&format!("2. Caches · {}", root.display()))
        && !text.contains("/Applications")
}
