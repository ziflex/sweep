//! Process findings retain only selected vnode associations.
use super::Index;
use crate::storage::AllocId;
use std::collections::{BTreeSet, HashMap};
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Use {
    WritableDescriptor,
    SharedWritableMapping,
    ReadDescriptor,
    ReadMapping,
    CopyOnWriteMapping,
    WritableMappingUnresolved,
    WorkingDirectory,
    /// The process root (a chroot) is the object: a known use, not a writer.
    RootDirectory,
    Unknown,
    WeakAssociation,
    /// A lock table entry names the object by device and inode only, and
    /// its holder PID may be stale (Linux `/proc/locks`). Positive-only:
    /// as weak as [`Use::WeakAssociation`], and recorded separately so its
    /// origin stays visible. Never supports an absence claim.
    LockAssociation,
}
impl Use {
    pub fn description(self) -> &'static str {
        match self {
            Self::WritableDescriptor => "writable descriptor",
            Self::SharedWritableMapping => "shared writable mapping",
            Self::ReadDescriptor => "read-only descriptor",
            Self::ReadMapping => "mapping without write permission",
            Self::CopyOnWriteMapping => "copy-on-write mapping",
            Self::WritableMappingUnresolved => "writable mapping, sharing unresolved",
            Self::WorkingDirectory => "working directory",
            Self::RootDirectory => "process root directory",
            Self::Unknown => "open resource, access mode unknown",
            Self::WeakAssociation => "possible allocation match, identity incomplete",
            Self::LockAssociation => "file lock listed, identity incomplete",
        }
    }
    pub fn writer(self) -> bool {
        matches!(self, Self::WritableDescriptor | Self::SharedWritableMapping)
    }
    pub fn known_use(self) -> bool {
        !matches!(self, Self::WeakAssociation | Self::LockAssociation)
    }
}
/// A process start time, in the units its platform reports. An observer
/// reads it before and after inspecting a process and compares the two
/// for equality only; the units of one platform never mean anything on
/// another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Start {
    /// Darwin: seconds and microseconds after the Unix epoch.
    Epoch { secs: u64, micros: u64 },
    /// Linux: clock ticks after boot (`/proc/<pid>/stat` field 22).
    BootTicks(u64),
}
impl std::fmt::Display for Start {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Epoch { secs, micros } => write!(f, "{secs}.{micros:06}"),
            Self::BootTicks(ticks) => write!(f, "{ticks} clock ticks after boot"),
        }
    }
}

