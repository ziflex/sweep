//! A listening name in the confined release PTY. The supervisor holds the
//! listener throughout review, cancellation, confirmation and replay.
use super::Session;
use crate::denial_tree::identity;
use std::fs;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixListener;
use std::path::Path;

pub(super) fn run(root: &Path, launch: impl FnOnce(fn(&mut Session))) {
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
    launch(confirm);
    assert_eq!(kept.map(|p| identity(p)), before);
    assert!(
        fs::symlink_metadata(&socket)
            .unwrap()
            .file_type()
            .is_socket()
    );
    assert!(!downloads.try_exists().unwrap() && !trace.try_exists().unwrap());
}

fn confirm(s: &mut Session) {
    s.key(b" ", "1 selected");

    for cancel in [true, false] {
        s.key(b"W", "s Review remaining");
        s.wait("1 selected · 2 to review");
        s.wait("s-1234abcd");
        s.key(b"s", "[ Cancel ]    Delete");
        s.wait("3 entries · 2 roots");
        s.until("exact deletion order", |screen| {
            let Some((_, order)) = screen.split_once("deletion order") else {
                return false;
            };
            let paths = order.lines().map(str::trim).collect::<String>();
            paths.contains("downloads/archive") && paths.contains("run/trace.log")
        });
        s.sync();

        if cancel {
            s.key(b"\r", "? help");
            s.wait("1 selected");
        }
    }

    s.key(b"\x1b[C", "Cancel    [ Delete ]");
    s.sync();
    s.key(b"\r", "3 confirmed removed");
    s.wait("Measurements refreshed");
    s.key(b"1", "Selected path");
    s.key(b"V", "3 confirmed removed");
    s.wait("s-1234abcd");
    s.key(b"1", "Selected path");
}
