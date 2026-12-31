//! Real records and terminal transitions in a disposable home.

#[path = "cache_fixture.rs"]
mod cache_fixture;

use super::*;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

#[cfg(target_os = "macos")]
fn populate(h: &Path) {
    for (folder, bytes) in [("Atlas", 16_384), ("Renamed", 524_288), ("Missing", 0)] {
        let contents = h.join(format!("Apps/{folder}.app/Contents"));
        fs::create_dir_all(contents.join("MacOS")).unwrap();
        fs::write(contents.join("Info.plist"), br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleIdentifier</key><string>org.example.Atlas</string>
<key>CFBundleExecutable</key><string>Atlas</string>
<key>CFBundleDisplayName</key><string>Atlas</string>
</dict></plist>"#).unwrap();
        if bytes > 0 {
            fs::write(contents.join("MacOS/Atlas"), vec![7; bytes]).unwrap();
        }
    }

    let redirect = h.join("Apps/Redirect.app/Contents");
    fs::create_dir_all(&redirect).unwrap();
    symlink(h.join("sentinel"), redirect.join("Info.plist")).unwrap();
}

#[cfg(target_os = "linux")]
fn launcher(h: &Path, id: &str, name: &str, target: &str) {
    let path = h.join(format!("data/applications/{id}.desktop"));
    let exec = h.join(format!("Apps/{target}"));
    fs::write(
        path,
        format!(
            "[Desktop Entry]\nName={name}\nType=Application\nExec={}\n",
            exec.display()
        ),
    )
    .unwrap();
}

#[cfg(target_os = "linux")]
fn populate(h: &Path) {
    let desktop = h.join("data/applications");
    fs::create_dir_all(&desktop).unwrap();
    fs::create_dir(h.join("Apps")).unwrap();
    fs::write(h.join("Apps/Atlas"), vec![7; 16_384]).unwrap();
    fs::write(h.join("Apps/Beacon"), vec![7; 524_288]).unwrap();
    launcher(h, "copy", "Atlas", "Atlas");
    launcher(h, "atlas", "Atlas", "Atlas");
    launcher(h, "beacon", "Beacon", "Beacon");
    launcher(h, "missing", "Missing", "Absent");
    symlink(h.join("sentinel"), desktop.join("link.desktop")).unwrap();
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        desktop.join("pipe.desktop"),
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
}

fn preview_fixture(pty: &mut Pty) {
    pty.send(b"OG\r");
    pty.wait_screen(140, 30, |s| s.contains("Preview · Applications"));

    #[cfg(target_os = "macos")]
    {
        // Discard both host suggestions before allowing a scan.
        pty.send(b"x");
        pty.wait_screen(140, 30, |s| {
            s.contains("Unavailable") && !s.contains("/Applications")
        });
        pty.send(b"a~/Apps\r");
        pty.wait_screen(140, 30, |s| s.contains("/Apps") && s.contains("[Scan]"));
        pty.send(b"a~/denied\r");
    }

    #[cfg(target_os = "linux")]
    pty.send(b"f~/Apps\r");

    pty.wait_screen(140, 30, |s| {
        s.contains("/Apps")
            && s.contains("/denied")
            && s.contains("[Scan]")
            && !s.contains("/Applications")
    });
    wait_for_scope_redraw(pty);
    pty.send(b"\r");
}

#[test]
fn native_application_comparison_reveals_resizes_rescans_and_restores() {
    let (_dir, h) = home();
    fs::write(h.join("sentinel"), b"untouched").unwrap();
    populate(&h);
    let denied = h.join("denied");
    fs::create_dir_all(denied.join("applications")).unwrap();
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
    let mut pty = Pty::open(140, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = sweep(&h)
        .env("XDG_DATA_HOME", h.join("data"))
        .env("XDG_DATA_DIRS", &denied)
        .args(["explore", "proj"])
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(pty.stdio())
        .spawn()
        .unwrap();
    pty.wait_screen(140, 30, |s| s.contains("big.bin"));
    preview_fixture(&mut pty);

    #[cfg(target_os = "macos")]
    let (first, second, evidence) = ("Renamed.app", "Atlas.app", "org.example.Atlas");
    #[cfg(target_os = "linux")]
    let (first, second, evidence) = ("Beacon", "Atlas", "Desktop ID · beacon.desktop");

    pty.wait_screen(140, 30, |s| {
        s.lines().nth(2).is_some_and(|l| l.contains(first))
            && s.lines().nth(3).is_some_and(|l| l.contains(second))
            && s.contains("gaps")
    });
    wait_for_scope_redraw(&mut pty);
    pty.send(b" Wi W");
    pty.wait_screen(140, 30, |s| {
        s.contains("Applications · Details")
            && s.contains(evidence)
            && s.contains("Installation method unknown")
    });
    resize_explorer(&pty, &child, 40, 10);
    pty.wait_screen(40, 10, |s| {
        s.contains("Applications · Details") && s.contains("below")
    });
    pty.send(b"?");
    pty.wait_screen(40, 10, |s| s.contains("Applications · Help"));
    pty.send(b"?");
    pty.wait_screen(40, 10, |s| s.contains("Applications · Details"));
    resize_explorer(&pty, &child, 140, 30);
    pty.wait_screen(140, 30, |s| s.contains(evidence));
    pty.send(b"\r");
    pty.wait_screen(140, 30, |s| {
        s.contains("Explorer") && s.contains(first) && !s.contains("Applications · Details")
    });
    pty.send(b"\x1b");
    pty.wait_screen(140, 30, |s| s.contains("Allocated ↓") && s.contains(first));
    pty.send(b"c");
    pty.wait_screen(140, 30, |s| {
        s.contains("Applications · Coverage")
            && s.contains("/denied")
            && (rustix::process::geteuid().is_root() || s.contains("permission"))
    });
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o700)).unwrap();
    pty.send(b"c");
    pty.wait_screen(140, 30, |s| s.contains("Allocated ↓"));

    #[cfg(target_os = "macos")]
    fs::rename(h.join("Apps/Renamed.app"), h.join("Moved.app")).unwrap();
    #[cfg(target_os = "linux")]
    launcher(&h, "beacon", "Atlas", "Atlas");

    pty.send(b"r");
    pty.wait_screen(140, 30, |s| {
        s.contains("Allocated ↓") && s.contains(second) && !s.contains(first)
    });
    wait_for_scope_redraw(&mut pty);
    #[cfg(target_os = "linux")]
    pty.wait_screen(140, 30, |s| {
        s.contains("3 refs") && s.contains("1 measured · 3 unknown")
    });
    pty.send(b"\x1b");
    pty.wait_screen(140, 30, |s| {
        s.contains("Overview") && !s.contains("Allocated ↓")
    });
    pty.send(b"q");
    assert!(wait_exit(child).success());
    pty.drain();
    assert_restored(&pty, &before);
    assert_eq!(fs::read(h.join("sentinel")).unwrap(), b"untouched");
}

