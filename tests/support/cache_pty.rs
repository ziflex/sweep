//! Exercise a production declaration and only manual Sweep in each
//! platform's confined release supervisor. All endpoints stay open.

#[path = "cache_fixture.rs"]
mod cache_fixture;

use super::Session;
use crate::cache_snapshot::{allocated, snapshot};
use std::fs;
use std::os::unix::net::UnixListener;
use std::path::Path;

pub(super) fn run(home: &Path, launch: impl FnOnce(&dyn Fn(&mut Session))) {
    let (root, name) = cache_fixture::editor(home);
    let cache = root.join(name);
    let archive = cache.join("downloads/archive");
    fs::create_dir_all(cache.join("downloads")).unwrap();
    fs::create_dir_all(cache.join("plugins/example")).unwrap();
    fs::write(&archive, vec![1; 262144]).unwrap();
    fs::write(cache.join("plugins/example/keep"), b"plugin").unwrap();
    fs::write(home.join("settings"), b"preference").unwrap();

    // Keep bind paths short even with a long ext4 temporary directory.
    let short = home.join("s");
    let mut listeners = Vec::new();

    for i in 0..17 {
        listeners.push(UnixListener::bind(&short).unwrap());
        fs::rename(&short, cache.join(format!("s-{:08x}", 0x1234abcd + i))).unwrap();
    }

    let mut saved = snapshot(home);
    let bytes = allocated(&cache);
    launch(&|s| {
        s.key(b"OG\r", "[ ] Include caches");
        s.key(b"x", "Unavailable");
        s.key(b"a~/Apps\r", "[Scan]");
        s.key(b"C", "[x] Include caches");
        s.until("only the disposable paths", |screen| {
            cache_fixture::proposed(screen, home, &root)
        });
        redraw(s, "[Scan]");
        s.key(b"\r", "Allocated ↓");
        redraw(s, "Allocated ↓");
        s.key(b"C W", "Possible match");
        s.wait(&format!("{bytes} B allocated"));
        s.key(b"\r", &format!("{name}/"));
        s.key(b"\r", "downloads/");
        s.key(b"\r", "archive");
        s.key(b" ", "1 selected");
        s.key(b"4W", "[ Cancel ]    Delete");
        s.wait("1 entry · 1 root");
        s.wait("archive");
        s.sync();
        s.key(b"\r", "? help");
        assert_eq!(snapshot(home), saved);
        s.key(b"W", "[ Cancel ]    Delete");
        s.wait("1 entry · 1 root");
        s.wait("archive");
        s.sync();
        s.key(b"\x1b[C", "Cancel    [ Delete ]");
        s.sync();
        s.key(b"\r", "1 confirmed removed");
        s.wait("Measurements refreshed");
        s.key(b"1", "Applications · A to browse");
        s.key(b"V", "1 confirmed removed");
        s.wait("archive");
        s.key(b"1", "Applications · A to browse");
        s.key(b"A", "Allocated ↓");
        s.key(b"C", "Possible match");
        let after = allocated(&cache);
        assert!(after < bytes);
        s.wait(&format!("Measured cache · {after} B allocated"));
        s.key(b"\x1b", "Allocated ↓");
        s.key(b"\x1b", "Applications · A to browse");
    });
    saved.remove(&archive).unwrap();
    assert_eq!(snapshot(home), saved);
    drop(listeners);
}

/// Wait for another frame so input follows the owner's acknowledgement.
fn redraw(s: &mut Session, expected: &str) {
    #[cfg(target_os = "macos")]
    {
        s.p.seen.clear();
        s.key(b"\x0c", expected);
    }

    #[cfg(target_os = "linux")]
    {
        s.sync();
        s.wait(expected);
    }
}
