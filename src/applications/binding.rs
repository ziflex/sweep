//! A pool job owns one bounded path and its expected stamps. No job retains
//! the scan, even while the kernel is still serving a cancelled read.

use crate::platform::{Kind, Meta};
use crate::storage::{AllocId, Node, NodeId, ScanResult, State, locate};
use crate::targets::walk::{self, Leaf, Namespace};
use crate::targets::{CONFIG_LIMIT, ConfigError as Error};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The driver schedules a single operation on its existing worker pool.
pub(crate) type Observe<'a> = dyn FnMut(Request) -> Result<String, Error> + 'a;
type Native = dyn Fn(Request, &dyn Fn() -> bool) -> Result<String, Error> + Send + Sync;

/// The terminal session installs the native implementation. In-memory
/// harnesses inject a namespace and never fall back to the host.
#[derive(Clone)]
pub struct Reader(Arc<Native>);

impl std::fmt::Debug for Reader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Application record reader")
    }
}

impl Reader {
    pub(crate) fn new<N: Namespace + Send + Sync + 'static>(ns: N) -> Self {
        Self(Arc::new(move |request, stop| request.perform(&ns, stop)))
    }

    pub(crate) fn observe(
        &self,
        request: Request,
        stop: &dyn Fn() -> bool,
    ) -> Result<String, Error> {
        (self.0)(request, stop)
    }
}

pub(super) enum Access {
    ReadRecord,
    Verify,
}

struct Directory {
    id: AllocId,
    epoch: bool,
    mode: Option<u16>,
    mount: Option<u64>,
}

pub(crate) struct Request {
    access: Access,
    path: PathBuf,
    file: Meta,
    /// Nearest first, including all ancestors up to the filesystem root.
    directories: Vec<Directory>,
    /// The scan records mount evidence through the tree's immediate parent.
    mount_depth: usize,
}

impl Request {
    /// Only names in the immutable arena may reach the native reader. A
    /// declaration can select a node but never supplies an OS path.
    pub(super) fn capture(scan: &ScanResult, id: NodeId, access: Access) -> Result<Self, Error> {
        let file = scan.node(id);

        let stamp = match access {
            Access::Verify if file.is_dir() => {
                if file.state() != State::Scanned || file.is_fs_boundary() || !file.has_mode() {
                    return Err(Error::Changed);
                }

                entry_stamp(file)?
            }
            _ => file_stamp(file)?,
        };

        let parent = file.parent().ok_or(Error::Binding)?;
        let path = file.path();
        let depth = path.ancestors().skip(1).take(walk::MAX_STEPS + 1).count();

        if depth > walk::MAX_STEPS {
            return Err(Error::TooLarge);
        }

        if !path.is_absolute() || path.file_name() != Some(file.name()) {
            return Err(Error::Binding);
        }

        let tree = locate::tree_of(scan, id);

        if scan.root_conflicts.iter().any(|&(root, _)| {
            scan.roots()[root]
                .node
                .is_some_and(|n| locate::tree_of(scan, n) == tree)
        }) {
            return Err(Error::Changed);
        }

        let mut directories = Vec::with_capacity(depth);

        for ancestor in std::iter::successors(Some(parent), |&n| scan.node(n).parent()) {
            let node = scan.node(ancestor);

            if !node.is_dir() || node.state().skipped() || !node.has_mode() {
                return Err(Error::Changed);
            }

            directories.push(Directory {
                id: node.object_id().ok_or(Error::Incomplete)?,
                epoch: node.epoch_birth(),
                mode: Some(node.mode()),
                mount: scan.directory_mount(ancestor),
            });
        }

        let above = scan.root_parents(tree).ok_or(Error::Incomplete)?;

        if directories.len() + above.len() != depth {
            return Err(Error::Binding);
        }

        let mount_depth = directories.len() + 1;
        let parent_mount = scan.parent_mount(scan.node(tree));

        for (i, &id) in above.iter().enumerate() {
            directories.push(Directory {
                id,
                epoch: scan.root_parent_epoch(tree, i),
                mode: None,
                mount: if i == 0 { parent_mount } else { None },
            });
        }

        Ok(Self {
            access,
            path,
            file: stamp,
            directories,
            mount_depth,
        })
    }

