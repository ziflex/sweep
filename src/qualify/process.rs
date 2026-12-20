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
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ResourceUse {
    pub pid: i32,
    pub start: (u64, u64),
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
    mut identity_of: impl FnMut(i32) -> Result<(u64, u64), i32>,
    mut inspect: impl FnMut(i32, &mut Coverage, &mut dyn FnMut(AllocId, Use)),
) -> Coverage {
    let mut c = Coverage {
        listed: ids.len(),
        ..Default::default()
    };
    let by_inode = by_inode(index);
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
                            pid,
                            start: identity,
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

/// Reviewed owners by `(device, inode)`, for keys without a birth time.
pub fn by_inode(index: &Index) -> HashMap<(u64, u64), Vec<usize>> {
    index.keys().fold(HashMap::new(), |mut map, key| {
        map.entry((key.dev, key.ino))
            .or_default()
            .extend_from_slice(&index[key]);
        map
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
                Ok((1, u64::from(second && pid % 4 == 2)))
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
            &mut |owner, r| hits.push((owner, r.usage, r.start)),
            |_| Ok((5, 0)),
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
        assert_eq!(
            hits,
            [
                (0, Use::RootDirectory, (5, 0)),
                (0, Use::WeakAssociation, (5, 0)),
                (1, Use::WeakAssociation, (5, 0)),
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
            |_| Ok((1, 0)),
            |_, _, emit| emit(key, Use::WritableDescriptor),
        );
        assert!(c.partial());
        assert_eq!(c.identified, 0);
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
