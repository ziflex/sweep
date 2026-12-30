//! Private, one-shot manual removal with explicit interactive confirmation.
//! See docs/execution.md for the limits of live validation.
#![forbid(unsafe_code)]

use crate::platform::{ErrClass, Kind, SpecialEvidence, SysOp};
use crate::scanner::CancelToken;
use crate::storage::{AllocId, DarwinTemp, Node, NodeId, ScanIdentity, ScanResult, State, locate};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
mod fixtures;
#[cfg(all(test, target_os = "linux"))]
mod linux_fixtures;
#[cfg(any(target_os = "linux", test))]
pub(crate) mod mount_paths;
mod outcome;
mod partition;
mod protection;
#[cfg(test)]
mod tests;
mod traversal;

#[cfg(all(target_os = "macos", target_arch = "aarch64", not(test)))]
pub(crate) use crate::platform::darwin::removal::darwin_temp;
pub(crate) use outcome::{
    Attempt, Counts, Observation, Outcome, Report, Status, permission_denied,
};
pub(crate) use protection::Protection;
use traversal::run;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Error {
    Empty,
    Stale,
    Incomplete,
    UnverifiedEpoch,
    Changed,
    /// Only a native pre-dispatch check of this directory can establish
    /// that its timestamps changed while the binding stayed verifiable.
    VerifiedDirectoryChange,
    // Two marks reach one location through different spellings. A rescan
    // observes the same namespace again; only the selection can resolve it.
    Overlap,
    Unexpected,
    Protected,
    UnverifiedTemp,
    #[cfg(any(target_os = "linux", test))]
    ProtectedAlias,
    #[cfg(any(target_os = "linux", test))]
    MountMapping,
    #[cfg(any(target_os = "linux", test))]
    MountChanged,
    // The table itself could not be read or parsed reliably.
    #[cfg(target_os = "linux")]
    MountTable,
    Boundary,
    ReadOnlyDirectory,
    Socket,
    Unsupported,
    Cancelled,
    Io(i32),
    Uncertain,
    Internal,
}

pub(crate) fn check(cancel: &CancelToken) -> Result<(), Error> {
    if cancel.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

/// Captured by the selection owner, while node ids still belong to its scan.
/// Never import an arbitrary list of numbers from another view or the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Selection {
    scan: ScanIdentity,
    revision: u64,
    ids: BTreeSet<NodeId>,
    // Marks that `ids` replaced with their siblings. They stay in place,
    // but still take part in the home and alias checks.
    split_roots: Vec<NodeId>,
}

impl Selection {
    pub(crate) fn capture(scan: &ScanResult, revision: u64, ids: &BTreeSet<NodeId>) -> Self {
        Self {
            scan: scan.identity().clone(),
            revision,
            ids: ids.clone(),
            split_roots: Vec::new(),
        }
    }

    /// Splitting a mark into siblings must not turn a home or a protected
    /// alias into an ordinary selection. Capture the split marks with the
    /// ids that replace them: preparation then retains the original checks,
    /// and dispatch refuses a selection that lost them.
    pub(crate) fn reduced(
        scan: &ScanResult,
        revision: u64,
        ids: &BTreeSet<NodeId>,
        split_roots: &BTreeSet<NodeId>,
    ) -> Self {
        Self {
            split_roots: split_roots.iter().copied().collect(),
            ..Self::capture(scan, revision, ids)
        }
    }

    pub(crate) fn matches(&self, scan: &ScanResult, revision: u64, ids: &BTreeSet<NodeId>) -> bool {
        &self.scan == scan.identity() && self.revision == revision && &self.ids == ids
    }

    /// Every root the home and alias checks cover, split marks first.
    fn guarded<'a>(&'a self, roots: &'a [NodeId]) -> impl Iterator<Item = NodeId> + 'a {
        self.split_roots.iter().chain(roots).copied()
    }
}

