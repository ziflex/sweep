//! In-memory [`Provider`] with fault injection, used by tests and benchmarks.
//!
//! Supports hard links, symbolic links, directory aliases (two names for one
//! directory identity, like APFS firmlinks or HFS+ directory hard links),
//! extra devices (mount points), case-insensitive lookup, per-path errors,
//! entries that vanish between listing and `lstat`, mid-listing failures,
//! runtime mutation (rename, replace with symlink) and **gates**: a gated
//! directory blocks inside `open_dir` (a gated root, with
//! [`MemFs::gate_resolve`], inside `resolve_root`) until the test releases
//! it, which lets
//! tests reproduce races deterministically, without sleeps.
//!
//! Listing order is deliberately not sorted, so the scanner's own ordering is
//! what tests observe.

use crate::platform::{
    DirReader, ErrClass, FileId, FsError, Kind, Listing, Meta, Provider, Resolved, RootEvidence,
    SpecialEvidence, SysOp,
};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// Timestamp given to every MemFs entry: 2024-01-02T03:04:05Z.
pub const MEMFS_TIME_NS: i64 = 1_704_164_645 * 1_000_000_000;

#[derive(Debug, Clone)]
struct MNode {
    meta: Meta,
    special: SpecialEvidence,
    children: BTreeMap<Vec<u8>, usize>,
    target: Vec<u8>,
}

#[derive(Debug, Default)]
struct Faults {
    open: HashMap<Vec<u8>, FsError>,
    lstat: HashMap<Vec<u8>, i32>,
    /// Entry is listed but `lstat` reports ENOENT (vanished in between).
    vanish: HashMap<Vec<u8>, ()>,
    /// Listing fails with errno after this many entries.
    fail_after: HashMap<Vec<u8>, (usize, i32)>,
    /// `open_dir` panics (a provider bug the scanner must survive).
    panic_open: HashMap<Vec<u8>, ()>,
}

#[derive(Debug)]
struct Gate {
    entered: Sender<()>,
    release: Receiver<()>,
}

/// Handle returned by [`MemFs::gate`].
#[derive(Debug)]
pub struct GateHandle {
    /// Receives one message each time a reader reaches the gate.
    pub entered: Receiver<()>,
    release: Option<Sender<()>>,
}

impl GateHandle {
    /// Lets every current and future reader through.
    pub fn release(&mut self) {
        self.release.take();
    }
}

/// Counters observed by tests.
#[derive(Debug, Default)]
pub struct MemStats {
    /// Directory and file observations by the injected application namespace.
    pub application_lookups: AtomicUsize,
    /// Every provider entry point, including non-directory reads.
    #[cfg(test)]
    pub(crate) reads: AtomicUsize,
    /// Attempts to open a pipe, including ones rejected as non-directories.
    #[cfg(test)]
    pub(crate) pipe_opens: AtomicUsize,
    #[cfg(test)]
    pub(crate) socket_opens: AtomicUsize,
    pub opens: AtomicUsize,
    pub open_now: AtomicUsize,
    pub open_max: AtomicUsize,
}

/// The in-memory filesystem.
#[derive(Debug)]
pub struct MemFs {
    nodes: Mutex<Vec<MNode>>,
    faults: Mutex<Faults>,
    gates: Mutex<HashMap<Vec<u8>, Gate>>,
    /// Gates in `resolve_root`, keyed by the path as requested.
    resolve_gates: Mutex<HashMap<Vec<u8>, Gate>>,
    case_insensitive: bool,
    normalization_insensitive: bool,
    next_ino: AtomicUsize,
    opened: Mutex<Vec<Vec<u8>>>,
    pub stats: Arc<MemStats>,
}

impl Default for MemFs {
    fn default() -> Self {
        MemFs::new()
    }
}

fn split(path: &[u8]) -> Vec<&[u8]> {
    path.split(|&b| b == b'/')
        .filter(|c| !c.is_empty() && *c != b".")
        .collect()
}

fn bytes(p: &Path) -> &[u8] {
    p.as_os_str().as_bytes()
}

fn err(sys: SysOp, errno: i32) -> FsError {
    FsError::os(sys, errno)
}

impl MemFs {
    /// An empty filesystem: `/` on device 1.
    pub fn new() -> MemFs {
        let root = MNode {
            meta: dir_meta(1, 1),
            special: SpecialEvidence::None,
            children: BTreeMap::new(),
            target: Vec::new(),
        };
        MemFs {
            nodes: Mutex::new(vec![root]),
            faults: Mutex::default(),
            gates: Mutex::default(),
            resolve_gates: Mutex::default(),
            case_insensitive: false,
            normalization_insensitive: false,
            next_ino: AtomicUsize::new(2),
            opened: Mutex::default(),
            stats: Arc::default(),
        }
    }

