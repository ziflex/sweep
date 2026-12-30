//! Compare an independently observed Darwin directory with the immutable
//! scan. No pathname lookup here can consult the live filesystem.
use super::super::{Error, check, component};
use super::Protection;
use crate::platform::Kind;
use crate::platform::user_temp::folders;
use crate::scanner::CancelToken;
use crate::storage::{
    AllocId, DarwinTemp, NodeId, RootConflict, RootStatus, ScanResult, State, locate,
};
use std::collections::{HashMap, HashSet};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

#[derive(Default)]
pub(in crate::execute) struct Review<'a> {
    pub(in crate::execute) temp: Option<&'a DarwinTemp>,
    redirected: HashSet<NodeId>,
}

impl<'a> Review<'a> {
    pub(in crate::execute) fn new(
        protection: Protection,
        scan: &'a ScanResult,
        cancel: &CancelToken,
    ) -> Result<Self, Error> {
        if protection != Protection::Darwin {
            return Ok(Self::default());
        }

        let mut temp = scan.darwin_temp.as_deref();
        let mut redirected = HashSet::new();

        for root in scan.roots() {
            check(cancel)?;
            let spelling = scan.request_spelling(root);
            let requested = spelling.as_ref();
            let resolved = root.path.as_deref().unwrap_or(requested);
            let exact = same_spelling(requested, resolved);

            // An enclosing redirect can land outside the protected tree,
            // even when no temp observation was requested. A failed lookup
            // with an ambiguous route cannot establish a disjoint absence.
            if (!exact || requested.components().any(|c| c == Component::ParentDir))
                && enters_folders(requested)
            {
                if let Some(id) = root.node {
                    redirected.insert(id);
                } else {
                    temp = None;
                }
            }

            let Some(t) = temp else { continue };
            let path = t.account.path();
            let overlaps = |p: &Path| p.starts_with(path) || path.starts_with(p);

            if let Some(id) = root.node {
                let observed = scan.node(id).path();

                if (overlaps(resolved) || overlaps(&observed))
                    && (!exact || observed != resolved || root.path.is_none())
                {
                    temp = None;
                }

                continue;
            }

            // A failed lookup retains the input spelling. Remove only
            // redundant separators and "." for this absence check. A
            // ".." component survives and cannot pass contains().
            let lexical: PathBuf = resolved.components().collect();
            let missing = lexical
                .strip_prefix("/var")
                .map(|rest| Path::new("/private/var").join(rest))
                .unwrap_or(lexical);

            if overlaps(&missing)
                && !(root.status == RootStatus::Missing
                    && exact
                    && contains(t, &missing)
                    && absent(scan, &missing, cancel)?)
            {
                temp = None;
            }
        }

        if let Some(t) = temp
            && !matches_scan(scan, t, cancel)?
        {
            temp = None;
        }

        Ok(Self { temp, redirected })
    }

    pub(in crate::execute) fn check_node(&self, id: NodeId) -> Result<(), Error> {
        if self.redirected.contains(&id) {
            return Err(Error::UnverifiedTemp);
        }

        Ok(())
    }
}

pub(super) fn contains(temp: &DarwinTemp, path: &Path) -> bool {
    let bytes = path.as_os_str().as_bytes();

    locate::below(temp.account.path().as_os_str().as_bytes(), bytes)
        .is_some_and(|rest| !rest.is_empty())
        && bytes
            .strip_prefix(b"/")
            .is_some_and(|raw| raw.split(|&b| b == b'/').all(component))
}

/// The final component may be a link. No enclosing link except the
/// independently checked system /var may redirect an explicit scan root.
fn same_spelling(requested: &Path, resolved: &Path) -> bool {
    // Component equality permits a relative "." and repeated separators
    // but never collapses ".." across an unverified enclosing component.
    requested == resolved
        || requested
            .strip_prefix("/var")
            .is_ok_and(|rest| resolved.strip_prefix("/private/var") == Ok(rest))
}

/// Refusal only. A parent step can precede the protected prefix, and a
/// later step can leave it again. Never use this lexical walk to prove a
/// path, since it cannot establish where an enclosing link would lead.
fn enters_folders(requested: &Path) -> bool {
    let mut prefix = PathBuf::new();

    for part in requested.components() {
        if part == Component::ParentDir {
            prefix.pop();
            continue;
        }

        prefix.push(part.as_os_str());
        if prefix == folders(&prefix) || prefix == Path::new("/var/folders") {
            return true;
        }
    }

    false
}

/// A removed explicit root should not invalidate a surviving sibling.
/// Reject an absence another tree directly contradicts.
fn absent(scan: &ScanResult, path: &Path, cancel: &CancelToken) -> Result<bool, Error> {
    for &tree in scan.trees() {
        check(cancel)?;
        let root = Path::new(scan.node(tree).name());
        if root.starts_with(path)
            || path.strip_prefix(root).is_ok_and(|rest| {
                locate::descend_from(scan, tree, rest.as_os_str().as_bytes()).is_ok()
            })
        {
            return Ok(false);
        }
    }

    Ok(true)
}

