//! Path → entry resolution inside a scan result, without the filesystem.
//!
//! This is the one location contract every consumer uses (the explorer's
//! selection and rescan reconciliation, the classifier's registered
//! locations): exact path bytes, one binary search per component, never
//! case folding or Unicode normalization, never a symbolic link followed.
//!
//! A path can be reached through several *entry points*:
//!
//! * every materialized tree, at its root path;
//! * every requested root the scanner matched to an entry (scanned,
//!   covered, duplicate), at its own resolved path. This is how aliases the
//!   scanner established by identity (another spelling of a
//!   case-insensitive name, a firmlink, a nested root covered by another
//!   tree) resolve: through the scanner's identity match, never through
//!   text. The requested spelling itself is not used: it may contain
//!   symbolic links.
//!
//! Entry points are tried most specific first (more path components, then
//! bytes, then id), and a failed descent moves on to the next one: a nested
//! root that a covering traversal excluded or never entered is its own
//! tree, and the covering tree's placeholder for it (an excluded or
//! other-filesystem entry without children) must not hide it. The order is
//! a function of the result alone, so lookups do not depend on the order
//! in which roots were requested.

use super::{NodeId, ScanResult};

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
    /// Not in the result; the deepest recorded ancestor reached from any
    /// entry point.
    Below(NodeId),
    /// No entry point covers the path.
    Outside,
}

/// The part of `path` below `root`, if `path` is `root` or lies below it
/// on a component boundary (exact bytes: `/rs` is not below `/r`).
pub fn below<'p>(root: &[u8], path: &'p [u8]) -> Option<&'p [u8]> {
    let rest = path.strip_prefix(root)?;
    (rest.is_empty() || root.ends_with(b"/") || rest.first() == Some(&b'/')).then_some(rest)
}

/// The non-empty `/`-separated components of `path`.
pub fn components(path: &[u8]) -> impl DoubleEndedIterator<Item = &[u8]> + Clone {
    path.split(|b| *b == b'/').filter(|c| !c.is_empty())
}

/// Descends the components of `rest` from `at`: the entry they name, or
/// the deepest entry reached and how many components matched.
pub fn descend_from(
    res: &ScanResult,
    mut at: NodeId,
    rest: &[u8],
) -> Result<NodeId, (NodeId, usize)> {
    for (matched, comp) in components(rest).enumerate() {
        match res.node(at).child(comp) {
            Some(c) => at = c,
            None => return Err((at, matched)),
        }
    }
    Ok(at)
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

/// A place where descent may start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryPoint<'a> {
    /// Absolute path bytes (a tree's root path or a requested root's
    /// resolved path).
    pub path: &'a [u8],
    pub node: NodeId,
    /// Number of path components.
    pub depth: usize,
    /// `node` is the root of a materialized tree (it has no parent in the
    /// result: nothing above it was observed).
    pub tree_root: bool,
}

/// Every entry point of a result, most specific first. Built in time
/// proportional to the number of trees and requested roots.
#[derive(Debug, Clone)]
pub struct EntryPoints<'a> {
    res: &'a ScanResult,
    points: Vec<EntryPoint<'a>>,
}

impl<'a> EntryPoints<'a> {
    pub fn new(res: &'a ScanResult) -> EntryPoints<'a> {
        let mut points: Vec<EntryPoint<'a>> = Vec::new();
        let mut push = |path: &'a [u8], node: NodeId| {
            if path.first() != Some(&b'/') {
                return;
            }
            points.push(EntryPoint {
                path,
                node,
                depth: components(path).count(),
                tree_root: res.node(node).parent().is_none(),
            });
        };
        for &t in res.trees() {
            push(res.node(t).name_bytes(), t);
        }
        for r in res.roots() {
            if let (Some(n), Some(p)) = (r.node, r.path.as_deref()) {
                push(p.as_os_str().as_encoded_bytes(), n);
            }
        }
        points.sort_by(|a, b| {
            b.depth
                .cmp(&a.depth)
                .then_with(|| a.path.cmp(b.path))
                .then_with(|| a.node.cmp(&b.node))
        });
        points.dedup_by(|a, b| a.path == b.path && a.node == b.node);
        EntryPoints { res, points }
    }

