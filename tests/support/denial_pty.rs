//! Real account and home checks in the release binary. Each platform
//! supplies its own confined launcher, sentinel and terminal checks.

use super::Session;
use crate::denial_tree::{identity, tree};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

pub(super) fn run(root: &Path, launch: impl FnOnce(fn(&mut Session))) {
    let paths = tree(root);
    // Sort both marked folders above the Linux smoke case's surviving
    // single-block file, regardless of directory allocation.
    fs::write(&paths[8], [8; 16384]).unwrap();
    let before = paths.each_ref().map(|p| identity(p));
    launch(confirm);

    for (i, path) in paths.iter().enumerate() {
        if [1, 2, 3, 5, 7].contains(&i) {
            assert_eq!(identity(path), before[i]);
        } else {
            assert!(!path.try_exists().unwrap());
        }
    }

    for i in [1, 2] {
        assert_eq!(fs::read(&paths[i]).unwrap(), [i as u8]);
    }

    assert_eq!(
        fs::metadata(&paths[3]).unwrap().permissions().mode() & 0o777,
        0o575
    );
    fs::set_permissions(&paths[3], fs::Permissions::from_mode(0o755)).unwrap();
    println!("release PTY: 10 reviewed, 5 removed, original denied branch and build mark retained");
}

fn confirm(s: &mut Session) {
    let counts =
        "5 confirmed removed · 1 failed call · 1 skipped · 3 kept · 0 uncertain · 0 unattempted";
    s.key(b" ", "1 selected");
    s.key(b" ", "2 selected");
    s.key(b"W", "[ Cancel ]    Delete");
    s.wait("10 entries · 2 roots");
    s.wait("If access is denied, Sweep may keep");
    s.sync();
    s.key(b"\x1b[C", "Cancel    [ Delete ]");
    s.sync();
    s.key(b"\r", "Partially completed");
    s.wait(counts);
    wait_for_denial(s);
    s.wait("Measurements refreshed");
    s.key(b"1", "Requested locations");
    s.key(b"4", "1 selected (0 inside");
    s.wait("build");
    s.key(b"V", "Partially completed");
    s.wait(counts);
    wait_for_denial(s);
    s.key(b"1", "Requested locations");
}

fn wait_for_denial(s: &mut Session) {
    // A long runner TMPDIR can wrap the example path.
    s.until("denied name and reason", |screen| {
        let text = screen.lines().map(str::trim).collect::<String>();
        text.contains("locked/a") && (text.contains("EACCES") || text.contains("EPERM"))
    });
}
