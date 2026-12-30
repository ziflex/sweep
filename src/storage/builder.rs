//! Mutable construction state and the compact arena layout.
//!
//! Layout (measured trade-off, see docs/architecture.md):
//!
//! * one fixed-size [`NodeRecord`] per entry in a single `Vec` (88 bytes);
//! * names as raw bytes in one shared buffer (no per-entry allocation, no UTF-8
//!   assumption); a tree root's name is its absolute path;
//! * a directory's children occupy one **contiguous** id range, sorted by name
//!   bytewise, because the coordinator inserts a whole listing at once;
//! * devices are interned (`u16` index instead of a `u64` per entry);
//! * issues live in a sparse side table; subtree statistics are allocated only
//!   for directories, in [`ScanBuilder::finish`].

use super::result::{ScanInfo, ScanResult};
use super::{AllocId, Issue, NodeId, RootConflict, RootRecord, State};
use crate::platform::{FileId, Kind, Meta, Resolved, SpecialEvidence};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub(crate) const NONE: u32 = u32::MAX;

/// Record flags.
pub(crate) const F_HAS_META: u8 = 1 << 0;
/// Owns its allocated bytes in `unique` (set by finish).
pub(crate) const F_COUNTED: u8 = 1 << 1;
/// Entry reported itself as a mount point.
pub(crate) const F_MOUNT_POINT: u8 = 1 << 2;
pub(crate) const F_EPOCH_BIRTH: u8 = 1 << 3;
pub(crate) const F_MODE_MISSING: u8 = 1 << 4;
/// Only for a root with a known immediate parent outside the arena.
pub(crate) const F_PARENT_NO_WRITE_BITS: u8 = 1 << 5;
/// A second sighting stays uncharged even if its coverage becomes incomplete.
const F_DIRECTORY_ALIAS: u8 = 1 << 6;
const F_SPECIAL_UNVERIFIED: u8 = 1 << 7;

/// Two private values of the low nibble refine the public Other kind.
const FIFO: u8 = 5;
const SOCKET: u8 = 6;
const _: () = assert!((Kind::Other as u8) < FIFO);

/// One entry. Field order minimises padding; size is pinned below.
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub(crate) struct NodeRecord {
    pub ino: u64,
    pub logical: u64,
    pub allocated: u64,
    pub mtime: i64,
    pub atime: i64,
    pub ctime: i64,
    pub btime: i64,
    pub parent: u32,
    pub first_child: u32,
    pub child_count: u32,
    pub name_off: u32,
    pub nlink: u32,
    /// Index into the directory statistics table (set by finish), or NONE.
    pub stats: u32,
    pub name_len: u16,
    pub dev: u16,
    pub mode: u16,
    /// Kind in the low nibble, [`State`] in the high nibble.
    pub kind_state: u8,
    pub flags: u8,
}

impl NodeRecord {
    #[inline]
    pub fn kind(&self) -> Kind {
        match self.kind_state & 0x0f {
            FIFO | SOCKET => Kind::Other,
            kind => Kind::from_u8(kind),
        }
    }

    pub fn special(&self) -> SpecialEvidence {
        if self.flags & F_SPECIAL_UNVERIFIED != 0 {
            SpecialEvidence::Unverified
        } else {
            match self.kind_state & 0x0f {
                FIFO => SpecialEvidence::Fifo,
                SOCKET => SpecialEvidence::Socket,
                _ => SpecialEvidence::None,
            }
        }
    }

    pub fn invalidate_special(&mut self) {
        self.flags |= F_SPECIAL_UNVERIFIED;
    }

    #[inline]
    pub fn state(&self) -> State {
        State::from_u8(self.kind_state >> 4)
    }

    pub fn contributes(&self) -> bool {
        !self.state().skipped() && self.flags & F_DIRECTORY_ALIAS == 0
    }

    #[inline]
    pub fn set_state(&mut self, s: State) {
        self.kind_state = (self.kind_state & 0x0f) | ((s as u8) << 4);
    }
}

const _: () = assert!(std::mem::size_of::<NodeRecord>() == 88);

