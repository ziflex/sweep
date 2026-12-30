//! Frozen, ordered locations. A declaration can only point into this scope.

use crate::platform::Platform;
use crate::storage::{NodeId, ScanResult, State};
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_ROOTS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locations {
    pub(crate) platform: Platform,
    pub(crate) paths: Arc<[PathBuf]>,
    /// Desktop entries in priority order (all bundle roots on Darwin).
    pub(crate) sources: usize,
    suggested: bool,
    pub(crate) truncated: bool,
}

impl Locations {
    pub(crate) fn suggested(
        platform: Platform,
        home: Option<&Path>,
        getenv: &dyn Fn(&str) -> Option<OsString>,
    ) -> Self {
        let mut paths = Vec::new();
        let mut truncated = false;

        match platform {
            Platform::Darwin => {
                paths.push(PathBuf::from("/Applications"));
                paths.extend(home.map(|h| h.join("Applications")));
            }
            Platform::Linux => {
                let user = getenv("XDG_DATA_HOME")
                    .map(PathBuf::from)
                    .filter(|path| path.is_absolute())
                    .or_else(|| home.map(|h| h.join(".local/share")));
                let dirs = getenv("XDG_DATA_DIRS")
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "/usr/local/share:/usr/share".into());

                for base in user.into_iter().chain(std::env::split_paths(&dirs)) {
                    if !base.is_absolute() {
                        continue;
                    }

                    if paths.len() == MAX_ROOTS {
                        truncated = true;
                        break;
                    }

                    paths.push(base.join("applications"));
                }
            }
        }

        paths.retain(|p| {
            let keep = valid(p);
            truncated |= !keep;
            keep
        });

        Self {
            platform,
            sources: paths.len(),
            paths: paths.into(),
            suggested: true,
            truncated,
        }
    }

    pub(crate) fn role(&self, index: usize) -> &'static str {
        match self.platform {
            Platform::Darwin => "Bundles",
            Platform::Linux if index < self.sources => "Desktop",
            Platform::Linux => "Files",
        }
    }

    pub(crate) fn can_scan(&self) -> bool {
        self.sources != 0 && !self.truncated
    }

    pub(crate) fn clear(&mut self) {
        self.paths = Arc::default();
        self.sources = 0;
        self.suggested = false;
        self.truncated = false;
    }

    pub(crate) fn remove_last(&mut self) {
        if let Some((_, rest)) = self.paths.split_last() {
            if rest.len() < self.sources {
                self.sources = rest.len();
                self.suggested = false;
            }

            self.paths = rest.into();
        }
    }

    pub(crate) fn add(&mut self, path: PathBuf, files: bool) -> Result<(), &'static str> {
        if !valid(&path) {
            return Err("Use an absolute path without . or ..");
        }

        if self.paths.len() >= MAX_ROOTS {
            return Err("64 locations maximum");
        }

        let mut paths = self.paths.to_vec();

        if files && self.platform == Platform::Linux {
            paths.push(path);
        } else {
            paths.insert(self.sources, path);
            self.sources += 1;
            self.suggested = false;
        }

        self.paths = paths.into();
        Ok(())
    }

    /// File locations are always explicit. Recheck only unedited XDG suggestions.
    pub(crate) fn revised(
        &self,
        home: Option<&Path>,
        getenv: &dyn Fn(&str) -> Option<OsString>,
    ) -> Option<Self> {
        if !self.suggested || self.platform != Platform::Linux {
            return None;
        }

        let mut fresh = Self::suggested(self.platform, home, getenv);
        let mut paths = fresh.paths.to_vec();
        paths.extend_from_slice(&self.paths[self.sources..]);
        fresh.truncated |= paths.len() > MAX_ROOTS;
        paths.truncate(MAX_ROOTS);
        fresh.paths = paths.into();

        (fresh.sources != self.sources
            || fresh.truncated != self.truncated
            || !same_paths(&fresh.paths, &self.paths))
        .then_some(fresh)
    }

    pub(crate) fn resolved(&self, paths: Vec<PathBuf>) -> Self {
        Self {
            suggested: false,
            truncated: paths.len() != self.paths.len() || paths.iter().any(|path| !valid(path)),
            paths: paths.into(),
            ..self.clone()
        }
    }

    pub(crate) fn check_request(&self, scan: &ScanResult) -> Result<(), &'static str> {
        if !self.can_scan()
            || !self
                .paths
                .iter()
                .map(|p| p.as_os_str())
                .eq(scan.roots().iter().map(|r| r.requested.as_os_str()))
        {
            return Err("Unexpected application locations");
        }

        Ok(())
    }

    /// A covered nested directory may have been matched by identity at a
    /// different name. Its old role must never follow that rename.
    pub(crate) fn confirmed_node(&self, scan: &ScanResult, index: usize) -> Option<NodeId> {
        let id = scan.roots()[index].node?;
        (scan.node(id).path().as_os_str() == self.paths[index].as_os_str()).then_some(id)
    }

    pub(crate) fn check(&self, scan: &ScanResult) -> Result<(), &'static str> {
        self.check_request(scan)?;

        if !(0..self.paths.len())
            .filter_map(|i| self.confirmed_node(scan, i))
            .any(|id| {
                let n = scan.node(id);
                n.is_dir()
                    && (n.state() == State::Scanned
                        || (n.state() == State::Unreadable && n.child_count() > 0))
            })
        {
            return Err("No readable locations");
        }

        Ok(())
    }
}

fn valid(path: &Path) -> bool {
    let bytes = path.as_os_str().as_bytes();
    path.is_absolute()
        && bytes.len() <= 4096
        && !bytes.contains(&0)
        && !bytes.split(|&b| b == b'/').any(|s| s == b"." || s == b"..")
}

fn same_paths(left: &[PathBuf], right: &[PathBuf]) -> bool {
    left.iter()
        .map(|p| p.as_os_str())
        .eq(right.iter().map(|p| p.as_os_str()))
}