    /// The entry points, most specific first.
    pub fn iter(&self) -> impl Iterator<Item = &EntryPoint<'a>> {
        self.points.iter()
    }

    /// Entry points that cover `path` (it is the entry point or lies below
    /// it), most specific first, with the rest of the path below each.
    pub fn covering<'p>(
        &self,
        path: &'p [u8],
    ) -> impl Iterator<Item = (&EntryPoint<'a>, &'p [u8])> {
        self.points
            .iter()
            .filter_map(move |e| below(e.path, path).map(|rest| (e, rest)))
    }

    /// The entry at absolute path `path`, if the result contains it.
    pub fn find(&self, path: &[u8]) -> Option<NodeId> {
        self.covering(path)
            .find_map(|(e, rest)| descend_from(self.res, e.node, rest).ok())
    }

    /// [`EntryPoints::find`], also telling a path missing inside the
    /// observed scope (with the deepest ancestor reached) from one outside
    /// every entry point.
    pub fn lookup(&self, path: &[u8]) -> Lookup {
        let mut best: Option<(usize, NodeId)> = None;
        for (e, rest) in self.covering(path) {
            match descend_from(self.res, e.node, rest) {
                Ok(at) => return Lookup::Found(at),
                Err((at, matched)) => {
                    let depth = e.depth + matched;
                    if best.is_none_or(|b| depth > b.0) {
                        best = Some((depth, at));
                    }
                }
            }
        }
        best.map_or(Lookup::Outside, |b| Lookup::Below(b.1))
    }
}

impl ScanResult {
    /// The entry points of this result ([`EntryPoints`]).
    pub fn entry_points(&self) -> EntryPoints<'_> {
        EntryPoints::new(self)
    }
}

/// The entry at absolute path `path` ([`EntryPoints::find`]).
pub fn find(res: &ScanResult, path: &[u8]) -> Option<NodeId> {
    EntryPoints::new(res).find(path)
}

