//! The finalized, immutable scan result and the aggregation pass.

use super::builder::{
    F_COUNTED, F_EPOCH_BIRTH, F_HAS_META, F_MODE_MISSING, F_MOUNT_POINT, F_PARENT_NO_WRITE_BITS,
    NONE, NodeRecord, ScanBuilder, name_of, path_bytes_of, path_of,
};
use super::{Issue, NodeId, RootConflict, RootRecord, RootStatus, State, Stats};
use crate::platform::{FileId, Kind, SpecialEvidence};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::num::NonZeroU64;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// Scan-level facts recorded alongside the tree.
#[derive(Debug, Clone)]
pub struct ScanInfo {
    pub started: SystemTime,
    pub duration: Duration,
    /// The scan was cancelled while work was outstanding; data is partial.
    pub interrupted: bool,
    pub workers: usize,
    pub cross_devices: bool,
    /// Exclusion patterns as given.
    pub exclude: Vec<String>,
    /// Time spent in [`ScanBuilder::finish`] (aggregation), filled by finish.
    pub finalize: Duration,
}

impl Default for ScanInfo {
    fn default() -> Self {
        ScanInfo {
            started: SystemTime::UNIX_EPOCH,
            duration: Duration::ZERO,
            interrupted: false,
            workers: 0,
            cross_devices: false,
            exclude: Vec::new(),
            finalize: Duration::ZERO,
        }
    }
}

/// Heap bytes held by a result, by component (capacity, not length).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemoryUsage {
    pub nodes: usize,
    pub names: usize,
    pub dir_stats: usize,
    pub issues: usize,
    pub other: usize,
}

impl MemoryUsage {
    pub fn total(&self) -> usize {
        self.nodes + self.names + self.dir_stats + self.issues + self.other
    }
}

/// The identity of one scan result, established when the result is
/// created ([`ScanBuilder::finish`]) and never derived from its contents,
/// its size, the addresses of its arena or a caller's generation number.
///
/// Everything computed from a result (a classification, a summary, a policy
/// assessor, a future cleanup plan) records the identity of the result it
/// was computed from and is valid for exactly that result
/// (docs/architecture.md, *Scan identity*). Two identities are equal only
/// if they are the same token: clones share it (a result shared through an
/// `Arc`, a cloned classification), independently created results never
/// do, even when they describe the same filesystem with the same entries
/// and the same node ids. Every holder keeps the token alive, so its
/// address cannot be reused by another result while anything that could
/// be compared with it exists. The identity is local to the process; it is
/// not serialized.
#[derive(Clone)]
pub struct ScanIdentity(Arc<Stamp>);

/// The token behind a [`ScanIdentity`]. It carries no data: the identity
/// is the allocation itself (the `Arc` holds its reference counts next to
/// it, so every token is a live, distinct allocation). No clock, counter
/// or global state is involved.
struct Stamp;

impl ScanIdentity {
    fn new() -> ScanIdentity {
        ScanIdentity(Arc::new(Stamp))
    }
}

impl PartialEq for ScanIdentity {
    fn eq(&self, other: &ScanIdentity) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ScanIdentity {}

impl std::fmt::Debug for ScanIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Opaque: the token's address is not an observable property.
        f.write_str("ScanIdentity")
    }
}

/// Independent directory observation for one scan. The path encodes the
/// account UUID and UID. Keep it out of diagnostics and public reports.
#[derive(PartialEq, Eq)]
pub(crate) struct DarwinTemp {
    pub account: crate::platform::user_temp::Account,
    pub var_link: AllocId,
    pub volume: [i32; 2],
    /// From the filesystem root through the temporary directory, inclusive.
    pub chain: Box<[AllocId]>,
}

impl std::fmt::Debug for DarwinTemp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DarwinTemp")
    }
}

/// A relative request may have been redirected outside the scan. Keep
/// its original base private, including when no directory was verified.
struct ScanDirectory(Box<Path>);

impl std::fmt::Debug for ScanDirectory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ScanDirectory")
    }
}