/// Compare every overlapping tree once. A second observation can disprove
/// the binding even if none of that tree's nodes are selected.
fn matches_scan(scan: &ScanResult, temp: &DarwinTemp, cancel: &CancelToken) -> Result<bool, Error> {
    let path = temp.account.path();
    let strong = |id: &AllocId| !id.weak() && id.dev != 0 && id.ino != 0;

    if temp.chain.len() != path.ancestors().count()
        || !temp.chain.iter().all(strong)
        || !strong(&temp.var_link)
    {
        return Ok(false);
    }

    for &(index, conflict) in &scan.root_conflicts {
        check(cancel)?;
        let Some(root) = scan.roots().get(index) else {
            return Ok(false);
        };
        let (Some(resolved), Some(id)) = (&root.path, root.node) else {
            return Ok(false);
        };
        if contradicts(path, resolved, conflict)
            || contradicts(path, &scan.node(id).path(), conflict)
        {
            return Ok(false);
        }
    }

    let mut materialized = None;

    for &tree in scan.trees() {
        check(cancel)?;
        let node = scan.node(tree);
        let root = Path::new(node.name());

        if !matches_var_link(scan, tree, temp.var_link) {
            return Ok(false);
        }

        let Some(parents) = scan.root_parents(tree) else {
            return Ok(false);
        };

        // root_parents starts at the nearest enclosing directory. For a
        // direct scan below T this includes T and all of its ancestors.
        // A sibling can also contradict a shared prefix. Compare only
        // through its last common component, never the sibling itself.
        let shared = root
            .components()
            .zip(path.components())
            .take_while(|(a, b)| a == b)
            .count();

        if parents.len() != root.ancestors().skip(1).count()
            || parents
                .iter()
                .rev()
                .zip(&temp.chain)
                .take(shared)
                .any(|(a, b)| a != b)
        {
            return Ok(false);
        }

        let Ok(suffix) = path.strip_prefix(root) else {
            continue;
        };
        let Some(remaining) = temp.chain.get(parents.len()..) else {
            return Ok(false);
        };
        let Some(id) = find_directory(scan, tree, suffix, remaining) else {
            return Ok(false);
        };
        materialized = Some(id);
    }

    if scan.trees().len() > 1 {
        return matches_descendants(scan, temp, materialized, cancel);
    }

    Ok(true)
}

/// A broad scan or a direct scan of the system link can disprove the
/// read-only observation. Never descend through the link.
fn matches_var_link(scan: &ScanResult, tree: NodeId, expected: AllocId) -> bool {
    let root = scan.node(tree);

    let link = match root.name().as_bytes() {
        b"/" => root.child(b"var"),
        b"/var" => Some(tree),
        _ => return true,
    };

    link.is_some_and(|id| {
        let observed = scan.node(id);
        observed.kind() == Kind::Symlink && observed.object_id() == Some(expected)
    })
}

/// A complete chain can localize a change to C alone. Even a separate
/// branch shares at least / with T. A gap prevents aligning the samples
/// and must never erase a disagreement about a shared ancestor.
fn contradicts(temp: &Path, root: &Path, conflict: RootConflict) -> bool {
    match conflict {
        RootConflict::Incomplete => true,
        RootConflict::At(height) => root.ancestors().nth(height).is_none_or(|prefix| {
            prefix.starts_with(temp) || temp.starts_with(prefix) || prefix == Path::new("/var")
        }),
    }
}

/// Follow the fixed-depth directory path through a covering arena.
fn find_directory(
    scan: &ScanResult,
    mut at: NodeId,
    suffix: &Path,
    remaining: &[AllocId],
) -> Option<NodeId> {
    let mut components = suffix.iter();

    for expected in remaining {
        let node = scan.node(at);

        if !node.is_dir() || node.is_fs_boundary() || node.object_id() != Some(*expected) {
            return None;
        }

        if let Some(name) = components.next() {
            at = node.child(name.as_bytes())?;
        }
    }

    Some(at)
}

/// A separately scanned tree can also appear as a placeholder in a
/// broader listing. Compare every shared name on the way down, including
/// shared parents that exist only in two root_parents chains. Tree order
/// places a covering root before its descendants.
fn matches_descendants(
    scan: &ScanResult,
    temp: &DarwinTemp,
    materialized: Option<NodeId>,
    cancel: &CancelToken,
) -> Result<bool, Error> {
    let Some(&directory) = temp.chain.last() else {
        return Ok(false);
    };
    let mut seen = HashMap::new();

    for &tree in scan.trees() {
        check(cancel)?;
        let root = scan.node(tree);
        let Ok(suffix) = Path::new(root.name()).strip_prefix(temp.account.path()) else {
            continue;
        };

        if suffix.as_os_str().is_empty() {
            continue;
        }

        let (Some(parents), Some(id)) = (scan.root_parents(tree), root.object_id()) else {
            return Ok(false);
        };
        let mut parent = directory;
        let mut arena = materialized;
        let mut names = suffix.iter().peekable();
        let chain = parents
            .iter()
            .rev()
            .skip(temp.chain.len())
            .copied()
            .chain([id]);

        for expected in chain {
            check(cancel)?;
            let Some(name) = names.next() else {
                return Ok(false);
            };
            let last = names.peek().is_none();
            let kind = if last { root.kind() } else { Kind::Dir };
            let (identity, observed_kind, listed) =
                seen.entry((parent, name)).or_insert((expected, kind, None));

            if *identity != expected || *observed_kind != kind {
                return Ok(false);
            }

            if let Some(at) = arena {
                let enclosing = scan.node(at);
                if let Some(child) = enclosing.child(name.as_bytes()) {
                    let node = scan.node(child);

                    if node.object_id() != Some(expected)
                        || node.kind() != kind
                        || node.is_fs_boundary()
                    {
                        return Ok(false);
                    }

                    listed.get_or_insert(child);
                } else if enclosing.state() != State::Excluded {
                    return Ok(false);
                }
            }

            if last {
                *listed = Some(tree);
            }

            parent = expected;
            arena = *listed;
        }

        if names.next().is_some() {
            return Ok(false);
        }
    }

    Ok(true)
}
