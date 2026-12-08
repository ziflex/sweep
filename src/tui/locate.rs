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
        match descend_from(res, t, &path[len..]) {
            Ok(at) => return Lookup::Found(at),
            Err((at, _)) => {
                if best.is_none() {
                    best = Some(at);
                }
            }
        }
    }
    best.map_or(Lookup::Outside, Lookup::Below)
}

/// The part of `path` below `root`, if `path` is `root` or lies below it
/// on a component boundary (exact bytes: `/rs` is not below `/r`).
pub fn below<'p>(root: &[u8], path: &'p [u8]) -> Option<&'p [u8]> {
    let rest = path.strip_prefix(root)?;
    (rest.is_empty() || root.ends_with(b"/") || rest.first() == Some(&b'/')).then_some(rest)
}

fn covering_trees(res: &ScanResult, path: &[u8]) -> Vec<(usize, NodeId)> {
    let mut trees: Vec<(usize, NodeId)> = res
        .trees()
        .iter()
        .filter_map(|&t| {
            let tp = res.node(t).name_bytes();
            below(tp, path).map(|_| (tp.len(), t))
        })
        .collect();
    trees.sort_by_key(|a| std::cmp::Reverse(a.0));
    trees
}

/// Descends the components of `rest` from `at`: the entry they name, or
/// the deepest entry reached and how many components matched.
pub fn descend_from(
    res: &ScanResult,
    mut at: NodeId,
    rest: &[u8],
) -> Result<NodeId, (NodeId, usize)> {
    for (matched, comp) in rest
        .split(|b| *b == b'/')
        .filter(|c| !c.is_empty())
        .enumerate()
    {
        match res.node(at).child(comp) {
            Some(c) => at = c,
            None => return Err((at, matched)),
        }
    }
    Ok(at)
}

/// The entry at absolute path `path`, if the result contains it. Trees
/// whose path is a prefix are tried longest first: a nested root that the
/// covering traversal never entered is its own tree.
pub fn find(res: &ScanResult, path: &[u8]) -> Option<NodeId> {
    covering_trees(res, path)
        .into_iter()
        .find_map(|(len, t)| descend_from(res, t, &path[len..]).ok())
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
        assert_eq!(below(b"/r", b"/r"), Some(&b""[..]));
        assert_eq!(below(b"/r", b"/r/x"), Some(&b"/x"[..]));
        assert_eq!(below(b"/r", b"/rs/x"), None);
        assert_eq!(below(b"/", b"/x"), Some(&b"x"[..]));
        assert_eq!(descend_from(&res, r, b"/sub/gone/deeper"), Err((sub, 1)));
        assert!(!is_below(&res, r, x));
        assert!(!is_below(&res, x, x));
    }
}