    /// The regular-file contents are supplied separately so tests can
    /// synchronize a replacement between the scan and a descriptor read.
    pub fn application_reader(
        self: &Arc<Self>,
        read: impl Fn(&Path, &dyn Fn() -> bool) -> Result<String, crate::targets::ConfigError>
        + Send
        + Sync
        + 'static,
    ) -> crate::applications::Reader {
        crate::applications::Reader::new(ApplicationNamespace {
            fs: self.clone(),
            read,
        })
    }

    /// Name lookup ignores ASCII case (like default APFS).
    pub fn case_insensitive(mut self) -> MemFs {
        self.case_insensitive = true;
        self
    }

    /// Name lookup treats the decomposed `e` + U+0301 and the precomposed
    /// `é` as equal: a minimal stand-in for APFS normalisation-insensitivity.
    pub fn normalization_insensitive(mut self) -> MemFs {
        self.normalization_insensitive = true;
        self
    }

    /// Blocks while `path` (exactly as given) is gated in `gates`.
    fn pass_gate(&self, gates: &Mutex<HashMap<Vec<u8>, Gate>>, path: &[u8]) {
        let gate = {
            let g = gates.lock().unwrap();
            g.get(path).map(|g| (g.entered.clone(), g.release.clone()))
        };
        if let Some((entered, release)) = gate {
            let _ = entered.try_send(());
            // Blocks until the handle is released (sender dropped).
            let _ = release.recv();
        }
    }

    /// Paths opened by `open_dir`, in order.
    pub fn opened(&self) -> Vec<Vec<u8>> {
        self.opened.lock().unwrap().clone()
    }

    fn fold(&self, name: &[u8]) -> Vec<u8> {
        let mut v = name.to_vec();
        if self.normalization_insensitive {
            let mut out = Vec::with_capacity(v.len());
            let mut i = 0;
            while i < v.len() {
                if v[i..].starts_with(b"e\xcc\x81") {
                    out.extend_from_slice("\u{e9}".as_bytes());
                    i += 3;
                } else {
                    out.push(v[i]);
                    i += 1;
                }
            }
            v = out;
        }
        if self.case_insensitive {
            v.make_ascii_lowercase();
        }
        v
    }

    fn nodes(&self) -> MutexGuard<'_, Vec<MNode>> {
        self.nodes.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lookup(&self, nodes: &[MNode], dir: usize, name: &[u8]) -> Option<usize> {
        self.lookup_entry(nodes, dir, name).map(|(i, _)| i)
    }

    /// Like [`MemFs::lookup`], also returning the stored (canonical) name.
    fn lookup_entry(&self, nodes: &[MNode], dir: usize, name: &[u8]) -> Option<(usize, Vec<u8>)> {
        let d = &nodes[dir];
        if let Some(&i) = d.children.get(name) {
            return Some((i, name.to_vec()));
        }
        if self.case_insensitive || self.normalization_insensitive {
            let want = self.fold(name);
            return d
                .children
                .iter()
                .find(|(k, _)| self.fold(k) == want)
                .map(|(k, &v)| (v, k.clone()));
        }
        None
    }

    /// Walks `path`. `follow_intermediate`: follow symlinks in non-final
    /// components (realpath-like); otherwise any symlink fails with ELOOP.
    /// Returns (node, parent node, canonical path bytes).
    fn walk(
        &self,
        nodes: &[MNode],
        path: &[u8],
        follow_intermediate: bool,
        sys: SysOp,
    ) -> Result<(usize, Vec<u8>), FsError> {
        self.walk_ex(nodes, path, follow_intermediate, false, sys)
    }

