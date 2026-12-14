//! Private, one-shot manual removal. Only the fixture harness can grant a
//! request in R1. See docs/execution.md for the limits of live validation.
#![forbid(unsafe_code)]

use crate::platform::{ErrClass, Kind};
use crate::scanner::CancelToken;
use crate::storage::{AllocId, Node, NodeId, ScanIdentity, ScanResult, State, locate};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
mod fixtures;
#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Error {
    Empty,
    Stale,
    Incomplete,
    Changed,
    Unexpected,
    Protected,
    Boundary,
    Unsupported,
    Cancelled,
    Io(i32),
    Uncertain,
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
#[derive(Debug, PartialEq, Eq)]
struct Selection {
    scan: ScanIdentity,
    revision: u64,
    ids: BTreeSet<NodeId>,
}

impl Selection {
    fn capture(scan: &ScanResult, revision: u64, ids: &BTreeSet<NodeId>) -> Self {
        Self {
            scan: scan.identity().clone(),
            revision,
            ids: ids.clone(),
        }
    }
}

#[derive(Debug)]
struct Request {
    scan: Arc<ScanResult>,
    selected: Selection,
    roots: Vec<NodeId>,
    order: Vec<NodeId>,
}

// The constructor belongs to a separate module. In a product build even
// request preparation has no way to mint a grant.
mod authority {
    use super::Request;

    pub(super) struct AuthorizedRequest(Request);

