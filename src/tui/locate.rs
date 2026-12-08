//! Path ↔ entry resolution inside a scan result, without the filesystem.
//!
//! Node ids are only meaningful within one result, so state that must
//! survive a rescan (selection, current directory, highlighted row) is
//! carried across as raw path bytes and resolved again here: exact bytes,
//! one binary search per component, never name folding.

use crate::storage::{NodeId, ScanResult};

/// Absolute path bytes of `id`.
pub fn path_of(res: &ScanResult, id: NodeId) -> Vec<u8> {
    let mut out = Vec::new();
    res.node(id).path_bytes(&mut out);
    out
}

/// Where a path lies in a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookup {
    /// The entry at exactly this path.
    Found(NodeId),
    /// Not in the result; the deepest recorded ancestor inside a tree.
    Below(NodeId),
    /// No tree of the result covers the path.
    Outside,
}

/// [`find`], also telling a path missing inside the scanned trees from one
/// outside them.
pub fn lookup(res: &ScanResult, path: &[u8]) -> Lookup {
    let mut best: Option<NodeId> = None;
    for (len, t) in covering_trees(res, path) {
        let (at, rest) = descend_partial(res, t, &path[len..]);
        if rest {
            if best.is_none() {
                best = Some(at);
            }
        } else {
            return Lookup::Found(at);
        }
    }
    best.map_or(Lookup::Outside, Lookup::Below)
}

fn covering_trees(res: &ScanResult, path: &[u8]) -> Vec<(usize, NodeId)> {
    let mut trees: Vec<(usize, NodeId)> = res
        .trees()
        .iter()
        .filter_map(|&t| {
            let tp = res.node(t).name_bytes();
            let inside = path == tp
                || (path.starts_with(tp)
                    && (tp.ends_with(b"/") || path.get(tp.len()) == Some(&b'/')));
            inside.then_some((tp.len(), t))
        })
        .collect();
    trees.sort_by_key(|a| std::cmp::Reverse(a.0));
    trees
}

/// Descends as far as the components exist; `true` if some remain.
fn descend_partial(res: &ScanResult, mut at: NodeId, rest: &[u8]) -> (NodeId, bool) {
    for comp in rest.split(|b| *b == b'/').filter(|c| !c.is_empty()) {
        match res.node(at).child(comp) {
            Some(c) => at = c,
            None => return (at, true),
        }
    }
    (at, false)
}

/// The entry at absolute path `path`, if the result contains it. Trees
/// whose path is a prefix are tried longest first: a nested root that the
/// covering traversal never entered is its own tree.
pub fn find(res: &ScanResult, path: &[u8]) -> Option<NodeId> {
    let mut trees: Vec<(usize, NodeId)> = res
        .trees()
        .iter()
        .filter_map(|&t| {
            let tp = res.node(t).name_bytes();
            let inside = path == tp
                || (path.starts_with(tp)
                    && (tp.ends_with(b"/") || path.get(tp.len()) == Some(&b'/')));
            inside.then_some((tp.len(), t))
        })
        .collect();
    trees.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (len, t) in trees {
        if let Some(id) = descend(res, t, &path[len..]) {
            return Some(id);
        }
    }
    None
}

fn descend(res: &ScanResult, mut at: NodeId, rest: &[u8]) -> Option<NodeId> {
    for comp in rest.split(|b| *b == b'/').filter(|c| !c.is_empty()) {
        at = res.node(at).child(comp)?;
    }
    Some(at)
}

/// Whether `id` lies strictly below `ancestor`.
pub fn is_below(res: &ScanResult, id: NodeId, ancestor: NodeId) -> bool {
    let mut cur = res.node(id).parent();
    while let Some(p) = cur {
        if p == ancestor {
            return true;
        }
        cur = res.node(p).parent();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{Kind, Meta};
    use crate::storage::{ChildSpec, ScanBuilder, ScanInfo, State};

    fn m(kind: Kind, ino: u64) -> Meta {
        Meta {
            kind,
            dev: 1,
            ino,
            nlink: 1,
            ..Meta::default()
        }
    }

    fn spec<'a>(name: &'a [u8], meta: &'a Meta) -> ChildSpec<'a> {
        ChildSpec {
            name,
            meta: Some(meta),
            kind: meta.kind,
            state: State::Scanned,
        }
    }

    #[test]
    fn finds_exact_paths_in_the_longest_tree() {
        let mut b = ScanBuilder::new();
        let r = b.add_tree(b"/r", &m(Kind::Dir, 1), State::Scanned).unwrap();
        let (d, f, g) = (m(Kind::Dir, 2), m(Kind::File, 3), m(Kind::File, 4));
        let first = b
            .add_children(r, [spec(b"a\xff", &f), spec(b"sub", &d)])
            .unwrap();
        let sub = NodeId::from_index(first.index() + 1);
        b.add_children(sub, [spec(b"x", &g)]).unwrap();
        let rs = b
            .add_tree(b"/rs", &m(Kind::Dir, 9), State::Scanned)
            .unwrap();
        let res = b.finish(Vec::new(), ScanInfo::default());

        assert_eq!(find(&res, b"/r"), Some(r));
        assert_eq!(find(&res, b"/rs"), Some(rs), "no prefix confusion");
        assert_eq!(find(&res, b"/r/a\xff"), Some(first));
        let x = find(&res, b"/r/sub/x").unwrap();
        assert_eq!(path_of(&res, x), b"/r/sub/x");
        assert_eq!(find(&res, b"/r/SUB/x"), None);
        assert_eq!(find(&res, b"/r/missing"), None);
        assert_eq!(find(&res, b"/other"), None);
        assert_eq!(lookup(&res, b"/r/sub/x"), Lookup::Found(x));
        assert_eq!(lookup(&res, b"/r/sub/gone/deeper"), Lookup::Below(sub));
        assert_eq!(lookup(&res, b"/elsewhere/x"), Lookup::Outside);
        assert!(is_below(&res, x, r));
        assert!(!is_below(&res, r, x));
        assert!(!is_below(&res, x, x));
    }
}
