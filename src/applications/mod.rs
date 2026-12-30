//! Opt-in application evidence for one immutable scan. Keep record contents,
//! declared identities, namespace entries and allocation identities distinct.

mod binding;
mod desktop;
mod discover;
mod locations;
mod plist;

#[cfg(test)]
mod tests;

pub(crate) use binding::Observe;
pub use binding::Reader;
pub(crate) use discover::{Cache, discover};
pub use locations::Locations;

use crate::storage::{NodeId, ScanIdentity, ScanResult};
use crate::targets::ConfigError;
use std::path::PathBuf;

#[derive(Debug)]
pub(crate) struct Catalog {
    pub scan: ScanIdentity,
    pub locations: Locations,
    pub rows: Vec<Row>,
    pub ascending: Vec<usize>,
    pub coverage: Vec<Coverage>,
    pub caches: Vec<Cache>,
    pub limit: Option<Gap>,
}

impl Catalog {
    fn order(&mut self, scan: &ScanResult) {
        let size = |row: &Row| {
            row.measurement
                .node()
                .map(|id| scan.node(id).stats().allocated)
        };

        let compare = |a: &Row, b: &Row, ascending: bool| {
            a.measurement
                .rank()
                .cmp(&b.measurement.rank())
                .then_with(|| {
                    if ascending {
                        size(a).cmp(&size(b))
                    } else {
                        size(b).cmp(&size(a))
                    }
                })
                .then_with(|| a.path.as_os_str().cmp(b.path.as_os_str()))
        };

        self.rows.sort_by(|a, b| compare(a, b, false));
        self.ascending = (0..self.rows.len()).collect();
        self.ascending
            .sort_by(|&a, &b| compare(&self.rows[a], &self.rows[b], true));
    }
}

#[derive(Debug)]
pub(crate) struct Coverage {
    pub issue: Option<&'static str>,
    pub skips: u64,
    pub unreadable: u64,
}

#[derive(Debug)]
pub(crate) struct Row {
    pub path: PathBuf,
    pub measurement: Measurement,
    pub references: Vec<Reference>,
    pub gap: Option<Gap>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Measurement {
    Bundle(NodeId),
    Folder(Option<NodeId>),
    File(NodeId),
    Unresolved,
}

impl Measurement {
    pub(crate) fn node(self) -> Option<NodeId> {
        match self {
            Self::Bundle(id) | Self::File(id) => Some(id),
            Self::Folder(id) => id,
            Self::Unresolved => None,
        }
    }

    fn rank(self) -> u8 {
        match self {
            Self::Bundle(_) | Self::File(_) => 0,
            Self::Folder(Some(_)) => 1,
            Self::Folder(None) | Self::Unresolved => 2,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Reference {
    pub path: PathBuf,
    pub root: usize,
    pub declared: Option<Declaration>,
    pub priority: Option<Priority>,
}

#[derive(Debug)]
pub(crate) enum Declaration {
    Bundle(plist::Bundle),
    Desktop(desktop::Entry),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Priority {
    First,
    Uncertain,
    PossibleNested,
    Shadowed { by: usize, masked: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Gap {
    #[error("Record missing or not scanned")]
    Record,
    #[error("Symlink or special file · not opened")]
    Kind,
    #[error("Excluded or unmeasured record")]
    Skipped,
    #[error("Record exceeds 1 MiB")]
    Oversize,
    #[error("Record inaccessible")]
    Denied,
    #[error("Binary plist or non-UTF-8 metadata unsupported")]
    Binary,
    #[error("Non-UTF-8 launcher unsupported")]
    Encoding,
    #[error("Changed or conflicting scan evidence")]
    Changed,
    #[error("Could not verify the scanned path")]
    Binding,
    #[error("Malformed or unsupported XML plist")]
    Xml,
    #[error("CFBundlePackageType is not APPL")]
    Package,
    #[error("Missing or invalid CFBundleIdentifier")]
    Identifier,
    #[error("Missing or unsafe CFBundleExecutable")]
    Executable,
    #[error("Main file missing, excluded or not a regular file")]
    Main,
    #[error("Malformed or unsupported desktop entry")]
    Desktop,
    #[error("Duplicate or conflicting fields")]
    Ambiguous,
    #[error("Hidden=true · masks lower entries")]
    Hidden,
    #[error("D-Bus activation · Exec may not apply")]
    Dbus,
    #[error("Exec needs one literal absolute path")]
    Exec,
    #[error("Outside selected file locations")]
    Outside,
    #[error("Target missing or not scanned")]
    Missing,
    #[error("Target excluded or unmeasured")]
    Excluded,
    #[error("Target is not a regular application file")]
    Target,
    #[error("Record structure exceeds parser limits")]
    Structure,
    #[error("Record or target exceeds path limits")]
    PathLimit,
    #[error("Discovery limit · 2,048 records")]
    Records,
    #[error("Discovery limit · 65,536 direct entries")]
    Entries,
    #[error("Discovery limit · 16 MiB of records")]
    Bytes,
    #[error("Discovery limit · 262,144 path components")]
    Components,
    #[error("Discovery cancelled")]
    Stopped,
}

impl From<ConfigError> for Gap {
    fn from(error: ConfigError) -> Self {
        match error {
            ConfigError::Inaccessible => Self::Denied,
            ConfigError::Changed => Self::Changed,
            ConfigError::NotRegular => Self::Kind,
            ConfigError::InvalidUtf8 => Self::Encoding,
            ConfigError::TooLarge => Self::PathLimit,
            ConfigError::Cancelled => Self::Stopped,
            _ => Self::Binding,
        }
    }
}
