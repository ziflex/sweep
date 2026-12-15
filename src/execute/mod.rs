//! Private, one-shot manual removal with explicit interactive confirmation.
//! See docs/execution.md for the limits of live validation.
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
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Selection {
    scan: ScanIdentity,
    revision: u64,
    ids: BTreeSet<NodeId>,
}

impl Selection {
    pub(crate) fn capture(scan: &ScanResult, revision: u64, ids: &BTreeSet<NodeId>) -> Self {
        Self {
            scan: scan.identity().clone(),
            revision,
            ids: ids.clone(),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Request {
    scan: Arc<ScanResult>,
    selected: Selection,
    roots: Vec<NodeId>,
    order: Vec<NodeId>,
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
    pub(crate) fn matches(&self, scan: &ScanResult, revision: u64, ids: &BTreeSet<NodeId>) -> bool {
        &self.selected.scan == scan.identity()
            && self.selected.revision == revision
            && &self.selected.ids == ids
    }

    #[cfg(test)]
    fn prepare(
        scan: Arc<ScanResult>,
        selected: Selection,
        cancel: &CancelToken,
    ) -> Result<Self, Error> {
        Self::prepare_with(scan, selected, cancel, |_| {})
    }

    pub(crate) fn prepare_with(
        scan: Arc<ScanResult>,
        selected: Selection,
        cancel: &CancelToken,
        mut visiting: impl FnMut(NodeId),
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
            visiting(id);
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
                visiting(n);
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
                    visiting(a);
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
pub(crate) enum Phase {
    Validating,
    Removing,
    Finished,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Progress {
    pub(crate) phase: Phase,
    pub(crate) current: Option<NodeId>,
    pub(crate) checked: usize,
    pub(crate) removed: usize,
    pub(crate) total: usize,
}

#[derive(Debug)]
pub(crate) struct Report {
    pub(crate) request: Request,
    // The first N entries in inclusive postorder were attempted. The
    // remainder is unattempted, never presumed still present.
    pub(crate) attempts: Vec<Attempt>,
    pub(crate) stopped: Option<(Option<NodeId>, Error)>,
    pub(crate) removed: usize,
    // A panic inside apply can prevent the adapter from returning an
    // observation. Never count this entry as definitely unattempted.
    pub(crate) interrupted_step: Option<NodeId>,
}

impl Report {
    pub(crate) fn partial(&self) -> bool {
        self.removed != 0 && self.stopped.is_some()
    }
    pub(crate) fn unattempted(&self) -> &[NodeId] {
        &self.request.order[self.attempts.len() + usize::from(self.interrupted_step.is_some())..]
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

// Preview and execution each use a new backend. Never retain live
// validation evidence across a user interaction.
pub(crate) fn inspect(
    request: &Request,
    backend: &mut dyn Backend,
    cancel: &CancelToken,
    state: &mut Progress,
    progress: &mut impl FnMut(Progress),
) -> Result<(), Error> {
    for &id in request.order.iter().rev() {
        state.current = Some(id);
        progress(*state);
        check(cancel)?;
        backend.inspect(&request.scan, request.scan.node(id), cancel)?;
        state.checked += 1;
    }
    Ok(())
}

impl Progress {
    pub(crate) fn new(request: &Request) -> Self {
        Self {
            phase: Phase::Validating,
            current: None,
            checked: 0,
            removed: 0,
            total: request.order.len(),
        }
    }
}

pub(crate) fn confirmed(
    request: Request,
    decision: crate::tui::Affirmed,
    current: &Selection,
    backend: Result<Box<dyn Backend>, Error>,
    cancel: &CancelToken,
    progress: impl FnMut(Progress),
) -> Report {
    let grant = AuthorizedRequest::interactive(request, decision);
    match backend {
        Ok(mut backend) => run(grant, current, &mut *backend, cancel, progress),
        Err(reason) => Report {
            request: grant.consume(),
            attempts: Vec::new(),
            removed: 0,
            stopped: Some((None, reason)),
            interrupted_step: None,
        },
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64", not(test)))]
pub(crate) fn native() -> Result<Box<dyn Backend>, Error> {
    Ok(Box::new(crate::platform::darwin::removal::Native::new()?))
}

fn run(
    grant: AuthorizedRequest,
    current: &Selection,
    backend: &mut dyn Backend,
    cancel: &CancelToken,
    mut progress: impl FnMut(Progress),
) -> Report {
    let request = grant.consume();
    let total = request.order.len();
    let mut attempts = Vec::with_capacity(total);
    let mut state = Progress::new(&request);
    let mut interrupted_step = None;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if &request.selected != current {
            return Err(Error::Stale);
        }
        check(cancel)?;
        let scan = &request.scan;
        inspect(&request, backend, cancel, &mut state, &mut progress)?;
        state.phase = Phase::Removing;
        for &id in &request.order {
            state.current = Some(id);
            progress(state);
            check(cancel)?;
            interrupted_step = Some(id);
            let attempt = backend.apply(Step { scan, id }, cancel);
            interrupted_step = None;
            let attempt = attempt?;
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
    }))
    .unwrap_or(Err(Error::Internal));
    let report = Report {
        interrupted_step,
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
