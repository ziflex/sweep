//! Frozen, ordered locations. A declaration can only point into this scope.

use crate::platform::Platform;
use crate::storage::{NodeId, ScanResult, State};
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_ROOTS: usize = 64;

#[derive(Debug, Clone, Eq)]
pub struct Locations {
    pub(crate) platform: Platform,
    pub(crate) paths: Arc<[PathBuf]>,
    /// Desktop entries in priority order (all bundle roots on Darwin).
    pub(crate) sources: usize,
    // When available the cache home always occupies the last slot. Keep
    // the proposal even when Home is unavailable so Coverage can explain it.
    pub(crate) cache: Option<CacheHome>,
    suggested: bool,
    pub(crate) truncated: bool,
}

impl PartialEq for Locations {
    fn eq(&self, other: &Self) -> bool {
        self.suggested == other.suggested
            && self.truncated == other.truncated
            && self.same_scope(other)
    }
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
            cache: None,
            suggested: true,
            truncated,
        }
    }

    pub(crate) fn same_scope(&self, other: &Self) -> bool {
        self.platform == other.platform
            && self.sources == other.sources
            && self.cache == other.cache
            && same_paths(&self.paths, &other.paths)
    }

    pub(crate) fn files(&self) -> std::ops::Range<usize> {
        self.sources..self.cache_root().unwrap_or(self.paths.len())
    }

    pub(crate) fn cache_root(&self) -> Option<usize> {
        self.cache.as_ref()?.requested.as_ref()?;
        self.paths.len().checked_sub(1)
    }

    pub(crate) fn role(&self, index: usize) -> &'static str {
        if self.cache_root() == Some(index) {
            return "Caches";
        }

        match self.platform {
            Platform::Darwin => "Bundles",
            Platform::Linux if index < self.sources => "Desktop",
            Platform::Linux => "Files",
        }
    }

    pub(crate) fn can_scan(&self) -> bool {
        self.sources != 0 && !self.truncated
    }

    pub(crate) fn full(&self) -> bool {
        self.paths.len() >= MAX_ROOTS
    }

    pub(crate) fn clear(&mut self) {
        self.cache = None;
        self.paths = Arc::default();
        self.sources = 0;
        self.suggested = false;
        self.truncated = false;
    }

    pub(crate) fn remove_last(&mut self) {
        if self.cache_root().is_some() {
            self.cache = None;
        }

        if let Some((_, rest)) = self.paths.split_last() {
            if rest.len() < self.sources {
                self.sources = rest.len();
                self.suggested = false;
            }

            self.paths = rest.into();
        }
    }

    pub(crate) fn include_caches(
        &mut self,
        home: Option<&Path>,
        getenv: &dyn Fn(&str) -> Option<OsString>,
    ) {
        let cache = CacheHome::suggest(self.platform, home, getenv);
        self.set_cache(cache);
    }

    pub(crate) fn exclude_caches(&mut self) {
        if self.cache_root().is_some() {
            self.remove_last();
        }

        self.cache = None;
    }

    fn set_cache(&mut self, mut cache: CacheHome) {
        self.exclude_caches();

        if let Some(path) = &cache.requested {
            if self.full() {
                cache.requested = None;
                cache.note = Some("64 locations maximum · remove one first");
            } else {
                let mut paths = self.paths.to_vec();
                paths.push(path.into());
                self.paths = paths.into();
            }
        }

        self.cache = Some(cache);
    }

    pub(crate) fn add(&mut self, path: PathBuf, files: bool) -> Result<(), &'static str> {
        if !valid(&path) {
            return Err("Use an absolute path without . or ..");
        }

        if self.full() {
            return Err("64 locations maximum");
        }

        let mut paths = self.paths.to_vec();

        if files && self.platform == Platform::Linux {
            paths.insert(self.files().end, path);
        } else {
            paths.insert(self.sources, path);
            self.sources += 1;
            self.suggested = false;
        }

        self.paths = paths.into();
        Ok(())
    }

    /// File locations and edited source lists are explicit. The cache
    /// suggestion remains independent even when the sources were edited.
    pub(crate) fn revised(
        &self,
        home: Option<&Path>,
        getenv: &dyn Fn(&str) -> Option<OsString>,
    ) -> Option<Self> {
        let mut fresh = self.clone();

        if self.suggested && self.platform == Platform::Linux {
            fresh = Self::suggested(self.platform, home, getenv);
            let mut paths = fresh.paths.to_vec();
            paths.extend_from_slice(&self.paths[self.files()]);
            fresh.truncated |= paths.len() > MAX_ROOTS;
            paths.truncate(MAX_ROOTS);
            fresh.paths = paths.into();
        }

        if let Some(active) = &self.cache {
            let cache = CacheHome::suggest(self.platform, home, getenv);

            if self.suggested || active.requested != cache.requested {
                fresh.set_cache(cache);
            } else {
                // Keep the reconfirmed parent if the environment still
                // uses its original spelling.
                fresh.cache = Some(cache);
                fresh.check_resolved_cache(home, getenv);
            }
        }

        (fresh != *self).then_some(fresh)
    }

    pub(crate) fn resolved(
        &self,
        paths: Vec<PathBuf>,
        home: Option<&Path>,
        getenv: &dyn Fn(&str) -> Option<OsString>,
    ) -> Self {
        let mut fresh = Self {
            suggested: false,
            truncated: paths.len() != self.paths.len() || paths.iter().any(|path| !valid(path)),
            paths: paths.into(),
            ..self.clone()
        };
        fresh.check_resolved_cache(home, getenv);
        fresh
    }

    fn check_resolved_cache(
        &mut self,
        home: Option<&Path>,
        getenv: &dyn Fn(&str) -> Option<OsString>,
    ) {
        if self.platform == Platform::Linux
            && let Some(root) = self.cache_root()
            && let Some(cache) = self.cache.as_mut()
            && cache.requested.as_deref() != Some(self.paths[root].as_os_str())
        {
            cache.mixed |= mixed_use(&self.paths[root], home, getenv);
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CacheHome {
    requested: Option<OsString>,
    pub(crate) note: Option<&'static str>,
    pub(crate) mixed: bool,
}

impl CacheHome {
    pub(crate) fn notes(&self) -> impl Iterator<Item = &'static str> {
        self.note.into_iter().chain(
            self.mixed
                .then_some("Cache home also holds data or settings · standard layout unsupported"),
        )
    }

    fn suggest(
        platform: Platform,
        home: Option<&Path>,
        getenv: &dyn Fn(&str) -> Option<OsString>,
    ) -> Self {
        let mut note = None;
        let mut mixed = false;

        let path = match platform {
            Platform::Darwin => home.map(|h| h.join("Library/Caches")),
            Platform::Linux => {
                let configured = getenv("XDG_CACHE_HOME")
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from);

                if configured.as_ref().is_some_and(|p| p.is_relative()) {
                    note = Some("Relative XDG_CACHE_HOME ignored");
                }

                let cache = configured
                    .filter(|p| p.is_absolute())
                    .or_else(|| home.map(|h| h.join(".cache")));
                mixed = cache.as_deref().is_some_and(|p| mixed_use(p, home, getenv));
                cache
            }
        };

        let requested = match path {
            Some(path) if valid(&path) => Some(path.into_os_string()),
            Some(_) => {
                note = Some("Invalid cache home · unavailable");
                None
            }
            None => {
                note = Some(if note.is_some() {
                    "Relative XDG_CACHE_HOME ignored · Home unavailable"
                } else {
                    "Home unavailable · no cache location"
                });
                None
            }
        };

        Self {
            requested,
            note,
            mixed,
        }
    }
}

fn mixed_use(cache: &Path, home: Option<&Path>, getenv: &dyn Fn(&str) -> Option<OsString>) -> bool {
    let xdg = |key: &str, fallback: &str| {
        getenv(key)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| home.map(|h| h.join(fallback)))
    };

    Some(cache) == xdg("XDG_DATA_HOME", ".local/share").as_deref()
        || Some(cache) == xdg("XDG_CONFIG_HOME", ".config").as_deref()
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
