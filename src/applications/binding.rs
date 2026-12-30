//! Bind only names in the installed arena. A launcher never supplies a path
//! for an OS call. Even the first content read requires a scan-time match.

use crate::platform::{Kind, Meta};
use crate::storage::{AllocId, Node, NodeId, ScanResult, State, locate};
use crate::targets::walk::{self, Leaf, Namespace};
use crate::targets::{CONFIG_LIMIT, ConfigError as Error};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::Arc;

type Observe =
    dyn Fn(&ScanResult, NodeId, bool, &dyn Fn() -> bool) -> Result<String, Error> + Send + Sync;

/// The terminal session installs the native implementation. In-memory
/// harnesses inject a namespace and never fall back to the host.
#[derive(Clone)]
pub struct Reader(Arc<Observe>);

impl std::fmt::Debug for Reader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Application record reader")
    }
}

impl Reader {
    pub(crate) fn new<N: Namespace + Send + Sync + 'static>(ns: N) -> Self {
        Self(Arc::new(move |scan, id, read, stop| {
            let leaf = bind(&ns, scan, id, stop)?;

            if !read {
                return Ok(String::new());
            }

            if leaf.stamp.size > CONFIG_LIMIT {
                return Err(Error::TooLarge);
            }

            walk::check(stop)?;
            let text = ns.read_file(leaf.parent, &leaf.name, &leaf.stamp, &mut |_| {}, stop)?;
            walk::check(stop)?;

            // A verified descriptor can survive a rename of any ancestor.
            // Recheck every component, including the name of the record.
            bind(&ns, scan, id, stop)?;

            if text.len() as u64 != leaf.stamp.size {
                return Err(Error::Changed);
            }

            Ok(text)
        }))
    }

    pub(super) fn read(
        &self,
        scan: &ScanResult,
        id: NodeId,
        stop: &dyn Fn() -> bool,
    ) -> Result<String, Error> {
        (self.0)(scan, id, true, stop)
    }

    pub(super) fn verify(
        &self,
        scan: &ScanResult,
        id: NodeId,
        stop: &dyn Fn() -> bool,
    ) -> Result<(), Error> {
        (self.0)(scan, id, false, stop).map(drop)
    }
}

fn bind<N: Namespace>(
    ns: &N,
    scan: &ScanResult,
    id: NodeId,
    stop: &dyn Fn() -> bool,
) -> Result<Leaf<N::Dir>, Error> {
    walk::check(stop)?;
    let file = scan.node(id);

    if file.kind() != Kind::File || file.state() != State::Scanned || !file.has_meta() {
        return Err(Error::NotRegular);
    }

    let parent = file.parent().ok_or(Error::Binding)?;
    let path = file.path();

    if path.as_os_str().as_bytes().len() >= N::PATH_LIMIT || !path.is_absolute() {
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

    let dirs: Vec<_> = path.ancestors().skip(1).take(walk::MAX_STEPS + 1).collect();

    if dirs.len() > walk::MAX_STEPS {
        return Err(Error::TooLarge);
    }

    let chain: Vec<_> = std::iter::successors(Some(parent), |&n| scan.node(n).parent()).collect();
    let parents = scan.root_parents(tree).ok_or(Error::Incomplete)?;

    if dirs.len() != chain.len() + parents.len() || dirs.last().copied() != Some(Path::new("/")) {
        return Err(Error::Binding);
    }

    for (depth, prefix) in dirs.into_iter().enumerate().rev() {
        walk::check(stop)?;
        let dir = ns.open_dir(prefix).map_err(walk::error)?;
        walk::check(stop)?;
        let actual = walk::stamp(ns.stat_dir(&dir)?)?;

        if actual.kind != Kind::Dir || actual.mode_missing {
            return Err(Error::Binding);
        }

        if let Some(&ancestor) = chain.get(depth) {
            let node = scan.node(ancestor);

            if !node.is_dir()
                || node.state().skipped()
                || !node.has_mode()
                || node.mode() != actual.mode
                || node.object_id() != Some(identity(&actual))
                || node.epoch_birth() != actual.epoch_birth
            {
                return Err(Error::Changed);
            }

            ns.check_mount(&dir, OsStr::new(""), scan.directory_mount(ancestor))?;
        } else {
            let above = depth - chain.len();

            if parents[above] != identity(&actual)
                || scan.root_parent_epoch(tree, above) != actual.epoch_birth
            {
                return Err(Error::Changed);
            }

            if above == 0 {
                ns.check_mount(&dir, OsStr::new(""), scan.parent_mount(scan.node(tree)))?;
            }
        }

        if depth == 0 {
            walk::check(stop)?;
            let name = file.name();
            let meta = ns.stat_at(&dir, name)?.ok_or(Error::Changed)?;
            let stamp = walk::stamp(meta)?;

            check_file(file, &stamp)?;
            ns.check_mount(&dir, name, scan.directory_mount(parent))?;
            return Ok(Leaf {
                parent: dir,
                name: name.into(),
                stamp,
            });
        }
    }

    Err(Error::Binding)
}

fn check_file(file: Node<'_>, stamp: &Meta) -> Result<(), Error> {
    if stamp.kind != Kind::File
        || !file.has_mode()
        || stamp.mode_missing
        || stamp.nlink == 0
        || stamp.nlink != file.nlink()
        || stamp.size != file.logical()
        || stamp.allocated != file.allocated()
        || stamp.ctime != file.ctime_ns()
        || stamp.mtime != file.mtime_ns()
        || stamp.mode != file.mode()
        || file.object_id() != Some(identity(stamp))
        || stamp.epoch_birth != file.epoch_birth()
        || file.is_fs_boundary()
        || file.has_weak_allocation_peer()
        || file.link_group().is_some_and(|links| {
            links.nlink_min != links.nlink_max || links.nlink_max < links.paths
        })
    {
        return Err(Error::Changed);
    }

    Ok(())
}

fn identity(m: &Meta) -> AllocId {
    AllocId {
        dev: m.dev,
        ino: m.ino,
        btime: m.btime,
    }
}
