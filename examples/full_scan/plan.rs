//! One plan from one mount inventory (study SCOPE.2): finds home, then
//! chooses the roots. The system's lookups come from the caller, so tests
//! drive the same steps with recorded ones.

use crate::home::{self, Unknown, Walk};
use crate::scope::{self, Disk, Facts, Look, Plan};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::PathBuf;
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