    fn walk_ex(
        &self,
        nodes: &[MNode],
        path: &[u8],
        follow_intermediate: bool,
        follow_last: bool,
        sys: SysOp,
    ) -> Result<(usize, Vec<u8>), FsError> {
        let mut stack: Vec<(usize, Vec<u8>)> = vec![(0, b"/".to_vec())];
        let mut comps: Vec<Vec<u8>> = split(path).into_iter().map(|c| c.to_vec()).collect();
        comps.reverse();
        let mut hops = 0;
        while let Some(c) = comps.pop() {
            let (cur, cur_path) = stack.last().cloned().unwrap_or((0, b"/".to_vec()));
            if c == b".." {
                if stack.len() > 1 {
                    stack.pop();
                }
                continue;
            }
            if nodes[cur].meta.kind != Kind::Dir {
                return Err(err(sys, libc::ENOTDIR));
            }
            let Some(next) = self.lookup(nodes, cur, &c) else {
                return Err(err(sys, libc::ENOENT));
            };
            let is_last = comps.is_empty();
            if nodes[next].meta.kind == Kind::Symlink && (!is_last || follow_last) {
                if !follow_intermediate {
                    return Err(err(sys, libc::ELOOP));
                }
                hops += 1;
                if hops > 32 {
                    return Err(err(sys, libc::ELOOP));
                }
                let target = nodes[next].target.clone();
                if target.starts_with(b"/") {
                    stack.truncate(1);
                }
                let mut tc: Vec<Vec<u8>> = split(&target).into_iter().map(|c| c.to_vec()).collect();
                tc.reverse();
                comps.extend(tc);
                continue;
            }
            let mut p = cur_path.clone();
            if p.last() != Some(&b'/') {
                p.push(b'/');
            }
            p.extend_from_slice(&c);
            stack.push((next, p));
        }
        let (n, p) = stack.pop().unwrap_or((0, b"/".to_vec()));
        Ok((n, p))
    }

