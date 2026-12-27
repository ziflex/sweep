//! One plan from one mount inventory (study SCOPE.2): finds home, then
//! chooses the roots. The system's lookups come from the caller, so tests
//! drive the same steps with recorded ones.

use crate::home::{self, Unknown, Walk};
use crate::names::Names;
use crate::scope::{self, Disk, Facts, Look, Plan};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use sweep::platform::Volume;
use sweep::platform::mountinfo::Mount;

/// The plan for this host at one moment, from a single read of its mounts.
#[derive(Debug, PartialEq, Eq)]
pub struct Planned {
    pub plan: Plan,
    /// The resolved home directory, or why its filesystem is not known.
    pub home: Result<PathBuf, Unknown>,
}

/// Plans a Linux scan. Both steps share one answer about each disk. The next
/// plan asks again, because the disk behind a mount can change.
pub fn linux(
    table: &[Mount],
    facts: &impl Facts,
    walk: &impl Walk,
    home: Option<&OsStr>,
) -> Planned {
    let facts = Once::new(facts);
    let home = home::resolve(walk, |at| scope::linux_barrier(table, &facts, at), home);

    Planned {
        plan: scope::linux(table, &facts, home.as_deref().ok()),
        home,
    }
}

/// Everything else a macOS plan looks up. No method is asked about a path at
/// or below an automount or a server.
pub trait Lookups: Walk {
    /// How the directory `dir`, which the search has passed, compares names.
    fn names(&self, dir: &Path) -> Names;

    /// The mount point of the volume that holds the resolved home directory.
    fn volume_of(&self, home: &Path) -> Option<PathBuf>;

    /// Asked only about volumes that qualify otherwise.
    fn look(&self, volume: &Volume) -> Look;
}

/// Plans a macOS scan.
pub fn darwin(volumes: &[Volume], system: &impl Lookups, home: Option<&OsStr>) -> Planned {
    let names = |dir: &Path| system.names(dir);
    let home = home::resolve(system, |at| scope::darwin_barrier(volumes, names, at), home);
    let volume = home.as_ref().ok().and_then(|h| system.volume_of(h));

    Planned {
        plan: scope::darwin(volumes, |v| system.look(v), volume.as_deref()),
        home,
    }
}

/// Facts that are asked about each disk once.
struct Once<'a, F> {
    facts: &'a F,
    disks: RefCell<HashMap<u64, Disk>>,
}

impl<F: Facts> Once<'_, F> {
    fn new(facts: &F) -> Once<'_, F> {
        Once {
            facts,
            disks: RefCell::default(),
        }
    }
}

impl<F: Facts> Facts for Once<'_, F> {
    fn disk(&self, mount: &Mount) -> Disk {
        *self
            .disks
            .borrow_mut()
            .entry(mount.id)
            .or_insert_with(|| self.facts.disk(mount))
    }

    fn look(&self, mount: &Mount) -> Look {
        self.facts.look(mount)
    }
}