#[derive(Debug)]
pub(crate) struct Request {
    scan: Arc<ScanResult>,
    selected: Selection,
    // The session's native policy at preparation. Live dispatch must use
    // the same one: `confirmed` refuses a backend bound to another.
    protection: Protection,
    // Only requests that depend on the exception retain this observation.
    pub(crate) darwin_temp: Option<Arc<DarwinTemp>>,
    roots: Vec<NodeId>,
    order: Vec<NodeId>,
    // Enter each directory immediately before its first postorder operation.
    // Nested directories may share an offset, outermost first.
    enter: Vec<(usize, NodeId)>,
    // The selected directories and every directory below a split mark.
    directories: HashSet<crate::platform::FileId>,
}

// The production constructor consumes both the reviewed request and the
// UI's single-use decision. Neither a preview nor a selection is authority.
mod authority {
    use super::Request;

    pub(super) struct AuthorizedRequest(Request);

    impl AuthorizedRequest {
        pub(super) fn interactive(request: Request, _decision: crate::tui::Affirmed) -> Self {
            Self(request)
        }

        #[cfg(test)]
        pub(super) fn fixture(request: Request) -> Self {
            Self(request)
        }

        pub(super) fn consume(self) -> Request {
            self.0
        }
    }
}
use authority::AuthorizedRequest;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum CheckSource {
    Entry,
    /// None for the recorded ancestry above the materialized tree.
    Enclosing(Option<NodeId>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InspectionFailure {
    pub source: CheckSource,
    pub error: Error,
}
impl From<Error> for InspectionFailure {
    fn from(error: Error) -> Self {
        Self {
            source: CheckSource::Entry,
            error,
        }
    }
}
#[derive(Debug, Clone)]
pub(crate) struct Finding {
    pub node: NodeId,
    pub error: Error,
    pub source: CheckSource,
    pub unchecked_contents: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct BlockedGroup {
    pub root: NodeId,
    pub findings: Vec<Finding>,
    /// Intermediate directories between sockets and this mark, in tree order.
    pub socket_parents: Vec<NodeId>,
    /// The reduced review contains siblings from inside this mark.
    pub split: bool,
}

#[derive(Debug)]
pub(crate) struct Blockers {
    pub groups: Vec<BlockedGroup>,
    pub remaining: BTreeSet<NodeId>,
    pub remaining_roots: usize,
}

/// The marks that a reduced review replaces with their siblings.
pub(crate) fn split_roots(groups: &[BlockedGroup]) -> impl Iterator<Item = NodeId> {
    groups.iter().filter(|g| g.split).map(|g| g.root)
}

#[derive(Debug)]
pub(crate) enum Preparation {
    Ready(Request),
    Blocked(Blockers),
}

impl Request {
    pub(crate) fn scan(&self) -> &Arc<ScanResult> {
        &self.scan
    }
    pub(crate) fn roots(&self) -> &[NodeId] {
        &self.roots
    }
    pub(crate) fn order(&self) -> &[NodeId] {
        &self.order
    }
    pub(crate) fn protection(&self) -> Protection {
        self.protection
    }
    pub(crate) fn matches(&self, scan: &ScanResult, revision: u64, ids: &BTreeSet<NodeId>) -> bool {
        self.selected.matches(scan, revision, ids)
    }

    /// The account comes from the native backend after confirmation. Check
    /// every enclosing root and every directory identity before issuing a
    /// step, even when a protected location sorts after an ordinary tree.
    pub(crate) fn protect_home(
        &self,
        home: &Path,
        id: AllocId,
        cancel: &CancelToken,
    ) -> Result<(), Error> {
        if self.directories.contains(&crate::platform::FileId {
            dev: id.dev,
            ino: id.ino,
        }) {
            return Err(Error::Protected);
        }

        for root in self.selected.guarded(&self.roots) {
            check(cancel)?;
            if home.starts_with(self.scan.node(root).path()) {
                return Err(Error::Protected);
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn prepare(
        scan: Arc<ScanResult>,
        selected: Selection,
        protection: Protection,
        cancel: &CancelToken,
    ) -> Result<Self, Error> {
        // Tests that expect a partition must inspect `Preparation` itself.
        match Self::prepare_with(scan, selected, protection, cancel, |_| {})
            .map_err(|failure| failure.error)?
        {
            Preparation::Ready(req) => Ok(req),
            Preparation::Blocked(b) => {
                panic!("expected a ready request or a request-wide error, got {b:?}")
            }
        }
    }

    // Only a complete, conflict-free walk may expose a partition. A
    // blocked result carries no request and can never become a grant.
    pub(crate) fn prepare_with(
        scan: Arc<ScanResult>,
        selected: Selection,
        protection: Protection,
        cancel: &CancelToken,
        mut visiting: impl FnMut(NodeId),
    ) -> Result<Preparation, InspectionFailure> {
        check(cancel)?;
        if &selected.scan != scan.identity()
            || selected
                .ids
                .iter()
                .chain(&selected.split_roots)
                .any(|id| id.index() >= scan.len())
        {
            return Err(Error::Stale.into());
        }
        if selected.ids.is_empty() {
            return Err(Error::Empty.into());
        }
        if scan.info().interrupted {
            return Err(Error::Incomplete.into());
        }

        let (roots, covered) = effective_roots(&scan, &selected, cancel)?;
        let review = protection::Review::new(protection, &scan, cancel)?;
        let mut needs_temp = false;

        let mut dirs = HashSet::new();
        let mut names = HashMap::new();
        let mut order = Vec::new();
        let mut enter = Vec::new();
        let mut stack = Vec::new();
        let mut effective = Vec::new();
        let mut groups = Vec::new();
        let mut remaining = BTreeSet::new();
        let mut sibling_roots = 0;
        let mut marks = Vec::new();
        // Include invalid nodes when testing attachment conflicts. A gap in
        // a skipped tree must never promote a separate observation within it.
        let mut scope = HashSet::new();
        for id in roots {
            check(cancel)?;
            let root = scan.node(id);
            let path = root.path();
            let decision = review
                .check_node(id)
                .and_then(|()| protection.check_path(&path, review.temp));
            let under_temp = decision == Ok(true);
            needs_temp |= under_temp;
            let mut veto = decision.err();

            if veto.is_none() {
                // Without a namespace key a second spelling of this entry
                // cannot be recognized. That is ambiguous overlap: no split.
                let parent = parent_id(&scan, root).map_err(|error| InspectionFailure {
                    source: CheckSource::Enclosing(root.parent()),
                    error,
                })?;
                let key = (parent, path.file_name().ok_or(Error::Changed)?.to_owned());
                if let Some(&previous) = names.get(&key) {
                    let other = scan.node(previous);
                    if root.is_dir()
                        || other.object_id() != root.object_id()
                        || other.kind() != root.kind()
                        || other.special() != root.special()
                    {
                        return Err(Error::Changed.into());
                    }
                    validate(root)?;
                    if remaining.contains(&previous) {
                        remaining.insert(id);
                    }
                    continue;
                }
                names.insert(key, id);
            }
            // Below a protected root, report the root alone. The walk still
            // records every node for the overlap and panic checks.
            let vetoed = veto.is_some();
            let mut findings = Vec::new();
            let mut read_only = false;

            if !vetoed
                && let Some(failure) =
                    unverified_ancestor(&scan, root, &review, under_temp, cancel)?
            {
                findings.push(Finding {
                    node: id,
                    source: failure.source,
                    error: failure.error,
                    unchecked_contents: root.is_dir(),
                });
            }
            stack.push((id, false));
            while let Some((n, visited)) = stack.pop() {
                check(cancel)?;
                let node = scan.node(n);
                if visited {
                    order.push(n);
                    continue;
                }
                visiting(n);
                if scan.trees().len() > 1 {
                    scope.insert(n);
                }
                if selected.ids.contains(&n) {
                    marks.push(n);
                }
                if node.is_dir() && node.object_id().is_some() && !dirs.insert(node.file_id()) {
                    return Err(Error::Overlap.into());
                }
                // A caught provider panic invalidates the whole partition,
                // including below a protected or otherwise blocked group.
                if node.issues().iter().any(|i| i.err.sys == SysOp::Internal) {
                    return Err(Error::Internal.into());
                }
                if (!vetoed || n == id)
                    && let Some(error) = veto
                        .take()
                        .or_else(|| review.check_node(n).and_then(|()| validate(node)).err())
                {
                    findings.push(Finding {
                        node: n,
                        error,
                        source: CheckSource::Entry,
                        unchecked_contents: node.is_dir(),
                    });
                }
                if node.is_dir() {
                    read_only |= partition::blocks_contents(node);
                    enter.push((order.len(), n));
                    stack.push((n, true));
                    stack.extend(node.children().rev().map(|child| (child, false)));
                } else {
                    order.push(n);
                }
            }

            if findings.is_empty() && !read_only && !root.parent_has_no_write_bits() {
                effective.push(id);
                remaining.extend(marks.drain(..));
            } else {
                marks.clear();
                let before = remaining.len();
                let socket_parents = partition::siblings(
                    &scan,
                    root,
                    &mut findings,
                    read_only,
                    &mut remaining,
                    cancel,
                )?;
                let added = remaining.len() - before;
                sibling_roots += added;
                findings.sort_by_cached_key(|f| locate::path_of(&scan, f.node));
                groups.push(BlockedGroup {
                    root: id,
                    findings,
                    socket_parents,
                    split: added > 0,
                });
            }
        }
        check_isolation(&scan, covered, &dirs, &scope, cancel)?;
        check(cancel)?;
        if !groups.is_empty() {
            return Ok(Preparation::Blocked(Blockers {
                groups,
                remaining,
                remaining_roots: effective.len() + sibling_roots,
            }));
        }
        if remaining != selected.ids {
            return Err(Error::Stale.into());
        }

        // A blocked group can lose its evidence on refresh. Partition
        // first so independent marks can still be reviewed. Every request
        // that reaches confirmation must also bind its retained folders.
        if protection == Protection::Darwin {
            for &id in &selected.split_roots {
                check(cancel)?;
                review.check_node(id)?;
                needs_temp |= protection.check_path(&scan.node(id).path(), review.temp)?;
            }
        }

        // Only now: a retained ancestor is not an overlapping selection.
        add_split_directories(&scan, &selected.split_roots, &mut dirs, cancel)?;

        Ok(Preparation::Ready(Self {
            darwin_temp: scan.darwin_temp.as_ref().filter(|_| needs_temp).cloned(),
            scan,
            selected,
            protection,
            roots: effective,
            order,
            enter,
            directories: dirs,
        }))
    }
}

// Protect the whole original tree by identity without adding operations or
// counting kept entries in the totals.
fn add_split_directories(
    scan: &ScanResult,
    split_roots: &[NodeId],
    dirs: &mut HashSet<crate::platform::FileId>,
    cancel: &CancelToken,
) -> Result<(), Error> {
    let mut stack = split_roots.to_vec();

    while let Some(id) = stack.pop() {
        check(cancel)?;
        let dir = scan.node(id);

        // A directory already present was selected with all its contents.
        if !dirs.insert(dir.file_id()) {
            continue;
        }

        for child in dir.children() {
            check(cancel)?;
            if scan.node(child).is_dir() {
                stack.push(child);
            }
        }
    }

    Ok(())
}

// Whether each unmarked ancestor is itself covered by a mark.
type Coverage = HashMap<NodeId, bool>;
fn effective_roots(
    scan: &ScanResult,
    selected: &Selection,
    cancel: &CancelToken,
) -> Result<(Vec<NodeId>, Coverage), Error> {
    // Memoize shared prefixes. Selecting a chain must not repeatedly walk
    // every ancestor or materialize every descendant's full path.
    let mut covered = HashMap::new();
    let mut roots = Vec::new();
    let mut chain = Vec::new();
    for &id in &selected.ids {
        check(cancel)?;
        let mut cur = scan.node(id).parent();
        let mut nested = false;
        while let Some(p) = cur {
            check(cancel)?;
            if selected.ids.contains(&p) {
                nested = true;
                break;
            }
            if let Some(&seen) = covered.get(&p) {
                nested = seen;
                break;
            }
            chain.push(p);
            cur = scan.node(p).parent();
        }
        for p in chain.drain(..) {
            covered.insert(p, nested);
        }
        if !nested {
            roots.push(id);
        }
    }
    roots.sort_by_cached_key(|&id| locate::path_of(scan, id));
    Ok((roots, covered))
}

fn check_isolation(
    scan: &ScanResult,
    covered: Coverage,
    dirs: &HashSet<crate::platform::FileId>,
    scope: &HashSet<NodeId>,
    cancel: &CancelToken,
) -> Result<(), Error> {
    // A second spelling may place a mark below a selected directory
    // without an arena edge between them. Check each shared prefix once,
    // including the ancestors recorded above materialized tree roots.
    let mut outer_trees = HashSet::new();
    for (p, nested) in covered {
        check(cancel)?;
        if !nested && scan.node(p).parent().is_none() {
            outer_trees.insert(p);
        }
        if !nested && dirs.contains(&scan.node(p).file_id()) {
            return Err(Error::Overlap);
        }
    }
    if scan.trees().len() > 1 {
        for &tree in scan.trees() {
            check(cancel)?;
            if !scope.contains(&tree) && !outer_trees.contains(&tree) {
                continue;
            }
            for parent in scan.root_parents(tree).unwrap_or_default() {
                if dirs.contains(&crate::platform::FileId {
                    dev: parent.dev,
                    ino: parent.ino,
                }) {
                    return Err(Error::Overlap);
                }
            }
        }
        for attachment in locate::attachments_with(scan, &|| check(cancel))? {
            if attachment
                .representation
                .is_some_and(|n| scope.contains(&n))
                || matches!(attachment.anchor, locate::Anchor::At(a) | locate::Anchor::Below(a)
                        if scope.contains(&a) || dirs.contains(&scan.node(a).file_id()))
            {
                return Err(Error::Overlap);
            }
        }
    }
    Ok(())
}

// A missing ancestor is already known at review time. Live verification
// must still rebind the recorded chain when execution reaches this branch.
fn unverified_ancestor<'a>(
    scan: &'a ScanResult,
    mut node: Node<'a>,
    review: &protection::Review<'_>,
    under_temp: bool,
    cancel: &CancelToken,
) -> Result<Option<InspectionFailure>, Error> {
    while let Some(parent) = node.parent() {
        check(cancel)?;
        node = scan.node(parent);

        let verified = if under_temp && node.is_fs_boundary() {
            Err(Error::Boundary)
        } else {
            review
                .check_node(parent)
                .and_then(|()| reviewed_directory(node))
        };

        if let Err(error) = verified {
            return Ok(Some(InspectionFailure {
                source: CheckSource::Enclosing(Some(parent)),
                error,
            }));
        }
    }

    Ok((!anchored(scan, node.id())).then_some(InspectionFailure {
        source: CheckSource::Enclosing(None),
        error: Error::Incomplete,
    }))
}

/// The chain above a tree root is complete, and each zero creation time
/// in it is one the provider reported as the epoch. A zero without that
/// record is an unavailable creation time and identifies nothing.
fn anchored(scan: &ScanResult, tree: NodeId) -> bool {
    scan.root_parents(tree).is_some_and(|chain| {
        chain
            .iter()
            .enumerate()
            .all(|(depth, id)| !id.weak() || scan.root_parent_epoch(tree, depth))
    })
}

fn validate(n: Node<'_>) -> Result<(), Error> {
    if n.is_fs_boundary() {
        return Err(Error::Boundary);
    }
    if n.state() != State::Scanned
        || !n.has_meta()
        || n.issues()
            .iter()
            .any(|i| i.err.class != ErrClass::SymlinkNotFollowed)
    {
        return Err(Error::Incomplete);
    }

    match n.special() {
        SpecialEvidence::Fifo | SpecialEvidence::Socket => {
            let id = n.file_id();

            if id.dev == 0
                || id.ino == 0
                || !n.has_mode()
                || n.nlink() == 0
                || n.has_weak_allocation_peer()
            {
                return Err(Error::Incomplete);
            }
        }
        SpecialEvidence::Unverified => return Err(Error::Incomplete),
        SpecialEvidence::None => {
            if !matches!(n.kind(), Kind::File | Kind::Symlink | Kind::Dir) {
                return Err(Error::Unsupported);
            }
        }
    }

    if n.is_dir() {
        reviewed_directory(n)?;
    } else if n.btime_ns() == 0 && !reviewed_epoch_entry(n) {
        return Err(Error::UnverifiedEpoch);
    }
    if n.parent().is_some() && !component(n.name_bytes()) {
        return Err(Error::Changed);
    }

    // Only an otherwise complete observation permits reviewing siblings.
    // A socket itself always fails preparation, including as a direct mark.
    if n.special() == SpecialEvidence::Socket {
        return Err(Error::Socket);
    }

    Ok(())
}

/// A file or link whose zero creation time the provider reported as the
/// epoch, with no other sighting that contradicts it. macOS providers
/// corroborate files only, so a link never carries the evidence there.
pub(crate) fn reviewed_epoch_entry(n: Node<'_>) -> bool {
    matches!(n.kind(), Kind::File | Kind::Symlink)
        && n.btime_ns() == 0
        && n.epoch_birth()
        && !n.has_weak_allocation_peer()
}

// A materialized directory carries the provider's epoch proof in its node.
// Above a tree root an AllocId on its own is insufficient: only the scan's
// record that the provider reported that zero counts (`anchored`).
fn reviewed_directory(n: Node<'_>) -> Result<AllocId, Error> {
    let id = n
        .object_id()
        .filter(|_| n.is_dir() && n.special() == SpecialEvidence::None)
        .ok_or(Error::Incomplete)?;
    if id.weak() {
        if n.is_fs_boundary() {
            return Err(Error::Boundary);
        }
        if n.state() != State::Scanned || !n.issues().is_empty() {
            return Err(Error::Incomplete);
        }
        if !n.epoch_birth() {
            return Err(Error::UnverifiedEpoch);
        }
        if n.parent().is_some() && !component(n.name_bytes()) {
            return Err(Error::Changed);
        }
    }
    Ok(id)
}

pub(crate) fn component(name: &[u8]) -> bool {
    !matches!(name, b"" | b"." | b"..") && !name.contains(&b'/') && !name.contains(&0)
}

pub(crate) fn parent_id(scan: &ScanResult, n: Node<'_>) -> Result<AllocId, Error> {
    match n.parent() {
        Some(id) => reviewed_directory(scan.node(id)),
        None => scan
            .root_parents(n.id())
            .and_then(|ids| ids.first().copied())
            .filter(|id| !id.weak() || scan.root_parent_epoch(n.id(), 0))
            .ok_or(Error::Incomplete),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Removing,
    Finished,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Progress {
    pub(crate) phase: Phase,
    pub(crate) current: Option<NodeId>,
    pub(crate) counts: Counts,
    pub(crate) total: usize,
}

/// Compare two observations of the same name around a failed call.
/// Reads may change access time. Even for a hard link, a denial cannot
/// explain another change to ctime or link count.
pub(crate) fn same_entry(before: crate::platform::Meta, after: crate::platform::Meta) -> bool {
    crate::platform::Meta {
        atime: after.atime,
        ..before
    } == after
}

/// Only Enter checks the reviewed membership. Remove requires emptiness.
/// Verify binds an already checked name again without enumerating it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BindingCheck {
    Enter,
    Remove,
    Verify,
}

/// Only this module can construct the non-cloneable, single-name capability.
/// Neither a path nor a read-only observer can be used as a substitute.
pub(crate) struct Step<'a> {
    scan: &'a ScanResult,
    id: NodeId,
}

impl<'a> Step<'a> {
    pub(crate) fn entry(&self) -> (&'a ScanResult, Node<'a>) {
        (self.scan, self.scan.node(self.id))
    }
}

pub(crate) trait Backend {
    fn begin(&mut self, request: &Request, cancel: &CancelToken) -> Result<(), Error>;
    /// Read-only checks of one effective root. Every root is checked
    /// before the first step, as preparation checks direct paths, so a
    /// refusal that only the backend can establish never follows an
    /// effect on an earlier root.
    fn check_root(
        &mut self,
        _scan: &ScanResult,
        _root: Node<'_>,
        _cancel: &CancelToken,
    ) -> Result<(), InspectionFailure> {
        Ok(())
    }
    fn inspect_directory(
        &mut self,
        scan: &ScanResult,
        n: Node<'_>,
        purpose: BindingCheck,
        cancel: &CancelToken,
    ) -> Result<(), InspectionFailure>;
    // Err is only for stops before dispatch. Once issued, preserve the return.
    fn apply(&mut self, step: Step<'_>, cancel: &CancelToken)
    -> Result<Attempt, InspectionFailure>;
}

/// The native removal of one explorer session: a path policy and the
/// constructor of the backend that enforces it, chosen together at session
/// setup from the provider. Preparation applies the policy. Only a
/// confirmed request with the same policy can construct the backend.
/// Neither part grants permission.
#[derive(Clone)]
pub(crate) struct Native {
    protection: Protection,
    backend: Arc<dyn Fn() -> Result<Box<dyn Backend>, Error> + Send + Sync>,
}

impl std::fmt::Debug for Native {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Native")
            .field("protection", &self.protection)
            .finish_non_exhaustive()
    }
}

impl Native {
    pub(crate) fn protection(&self) -> Protection {
        self.protection
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64", not(test)))]
    pub(crate) fn darwin() -> Self {
        Self {
            protection: Protection::Darwin,
            backend: Arc::new(|| Ok(Box::new(crate::platform::darwin::removal::Native::new()?))),
        }
    }

    // One implementation for every Linux architecture.
    #[cfg(all(target_os = "linux", not(test)))]
    pub(crate) fn linux() -> Self {
        Self {
            protection: Protection::Linux,
            backend: Arc::new(|| Ok(Box::new(crate::platform::linux::removal::Native::new()?))),
        }
    }

    #[cfg(test)]
    pub(crate) fn fixture(
        protection: Protection,
        backend: impl Fn() -> Result<Box<dyn Backend>, Error> + Send + Sync + 'static,
    ) -> Self {
        Self {
            protection,
            backend: Arc::new(backend),
        }
    }
}

pub(crate) fn confirmed(
    request: Request,
    decision: crate::tui::Affirmed,
    current: &Selection,
    native: &Native,
    cancel: &CancelToken,
    progress: impl FnMut(Progress),
) -> Report {
    let backend = if &request.selected != current {
        Err(Error::Stale)
    } else if request.protection != native.protection {
        // Never pair a reviewed request with another platform's backend.
        Err(Error::Internal)
    } else {
        check(cancel).and_then(|_| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (native.backend)()))
                .unwrap_or(Err(Error::Internal))
        })
    };
    let grant = AuthorizedRequest::interactive(request, decision);
    match backend {
        Ok(mut backend) => run(grant, current, &mut *backend, cancel, progress),
        Err(reason) => {
            let mut report = Report::new(grant.consume());
            report.stopped = Some((None, reason.into()));
            report
        }
    }
}