fn preview_caches(pty: &mut Pty, home: &Path, root: &Path) {
    pty.send(b"OG\r");
    pty.wait_screen(140, 30, |s| s.contains("[ ] Include caches"));
    // Clear every suggestion before choosing the disposable source.
    pty.send(b"xa~/Apps\rC");
    pty.wait_screen(140, 30, |s| cache_fixture::proposed(s, home, root));
    wait_for_scope_redraw(pty);
}

#[test]
fn cache_preview_cancel_help_and_exact_return_at_both_terminal_sizes() {
    let (_dir, h) = home();
    let (root, name) = cache_fixture::editor(&h);
    let cache = root.join(name);
    fs::create_dir_all(cache.join("tiles")).unwrap();
    let archive = cache.join("tiles/archive");
    fs::write(&archive, vec![3; 65536]).unwrap();
    let mut pty = Pty::open(140, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = sweep(&h)
        .env("XDG_DATA_HOME", h.join("data"))
        .env("XDG_DATA_DIRS", h.join("system"))
        .env("XDG_CACHE_HOME", &root)
        .args(["explore", "proj"])
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(pty.stdio())
        .spawn()
        .unwrap();
    pty.wait_screen(140, 30, |s| s.contains("big.bin"));
    let leaf = root.file_name().unwrap().to_str().unwrap();
    preview_caches(&mut pty, &h, &root);
    pty.send(b"\x1b[D");
    pty.wait_screen(140, 30, |s| s.contains("[Cancel]"));
    wait_for_scope_redraw(&mut pty);
    pty.send(b"\r");
    pty.wait_screen(140, 30, |s| s.contains("big.bin"));
    preview_caches(&mut pty, &h, &root);
    pty.send(b"\r");
    pty.wait_screen(140, 30, |s| {
        s.contains("Allocated ↓") && s.contains("read-only")
    });
    wait_for_scope_redraw(&mut pty);
    pty.send(b"C W");

    let panel = |s: &str| {
        s.contains("Applications · Caches")
            && s.contains(cache.to_str().unwrap())
            && s.contains("Writer unknown")
            && s.contains("Measured cache")
    };

    pty.wait_screen(140, 30, panel);
    resize_explorer(&pty, &child, 40, 10);
    pty.wait_screen(40, 10, |s| {
        s.contains("Possible match") && s.contains("below")
    });
    pty.send(b"?");
    pty.wait_screen(40, 10, |s| s.contains("Applications · Help"));
    pty.send(b"?");
    pty.wait_screen(40, 10, |s| s.contains("Possible match"));
    pty.send(b"\r");
    pty.wait_screen(40, 10, |s| {
        s.contains(name) && !s.contains("Possible match")
    });
    pty.send(b"\x1b");
    pty.wait_screen(40, 10, |s| s.contains("Applications · Caches"));
    resize_explorer(&pty, &child, 140, 30);
    pty.wait_screen(140, 30, panel);
    pty.send(b"\r");
    pty.wait_screen(140, 30, |s| {
        s.contains("Explorer")
            && s.contains(leaf)
            && s.contains(&format!("{name}/"))
            && s.contains("Esc back")
    });
    pty.send(b"\x1b");
    pty.wait_screen(140, 30, panel);
    pty.send(b"\x1b");
    pty.wait_screen(140, 30, |s| s.contains("Allocated ↓"));
    pty.send(b"\x1b");
    pty.wait_screen(140, 30, |s| {
        s.contains("Overview") && !s.contains("Allocated ↓")
    });
    pty.send(b"q");
    assert!(wait_exit(child).success());
    pty.drain();
    assert_restored(&pty, &before);
    assert_eq!(fs::read(archive).unwrap(), vec![3; 65536]);
}