/// The outcome of one scan. Immutable: every method takes `&self`, so a
/// result can be shared between threads (`Send + Sync`) and explored any
/// number of times without touching the filesystem.
#[derive(Debug)]
pub struct ScanResult {
    /// Established once, here; see [`ScanIdentity`].
    identity: ScanIdentity,
    nodes: Vec<NodeRecord>,
    names: Vec<u8>,
    devs: Vec<u64>,
    stats: Vec<Stats>,
    /// Filesystem boundaries strictly below each directory, aligned with
    /// `stats` slots; empty when the scan observed none (see
    /// [`Node::fs_boundaries_below`]).
    fs_bounds: Vec<u32>,
    /// Issue owners, sorted; `issues[i]` belongs to `issue_nodes[i]`.
    issue_nodes: Vec<NodeId>,
    issues: Vec<Issue>,
    /// Distinct top-level trees, sorted by path bytewise.
    trees: Vec<NodeId>,
    roots: Vec<RootRecord>,
    relative_base: Option<ScanDirectory>,
    /// Sparse disagreements by requested root index.
    pub(crate) root_conflicts: Vec<(usize, RootConflict)>,
    /// Aligned with directory stats, absent on providers without mount IDs.
    directory_mounts: Vec<Option<NonZeroU64>>,
    root_parent_mounts: HashMap<NodeId, u64>,
    /// Per materialized tree, nearest directory first.
    root_parents: HashMap<NodeId, Box<[AllocId]>>,
    /// Aligned with `root_parents`: the provider reported that directory's
    /// zero creation time as the epoch. Absent means no such report.
    root_parent_epochs: HashMap<NodeId, Box<[bool]>>,
    /// Allocation identities that may be shared, sorted by key (see
    /// [`LinkGroup`]). Identities seen once with a link count of one are
    /// not listed: their only observed path owns them.
    links: Vec<LinkRecord>,
    /// Inodes seen both with and without a reported birth time. A weak
    /// sighting cannot establish that it is distinct from a strong one.
    weak_peers: Vec<(u16, u64)>,
    totals: Stats,
    info: ScanInfo,
    pub(crate) home_exclusions: Option<Arc<crate::home::HomeExclusions>>,
    /// Only the native Darwin explorer can supply this before publication.
    pub(crate) darwin_temp: Option<Arc<DarwinTemp>>,
}

/// Allocation identity: `(device, inode, birth time)`, the only key for
/// unique bytes. Hard links share all three. Birth time can distinguish
/// objects that reuse an inode during or between scans.
/// A zero birth time is ambiguous in this key,
/// even when an individual observation reports the epoch explicitly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AllocId {
    pub dev: u64,
    pub ino: u64,
    pub btime: i64,
}

impl AllocId {
    /// Zero cannot distinguish an unavailable birth time from the epoch.
    pub fn weak(&self) -> bool {
        self.btime == 0
    }
}

/// Scan-wide observations of one allocation identity that was seen at more
/// than one path or with a link count above one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkGroup {
    /// Namespace entries (paths) in the scan with this identity, excluding
    /// policy-skipped subtrees.
    pub paths: u32,
    /// Smallest and largest link count observed across those entries.
    /// They differ when links were added or removed during the scan.
    pub nlink_min: u32,
    pub nlink_max: u32,
}

/// The entry starts another filesystem than its parent's: a directory the
/// kernel reported as a mount point, an entry whose device differs from
/// its parent's (both examined), or a placeholder the scan did not enter
/// because it is on another filesystem. The device alone is not enough (a
/// mount of the same device keeps it), and neither is the mount flag alone
/// (not every kernel path reports it): either suffices.
fn is_fs_boundary(nodes: &[NodeRecord], r: &NodeRecord) -> bool {
    let parent = (r.parent != NONE).then(|| &nodes[r.parent as usize]);
    is_boundary_below(parent, r)
}

/// [`is_fs_boundary`] with the parent's record at hand (`None` for a tree
/// root): the aggregation pass already holds it.
#[inline]
fn is_boundary_below(parent: Option<&NodeRecord>, r: &NodeRecord) -> bool {
    if r.flags & F_MOUNT_POINT != 0 || r.state() == State::OtherFs {
        return true;
    }
    parent.is_some_and(|p| r.flags & F_HAS_META != 0 && p.flags & F_HAS_META != 0 && p.dev != r.dev)
}

/// Internal form of the allocation key (device as an index into `devs`).
type AllocKey = (u16, u64, i64);
type AllocationPosition = (u16, u64, i64, u32);

/// The one definition of allocation identity over stored records: `None`
/// for directories, entries without metadata and policy-skipped entries
/// (they own no allocation of their own in unique attribution).
fn alloc_key(r: &NodeRecord) -> Option<AllocKey> {
    if r.state().skipped() || r.kind() == Kind::Dir || r.flags & F_HAS_META == 0 {
        None
    } else {
        Some((r.dev, r.ino, r.btime))
    }
}

#[derive(Debug, Clone, Copy)]
struct LinkRecord {
    key: AllocKey,
    group: LinkGroup,
}

// Compile-time proof that results can be handed to other threads.
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<ScanResult>();
    assert_send_sync::<ScanIdentity>();
};