    impl AuthorizedRequest {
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

impl Request {
    fn prepare(
        scan: Arc<ScanResult>,
        selected: Selection,
        cancel: &CancelToken,
    ) -> Result<Self, Error> {
        check(cancel)?;
        if &selected.scan != scan.identity()
            || selected.ids.iter().any(|id| id.index() >= scan.len())
        {
            return Err(Error::Stale);
        }
        if selected.ids.is_empty() {
            return Err(Error::Empty);
        }
        if scan.info().interrupted {
            return Err(Error::Incomplete);
        }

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
        roots.sort_by_cached_key(|&id| locate::path_of(&scan, id));
        let mut dirs = HashSet::new();
        let mut names = HashMap::new();
        let mut order = Vec::new();
        let mut stack = Vec::new();
        let mut effective = Vec::new();
        for id in roots {
            let root = scan.node(id);
            let path = root.path();
            if !path.is_absolute() || path.file_name().is_none() || protected(&path) {
                return Err(Error::Protected);
            }
            // The scanner has already coalesced duplicate and covered roots.
            // Never conflate distinct hard links by allocation identity.
            let parent = parent_id(&scan, root)?;
            let key = (parent, path.file_name().ok_or(Error::Changed)?.to_owned());
            if let Some(previous) = names.insert(key, id) {
                let previous = scan.node(previous);
                if root.is_dir()
                    || previous.object_id() != root.object_id()
                    || previous.kind() != root.kind()
                {
                    return Err(Error::Changed);
                }
                validate(root)?;
                continue;
            }
            effective.push(id);
            stack.push((id, false));
            while let Some((n, visited)) = stack.pop() {
                check(cancel)?;
                let node = scan.node(n);
                if visited {
                    order.push(n);
                    continue;
                }
                validate(node)?;
                if node.is_dir() {
                    if !dirs.insert(node.file_id()) {
                        return Err(Error::Changed);
                    }
                    stack.push((n, true));
                    stack.extend(node.children().rev().map(|child| (child, false)));
                } else {
                    order.push(n);
                }
            }
        }
        // A second materialized tree reached through a gap or an alias
        // must never enlarge an already reviewed recursive operation.
        if scan.trees().len() > 1 && !dirs.is_empty() {
            for attachment in locate::attachments_with(&scan, &|| check(cancel))? {
                if let locate::Anchor::At(a) | locate::Anchor::Below(a) = attachment.anchor
                    && dirs.contains(&scan.node(a).file_id())
                {
                    return Err(Error::Changed);
                }
            }
        }
        Ok(Self {
            scan,
            selected,
            roots: effective,
            order,
        })
    }
}

fn validate(n: Node<'_>) -> Result<(), Error> {
    if n.is_fs_boundary() {
        return Err(Error::Boundary);
    }
    if n.state() != State::Scanned
        || n.object_id().is_none_or(|id| id.weak())
        || n.issues()
            .iter()
            .any(|i| i.err.class != ErrClass::SymlinkNotFollowed)
    {
        return Err(Error::Incomplete);
    }
    if !matches!(n.kind(), Kind::File | Kind::Symlink | Kind::Dir) {
        return Err(Error::Unsupported);
    }
    if n.parent().is_some() && !component(n.name_bytes()) {
        return Err(Error::Changed);
    }
    Ok(())
}

pub(crate) fn component(name: &[u8]) -> bool {
    !matches!(name, b"" | b"." | b"..") && !name.contains(&b'/') && !name.contains(&0)
}

pub(crate) fn parent_id(scan: &ScanResult, n: Node<'_>) -> Result<AllocId, Error> {
    match n.parent() {
        Some(id) => scan.node(id).object_id(),
        None => scan
            .root_parents(n.id())
            .and_then(|ids| ids.first().copied()),
    }
    .filter(|id| !id.weak())
    .ok_or(Error::Incomplete)
}

pub(crate) fn protected(p: &Path) -> bool {
    [
        "/",
        "/Users",
        "/Volumes",
        "/Library",
        "/Applications",
        "/opt",
        "/private",
        "/private/tmp",
        "/usr/local",
        "/etc",
        "/var",
        "/tmp",
    ]
    .iter()
    .any(|x| p == Path::new(x))
        || [
            "/System",
            "/bin",
            "/sbin",
            "/dev",
            "/private/etc",
            "/private/var",
        ]
        .iter()
        .any(|x| p.starts_with(x))
        || (p.starts_with("/usr") && !p.starts_with("/usr/local"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Observation {
    Absent,
    Remains,
    Changed,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Attempt {
    pub(crate) call: Result<(), i32>,
    pub(crate) observed: Observation,
    pub(crate) uncertainty: Option<Error>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Validating,
    Removing,
    Finished,
}

#[derive(Debug, Clone, Copy)]
struct Progress {
    phase: Phase,
    current: Option<NodeId>,
    checked: usize,
    removed: usize,
    total: usize,
}

#[derive(Debug)]
struct Report {
    request: Request,
    // The first N entries in inclusive postorder were attempted. The
    // remainder is unattempted, never presumed still present.
    attempts: Vec<Attempt>,
    stopped: Option<(Option<NodeId>, Error)>,
    removed: usize,
}

impl Report {
    fn partial(&self) -> bool {
        self.removed != 0 && self.stopped.is_some()
    }
    fn unattempted(&self) -> &[NodeId] {
        &self.request.order[self.attempts.len()..]
    }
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
    fn inspect(
        &mut self,
        scan: &ScanResult,
        n: Node<'_>,
        cancel: &CancelToken,
    ) -> Result<(), Error>;
    // Err is only for stops before dispatch. Once issued, preserve the return.
    fn apply(&mut self, step: Step<'_>, cancel: &CancelToken) -> Result<Attempt, Error>;
}

fn run(
    grant: AuthorizedRequest,
    current: &Selection,
    backend: &mut impl Backend,
    cancel: &CancelToken,
    mut progress: impl FnMut(Progress),
) -> Report {
    let request = grant.consume();
    let total = request.order.len();
    let mut attempts = Vec::with_capacity(total);
    let mut state = Progress {
        phase: Phase::Validating,
        current: None,
        checked: 0,
        removed: 0,
        total,
    };
    let result = (|| {
        if &request.selected != current {
            return Err(Error::Stale);
        }
        check(cancel)?;
        let scan = &request.scan;
        for &id in request.order.iter().rev() {
            state.current = Some(id);
            progress(state);
            check(cancel)?;
            backend.inspect(scan, scan.node(id), cancel)?;
            state.checked += 1;
        }
        state.phase = Phase::Removing;
        for &id in &request.order {
            state.current = Some(id);
            progress(state);
            check(cancel)?;
            let attempt = backend.apply(Step { scan, id }, cancel)?;
            attempts.push(attempt);
            attempt.call.map_err(Error::Io)?;
            if let Some(reason) = attempt.uncertainty {
                return Err(reason);
            }
            if attempt.observed != Observation::Absent {
                return Err(Error::Uncertain);
            }
            state.removed += 1;
        }
        Ok(())
    })();
    let report = Report {
        request,
        attempts,
        removed: state.removed,
        stopped: result.err().map(|err| (state.current, err)),
    };
    progress(Progress {
        phase: Phase::Finished,
        current: None,
        ..state
    });
    report
}
