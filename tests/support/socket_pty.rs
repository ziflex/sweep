//! A listening name in the confined release PTY. The supervisor holds the
//! listener throughout review, cancellation, confirmation and replay.
use super::Session;
use crate::denial_tree::identity;
use std::fs;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixListener;
use std::path::Path;

pub(super) fn run(root: &Path, launch: impl FnOnce(&dyn Fn(&mut Session))) {
    let build = root.join("build-socket");
    let downloads = build.join("downloads");
    let archive = downloads.join("archive");
    let run = build.join("run");
    let socket = run.join("s-1234abcd");
    let trace = run.join("trace.log");
    fs::create_dir_all(&downloads).unwrap();
    fs::create_dir(&run).unwrap();
    // Sort the folder above other files left by the Linux smoke cases.
    fs::write(&archive, vec![1; 256 * 1024]).unwrap();
    fs::write(&trace, b"log").unwrap();
    let short = root.join("s");
    let _listener = UnixListener::bind(&short).unwrap();
    fs::rename(short, &socket).unwrap();
    let kept = [&build, &run, &socket];
    let before = kept.map(|p| identity(p));
    let proposed = [&archive, &downloads, &trace];
    let original = proposed.map(|p| identity(p));
    let expected = proposed.map(|p| p.to_str().unwrap()).concat();
    launch(&|s| {
        s.key(b" ", "1 selected");
        review(s, &expected);
        s.key(b"\r", "? help");
        s.wait("1 selected");
        assert_eq!(kept.map(|p| identity(p)), before);
        assert_eq!(proposed.map(|p| identity(p)), original);

        review(s, &expected);
        s.key(b"\x1b[C", "Cancel    [ Delete ]");
        s.sync();
        s.key(b"\r", "3 confirmed removed");
        s.wait("Measurements refreshed");
        s.key(b"1", "Selected path");
        s.key(b"V", "3 confirmed removed");
        s.wait("s-1234abcd");
        s.key(b"1", "Selected path");
    });
    assert_eq!(kept.map(|p| identity(p)), before);
    assert!(
        fs::symlink_metadata(&socket)
            .unwrap()
            .file_type()
            .is_socket()
    );
    assert!(!downloads.try_exists().unwrap() && !trace.try_exists().unwrap());
}

fn review(s: &mut Session, expected: &str) {
    s.key(b"W", "s Review remaining");
    s.wait("1 selected · 2 to review");
    s.wait("s-1234abcd");
    s.key(b"s", "[ Cancel ]    Delete");
    s.wait("3 entries · 2 roots");
    // Long temporary paths can wrap. Compare all three names in order,
    // including the directory as a separate operation after its child.
    s.until("exact deletion order", |screen| {
        let (_, rows) = screen.split_once("deletion order").unwrap_or_default();
        let (paths, _) = rows.split_once("[ Cancel ]").unwrap_or_default();
        paths.lines().map(str::trim).collect::<String>() == expected
    });
    s.sync();
}