impl ScanResult {
    pub(crate) fn from_builder(
        b: ScanBuilder,
        roots: Vec<RootRecord>,
        mut info: ScanInfo,
    ) -> ScanResult {
        let t0 = std::time::Instant::now();
        let ScanBuilder {
            mut nodes,
            mut names,
            mut devs,
            mut issues,
            mut trees,
            directory_mounts,
            root_parent_mounts,
            root_parents,
            root_parent_epochs,
            boundary_hint,
            special_hint,
            displaced,
            special_placeholders,
            ..
        } = b;
        // Boundaries need a mount flag, an `other_filesystem` entry or a
        // second device.
        let check_bounds = boundary_hint || devs.len() > 1;
        trees.sort_by(|a, b| name_of(&nodes, &names, *a).cmp(name_of(&nodes, &names, *b)));
        issues.sort_by_key(|(id, _)| *id);

        // 1. Preorder over trees sorted by path and children sorted by name:
        //    the order every observable result is defined in.
        let mut order: Vec<u32> = Vec::with_capacity(nodes.len());
        let mut stack: Vec<u32> = Vec::new();
        for t in trees.iter().rev() {
            stack.push(t.0);
        }
        while let Some(n) = stack.pop() {
            order.push(n);
            let r = &nodes[n as usize];
            if r.child_count > 0 {
                for c in (r.first_child..r.first_child + r.child_count).rev() {
                    stack.push(c);
                }
            }
        }
        drop(stack);

        // 2. Unique attribution by identity, independent of the observed link
        //    count (which can change during the walk). The first sighting in
        //    preorder owns the bytes. Birth time is part of the key so that an
        //    inode number reused during the scan is not merged with a different
        //    file (hard links share their birth time). The same sorted pass
        //    records, compactly, every identity that may be shared: seen at
        //    more than one path or with a link count above one.
        // Flat 24-byte tuples (a nested key tuple would pad to 32 and slow
        // the sort); the link count is read from the node, which the first
        // sighting touches anyway.
        let mut ids: Vec<AllocationPosition> = Vec::new();
        let mut skipped_peers = false;

        for (pos, &n) in order.iter().enumerate() {
            let r = &mut nodes[n as usize];
            r.flags &= !F_COUNTED;

            // A discarded observation cannot contribute a path. It can
            // still refute the evidence on the only surviving name, even
            // if its birth time was unavailable.
            if !displaced.is_empty() && r.flags & F_HAS_META != 0 && r.kind() != Kind::Dir {
                let id = FileId {
                    dev: devs[r.dev as usize],
                    ino: r.ino,
                };
                if displaced.contains(&(id, r.btime)) || displaced.contains(&(id, 0)) {
                    r.invalidate_special();
                }
            }

            if !r.contributes() {
                if special_hint && r.kind() != Kind::Dir && r.flags & F_HAS_META != 0 {
                    ids.push((r.dev, r.ino, r.btime, pos as u32));
                    skipped_peers = true;
                }

                continue;
            }
            match alloc_key(r) {
                None => r.flags |= F_COUNTED,
                Some((dev, ino, bt)) => ids.push((dev, ino, bt, pos as u32)),
            }
        }
        ids.sort_unstable();

        if special_hint {
            check_special_peers(&mut nodes, &order, &ids, &special_placeholders);

            if skipped_peers {
                ids.retain(|p| nodes[order[p.3 as usize] as usize].contributes());
            }
        }

        let mut links: Vec<LinkRecord> = Vec::new();
        let mut weak_peers = Vec::new();
        let mut i = 0;
        while i < ids.len() {
            let (dev, ino, bt, first) = ids[i];
            let key = (dev, ino, bt);
            let owner = &mut nodes[order[first as usize] as usize];
            owner.flags |= F_COUNTED;
            let (mut lo, mut hi) = (owner.nlink, owner.nlink);
            let mut j = i + 1;
            while j < ids.len() && (ids[j].0, ids[j].1, ids[j].2) == key {
                let nl = nodes[order[ids[j].3 as usize] as usize].nlink;
                lo = lo.min(nl);
                hi = hi.max(nl);
                j += 1;
            }
            let paths = (j - i) as u32;
            // A zero key alone cannot identify two sightings as hard links.
            // Keep the accounting key, but withhold manual epoch evidence if
            // another observation is missing it or contradicts the first.
            if bt == 0 && paths > 1 {
                let first = &nodes[order[first as usize] as usize];
                if paths > lo
                    || lo != hi
                    || ids[i..j].iter().any(|&(_, _, _, pos)| {
                        let n = &nodes[order[pos as usize] as usize];
                        n.flags & F_EPOCH_BIRTH == 0
                            || n.ctime != first.ctime
                            || n.mtime != first.mtime
                            || n.mode != first.mode
                            || n.logical != first.logical
                    })
                {
                    for &(_, _, _, pos) in &ids[i..j] {
                        nodes[order[pos as usize] as usize].flags &= !F_EPOCH_BIRTH;
                    }
                }
            }
            if bt == 0
                && (i
                    .checked_sub(1)
                    .is_some_and(|p| (ids[p].0, ids[p].1) == (dev, ino))
                    || ids
                        .get(j)
                        .is_some_and(|next| (next.0, next.1) == (dev, ino)))
            {
                weak_peers.push((dev, ino));
            }
            if paths > 1 || hi > 1 {
                links.push(LinkRecord {
                    key,
                    group: LinkGroup {
                        paths,
                        nlink_min: lo,
                        nlink_max: hi,
                    },
                });
            }
            i = j;
        }
        drop(ids);
        links.shrink_to_fit();

        // 3. Issue counters per node.
        let mut issue_counts: HashMap<u32, (u64, u64)> = HashMap::new();
        for (id, is) in &issues {
            let e = issue_counts.entry(id.0).or_default();
            if is.warning {
                e.0 += 1;
            } else {
                e.1 += 1;
            }
        }

        // 4. Statistics slots for directories (and anything with children).
        let mut stats: Vec<Stats> = Vec::new();
        let ndirs = nodes
            .iter()
            .filter(|r| r.kind() == Kind::Dir || r.child_count > 0)
            .count();
        stats.resize(ndirs, Stats::default());
        let mut slot = 0u32;
        for r in nodes.iter_mut() {
            if r.kind() == Kind::Dir || r.child_count > 0 {
                r.stats = slot;
                slot += 1;
            } else {
                r.stats = NONE;
            }
        }

        let mut mounts = Vec::new();
        if !directory_mounts.is_empty() {
            mounts.resize(ndirs, None);
            for (id, mount) in directory_mounts {
                mounts[nodes[id.index()].stats as usize] = NonZeroU64::new(mount);
            }
        }
        let directory_mounts = mounts;

        // 5. Post-order aggregation: reverse preorder visits children first.
        //    Filesystem boundaries are counted in the same pass, into a side
        //    table allocated at the first boundary (every count before it is
        //    zero, so allocating late loses nothing).
        let mut fs_bounds: Vec<u32> = Vec::new();
        for &n in order.iter().rev() {
            let r = nodes[n as usize];
            let mut s = self_stats(&r, issue_counts.get(&n).copied().unwrap_or_default());
            for c in r.first_child..r.first_child.saturating_add(r.child_count) {
                if r.child_count == 0 {
                    break;
                }
                let cr = &nodes[c as usize];
                let cs = if cr.stats != NONE {
                    stats[cr.stats as usize]
                } else {
                    self_stats(cr, issue_counts.get(&c).copied().unwrap_or_default())
                };
                s.add(&cs);
                if check_bounds && r.stats != NONE {
                    let here = is_boundary_below(Some(&r), cr);
                    if here && fs_bounds.is_empty() {
                        fs_bounds = vec![0; ndirs];
                    }
                    if !fs_bounds.is_empty() {
                        let below = if cr.stats != NONE {
                            fs_bounds[cr.stats as usize]
                        } else {
                            0
                        };
                        let b = below.saturating_add(u32::from(here));
                        let slot = &mut fs_bounds[r.stats as usize];
                        *slot = slot.saturating_add(b);
                    }
                }

                if cr.contributes() {
                    match cr.kind() {
                        Kind::File => s.files += 1,
                        Kind::Dir => s.dirs += 1,
                        Kind::Symlink => s.symlinks += 1,
                        _ => s.others += 1,
                    }
                }
            }
            if r.stats != NONE {
                stats[r.stats as usize] = s;
            }
        }
        drop(order);

        let mut totals = Stats::default();
        for t in &trees {
            let r = &nodes[t.index()];
            let s = if r.stats != NONE {
                stats[r.stats as usize]
            } else {
                self_stats(r, issue_counts.get(&t.0).copied().unwrap_or_default())
            };
            totals.add(&s);
        }

        nodes.shrink_to_fit();
        names.shrink_to_fit();
        devs.shrink_to_fit();
        let (issue_nodes, issues): (Vec<NodeId>, Vec<Issue>) = issues.into_iter().unzip();
        info.finalize = t0.elapsed();
        ScanResult {
            identity: ScanIdentity::new(),
            nodes,
            names,
            devs,
            stats,
            fs_bounds,
            issue_nodes,
            issues,
            trees,
            directory_mounts,
            root_parent_mounts,
            root_parents,
            root_parent_epochs,
            roots,
            relative_base: None,
            root_conflicts: Vec::new(),
            links,
            weak_peers,
            totals,
            info,
            home_exclusions: None,
            darwin_temp: None,
        }
    }

