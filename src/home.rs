//! HOME is an input to scope and discovery, never an account identity.
//! Capture once per session or independent passive observation.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Home(Result<PathBuf, Unavailable>);

#[derive(Debug, Clone, Copy, thiserror::Error)]
pub(crate) enum Unavailable {
    #[error("HOME is unset. Set HOME to an absolute path.")]
    Unset,
    #[error("HOME is empty. Set HOME to an absolute path.")]
    Empty,
    #[error("HOME is relative. Set HOME to an absolute path.")]
    Relative,
}

impl Home {
    /// Preserve native bytes. Only the filesystem can decide whether the path exists.
    pub fn new(value: Option<OsString>) -> Self {
        match value {
            None => Self(Err(Unavailable::Unset)),
            Some(value) => PathBuf::from(value).into(),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.0.as_deref().ok()
    }

    pub(crate) fn require(&self) -> Result<&Path, Unavailable> {
        self.0.as_deref().map_err(|e| *e)
    }

    pub(crate) fn expand(&self, path: &Path) -> Result<PathBuf, Unavailable> {
        match suffix(path.as_os_str().as_bytes()) {
            Some(rest) => Ok(join(self.require()?, rest)),
            None => Ok(path.to_owned()),
        }
    }
}

impl From<PathBuf> for Home {
    fn from(path: PathBuf) -> Self {
        Self(if path.as_os_str().is_empty() {
            Err(Unavailable::Empty)
        } else if path.is_absolute() {
            Ok(path)
        } else {
            Err(Unavailable::Relative)
        })
    }
}

impl From<&str> for Home {
    fn from(path: &str) -> Self {
        PathBuf::from(path).into()
    }
}

/// Scan-owned inputs for exact replay. JSON v1 carries display strings only.
#[derive(Debug)]
pub(crate) struct HomeExclusions {
    pub home: PathBuf,
    pub patterns: Vec<String>,
}

/// A second leading slash would cause Path::join to discard the base.
/// Only consume the separators immediately after a standalone tilde.
pub(crate) fn suffix(path: &[u8]) -> Option<&[u8]> {
    let rest = path.strip_prefix(b"~")?;

    if !rest.is_empty() && !rest.starts_with(b"/") {
        return None;
    }

    let start = rest.iter().position(|&b| b != b'/').unwrap_or(rest.len());
    Some(&rest[start..])
}

pub(crate) fn join(home: &Path, suffix: &[u8]) -> PathBuf {
    if suffix.is_empty() {
        home.to_owned()
    } else {
        home.join(OsStr::from_bytes(suffix))
    }
}