    fn perform<N: Namespace>(&self, ns: &N, stop: &dyn Fn() -> bool) -> Result<String, Error> {
        let leaf = self.bind(ns, stop)?;

        if matches!(self.access, Access::Verify) {
            return Ok(String::new());
        }

        if leaf.stamp.size > CONFIG_LIMIT {
            return Err(Error::TooLarge);
        }

        walk::check(stop)?;
        let text = ns.read_file(leaf.parent, &leaf.name, &leaf.stamp, &mut |_| {}, stop)?;
        walk::check(stop)?;

        // A verified descriptor can survive a rename of any ancestor.
        self.bind(ns, stop)?;

        if text.len() as u64 != leaf.stamp.size {
            return Err(Error::Changed);
        }

        Ok(text)
    }

    fn bind<N: Namespace>(&self, ns: &N, stop: &dyn Fn() -> bool) -> Result<Leaf<N::Dir>, Error> {
        if self.path.as_os_str().as_bytes().len() >= N::PATH_LIMIT {
            return Err(Error::TooLarge);
        }

        let mut prefixes = self.path.ancestors().skip(1).collect::<Vec<_>>();

        if prefixes.last().copied() != Some(Path::new("/")) {
            return Err(Error::Binding);
        }

        while let Some(prefix) = prefixes.pop() {
            walk::check(stop)?;
            let depth = prefixes.len();
            let expected = &self.directories[depth];
            let dir = ns.open_dir(prefix).map_err(walk::error)?;
            walk::check(stop)?;
            let actual = walk::stamp(ns.stat_dir(&dir)?)?;

            if actual.kind != Kind::Dir || actual.mode_missing {
                return Err(Error::Binding);
            }

            if expected.id != identity(&actual)
                || expected.epoch != actual.epoch_birth
                || expected.mode.is_some_and(|mode| mode != actual.mode)
            {
                return Err(Error::Changed);
            }

            if depth < self.mount_depth {
                ns.check_mount(&dir, OsStr::new(""), expected.mount)?;
            }

            if depth == 0 {
                walk::check(stop)?;
                let name = self.path.file_name().ok_or(Error::Binding)?;
                let stamp = walk::stamp(ns.stat_at(&dir, name)?.ok_or(Error::Changed)?)?;

                if stamp != self.file {
                    return Err(Error::Changed);
                }

                ns.check_mount(&dir, name, expected.mount)?;
                return Ok(Leaf {
                    parent: dir,
                    name: name.into(),
                    stamp,
                });
            }
        }

        Err(Error::Binding)
    }
}

fn file_stamp(file: Node<'_>) -> Result<Meta, Error> {
    if file.kind() != Kind::File || file.state() != State::Scanned || !file.has_meta() {
        return Err(Error::NotRegular);
    }

    if !file.has_mode()
        || file.nlink() == 0
        || file.is_fs_boundary()
        || file.has_weak_allocation_peer()
        || file.link_group().is_some_and(|links| {
            links.nlink_min != links.nlink_max || links.nlink_max < links.paths
        })
    {
        return Err(Error::Changed);
    }

    entry_stamp(file)
}

// Directory observations bind identity and mode only. Their changing
// contents are described by the scan, never reread by this job.
fn entry_stamp(file: Node<'_>) -> Result<Meta, Error> {
    let id = file.file_id();
    walk::stamp(Meta {
        kind: file.kind(),
        dev: id.dev,
        ino: id.ino,
        nlink: file.nlink(),
        size: file.logical(),
        allocated: file.allocated(),
        mtime: file.mtime_ns(),
        ctime: file.ctime_ns(),
        btime: file.btime_ns(),
        epoch_birth: file.epoch_birth(),
        mode: file.mode(),
        ..Meta::default()
    })
}

fn identity(m: &Meta) -> AllocId {
    AllocId {
        dev: m.dev,
        ino: m.ino,
        btime: m.btime,
    }
}