/// [`EntryPoints::lookup`] for one path.
pub fn lookup(res: &ScanResult, path: &[u8]) -> Lookup {
    EntryPoints::new(res).lookup(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{Kind, Meta};
    use crate::storage::{ChildSpec, RootRecord, RootStatus, ScanBuilder, ScanInfo, State};
    use std::path::PathBuf;

    fn m(kind: Kind, dev: u64, ino: u64) -> Meta {
        Meta {
            kind,
            dev,
            ino,
            nlink: 1,
            ..Meta::default()
        }
    }

    fn spec<'a>(name: &'a [u8], meta: &'a Meta, state: State) -> ChildSpec<'a> {
        ChildSpec {
            name,
            meta: Some(meta),
            kind: meta.kind,
            state,
        }
    }

    fn root(req: &str, path: &str, status: RootStatus, node: Option<NodeId>) -> RootRecord {
        RootRecord {
            requested: PathBuf::from(req),
            path: Some(PathBuf::from(path)),
            status,
            node,
            issue: None,
        }
    }

    #[test]
    fn finds_exact_paths_in_the_longest_tree() {
        let mut b = ScanBuilder::new();
        let r = b
            .add_tree(b"/r", &m(Kind::Dir, 1, 1), State::Scanned)
            .unwrap();
        let (d, f, g) = (m(Kind::Dir, 1, 2), m(Kind::File, 1, 3), m(Kind::File, 1, 4));
        let first = b
            .add_children(
                r,
                [
                    spec(b"a\xff", &f, State::Scanned),
                    spec(b"sub", &d, State::Scanned),
                ],
            )
            .unwrap();
        let sub = NodeId::from_index(first.index() + 1);
        b.add_children(sub, [spec(b"x", &g, State::Scanned)])
            .unwrap();
        let rs = b
            .add_tree(b"/rs", &m(Kind::Dir, 1, 9), State::Scanned)
            .unwrap();
        let res = b.finish(Vec::new(), ScanInfo::default());

        assert_eq!(find(&res, b"/r"), Some(r));
        assert_eq!(find(&res, b"/rs"), Some(rs), "no prefix confusion");
        assert_eq!(find(&res, b"/r/a\xff"), Some(first), "raw bytes");
        let x = find(&res, b"/r/sub/x").unwrap();
        assert_eq!(path_of(&res, x), b"/r/sub/x");
        assert_eq!(find(&res, b"/r//sub/x/"), Some(x), "empty components");
        assert_eq!(find(&res, b"/r/SUB/x"), None, "case is not folded");
        assert_eq!(find(&res, b"/r/missing"), None);
        assert_eq!(find(&res, b"/other"), None);
        assert_eq!(find(&res, b"relative"), None);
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

    /// `sweep ~ ~/Library --exclude Library`: the covering tree holds an
    /// excluded placeholder for `Library`; the nested tree is the real one.
    /// Lookups must reach the nested tree whatever the order of the roots,
    /// and also when it lies on another device.
    fn excluded_nested(order: [usize; 2], dev: u64) -> (ScanResult, NodeId, NodeId) {
        let mut b = ScanBuilder::new();
        let mut home = None;
        let mut lib = None;
        for i in order {
            if i == 0 {
                let h = b
                    .add_tree(b"/h", &m(Kind::Dir, 1, 1), State::Scanned)
                    .unwrap();
                let ld = m(Kind::Dir, 1, 2);
                let ad = m(Kind::Dir, 1, 3);
                b.add_children(
                    h,
                    [
                        spec(b"Library", &ld, State::Excluded),
                        spec(b"a", &ad, State::Scanned),
                    ],
                )
                .unwrap();
                home = Some(h);
            } else {
                let l = b
                    .add_tree(b"/h/Library", &m(Kind::Dir, dev, 2), State::Scanned)
                    .unwrap();
                let c = m(Kind::Dir, dev, 5);
                let first = b
                    .add_children(l, [spec(b"Caches", &c, State::Scanned)])
                    .unwrap();
                let f = m(Kind::File, dev, 6);
                b.add_children(first, [spec(b"blob", &f, State::Scanned)])
                    .unwrap();
                lib = Some(l);
            }
        }
        let (home, lib) = (home.unwrap(), lib.unwrap());
        let roots = vec![
            root("/h", "/h", RootStatus::Scanned, Some(home)),
            root("/h/Library", "/h/Library", RootStatus::Scanned, Some(lib)),
        ];
        (b.finish(roots, ScanInfo::default()), home, lib)
    }

    #[test]
    fn failed_descent_continues_with_the_next_entry_point() {
        for dev in [1, 2] {
            for order in [[0, 1], [1, 0]] {
                let (res, home, lib) = excluded_nested(order, dev);
                assert_eq!(find(&res, b"/h/Library"), Some(lib), "{order:?}");
                let blob = find(&res, b"/h/Library/Caches/blob").unwrap();
                assert_eq!(path_of(&res, blob), b"/h/Library/Caches/blob");
                assert!(is_below(&res, blob, lib));
                assert!(find(&res, b"/h/a").is_some_and(|a| is_below(&res, a, home)));
                assert_eq!(
                    lookup(&res, b"/h/Library/Caches/gone"),
                    Lookup::Below(find(&res, b"/h/Library/Caches").unwrap())
                );
            }
        }
    }

    #[test]
    fn requested_roots_are_entry_points_at_their_resolved_path() {
        // A covered root and an alias (another spelling of the same entry,
        // matched by identity by the scanner) resolve through the entry
        // they were matched to; a different spelling without a record
        // does not.
        let mut b = ScanBuilder::new();
        let t = b
            .add_tree(b"/v/Data", &m(Kind::Dir, 1, 1), State::Scanned)
            .unwrap();
        let d = m(Kind::Dir, 1, 2);
        let first = b
            .add_children(t, [spec(b"proj", &d, State::Scanned)])
            .unwrap();
        let f = m(Kind::File, 1, 3);
        b.add_children(first, [spec(b"x", &f, State::Scanned)])
            .unwrap();
        let roots = vec![
            root("/v/Data", "/v/Data", RootStatus::Scanned, Some(t)),
            root("/link", "/fw/proj", RootStatus::Covered, Some(first)),
            root("/v/DATA", "/v/DATA", RootStatus::Duplicate, Some(t)),
            root("/gone", "/gone", RootStatus::Missing, None),
        ];
        let res = b.finish(roots, ScanInfo::default());
        let ep = res.entry_points();
        let x = ep.find(b"/v/Data/proj/x").unwrap();
        assert_eq!(ep.find(b"/fw/proj/x"), Some(x), "firmlink-style alias");
        assert_eq!(ep.find(b"/v/DATA/proj/x"), Some(x), "recorded case alias");
        assert_eq!(
            ep.find(b"/v/data/proj/x"),
            None,
            "no folding without a record"
        );
        assert_eq!(
            ep.find(b"/link/x"),
            None,
            "requested spellings are not used"
        );
        assert_eq!(ep.lookup(b"/gone/x"), Lookup::Outside);
        let tops: Vec<bool> = ep.iter().map(|e| e.tree_root).collect();
        assert_eq!(tops.iter().filter(|t| **t).count(), 2, "tree and its alias");
        let depths: Vec<usize> = ep.iter().map(|e| e.depth).collect();
        assert!(
            depths.windows(2).all(|w| w[0] >= w[1]),
            "most specific first"
        );
    }
}