/// The arena would exceed one of its compact index types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CapacityError {
    #[error("too many entries for one scan (limit {})", u32::MAX - 1)]
    Entries,
    #[error("total length of entry names exceeds 4 GiB")]
    Names,
    #[error("more than 65535 distinct filesystems in one scan")]
    Devices,
    #[error("name longer than 65535 bytes")]
    NameLength,
}

/// One child to insert. `meta` is `None` when the entry's metadata could not
/// be read; `kind` is then the kind reported by the directory listing.
#[derive(Debug, Clone, Copy)]
pub struct ChildSpec<'a> {
    pub name: &'a [u8],
    pub meta: Option<&'a Meta>,
    pub kind: Kind,
    pub state: State,
}

/// Mutable construction state. Owned by exactly one thread; consumed by
/// [`ScanBuilder::finish`].
#[derive(Debug, Default)]
pub struct ScanBuilder {
    pub(crate) nodes: Vec<NodeRecord>,
    pub(crate) names: Vec<u8>,
    pub(crate) devs: Vec<u64>,
    dev_index: HashMap<u64, u16>,
    pub(crate) issues: Vec<(NodeId, Issue)>,
    pub(crate) trees: Vec<NodeId>,
    // Evidence for manual removal only. Never part of traversal or allocation identity.
    pub(crate) directory_mounts: Vec<(NodeId, u64)>,
    pub(crate) root_parent_mounts: HashMap<NodeId, u64>,
    pub(crate) root_parents: HashMap<NodeId, Box<[super::AllocId]>>,
    /// Aligned with `root_parents`, present only when a provider reported
    /// an epoch creation time for one of them.
    pub(crate) root_parent_epochs: HashMap<NodeId, Box<[bool]>>,
    /// An entry with the mount flag or in state `other_filesystem` was
    /// added: `finish` must look for filesystem boundaries (so must it when
    /// more than one device was interned). Lets a scan without any skip
    /// that work.
    pub(crate) boundary_hint: bool,
    /// Only scans with a FIFO or socket observation need this peer check.
    pub(crate) special_hint: bool,
    /// Conflicting observations lost to root coalescence or reader fallback.
    /// Neither these nor excluded placeholders add paths to the public group.
    pub(crate) displaced: HashSet<(FileId, i64)>,
    /// Excluded names also represented by separately requested roots.
    pub(crate) special_placeholders: HashSet<NodeId>,
}

impl ScanBuilder {
    pub fn new() -> ScanBuilder {
        ScanBuilder::default()
    }

