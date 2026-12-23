//! The same ten reviewed names for the confined adapter and release PTY tests.
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

const ORDER: [&str; 10] = [
    "build/a",
    "build/cache/locked/a",
    "build/cache/locked/b",
    "build/cache/locked",
    "build/cache/ok",
    "build/cache",
    "build/z",
    "build",
    "other/log",
    "other",
];

pub(super) fn identity(path: &Path) -> (u64, u64) {
    let m = fs::symlink_metadata(path).unwrap();
    (m.dev(), m.ino())
}

#[allow(
    clippy::disallowed_methods,
    reason = "build the disposable supervisor fixture"
)]
pub(super) fn tree(home: &Path) -> [PathBuf; 10] {
    let paths = ORDER.map(|name| home.join(name));
    fs::create_dir_all(&paths[3]).unwrap();
    fs::create_dir(&paths[9]).unwrap();

    for i in [0, 1, 2, 4, 6, 8] {
        fs::write(&paths[i], [i as u8]).unwrap();
    }

    fs::set_permissions(&paths[3], fs::Permissions::from_mode(0o575)).unwrap();
    paths
}