    fn parent_and_name<'p>(&self, nodes: &[MNode], path: &'p [u8]) -> (usize, &'p [u8]) {
        let comps = split(path);
        let (name, parents) = comps.split_last().expect("path must not be /");
        let mut cur = 0;
        for c in parents {
            cur = self
                .lookup(nodes, cur, c)
                .unwrap_or_else(|| panic!("missing parent {}", String::from_utf8_lossy(c)));
        }
        (cur, name)
    }

    fn insert(&self, path: &str, meta: Meta, target: &[u8]) -> u64 {
        self.insert_raw(path.as_bytes(), meta, target)
    }

    fn insert_raw(&self, path: &[u8], meta: Meta, target: &[u8]) -> u64 {
        self.insert_entry(path, meta, target, SpecialEvidence::None)
    }

    fn insert_entry(
        &self,
        path: &[u8],
        mut meta: Meta,
        target: &[u8],
        special: SpecialEvidence,
    ) -> u64 {
        let mut nodes = self.nodes();
        let (parent, name) = self.parent_and_name(&nodes, path);
        meta.dev = if meta.dev == 0 {
            nodes[parent].meta.dev
        } else {
            meta.dev
        };
        meta.ino = self.next_ino.fetch_add(1, Ordering::Relaxed) as u64;
        let ino = meta.ino;
        let idx = nodes.len();
        nodes.push(MNode {
            meta,
            special,
            children: BTreeMap::new(),
            target: target.to_vec(),
        });
        nodes[parent].children.insert(name.to_vec(), idx);
        ino
    }

    /// Creates every missing directory of `path`.
    pub fn mkdir_all(&self, path: &str) -> &MemFs {
        self.mkdir_all_raw(path.as_bytes())
    }

    /// Creates directories whose names may be arbitrary bytes.
    pub fn mkdir_all_raw(&self, path: &[u8]) -> &MemFs {
        let mut built = Vec::new();
        for c in split(path) {
            built.push(b'/');
            built.extend_from_slice(c);
            let exists = {
                let nodes = self.nodes();
                self.walk(&nodes, &built, false, SysOp::Lstat).is_ok()
            };
            if !exists {
                self.insert_raw(&built, dir_meta(0, 0), b"");
            }
        }
        self
    }

    /// Creates a regular file (and its parent directories).
    pub fn file(&self, path: &str, logical: u64, allocated: u64) -> &MemFs {
        if let Some((parent, _)) = path.rsplit_once('/')
            && !parent.is_empty()
        {
            self.mkdir_all(parent);
        }
        let m = Meta {
            kind: Kind::File,
            mode: 0o644,
            nlink: 1,
            size: logical,
            allocated,
            ..times()
        };
        self.insert(path, m, b"");
        self
    }

    /// Creates a regular file whose name may be any bytes (parent must exist).
    pub fn file_raw(&self, path: &[u8], logical: u64, allocated: u64) -> &MemFs {
        let m = Meta {
            kind: Kind::File,
            mode: 0o644,
            nlink: 1,
            size: logical,
            allocated,
            ..times()
        };
        self.insert_raw(path, m, b"");
        self
    }

    /// Creates an unsupported special entry.
    pub fn other(&self, path: &str) -> &MemFs {
        self.special(path, SpecialEvidence::None)
    }

    /// Creates a named pipe with positive no-follow metadata.
    pub fn fifo(&self, path: &str) -> &MemFs {
        self.special(path, SpecialEvidence::Fifo)
    }

    /// Creates a Unix socket with positive no-follow metadata.
    pub fn socket(&self, path: &str) -> &MemFs {
        self.special(path, SpecialEvidence::Socket)
    }

    fn special(&self, path: &str, special: SpecialEvidence) -> &MemFs {
        let m = Meta {
            kind: Kind::Other,
            mode: 0o644,
            nlink: 1,
            ..times()
        };
        self.insert_entry(path.as_bytes(), m, b"", special);
        self
    }

    /// Creates a symbolic link (size = target length, 0 allocated).
    pub fn symlink(&self, path: &str, target: &str) -> &MemFs {
        if let Some((parent, _)) = path.rsplit_once('/')
            && !parent.is_empty()
        {
            self.mkdir_all(parent);
        }
        let m = Meta {
            kind: Kind::Symlink,
            mode: 0o755,
            nlink: 1,
            size: target.len() as u64,
            ..times()
        };
        self.insert(path, m, target.as_bytes());
        self
    }

    /// Adds another name for an existing entry. For files this is a hard
    /// link (link counts updated); for directories an alias of the same
    /// identity (firmlink-like).
    pub fn link(&self, existing: &str, new: &str) -> &MemFs {
        if let Some((parent, _)) = new.rsplit_once('/')
            && !parent.is_empty()
        {
            self.mkdir_all(parent);
        }
        let mut nodes = self.nodes();
        let (idx, _) = self
            .walk(&nodes, existing.as_bytes(), false, SysOp::Lstat)
            .expect("link source");
        let (parent, name) = self.parent_and_name(&nodes, new.as_bytes());
        nodes[parent].children.insert(name.to_vec(), idx);
        if nodes[idx].meta.kind != Kind::Dir {
            nodes[idx].meta.nlink += 1;
        }
        drop(nodes);
        self
    }

    /// Sets the link count of an entry as reported (without adding names).
    pub fn set_nlink(&self, path: &str, nlink: u32) -> &MemFs {
        let mut nodes = self.nodes();
        let (idx, _) = self
            .walk(&nodes, path.as_bytes(), false, SysOp::Lstat)
            .expect("path");
        nodes[idx].meta.nlink = nlink;
        drop(nodes);
        self
    }

    /// Creates a directory on another device (a mount point).
    pub fn mount(&self, path: &str, dev: u64) -> &MemFs {
        if let Some((parent, _)) = path.rsplit_once('/')
            && !parent.is_empty()
        {
            self.mkdir_all(parent);
        }
        self.insert(path, dir_meta(dev, 0), b"");
        self
    }

    /// Creates a directory the kernel reports as a mount point on the
    /// **same** device as its parent (a bind or nullfs-style mount, a
    /// volume mounted again): the device id alone does not reveal it.
    pub fn mount_same_device(&self, path: &str) -> &MemFs {
        if let Some((parent, _)) = path.rsplit_once('/')
            && !parent.is_empty()
        {
            self.mkdir_all(parent);
        }
        let mut m = dir_meta(0, 0);
        m.mount_point = true;
        self.insert(path, m, b"");
        self
    }

    /// Creates a regular file the kernel reports as mounted over its name
    /// (a bind-mounted file, Linux only). `dev` 0 keeps the parent's
    /// device (a bind mount within one filesystem); another value is a
    /// file from another filesystem, such as a mounted `/dev/null`.
    pub fn mount_leaf(&self, path: &str, dev: u64, logical: u64, allocated: u64) -> &MemFs {
        if let Some((parent, _)) = path.rsplit_once('/')
            && !parent.is_empty()
        {
            self.mkdir_all(parent);
        }
        let m = Meta {
            kind: Kind::File,
            mode: 0o644,
            dev,
            nlink: 1,
            size: logical,
            allocated,
            mount_point: true,
            ..times()
        };
        self.insert(path, m, b"");
        self
    }

    /// Opening the directory fails with `errno`.
    pub fn fail_open(&self, path: &str, errno: i32) -> &MemFs {
        self.fail_open_with(path, err(SysOp::Open, errno))
    }

    /// Opening the directory fails with `e`, for refusals that are not an
    /// OS error (such as [`FsError::automount_not_triggered`]).
    pub fn fail_open_with(&self, path: &str, e: FsError) -> &MemFs {
        self.faults
            .lock()
            .unwrap()
            .open
            .insert(path.as_bytes().to_vec(), e);
        self
    }

    /// `lstat` of the entry fails with `errno` (both as a listing entry and
    /// through [`Provider::lstat`] / root resolution).
    pub fn fail_lstat(&self, path: &str, errno: i32) -> &MemFs {
        self.faults
            .lock()
            .unwrap()
            .lstat
            .insert(path.as_bytes().to_vec(), errno);
        self
    }

    /// The entry is listed by its directory but has vanished by `lstat` time.
    pub fn vanish_on_lstat(&self, path: &str) -> &MemFs {
        self.faults
            .lock()
            .unwrap()
            .vanish
            .insert(path.as_bytes().to_vec(), ());
        self
    }

    /// Listing the directory fails with `errno` after `n` entries.
    pub fn fail_listing_after(&self, path: &str, n: usize, errno: i32) -> &MemFs {
        self.faults
            .lock()
            .unwrap()
            .fail_after
            .insert(path.as_bytes().to_vec(), (n, errno));
        self
    }

    /// `open_dir(path)` panics: a provider bug that the scanner turns into
    /// an error on that directory.
    pub fn panic_on_open(&self, path: &str) -> &MemFs {
        self.faults
            .lock()
            .unwrap()
            .panic_open
            .insert(path.as_bytes().to_vec(), ());
        self
    }

    /// Report these permission bits without simulating kernel access checks.
    pub fn set_mode(&self, path: &str, mode: u16) -> &MemFs {
        let mut nodes = self.nodes();
        let (idx, _) = self
            .walk(&nodes, path.as_bytes(), false, SysOp::Lstat)
            .expect("path");
        nodes[idx].meta.mode = mode;
        self
    }

    /// Set just the modification timestamp, preserving all identity evidence.
    pub fn set_mtime(&self, path: &str, mtime: i64) -> &MemFs {
        let mut nodes = self.nodes();
        let (idx, _) = self
            .walk(&nodes, path.as_bytes(), false, SysOp::Lstat)
            .expect("path");
        nodes[idx].meta.mtime = mtime;
        drop(nodes);
        self
    }

    /// Sets the reported birth time (0: not reported by the filesystem).
    pub fn set_btime(&self, path: &str, btime: i64) -> &MemFs {
        let mut nodes = self.nodes();
        let (idx, _) = self
            .walk(&nodes, path.as_bytes(), false, SysOp::Lstat)
            .expect("path");
        nodes[idx].meta.btime = btime;
        nodes[idx].meta.epoch_birth = false;
        drop(nodes);
        self
    }

    /// Models a file or directory whose creation and modification times were
    /// both explicitly reported as the Unix epoch.
    pub fn reported_epoch(&self, path: &str) -> &MemFs {
        let mut nodes = self.nodes();
        let (idx, _) = self
            .walk(&nodes, path.as_bytes(), false, SysOp::Lstat)
            .expect("path");
        let meta = &mut nodes[idx].meta;
        assert!(matches!(meta.kind, Kind::File | Kind::Dir));
        meta.btime = 0;
        meta.mtime = 0;
        meta.epoch_birth = true;
        drop(nodes);
        self
    }

    /// Replaces the entry at `path` with a new object that reuses its inode
    /// number (different birth time, the size given), as a filesystem may
    /// after a delete and create.
    pub fn reuse_inode(&self, path: &str, allocated: u64) {
        let mut nodes = self.nodes();
        let (idx, _) = self
            .walk(&nodes, path.as_bytes(), false, SysOp::Lstat)
            .expect("path");
        let mut meta = nodes[idx].meta;
        meta.btime += 1_000_000_000;
        meta.epoch_birth = false;
        meta.nlink = 1;
        meta.size = allocated;
        meta.allocated = allocated;
        let (p, name) = self.parent_and_name(&nodes, path.as_bytes());
        let new = nodes.len();
        let special = nodes[idx].special;

        nodes.push(MNode {
            meta,
            special,
            children: BTreeMap::new(),
            target: Vec::new(),
        });
        nodes[p].children.insert(name.to_vec(), new);
    }

    /// Rewrites a file in place: same object, new size and times.
    pub fn modify(&self, path: &str, allocated: u64) {
        let mut nodes = self.nodes();
        let (idx, _) = self
            .walk(&nodes, path.as_bytes(), false, SysOp::Lstat)
            .expect("path");
        let m = &mut nodes[idx].meta;
        m.size = allocated;
        m.allocated = allocated;
        m.mtime += 1_000_000_000;
        m.ctime += 1_000_000_000;
    }

    /// Replaces a file with a new file (new identity) of the given size.
    pub fn replace_file(&self, path: &str, allocated: u64) {
        self.remove(path);
        self.file(path, allocated, allocated);
    }

    /// Blocks `open_dir(path)` until the returned handle is released or
    /// dropped. `entered` fires each time a reader arrives.
    pub fn gate(&self, path: &str) -> GateHandle {
        Self::add_gate(&self.gates, path)
    }

    /// Like [`MemFs::gate`], for `resolve_root` of a root requested exactly
    /// as `path` (root resolution, also by [`crate::scanner::Engine::resolve`]).
    pub fn gate_resolve(&self, path: &str) -> GateHandle {
        Self::add_gate(&self.resolve_gates, path)
    }

    fn add_gate(gates: &Mutex<HashMap<Vec<u8>, Gate>>, path: &str) -> GateHandle {
        let (etx, erx) = bounded(1024);
        let (rtx, rrx) = bounded::<()>(0);
        gates.lock().unwrap().insert(
            path.as_bytes().to_vec(),
            Gate {
                entered: etx,
                release: rrx,
            },
        );
        GateHandle {
            entered: erx,
            release: Some(rtx),
        }
    }

    /// Moves an entry (runtime mutation).
    pub fn rename(&self, from: &str, to: &str) {
        let mut nodes = self.nodes();
        let (fp, fname) = self.parent_and_name(&nodes, from.as_bytes());
        let idx = nodes[fp].children.remove(fname).expect("rename source");
        let (tp, tname) = self.parent_and_name(&nodes, to.as_bytes());
        nodes[tp].children.insert(tname.to_vec(), idx);
    }

    /// Replaces an entry with a symbolic link (runtime mutation).
    pub fn replace_with_symlink(&self, path: &str, target: &str) {
        {
            let mut nodes = self.nodes();
            let (p, name) = self.parent_and_name(&nodes, path.as_bytes());
            nodes[p].children.remove(name);
        }
        self.symlink(path, target);
    }

    /// Replaces a directory with a new, empty directory (new identity).
    pub fn replace_dir(&self, path: &str) {
        {
            let mut nodes = self.nodes();
            let (p, name) = self.parent_and_name(&nodes, path.as_bytes());
            nodes[p].children.remove(name);
        }
        self.insert(path, dir_meta(0, 0), b"");
    }

    /// Removes an entry (runtime mutation).
    pub fn remove(&self, path: &str) {
        let mut nodes = self.nodes();
        let (p, name) = self.parent_and_name(&nodes, path.as_bytes());
        nodes[p].children.remove(name);
    }

    /// Identity of `path` (panics if missing).
    pub fn id(&self, path: &str) -> FileId {
        self.lstat(Path::new(path)).expect("id").id()
    }

    fn lstat_fault(&self, path: &[u8]) -> Option<FsError> {
        let f = self.faults.lock().unwrap();
        if f.vanish.contains_key(path) {
            return Some(err(SysOp::Lstat, libc::ENOENT));
        }
        f.lstat.get(path).map(|&e| err(SysOp::Lstat, e))
    }
}