    /// The identity of this result ([`ScanIdentity`]).
    pub fn identity(&self) -> &ScanIdentity {
        &self.identity
    }

    /// Reuse the private qualification arena with a different set of bound
    /// spellings. Classification and policy must belong to the new view.
    pub(crate) fn with_qualification_roots(mut self, roots: Vec<RootRecord>) -> Self {
        self.roots = roots;
        self.identity = ScanIdentity::new();
        self.darwin_temp = None;
        self.relative_base = None;
        self.root_conflicts.clear();
        self
    }

    /// Restore the caller's spelling before publication. The driver used
    /// this same base for every relative root it passed to the scanner.
    pub(crate) fn with_request_spellings(mut self, base: PathBuf, requested: Vec<PathBuf>) -> Self {
        debug_assert_eq!(self.roots.len(), requested.len());

        for (root, original) in self.roots.iter_mut().zip(requested) {
            root.requested = original;
        }

        self.relative_base = Some(ScanDirectory(base.into()));
        self
    }

    pub(crate) fn request_spelling<'a>(&self, root: &'a RootRecord) -> std::borrow::Cow<'a, Path> {
        if root.requested.is_relative()
            && let Some(base) = &self.relative_base
        {
            return base.0.join(&root.requested).into();
        }

        root.requested.as_path().into()
    }

    /// Number of entries (all trees).
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Complete scan-time evidence above a materialized tree, nearest first.
    pub(crate) fn root_parents(&self, id: NodeId) -> Option<&[AllocId]> {
        self.root_parents.get(&id).map(AsRef::as_ref)
    }

    /// Whether the scan recorded that the provider reported an epoch
    /// creation time for the directory `depth` levels above the tree `id`
    /// (0 is its parent). A zero in [`ScanResult::root_parents`] without
    /// this record is an unavailable creation time, never the epoch.
    pub(crate) fn root_parent_epoch(&self, id: NodeId, depth: usize) -> bool {
        self.root_parents(id)
            .and_then(|chain| chain.get(depth))
            .is_some_and(AllocId::weak)
            && self
                .root_parent_epochs
                .get(&id)
                .and_then(|epochs| epochs.get(depth))
                .is_some_and(|&reported| reported)
    }

    /// Fixture only: drop the epoch record of every node (`false`) or
    /// claim one for every node with a zero creation time (`true`), so a
    /// native case can show what the removal adapter does without the
    /// scan's evidence, and with evidence the filesystem never gave.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn fixture_node_epochs(mut self, claimed: bool) -> Self {
        for r in &mut self.nodes {
            if claimed && r.btime == 0 && r.flags & F_HAS_META != 0 {
                r.flags |= F_EPOCH_BIRTH;
            } else {
                r.flags &= !F_EPOCH_BIRTH;
            }
        }

        self
    }

    /// Fixture only: the same for the directories above each tree.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn fixture_root_parent_epochs(mut self, claimed: bool) -> Self {
        self.root_parent_epochs = if claimed {
            self.root_parents
                .iter()
                .map(|(&tree, chain)| (tree, chain.iter().map(AllocId::weak).collect()))
                .collect()
        } else {
            HashMap::new()
        };

        self
    }

    /// The parent was either listed by this scan or recorded immediately
    /// above an explicit root. Never infer a mount from an allocation ID.
    pub(crate) fn parent_mount(&self, node: Node<'_>) -> Option<u64> {
        match node.parent() {
            Some(id) => self.directory_mount(id),
            None => self.root_parent_mounts.get(&node.id()).copied(),
        }
    }

    pub(crate) fn directory_mount(&self, id: NodeId) -> Option<u64> {
        self.directory_mounts
            .get(self.nodes[id.index()].stats as usize)
            .copied()
            .flatten()
            .map(NonZeroU64::get)
    }

    /// Requested roots, in request order.
    pub fn roots(&self) -> &[RootRecord] {
        &self.roots
    }

    /// Distinct top-level trees, sorted by path.
    pub fn trees(&self) -> &[NodeId] {
        &self.trees
    }

    /// Sum over [`ScanResult::trees`]; overlapping roots are counted once.
    pub fn totals(&self) -> &Stats {
        &self.totals
    }

    pub fn info(&self) -> &ScanInfo {
        &self.info
    }

    /// Replaces the recorded start time and duration (consumes the result;
    /// used for reproducible golden output).
    pub fn with_timing(mut self, started: SystemTime, duration: Duration) -> ScanResult {
        self.info.started = started;
        self.info.duration = duration;
        self
    }

    /// Whether the whole requested scope was examined.
    pub fn complete(&self) -> bool {
        self.complete_with(false)
    }

    /// [`ScanResult::complete`], optionally treating `missing` roots as
    /// out of scope: a default target that does not exist on this machine
    /// is "not present", not "could not be read".
    pub fn complete_with(&self, missing_is_absent: bool) -> bool {
        !self.info.interrupted
            && self.totals.complete()
            && self.roots.iter().all(|r| match r.status {
                RootStatus::Missing => missing_is_absent,
                RootStatus::Inaccessible | RootStatus::NotScanned => false,
                _ => true,
            })
    }

    /// A view of one entry.
    pub fn node(&self, id: NodeId) -> Node<'_> {
        Node { r: self, id }
    }

    /// Depth-first preorder walk from `id`, children in name order. Return
    /// `false` from `f` to skip a node's children.
    pub fn walk(&self, id: NodeId, mut f: impl FnMut(Node<'_>) -> bool) {
        let mut stack = vec![id.0];
        while let Some(n) = stack.pop() {
            let node = self.node(NodeId(n));
            if !f(node) {
                continue;
            }
            let r = &self.nodes[n as usize];
            if r.child_count > 0 {
                for c in (r.first_child..r.first_child + r.child_count).rev() {
                    stack.push(c);
                }
            }
        }
    }

    /// All issues in deterministic path order (trees, then preorder).
    pub fn issues_in_order(&self) -> Vec<(NodeId, Issue)> {
        let mut out = Vec::with_capacity(self.issues.len());
        if self.issues.is_empty() {
            return out;
        }
        for &t in &self.trees {
            self.walk(t, |n| {
                out.extend(n.issues().iter().map(|i| (n.id(), *i)));
                true
            });
        }
        out
    }

    /// Number of issues attached to entries.
    pub fn issue_count(&self) -> usize {
        self.issues.len()
    }

    /// Sparse issue records in arena order. Presentation supplies its own
    /// ordering when it does not need to walk the arena.
    pub(crate) fn issue_records(&self) -> impl Iterator<Item = (NodeId, Issue)> + '_ {
        self.issue_nodes
            .iter()
            .copied()
            .zip(self.issues.iter().copied())
    }

    /// Heap bytes held, by component.
    pub fn memory_usage(&self) -> MemoryUsage {
        use std::mem::size_of;
        MemoryUsage {
            nodes: self.nodes.capacity() * size_of::<NodeRecord>(),
            names: self.names.capacity(),
            dir_stats: self.stats.capacity() * size_of::<Stats>() + self.fs_bounds.capacity() * 4,
            issues: self.issues.capacity() * size_of::<Issue>() + self.issue_nodes.capacity() * 4,
            other: self.devs.capacity() * 8
                + self.root_conflicts.capacity() * size_of::<(usize, RootConflict)>()
                + self
                    .relative_base
                    .as_ref()
                    .map_or(0, |base| base.0.as_os_str().len())
                + self.darwin_temp.as_ref().map_or(0, |temp| {
                    size_of::<DarwinTemp>()
                        + temp.account.path().as_os_str().len()
                        + size_of_val(&*temp.chain)
                })
                + self.home_exclusions.as_ref().map_or(0, |inputs| {
                    inputs.home.capacity()
                        + inputs.patterns.capacity() * size_of::<String>()
                        + inputs.patterns.iter().map(String::capacity).sum::<usize>()
                })
                + self.links.capacity() * size_of::<LinkRecord>()
                + self.weak_peers.capacity() * size_of::<(u16, u64)>()
                + self.trees.capacity() * 4
                + self.roots.capacity() * size_of::<RootRecord>()
                + self.directory_mounts.capacity() * size_of::<Option<NonZeroU64>>()
                + self.root_parent_mounts.capacity() * size_of::<(NodeId, u64)>()
                + self.root_parents.capacity() * size_of::<(NodeId, Box<[AllocId]>)>()
                + self
                    .root_parents
                    .values()
                    .map(|p| size_of_val(&**p))
                    .sum::<usize>()
                + self.root_parent_epochs.capacity() * size_of::<(NodeId, Box<[bool]>)>()
                + self
                    .root_parent_epochs
                    .values()
                    .map(|p| size_of_val(&**p))
                    .sum::<usize>(),
        }
    }

    /// Scan-wide sharing observations of `id`, if it was seen at more than
    /// one path or with a link count above one. `None` means: one path, link
    /// count one, as far as this scan observed. Binary search; no
    /// allocation.
    pub fn link_group(&self, id: AllocId) -> Option<LinkGroup> {
        let dev = u16::try_from(self.devs.iter().position(|d| *d == id.dev)?).ok()?;
        let key = (dev, id.ino, id.btime);
        self.links
            .binary_search_by(|l| l.key.cmp(&key))
            .ok()
            .map(|i| self.links[i].group)
    }

    /// Number of identities with a [`LinkGroup`].
    pub fn link_groups(&self) -> usize {
        self.links.len()
    }

    /// Index from file identity to every entry (path) with that identity, in
    /// preorder. Built on demand and owned by the caller, so the result itself
    /// stays immutable and needs no interior mutability.
    pub fn identity_index(&self) -> HashMap<FileId, Vec<NodeId>> {
        let mut m: HashMap<FileId, Vec<NodeId>> = HashMap::new();
        for &t in &self.trees {
            self.walk(t, |n| {
                if n.has_meta() {
                    m.entry(n.file_id()).or_default().push(n.id());
                }
                true
            });
        }
        m
    }
}

