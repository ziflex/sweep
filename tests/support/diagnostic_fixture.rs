//! One deterministic mix for both the terminal captures and provider counters.
use super::{Arc, MemFs};

pub(super) const ROOTS: &[&str] = &[
    "/r",
    "/r/group",
    "/r/./group",
    "/locked",
    "/missing",
    "/z-link",
];

pub(super) fn mixed() -> Arc<MemFs> {
    let fs = Arc::new(MemFs::new());
    for i in 0..270 {
        let path = format!("/r/group/{i:03}.dat");
        fs.file(&path, 50, 50)
            .fail_lstat(&path, [libc::EACCES, libc::EPERM, libc::EIO][i % 3]);
    }
    fs.mkdir_all("/r/pending")
        .mkdir_all("/r/private")
        .fail_open("/r/private", libc::EACCES)
        .mkdir_all("/r/cache")
        .fail_open("/r/cache", libc::EPERM)
        .file("/r/broken/first", 10, 10)
        .file("/r/broken/second", 10, 10)
        .fail_listing_after("/r/broken", 1, libc::EIO)
        .file("/r/unknown", 12, 12)
        .fail_lstat("/r/unknown", libc::EACCES)
        .file("/r/io", 12, 12)
        .fail_lstat("/r/io", libc::EIO)
        .file("/r/zero", 0, 0)
        .file("/r/keep", 4096, 4096)
        .file("/r/group/lost-a", 1, 1)
        .vanish_on_lstat("/r/group/lost-a")
        .file("/r/group/lost-b", 1, 1)
        .vanish_on_lstat("/r/group/lost-b")
        .mount("/r/boundary", 7)
        .mkdir_all("/locked")
        .fail_lstat("/locked", libc::EPERM)
        .symlink("/z-link", "/r");
    fs
}