fn times() -> Meta {
    Meta {
        mtime: MEMFS_TIME_NS,
        atime: MEMFS_TIME_NS,
        ctime: MEMFS_TIME_NS,
        btime: MEMFS_TIME_NS,
        ..Meta::default()
    }
}

fn dir_meta(dev: u64, ino: u64) -> Meta {
    Meta {
        kind: Kind::Dir,
        mode: 0o755,
        dev,
        ino,
        nlink: 2,
        ..times()
    }
}

/// Deterministic, unsorted order: by a hash of the name.
fn scramble(name: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in name {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

#[derive(Debug)]
struct MemEntry {
    name: Vec<u8>,
    meta: Result<Meta, FsError>,
    kind: Kind,
    special: SpecialEvidence,
}

/// An open MemFs directory: a snapshot taken at open time.
#[derive(Debug)]
pub struct MemDir {
    entries: Vec<MemEntry>,
    pos: usize,
    fail_after: Option<(usize, i32)>,
    stats: Arc<MemStats>,
}

impl Drop for MemDir {
    fn drop(&mut self) {
        self.stats.open_now.fetch_sub(1, Ordering::SeqCst);
    }
}

impl DirReader for MemDir {
    fn read_batch(&mut self, out: &mut Listing, max: usize) -> Result<bool, FsError> {
        #[cfg(test)]
        self.stats.reads.fetch_add(1, Ordering::SeqCst);
        let mut n = 0;
        while self.pos < self.entries.len() && n < max {
            if let Some((after, errno)) = self.fail_after
                && self.pos >= after
            {
                return Err(err(SysOp::Readdir, errno));
            }

            let MemEntry {
                name,
                meta,
                kind,
                special,
            } = &self.entries[self.pos];

            match meta {
                Ok(m) => out.push_observed(name, *m, None, *special),
                Err(e) => out.push(
                    name,
                    Meta {
                        kind: *kind,
                        ..Meta::default()
                    },
                    Some(*e),
                ),
            }
            self.pos += 1;
            n += 1;
        }
        Ok(self.pos < self.entries.len())
    }
}

impl Provider for MemFs {
    type Dir = MemDir;

    /// Exercises polling on every host.
    const POLL_LISTINGS: bool = true;

    fn resolve_root(&self, path: &Path) -> Result<Resolved, FsError> {
        self.resolve_root_for_scan(path, &|| false, &mut RootEvidence::default())
    }

    fn resolve_root_for_scan(
        &self,
        path: &Path,
        _stale: &dyn Fn() -> bool,
        evidence: &mut RootEvidence,
    ) -> Result<Resolved, FsError> {
        #[cfg(test)]
        self.stats.reads.fetch_add(1, Ordering::SeqCst);
        let raw = bytes(path);
        self.pass_gate(&self.resolve_gates, raw);
        let mut comps = split(raw);
        // Trailing "." / ".." are resolved as part of the parent.
        let last_is_name = comps.last().is_some_and(|c| *c != b"..");
        let nodes = self.nodes();
        let (parent_path, name) = if last_is_name {
            let name = comps.pop().map(|c| c.to_vec());
            (comps.join(&b'/'), name)
        } else {
            (comps.join(&b'/'), None)
        };
        let (pidx, mut canon) = self.walk_ex(&nodes, &parent_path, true, true, SysOp::Realpath)?;
        let (idx, stored) = match &name {
            None => (pidx, None),
            Some(n) => {
                if nodes[pidx].meta.kind != Kind::Dir {
                    return Err(err(SysOp::Lstat, libc::ENOTDIR));
                }
                let (i, stored) = self
                    .lookup_entry(&nodes, pidx, n)
                    .ok_or_else(|| err(SysOp::Lstat, libc::ENOENT))?;
                if canon.last() != Some(&b'/') {
                    canon.push(b'/');
                }
                canon.extend_from_slice(n);
                (i, Some(stored))
            }
        };
        // Like the Darwin provider: the stored spelling for non-directories
        // that are not symbolic links, the requested one otherwise.
        let kind = nodes[idx].meta.kind;
        let name = match (stored, kind) {
            (Some(s), k) if k != Kind::Dir && k != Kind::Symlink => Some(s),
            _ => canon
                .rsplit(|&b| b == b'/')
                .next()
                .filter(|n| !n.is_empty())
                .map(<[u8]>::to_vec),
        };
        let parent_path: Vec<u8> = match canon.iter().rposition(|&b| b == b'/') {
            Some(0) if canon.len() > 1 => b"/".to_vec(),
            Some(i) if i > 0 => canon[..i].to_vec(),
            _ => Vec::new(),
        };
        let parent = if parent_path.is_empty() {
            None
        } else {
            self.walk(&nodes, &parent_path, false, SysOp::Lstat)
                .ok()
                .map(|(p, _)| nodes[p].meta.id())
        };
        drop(nodes);
        if let Some(e) = self.lstat_fault(&canon) {
            return Err(e);
        }

        let nodes = self.nodes();

        evidence.special = nodes[idx].special;

        Ok(Resolved {
            path: PathBuf::from(OsString::from_vec(canon)),
            meta: nodes[idx].meta,
            parent,
            name,
        })
    }

    fn lstat(&self, path: &Path) -> Result<Meta, FsError> {
        #[cfg(test)]
        self.stats.reads.fetch_add(1, Ordering::SeqCst);
        if let Some(e) = self.lstat_fault(bytes(path)) {
            return Err(e);
        }
        let nodes = self.nodes();
        let (idx, _) = self.walk(&nodes, bytes(path), true, SysOp::Lstat)?;
        Ok(nodes[idx].meta)
    }

    fn open_dir(&self, path: &Path, expect: FileId) -> Result<MemDir, FsError> {
        #[cfg(test)]
        self.stats.reads.fetch_add(1, Ordering::SeqCst);
        let raw = bytes(path).to_vec();
        self.pass_gate(&self.gates, &raw);
        let panics = self.faults.lock().unwrap().panic_open.contains_key(&raw);
        if panics {
            // No lock held: the panic poisons nothing.
            panic!("injected provider panic in open_dir");
        }
        if let Some(&e) = self.faults.lock().unwrap().open.get(&raw) {
            return Err(e);
        }
        let nodes = self.nodes();
        let (idx, _) = self.walk(&nodes, &raw, false, SysOp::Open).map_err(|e| {
            if e.errno == libc::ELOOP || e.errno == libc::ENOTDIR {
                FsError {
                    class: ErrClass::Changed,
                    ..e
                }
            } else {
                e
            }
        })?;
        let node = &nodes[idx];

        #[cfg(test)]
        if node.special == SpecialEvidence::Fifo {
            self.stats.pipe_opens.fetch_add(1, Ordering::SeqCst);
        }

        #[cfg(test)]
        if node.special == SpecialEvidence::Socket {
            self.stats.socket_opens.fetch_add(1, Ordering::SeqCst);
        }

        if node.meta.kind == Kind::Symlink {
            return Err(FsError {
                sys: SysOp::Open,
                class: ErrClass::Changed,
                errno: libc::ELOOP,
            });
        }
        if node.meta.kind != Kind::Dir {
            return Err(FsError {
                sys: SysOp::Open,
                class: ErrClass::Changed,
                errno: libc::ENOTDIR,
            });
        }
        if node.meta.id() != expect {
            return Err(FsError::identity_changed());
        }
        let mut entries = Vec::with_capacity(node.children.len());
        for (name, &ci) in &node.children {
            let mut full = raw.clone();
            if full.last() != Some(&b'/') {
                full.push(b'/');
            }
            full.extend_from_slice(name);
            let kind = nodes[ci].meta.kind;
            let meta = match self.lstat_fault(&full) {
                Some(e) => Err(e),
                None => Ok(nodes[ci].meta),
            };

            entries.push(MemEntry {
                name: name.clone(),
                meta,
                kind,
                special: nodes[ci].special,
            });
        }

        entries.sort_by_key(|entry| scramble(&entry.name));
        let fail_after = self.faults.lock().unwrap().fail_after.get(&raw).copied();
        self.stats.opens.fetch_add(1, Ordering::SeqCst);
        self.opened.lock().unwrap().push(raw.clone());
        let now = self.stats.open_now.fetch_add(1, Ordering::SeqCst) + 1;
        self.stats.open_max.fetch_max(now, Ordering::SeqCst);
        Ok(MemDir {
            entries,
            pos: 0,
            fail_after,
            stats: self.stats.clone(),
        })
    }
}

struct ApplicationNamespace<F> {
    fs: Arc<MemFs>,
    read: F,
}

impl<F> crate::targets::walk::Namespace for ApplicationNamespace<F>
where
    F: Fn(&Path, &dyn Fn() -> bool) -> Result<String, crate::targets::ConfigError>,
{
    type Dir = (usize, PathBuf);
    const PATH_LIMIT: usize = 4096;

    fn open_dir(&self, path: &Path) -> Result<Self::Dir, rustix::io::Errno> {
        self.fs
            .stats
            .application_lookups
            .fetch_add(1, Ordering::SeqCst);
        let nodes = self.fs.nodes();
        let (id, _) = self
            .fs
            .walk(&nodes, bytes(path), false, SysOp::Open)
            .map_err(|e| rustix::io::Errno::from_raw_os_error(e.errno))?;

        if nodes[id].meta.kind != Kind::Dir {
            return Err(rustix::io::Errno::NOTDIR);
        }

        Ok((id, path.to_owned()))
    }

    fn stat_dir(&self, dir: &Self::Dir) -> Result<Meta, crate::targets::ConfigError> {
        Ok(self.fs.nodes()[dir.0].meta)
    }

    fn stat_at(
        &self,
        dir: &Self::Dir,
        name: &std::ffi::OsStr,
    ) -> Result<Option<Meta>, crate::targets::ConfigError> {
        self.fs
            .stats
            .application_lookups
            .fetch_add(1, Ordering::SeqCst);
        let nodes = self.fs.nodes();
        Ok(nodes[dir.0]
            .children
            .get(name.as_bytes())
            .map(|&id| nodes[id].meta))
    }

    fn read_link(&self, _: &Self::Dir, _: &std::ffi::OsStr) -> Result<Vec<u8>, rustix::io::Errno> {
        panic!("application reads never resolve links")
    }

    fn read_file(
        &self,
        dir: Self::Dir,
        name: &std::ffi::OsStr,
        expected: &Meta,
        _: &mut dyn FnMut(crate::targets::file::Stage),
        stop: &dyn Fn() -> bool,
    ) -> Result<String, crate::targets::ConfigError> {
        use crate::targets::{ConfigError, walk};

        let check = || {
            let meta = self.stat_at(&dir, name)?.ok_or(ConfigError::Changed)?;

            if walk::stamp(meta)? != *expected {
                return Err(ConfigError::Changed);
            }

            Ok(())
        };

        check()?;
        let text = (self.read)(&dir.1.join(name), stop)?;
        check()?;
        Ok(text)
    }
}