// The sorted observations include skipped entries for this check alone.
// A distinct excluded name still requires a link. Matching placeholders
// corroborate a separately seeded root. A mount can be an alias.
fn check_special_peers(
    nodes: &mut [NodeRecord],
    order: &[u32],
    ids: &[AllocationPosition],
    placeholders: &HashSet<NodeId>,
) {
    for inode in ids.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        if inode.len() < 2 {
            continue;
        }

        let weak = inode.iter().any(|id| id.2 == 0);

        for peers in inode.chunk_by(|a, b| a.2 == b.2) {
            let indices = peers.iter().map(|p| order[p.3 as usize] as usize);

            if !indices
                .clone()
                .any(|i| nodes[i].special() != SpecialEvidence::None)
            {
                continue;
            }

            let first = &nodes[order[peers[0].3 as usize] as usize];
            let paths = indices
                .clone()
                .filter(|&i| {
                    let n = &nodes[i];
                    n.contributes()
                        || (n.state() == State::Excluded
                            && !is_fs_boundary(nodes, n)
                            && !placeholders.contains(&NodeId(i as u32)))
                })
                .count();
            let consistent = first.special().identified()
                && !weak
                && paths <= first.nlink as usize
                && indices.clone().all(|i| {
                    let n = &nodes[i];
                    n.special() == first.special()
                        && n.flags & F_MODE_MISSING == 0
                        && n.nlink == first.nlink
                        && n.ctime == first.ctime
                        && n.mtime == first.mtime
                        && n.mode == first.mode
                        && n.logical == first.logical
                        && n.allocated == first.allocated
                });

            if !consistent {
                for i in indices {
                    nodes[i].invalidate_special();
                }
            }
        }
    }
}