/// The process a [`ResourceUse`] names, and how far its identity is
/// established. Only [`Holder::Pinned`] carries a start time: a value is
/// never shown for a process that was not pinned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Holder {
    /// The same start time was read before and after the process was
    /// inspected by the shared inventory.
    Pinned { pid: i32, start: Start },
    /// A process number from a source that cannot pin it (Linux
    /// `/proc/locks`): it may name a process that has exited, or another
    /// process that reused the number.
    Unpinned { pid: i32 },
    /// The source names no local process (a Linux open file description
    /// lock, or a lock held through a remote filesystem).
    Unnamed,
}
impl Holder {
    /// The process number, where the source names one.
    pub fn pid(self) -> Option<i32> {
        match self {
            Self::Pinned { pid, .. } | Self::Unpinned { pid } => Some(pid),
            Self::Unnamed => None,
        }
    }
}
impl std::fmt::Display for Holder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pinned { pid, start } => write!(f, "PID {pid} started {start}"),
            Self::Unpinned { pid } => {
                write!(f, "PID {pid} not pinned (may have exited or been reused)")
            }
            Self::Unnamed => f.write_str("no holding process named"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ResourceUse {
    pub holder: Holder,
    pub object: AllocId,
    pub usage: Use,
}
#[derive(Debug, Clone, Default)]
pub struct Coverage {
    pub listed: usize,
    pub identified: usize,
    pub denied: usize,
    pub lost: usize,
    pub incomplete: usize,
    pub unavailable: bool,
}
impl Coverage {
    pub fn partial(&self) -> bool {
        self.unavailable || self.denied + self.lost + self.incomplete > 0
    }
}
pub trait ProcessObserver: Send + Sync {
    fn observe(
        &self,
        index: &Index,
        stop: &dyn Fn() -> bool,
        found: &mut dyn FnMut(usize, ResourceUse),
    ) -> Coverage;
}

/// Counts one failed query: denial, a process that went away, or anything
/// else as incomplete coverage.
pub fn note(c: &mut Coverage, errno: i32) {
    match errno {
        libc::EACCES | libc::EPERM => c.denied += 1,
        libc::ESRCH | libc::EBADF | libc::ENOENT => c.lost += 1,
        _ => c.incomplete += 1,
    }
}

/// One bounded pass over `ids`, shared by the native observers. Each
/// process is pinned by its start identity before and after inspection: a
/// process whose identity cannot be read twice, or changed, is lost and its
/// pending associations are discarded. An association with a weak key (no
/// birth time) is matched by device and inode only and reported as
/// [`Use::WeakAssociation`]; a strong key that matches no reviewed
/// allocation, but matches one without a birth time, is weak too.
pub fn inventory_with(
    ids: &[i32],
    index: &Index,
    stop: &dyn Fn() -> bool,
    found: &mut dyn FnMut(usize, ResourceUse),
    identity_of: impl FnMut(i32) -> Result<Start, i32>,
    inspect: impl FnMut(i32, &mut Coverage, &mut dyn FnMut(AllocId, Use)),
) -> Coverage {
    let inodes = match prepare_inodes(index, ids.len(), stop) {
        Ok(map) => map,
        Err(partial) => return partial,
    };
    inventory_indexed(ids, index, &inodes, stop, found, identity_of, inspect)
}

/// Linux also uses this index to filter descriptors and match locks.
pub(crate) fn inventory_indexed(
    ids: &[i32],
    index: &Index,
    by_inode: &Inodes,
    stop: &dyn Fn() -> bool,
    found: &mut dyn FnMut(usize, ResourceUse),
    mut identity_of: impl FnMut(i32) -> Result<Start, i32>,
    mut inspect: impl FnMut(i32, &mut Coverage, &mut dyn FnMut(AllocId, Use)),
) -> Coverage {
    let mut c = Coverage {
        listed: ids.len(),
        ..Default::default()
    };
    for &pid in ids {
        if stop() {
            c.incomplete += 1;
            break;
        }
        let identity = match identity_of(pid) {
            Ok(s) => s,
            Err(e) => {
                note(&mut c, e);
                continue;
            }
        };
        let mut hits = BTreeSet::new();
        inspect(pid, &mut c, &mut |key, usage| {
            let (owners, usage) = if key.weak() {
                (by_inode.get(&(key.dev, key.ino)), Use::WeakAssociation)
            } else if let Some(owners) = index.get(&key) {
                (Some(owners), usage)
            } else {
                (
                    index.get(&AllocId { btime: 0, ..key }),
                    Use::WeakAssociation,
                )
            };
            if let Some(owners) = owners {
                for &owner in owners {
                    let hit = (
                        owner,
                        ResourceUse {
                            holder: Holder::Pinned {
                                pid,
                                start: identity,
                            },
                            object: key,
                            usage,
                        },
                    );
                    hits.insert(hit);
                }
            }
        });
        if stop() {
            c.incomplete += 1;
            break;
        }
        if identity_of(pid) != Ok(identity) {
            c.lost += 1;
            continue;
        }
        c.identified += 1;
        for (owner, hit) in hits {
            found(owner, hit)
        }
    }
    c
}

pub(crate) type Inodes = HashMap<(u64, u64), Vec<usize>>;
const INDEX_BATCH: usize = 256;

/// Reviewed owners by `(device, inode)`, for keys without a birth time.
pub fn by_inode(index: &Index) -> HashMap<(u64, u64), Vec<usize>> {
    prepare_inodes(index, 0, &|| false).unwrap_or_default()
}

/// Only a complete secondary index can filter resources. On interruption
/// retain the PID count and discard the partial map before any inspection.
pub(crate) fn prepare_inodes(
    index: &Index,
    listed: usize,
    stop: &dyn Fn() -> bool,
) -> Result<Inodes, Coverage> {
    let mut map = Inodes::new();
    let interrupted = || Coverage {
        listed,
        incomplete: 1,
        ..Default::default()
    };
    for (i, (key, owners)) in index.iter().enumerate() {
        if (i + 1).is_multiple_of(INDEX_BATCH) && stop() {
            return Err(interrupted());
        }
        let entry = map.entry((key.dev, key.ino)).or_default();
        for (chunk, group) in owners.chunks(INDEX_BATCH).enumerate() {
            if chunk > 0 && stop() {
                return Err(interrupted());
            }
            entry.extend_from_slice(group);
        }
    }
    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_during_indexing_skips_process_inspection() {
        let key = |ino| AllocId {
            dev: 1,
            ino,
            btime: 2,
        };
        let many_keys = (0..1024).map(|ino| (key(ino), vec![0, 1])).collect();
        let many_owners = Index::from([(key(1), (0..1024).collect())]);
        for index in [many_keys, many_owners] {
            let polls = std::cell::Cell::new(0);
            let coverage = inventory_with(
                &[7, 8],
                &index,
                &|| {
                    polls.set(polls.get() + 1);
                    polls.get() >= 2
                },
                &mut |_, _| panic!("published a partial index"),
                |_| panic!("read a PID while indexing"),
                |_, _, _| panic!("inspected a PID while indexing"),
            );
            assert_eq!(polls.get(), 2);
            assert_eq!(
                (coverage.listed, coverage.identified, coverage.incomplete),
                (2, 0, 1)
            );
        }
    }

    #[test]
    fn pid_reuse_denial_exit_and_large_inventory() {
        let key = AllocId {
            dev: 1,
            ino: 2,
            btime: 3,
        };
        let index = Index::from([(key, vec![0])]);
        let pids: Vec<_> = (1..=10000).collect();
        let mut previous = 0;
        let mut hits = 0;
        let c = inventory_with(
            &pids,
            &index,
            &|| false,
            &mut |_, _| hits += 1,
            |pid| {
                if pid % 4 == 0 {
                    return Err(libc::EPERM);
                }
                let second = previous == pid;
                previous = pid;
                if second && pid % 4 == 1 {
                    return Err(libc::ESRCH);
                }
                // A changed start identity is PID reuse.
                Ok(Start::Epoch {
                    secs: 1,
                    micros: u64::from(second && pid % 4 == 2),
                })
            },
            |_, _, emit| emit(key, Use::WritableDescriptor),
        );
        assert_eq!(
            (c.identified, c.denied, c.lost, hits),
            (2500, 2500, 5000, 2500)
        );
    }

    #[test]
    fn weak_keys_and_weak_reviewed_allocations_never_become_strong() {
        let strong = AllocId {
            dev: 1,
            ino: 2,
            btime: 3,
        };
        let reviewed_weak = AllocId {
            dev: 1,
            ino: 9,
            btime: 0,
        };
        let index = Index::from([(strong, vec![0]), (reviewed_weak, vec![1])]);
        let mut hits = Vec::new();
        let c = inventory_with(
            &[7],
            &index,
            &|| false,
            &mut |owner, r| hits.push((owner, r.usage, r.holder)),
            |_| Ok(Start::BootTicks(5)),
            |_, _, emit| {
                emit(AllocId { btime: 0, ..strong }, Use::SharedWritableMapping);
                emit(
                    AllocId {
                        btime: 4,
                        ..reviewed_weak
                    },
                    Use::WritableDescriptor,
                );
                emit(strong, Use::RootDirectory);
                emit(AllocId { ino: 99, ..strong }, Use::WritableDescriptor);
            },
        );
        hits.sort();
        let pinned = Holder::Pinned {
            pid: 7,
            start: Start::BootTicks(5),
        };
        assert_eq!(
            hits,
            [
                (0, Use::RootDirectory, pinned),
                (0, Use::WeakAssociation, pinned),
                (1, Use::WeakAssociation, pinned),
            ]
        );
        assert_eq!((c.listed, c.identified), (1, 1));
        assert!(!c.partial());
    }

    #[test]
    fn interrupted_inventories_publish_nothing_pending() {
        let key = AllocId {
            dev: 1,
            ino: 2,
            btime: 3,
        };
        let index = Index::from([(key, vec![0])]);
        let polls = std::cell::Cell::new(0);
        let c = inventory_with(
            &[1, 2, 3],
            &index,
            &|| {
                polls.set(polls.get() + 1);
                polls.get() > 1
            },
            &mut |_, _| panic!("published an interrupted process"),
            |_| Ok(Start::BootTicks(1)),
            |_, _, emit| emit(key, Use::WritableDescriptor),
        );
        assert!(c.partial());
        assert_eq!(c.identified, 0);
    }

    /// A start time is shown in its platform's units, and only for a pinned
    /// process: an unpinned or absent holder never shows a start.
    #[test]
    fn holders_show_only_what_was_pinned() {
        let darwin = Holder::Pinned {
            pid: 7,
            start: Start::Epoch {
                secs: 1_766_250_000,
                micros: 42,
            },
        };
        let linux = Holder::Pinned {
            pid: 7,
            start: Start::BootTicks(873_412),
        };
        assert_eq!(darwin.to_string(), "PID 7 started 1766250000.000042");
        assert_eq!(
            linux.to_string(),
            "PID 7 started 873412 clock ticks after boot"
        );
        assert_eq!(
            Holder::Unpinned { pid: 9 }.to_string(),
            "PID 9 not pinned (may have exited or been reused)"
        );
        assert_eq!(Holder::Unnamed.to_string(), "no holding process named");
        assert_eq!(
            [darwin, Holder::Unpinned { pid: 9 }, Holder::Unnamed].map(Holder::pid),
            [Some(7), Some(9), None]
        );
        // The same number in another platform's units is another start.
        assert_ne!(Start::Epoch { secs: 5, micros: 0 }, Start::BootTicks(5));
    }

    #[test]
    fn use_classes() {
        for u in [Use::WeakAssociation, Use::LockAssociation] {
            assert!(!u.known_use() && !u.writer(), "{u:?}");
        }
        assert!(Use::RootDirectory.known_use() && !Use::RootDirectory.writer());
        let mut c = Coverage::default();
        for e in [
            libc::EACCES,
            libc::EPERM,
            libc::ESRCH,
            libc::ENOENT,
            libc::EIO,
        ] {
            note(&mut c, e);
        }
        assert_eq!((c.denied, c.lost, c.incomplete), (2, 2, 1));
    }
}