    /// Number of entries so far.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    fn intern_dev(&mut self, dev: u64) -> Result<u16, CapacityError> {
        if let Some(&i) = self.dev_index.get(&dev) {
            return Ok(i);
        }
        let i = u16::try_from(self.devs.len()).map_err(|_| CapacityError::Devices)?;
        self.devs.push(dev);
        self.dev_index.insert(dev, i);
        Ok(i)
    }

    fn push(
        &mut self,
        parent: u32,
        name: &[u8],
        meta: Option<&Meta>,
        kind: Kind,
        state: State,
    ) -> Result<NodeId, CapacityError> {
        let id = u32::try_from(self.nodes.len())
            .ok()
            .filter(|&i| i != NONE)
            .ok_or(CapacityError::Entries)?;
        let name_off = u32::try_from(self.names.len()).map_err(|_| CapacityError::Names)?;
        let name_len = u16::try_from(name.len()).map_err(|_| CapacityError::NameLength)?;
        u32::try_from(self.names.len() + name.len()).map_err(|_| CapacityError::Names)?;
        let m = meta.copied().unwrap_or_default();
        let dev = self.intern_dev(m.dev)?;
        let mut flags = 0;

        if state == State::AlreadyVisited {
            flags |= F_DIRECTORY_ALIAS;
        }

        if meta.is_some() {
            flags |= F_HAS_META;
        }
        if m.mode_missing {
            flags |= F_MODE_MISSING;
        }
        if m.epoch_birth
            && m.btime == 0
            && m.dev != 0
            && m.ino != 0
            && match m.kind {
                // macOS providers corroborate files and directories only.
                // Linux reports the creation time of a link in its record.
                Kind::File | Kind::Symlink => m.nlink != 0,
                Kind::Dir => !m.mount_point,
                _ => false,
            }
        {
            flags |= F_EPOCH_BIRTH;
        }
        if m.mount_point {
            flags |= F_MOUNT_POINT;
            self.boundary_hint = true;
        }
        if state == State::OtherFs {
            self.boundary_hint = true;
        }
        self.names.extend_from_slice(name);
        self.nodes.push(NodeRecord {
            ino: m.ino,
            logical: m.size,
            allocated: m.allocated,
            mtime: m.mtime,
            atime: m.atime,
            ctime: m.ctime,
            btime: m.btime,
            parent,
            first_child: NONE,
            child_count: 0,
            name_off,
            nlink: m.nlink,
            stats: NONE,
            name_len,
            dev,
            mode: m.mode,
            kind_state: (if meta.is_some() {
                m.kind as u8
            } else {
                kind as u8
            }) | ((state as u8) << 4),
            flags,
        });
        Ok(NodeId(id))
    }

    /// Adds the root entry of a new tree. `name` is its absolute path.
    pub fn add_tree(
        &mut self,
        path: &[u8],
        meta: &Meta,
        state: State,
    ) -> Result<NodeId, CapacityError> {
        let id = self.push(NONE, path, Some(meta), meta.kind, state)?;
        self.trees.push(id);
        Ok(id)
    }

    pub(crate) fn record_special(&mut self, id: NodeId, special: SpecialEvidence) {
        self.special_hint |= special != SpecialEvidence::None;
        let record = &mut self.nodes[id.index()];

        if special == SpecialEvidence::None {
            return;
        }

        if record.kind() != Kind::Other
            || record.flags & F_HAS_META == 0
            || (record.special() != SpecialEvidence::None && record.special() != special)
        {
            record.invalidate_special();
            return;
        }

        let kind = match special {
            SpecialEvidence::Fifo => FIFO,
            SpecialEvidence::Socket => SOCKET,
            _ => return record.invalidate_special(),
        };

        record.kind_state = (record.kind_state & 0xf0) | kind;
    }

    pub(crate) fn record_root_parent_mode(&mut self, root: NodeId, mode: u16) {
        if mode & 0o222 == 0 {
            self.nodes[root.index()].flags |= F_PARENT_NO_WRITE_BITS;
        }
    }

    /// Coalescing roots by traversal or namespace identity must not erase
    /// disagreement about a shared ancestor. A gap anywhere in either
    /// chain is distinct from a verified change at the root alone.
    pub(crate) fn attached_conflict(
        &self,
        node: NodeId,
        resolved: &Resolved,
        parents: impl ExactSizeIterator<Item = AllocId>,
    ) -> Option<RootConflict> {
        if parents.len() != resolved.path.ancestors().skip(1).count() {
            // An incomplete chain cannot be aligned by depth.
            return Some(RootConflict::Incomplete);
        }

        let mut parents = parents.peekable();
        let first = parents.peek().map(|p| crate::platform::FileId {
            dev: p.dev,
            ino: p.ino,
        });
        let mut conflict = (self.file_id(node) != resolved.meta.id()
            || self.kind(node) != resolved.meta.kind
            || self.nodes[node.index()].btime != resolved.meta.btime)
            .then_some(0);

        if first != resolved.parent {
            conflict = Some(usize::from(first.is_some()));
        }

        let mut at = node;
        let mut height = 0;

        loop {
            let parent = self.nodes[at.index()].parent;

            if parent == NONE {
                let Some(chain) = self.root_parents.get(&at) else {
                    return Some(RootConflict::Incomplete);
                };

                if chain.len() != parents.len() {
                    return Some(RootConflict::Incomplete);
                }

                for (seen, expected) in parents.zip(chain) {
                    height += 1;
                    if seen != *expected {
                        conflict = Some(height);
                    }
                }

                return conflict.map(RootConflict::At);
            }

            let Some(seen) = parents.next() else {
                return Some(RootConflict::Incomplete);
            };
            at = NodeId(parent);
            let r = &self.nodes[at.index()];
            height += 1;
            if r.flags & F_HAS_META == 0
                || seen.dev != self.devs[r.dev as usize]
                || seen.ino != r.ino
                || seen.btime != r.btime
            {
                conflict = Some(height);
            }
        }
    }

    /// Inserts all children of `parent` at once (they become one contiguous,
    /// name-sorted range). May be called at most once per parent; `children`
    /// must already be sorted by name. Returns the id of the first child.
    pub fn add_children<'a, I>(
        &mut self,
        parent: NodeId,
        children: I,
    ) -> Result<NodeId, CapacityError>
    where
        I: IntoIterator<Item = ChildSpec<'a>>,
    {
        let first = NodeId(u32::try_from(self.nodes.len()).map_err(|_| CapacityError::Entries)?);
        debug_assert_eq!(
            self.nodes[parent.index()].first_child,
            NONE,
            "children added twice"
        );
        let mut count = 0u32;
        let mut prev: Option<&[u8]> = None;
        for c in children {
            debug_assert!(
                prev.is_none_or(|p| p < c.name),
                "children must be sorted by name"
            );
            prev = Some(c.name);
            self.push(parent.0, c.name, c.meta, c.kind, c.state)?;
            count += 1;
        }
        let p = &mut self.nodes[parent.index()];
        if count > 0 {
            p.first_child = first.0;
        }
        p.child_count = count;
        Ok(first)
    }

    pub fn set_state(&mut self, id: NodeId, state: State) {
        if state == State::OtherFs {
            self.boundary_hint = true;
        }
        self.nodes[id.index()].set_state(state);
    }

    pub fn state(&self, id: NodeId) -> State {
        self.nodes[id.index()].state()
    }

    pub fn kind(&self, id: NodeId) -> Kind {
        self.nodes[id.index()].kind()
    }

    /// `(dev, ino)` of an entry.
    pub fn file_id(&self, id: NodeId) -> crate::platform::FileId {
        let r = &self.nodes[id.index()];
        crate::platform::FileId {
            dev: self.devs[r.dev as usize],
            ino: r.ino,
        }
    }

    pub fn add_issue(&mut self, id: NodeId, issue: Issue) {
        self.issues.push((id, issue));
    }

    /// Absolute path of `id` (rebuilt from parent links).
    pub fn path(&self, id: NodeId) -> PathBuf {
        path_of(&self.nodes, &self.names, id)
    }

    /// Appends the path of `id` to `out` (raw bytes).
    pub fn path_bytes(&self, id: NodeId, out: &mut Vec<u8>) {
        path_bytes_of(&self.nodes, &self.names, id, out);
    }

    /// Consumes the construction state, computes statistics and hard-link
    /// attribution deterministically, and returns the immutable result.
    pub fn finish(self, roots: Vec<RootRecord>, info: ScanInfo) -> ScanResult {
        ScanResult::from_builder(self, roots, info)
    }
}

pub(crate) fn name_of<'a>(nodes: &[NodeRecord], names: &'a [u8], id: NodeId) -> &'a [u8] {
    let r = &nodes[id.index()];
    &names[r.name_off as usize..r.name_off as usize + r.name_len as usize]
}

pub(crate) fn path_bytes_of(nodes: &[NodeRecord], names: &[u8], id: NodeId, out: &mut Vec<u8>) {
    let mut chain = Vec::with_capacity(16);
    let mut cur = id.0;
    while cur != NONE {
        chain.push(cur);
        cur = nodes[cur as usize].parent;
    }
    for (i, n) in chain.iter().rev().enumerate() {
        let name = name_of(nodes, names, NodeId(*n));
        if i > 0 && out.last() != Some(&b'/') {
            out.push(b'/');
        }
        out.extend_from_slice(name);
    }
}

pub(crate) fn path_of(nodes: &[NodeRecord], names: &[u8], id: NodeId) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let mut out = Vec::with_capacity(128);
    path_bytes_of(nodes, names, id, &mut out);
    PathBuf::from(std::ffi::OsString::from_vec(out))
}