fn self_stats(r: &NodeRecord, (warnings, errors): (u64, u64)) -> Stats {
    let st = r.state();
    let mut s = Stats {
        warnings,
        errors,
        ..Stats::default()
    };
    if st.skipped() {
        s.skipped = 1;
    } else if r.contributes() {
        s.logical = r.logical;
        s.allocated = r.allocated;
        if r.flags & F_COUNTED != 0 {
            s.unique = r.allocated;
        }
    }
    match st {
        State::Unreadable => s.unreadable = 1,
        State::NotScanned => s.not_scanned = 1,
        _ => {}
    }
    s
}

/// Read-only view of one entry.
#[derive(Debug, Clone, Copy)]
pub struct Node<'a> {
    r: &'a ScanResult,
    id: NodeId,
}

impl<'a> Node<'a> {
    fn rec(&self) -> &'a NodeRecord {
        &self.r.nodes[self.id.index()]
    }

    pub fn id(&self) -> NodeId {
        self.id
    }

    /// Base name (raw bytes); for a tree root, the absolute path.
    pub fn name(&self) -> &'a OsStr {
        OsStr::from_bytes(self.name_bytes())
    }

    pub fn name_bytes(&self) -> &'a [u8] {
        name_of(&self.r.nodes, &self.r.names, self.id)
    }

    /// Absolute path.
    pub fn path(&self) -> PathBuf {
        path_of(&self.r.nodes, &self.r.names, self.id)
    }

    /// Absolute path as raw bytes, appended to `out`.
    pub fn path_bytes(&self, out: &mut Vec<u8>) {
        path_bytes_of(&self.r.nodes, &self.r.names, self.id, out);
    }

    pub fn kind(&self) -> Kind {
        self.rec().kind()
    }

    pub fn state(&self) -> State {
        self.rec().state()
    }

    pub fn is_dir(&self) -> bool {
        self.kind() == Kind::Dir
    }

    /// Include this entry in content totals. A directory alias can carry
    /// incomplete coverage without owning a second copy of the directory.
    pub(crate) fn contributes(&self) -> bool {
        self.rec().contributes()
    }

    pub fn logical(&self) -> u64 {
        self.rec().logical
    }

    pub fn allocated(&self) -> u64 {
        self.rec().allocated
    }

    pub fn nlink(&self) -> u32 {
        self.rec().nlink
    }

    pub fn mode(&self) -> u16 {
        self.rec().mode
    }

    pub(crate) fn has_mode(&self) -> bool {
        self.has_meta() && self.rec().flags & F_MODE_MISSING == 0
    }

    /// A clear flag includes unknown modes. It cannot establish write access.
    pub(crate) fn parent_has_no_write_bits(&self) -> bool {
        match self.parent() {
            Some(id) => self.r.node(id).has_no_write_bits(),
            None => self.rec().flags & F_PARENT_NO_WRITE_BITS != 0,
        }
    }

    pub(crate) fn has_no_write_bits(&self) -> bool {
        self.has_mode() && self.mode() & 0o222 == 0
    }

    pub fn file_id(&self) -> FileId {
        let r = self.rec();
        FileId {
            dev: self.r.devs[r.dev as usize],
            ino: r.ino,
        }
    }

    /// Allocation identity ([`AllocId`]); `None` for directories, entries
    /// without metadata and policy-skipped entries.
    pub fn alloc_id(&self) -> Option<AllocId> {
        alloc_key(self.rec()).map(|(dev, ino, btime)| AllocId {
            dev: self.r.devs[dev as usize],
            ino,
            btime,
        })
    }

    /// The `(device, inode, birth time)` triple of any entry with metadata,
    /// directories included: the identity of the object a path names, used
    /// to tell an unchanged object from a replacement across scans. For a
    /// non-directory outside skipped subtrees it equals
    /// [`Node::alloc_id`].
    pub fn object_id(&self) -> Option<AllocId> {
        self.has_meta().then(|| {
            let f = self.file_id();
            AllocId {
                dev: f.dev,
                ino: f.ino,
                btime: self.btime_ns(),
            }
        })
    }

    /// Scan-wide sharing observations of this entry's allocation identity.
    pub fn link_group(&self) -> Option<LinkGroup> {
        let (dev, ino, btime) = alloc_key(self.rec())?;
        let key = (dev, ino, btime);
        let l = &self.r.links;
        l.binary_search_by(|x| x.key.cmp(&key))
            .ok()
            .map(|i| l[i].group)
    }

    /// A sighting of this inode without a birth time might be another
    /// observation of this allocation. Existing unique attribution keeps
    /// the distinct allocation keys unchanged.
    pub fn has_weak_allocation_peer(&self) -> bool {
        alloc_key(self.rec())
            .is_some_and(|(dev, ino, _)| self.r.weak_peers.binary_search(&(dev, ino)).is_ok())
    }

    /// Metadata was read (false for entries whose `lstat` failed).
    pub fn has_meta(&self) -> bool {
        self.rec().flags & F_HAS_META != 0
    }

    /// A listing can identify a regular file even when its size is unknown.
    /// Callers still decide which subtrees to skip.
    pub(crate) fn is_measured_file(&self) -> bool {
        self.kind() == Kind::File && self.has_meta()
    }

    pub fn mount_point(&self) -> bool {
        self.rec().flags & F_MOUNT_POINT != 0
    }

    /// The entry starts another filesystem than its parent's (mount flag,
    /// device change between examined entries, or an `other-fs`
    /// placeholder). A tree root is one only by its mount flag or state.
    pub fn is_fs_boundary(&self) -> bool {
        is_fs_boundary(&self.r.nodes, self.rec())
    }

    /// Filesystem boundaries strictly below this entry (saturating). O(1):
    /// computed once when the result is built, never by a walk.
    pub fn fs_boundaries_below(&self) -> u32 {
        let r = self.rec();
        if r.stats == NONE || self.r.fs_bounds.is_empty() {
            0
        } else {
            self.r.fs_bounds[r.stats as usize]
        }
    }

    /// The entry's allocated bytes count towards `unique` (false for the
    /// second and later paths of the same file identity).
    pub fn counted(&self) -> bool {
        self.rec().flags & F_COUNTED != 0
    }

    pub fn mtime_ns(&self) -> i64 {
        self.rec().mtime
    }

    pub fn atime_ns(&self) -> i64 {
        self.rec().atime
    }

    pub fn ctime_ns(&self) -> i64 {
        self.rec().ctime
    }

    /// Creation time. Zero can also mean unavailable.
    pub fn btime_ns(&self) -> i64 {
        self.rec().btime
    }

    /// No-follow evidence used only when the exact namespace type matters.
    pub(crate) fn special(&self) -> SpecialEvidence {
        self.rec().special()
    }

    /// Per-observation evidence, deliberately outside the allocation key.
    pub(crate) fn epoch_birth(&self) -> bool {
        self.rec().flags & F_EPOCH_BIRTH != 0
    }

    pub fn parent(&self) -> Option<NodeId> {
        let p = self.rec().parent;
        (p != NONE).then_some(NodeId(p))
    }

    /// Children, sorted by name bytewise.
    pub fn children(&self) -> impl ExactSizeIterator<Item = NodeId> + DoubleEndedIterator + 'a {
        let r = self.rec();
        let start = if r.child_count == 0 { 0 } else { r.first_child };
        (start..start + r.child_count).map(NodeId)
    }

    pub fn child_count(&self) -> usize {
        self.rec().child_count as usize
    }

    /// Child with exactly this name (binary search over the contiguous,
    /// name-sorted child range; bytewise; no allocation).
    pub fn child(&self, name: &[u8]) -> Option<NodeId> {
        let r = self.rec();
        if r.child_count == 0 {
            return None;
        }
        let (mut lo, mut hi) = (r.first_child, r.first_child + r.child_count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match name_of(&self.r.nodes, &self.r.names, NodeId(mid)).cmp(name) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Some(NodeId(mid)),
            }
        }
        None
    }

    /// Aggregated statistics of the subtree rooted here (including itself).
    pub fn stats(&self) -> Stats {
        let r = self.rec();
        if r.stats != NONE {
            return self.r.stats[r.stats as usize];
        }
        let (mut w, mut e) = (0, 0);
        for i in self.issues() {
            if i.warning {
                w += 1;
            } else {
                e += 1;
            }
        }
        self_stats(r, (w, e))
    }

    /// Issues attached to this entry.
    pub fn issues(&self) -> &'a [Issue] {
        let ids = &self.r.issue_nodes;
        let start = ids.partition_point(|id| *id < self.id);
        let end = ids[start..].partition_point(|id| *id == self.id) + start;
        &self.r.issues[start..end]
    }
}
