//! Native fixture measurements independent of the scanner and its receipt.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(PartialEq, Eq)]
pub(super) struct Saved {
    pub identity: (u64, u64),
    mode: u32,
    contents: Option<Vec<u8>>,
}

impl std::fmt::Debug for Saved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Saved")
            .field("identity", &self.identity)
            .field("mode", &self.mode)
            .field("bytes", &self.contents.as_ref().map(Vec::len))
            .finish()
    }
}

pub(super) type Snapshot = BTreeMap<PathBuf, Saved>;

pub(super) fn snapshot(path: &Path) -> Snapshot {
    let mut entries = BTreeMap::new();
    let meta = fs::symlink_metadata(path).unwrap();

    if meta.is_dir() {
        for child in fs::read_dir(path).unwrap() {
            entries.extend(snapshot(&child.unwrap().path()));
        }
    }

    entries.insert(
        path.to_owned(),
        Saved {
            identity: (meta.dev(), meta.ino()),
            mode: meta.mode(),
            contents: meta.is_file().then(|| fs::read(path).unwrap()),
        },
    );
    entries
}

pub(super) fn allocated(path: &Path) -> u64 {
    let meta = fs::symlink_metadata(path).unwrap();
    let mut bytes = meta.blocks() * 512;

    if meta.is_dir() {
        for child in fs::read_dir(path).unwrap() {
            bytes += allocated(&child.unwrap().path());
        }
    }

    bytes
}
