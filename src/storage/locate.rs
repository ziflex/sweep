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

/// The entries that enclose `id` in its tree, nearest first.
pub fn ancestors(res: &ScanResult, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    std::iter::successors(res.node(id).parent(), |&p| res.node(p).parent())
}

/// Whether `id` lies strictly below `ancestor`.
pub fn is_below(res: &ScanResult, id: NodeId, ancestor: NodeId) -> bool {
    ancestors(res, id).any(|p| p == ancestor)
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

/// The root of the materialized tree that contains `id`.
pub fn tree_of(res: &ScanResult, mut id: NodeId) -> NodeId {
    while let Some(p) = res.node(id).parent() {
        id = p;
    }
    id
}

/// Where a tree's root lies in the rest of the result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    /// Another tree holds the tree root's parent directory at this entry.
    At(NodeId),
    /// Another tree covers the parent path, but its deepest recorded entry
    /// on the way is this one (intermediate directories were not
    /// recorded).
    Below(NodeId),
    /// No other tree covers the tree root's location.
    Detached,
}

/// How one materialized tree is attached to the others. Nested roots
/// (`sweep ~ ~/Library --exclude Library`, a nested root on another
/// filesystem) are separate trees: arena parents never cross between
/// trees, so a consumer that aggregates *logical* descendants must follow
/// attachments. Duplicate and covered roots are not trees (the scanner
/// matched them to an existing entry by identity), so following
/// attachments never counts an entry twice.
///
/// A tree can have **several** attachments: one per scanner-established
/// spelling of its root (its stored path and the resolved path of every
/// requested root matched to it) that places it inside another tree. All
/// of them are legitimate logical relationships; a consumer must follow
/// every one (and count each tree once per aggregate).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attachment {
    pub tree: NodeId,
    pub anchor: Anchor,
    /// The entry of another tree at exactly this spelling of the tree
    /// root's path: normally a placeholder (excluded, another filesystem,
    /// already visited).
    pub representation: Option<NodeId>,
    /// Established through a recorded alias of the tree root (a requested
    /// root the scanner matched to it by identity), not its stored path.
    pub alias: bool,
}

/// Where the tree root `t` lies, spelled `path`, among the entry points of
/// the *other* trees.
fn attach_at(
    res: &ScanResult,
    ep: &EntryPoints<'_>,
    t: NodeId,
    path: &[u8],
) -> (Anchor, Option<NodeId>) {
    let other = |e: &EntryPoint<'_>| tree_of(res, e.node) != t;
    let representation = ep
        .covering(path)
        .filter(|(e, _)| other(e))
        .find_map(|(e, rest)| descend_from(res, e.node, rest).ok())
        .filter(|n| *n != t);
    let parent = match path.iter().rposition(|b| *b == b'/') {
        Some(0) if path.len() > 1 => Some(&path[..1]),
        Some(0) | None => None,
        Some(i) => Some(&path[..i]),
    };
    let mut anchor = Anchor::Detached;
    if let Some(parent) = parent {
        let mut best: Option<(usize, NodeId)> = None;
        for (e, rest) in ep.covering(parent).filter(|(e, _)| other(e)) {
            match descend_from(res, e.node, rest) {
                Ok(at) => {
                    anchor = Anchor::At(at);
                    best = None;
                    break;
                }
                Err((at, matched)) => {
                    let depth = e.depth + matched;
                    if best.is_none_or(|b| depth > b.0) {
                        best = Some((depth, at));
                    }
                }
            }
        }
        if let Some((_, at)) = best {
            anchor = Anchor::Below(at);
        }
    }
    (anchor, representation)
}

/// Every attachment of every tree, grouped by tree in tree order. A tree's
/// spellings are its stored root path and the resolved path of each
/// requested root the scanner matched to the tree root (aliases established
/// by identity; never a path derived from text, never the requested
/// spelling). Each spelling resolves through [`EntryPoints`], skipping
/// entry points inside the tree itself; equal relationships are reported
/// once (the stored path's first), spellings are tried in byte order, and
/// a tree no spelling places anywhere has one `Detached` attachment. Cost
/// is proportional to (trees + requested roots) × path depth.
pub fn attachments(res: &ScanResult) -> Vec<Attachment> {
    match attachments_with(res, &|| Ok::<_, std::convert::Infallible>(())) {
        Ok(attachments) => attachments,
        Err(never) => match never {},
    }
}

pub(crate) fn attachments_with<E>(
    res: &ScanResult,
    check: &impl Fn() -> Result<(), E>,
) -> Result<Vec<Attachment>, E> {
    check()?;
    let ep = res.entry_points();
    let mut out = Vec::with_capacity(res.trees().len());
    let mut spellings: Vec<(&[u8], bool)> = Vec::new();
    for &t in res.trees() {
        check()?;
        let stored = res.node(t).name_bytes();
        spellings.clear();
        spellings.push((stored, false));
        for r in res.roots() {
            check()?;
            if r.node == Some(t)
                && let Some(p) = r.path.as_deref()
            {
                let p = p.as_os_str().as_encoded_bytes();
                if p.first() == Some(&b'/') && p != stored {
                    spellings.push((p, true));
                }
            }
        }
        spellings[1..].sort_unstable();
        spellings.dedup();
        let first = out.len();
        for &(path, alias) in &spellings {
            check()?;
            let (anchor, representation) = attach_at(res, &ep, t, path);
            if anchor == Anchor::Detached && representation.is_none() {
                continue;
            }
            if out[first..]
                .iter()
                .any(|a: &Attachment| a.anchor == anchor && a.representation == representation)
            {
                continue;
            }
            out.push(Attachment {
                tree: t,
                anchor,
                representation,
                alias,
            });
        }
        if out.len() == first {
            out.push(Attachment {
                tree: t,
                anchor: Anchor::Detached,
                representation: None,
                alias: false,
            });
        }
    }
    Ok(out)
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

    #[test]
    fn nested_trees_attach_to_their_placeholder_whatever_the_order() {
        for dev in [1, 2] {
            for order in [[0, 1], [1, 0]] {
                let (res, home, lib) = excluded_nested(order, dev);
                let att = attachments(&res);
                assert_eq!(att.len(), 2);
                let placeholder = res.node(home).child(b"Library").unwrap();
                let a = att.iter().find(|a| a.tree == lib).unwrap();
                assert_eq!(a.anchor, Anchor::At(home), "{order:?}");
                assert_eq!(a.representation, Some(placeholder));
                let h = att.iter().find(|a| a.tree == home).unwrap();
                assert_eq!(h.anchor, Anchor::Detached);
                assert_eq!(h.representation, None);
                assert_eq!(tree_of(&res, placeholder), home);
            }
        }
    }

    #[test]
    fn attachments_cross_unrecorded_directories_and_chain() {
        // /h holds an excluded `x`; /h/x/y/z is scanned on its own (its
        // parent `y` was never recorded), and /h/x/y/z/n is nested again
        // under an excluded placeholder of the middle tree.
        let mut b = ScanBuilder::new();
        let h = b
            .add_tree(b"/h", &m(Kind::Dir, 1, 1), State::Scanned)
            .unwrap();
        let x = m(Kind::Dir, 1, 2);
        b.add_children(h, [spec(b"x", &x, State::Excluded)])
            .unwrap();
        let z = b
            .add_tree(b"/h/x/y/z", &m(Kind::Dir, 1, 3), State::Scanned)
            .unwrap();
        let nm = m(Kind::Dir, 1, 4);
        b.add_children(z, [spec(b"n", &nm, State::Excluded)])
            .unwrap();
        b.add_tree(b"/h/x/y/z/n", &m(Kind::Dir, 1, 4), State::Scanned)
            .unwrap();
        let res = b.finish(Vec::new(), ScanInfo::default());
        // Ids are reassigned by `finish`: look entries up by path (the
        // most specific entry point wins, so `/h/x/y/z/n` is the tree).
        let ids = |t: &[u8]| find(&res, t).unwrap();
        let (h, px, z, n) = (
            ids(b"/h"),
            ids(b"/h/x"),
            ids(b"/h/x/y/z"),
            ids(b"/h/x/y/z/n"),
        );
        assert!(res.node(n).parent().is_none());
        let att = attachments(&res);
        let of = |t: NodeId| *att.iter().find(|a| a.tree == t).unwrap();
        assert_eq!(of(z).anchor, Anchor::Below(px), "deepest recorded entry");
        assert_eq!(of(z).representation, None);
        assert_eq!(of(n).anchor, Anchor::At(z));
        assert_eq!(of(n).representation, Some(res.node(z).child(b"n").unwrap()));
        assert_eq!(of(h).anchor, Anchor::Detached);
    }

    #[test]
    fn duplicate_covered_and_alias_roots_are_not_trees() {
        // A covered root and a duplicate spelling are matched to existing
        // entries: one tree, no attachment to count twice. A nested tree
        // below an alias resolves through the alias's entry point.
        let mut b = ScanBuilder::new();
        let t = b
            .add_tree(b"/v/Data", &m(Kind::Dir, 1, 1), State::Scanned)
            .unwrap();
        let d = m(Kind::Dir, 1, 2);
        let proj = b
            .add_children(t, [spec(b"proj", &d, State::Scanned)])
            .unwrap();
        let o = m(Kind::Dir, 1, 3);
        let out = b
            .add_children(proj, [spec(b"out", &o, State::OtherFs)])
            .unwrap();
        let nested = b
            .add_tree(b"/fw/proj/out", &m(Kind::Dir, 2, 1), State::Scanned)
            .unwrap();
        let roots = vec![
            root("/v/Data", "/v/Data", RootStatus::Scanned, Some(t)),
            root("/link", "/fw/proj", RootStatus::Covered, Some(proj)),
            root("/v/DATA", "/v/DATA", RootStatus::Duplicate, Some(t)),
            root(
                "/fw/proj/out",
                "/fw/proj/out",
                RootStatus::Scanned,
                Some(nested),
            ),
        ];
        let res = b.finish(roots, ScanInfo::default());
        let att = attachments(&res);
        assert_eq!(att.len(), 2, "duplicate and covered roots add no tree");
        let a = att.iter().find(|a| a.tree == nested).unwrap();
        assert_eq!(a.anchor, Anchor::At(proj), "through the alias");
        assert_eq!(a.representation, Some(out));
        let top = att.iter().find(|a| a.tree == t).unwrap();
        assert_eq!(top.anchor, Anchor::Detached);
    }

    /// `/h` (stored as `/v/h`, recorded as `/h`) with excluded `c` and `d`;
    /// `/fw/c` scanned on its own and recorded as `/h/c`, `/h/d` and again
    /// as `/fw/c`. `order` permutes trees and records.
    fn aliased(order: [usize; 2]) -> ScanResult {
        let mut b = ScanBuilder::new();
        let (mut h, mut c) = (None, None);
        for i in order {
            if i == 0 {
                let t = b
                    .add_tree(b"/v/h", &m(Kind::Dir, 1, 1), State::Scanned)
                    .unwrap();
                let (cm, dm) = (m(Kind::Dir, 1, 2), m(Kind::Dir, 1, 3));
                b.add_children(
                    t,
                    [
                        spec(b"c", &cm, State::Excluded),
                        spec(b"d", &dm, State::Excluded),
                    ],
                )
                .unwrap();
                h = Some(t);
            } else {
                let t = b
                    .add_tree(b"/fw/c", &m(Kind::Dir, 1, 9), State::Scanned)
                    .unwrap();
                let f = m(Kind::File, 1, 10);
                b.add_children(t, [spec(b"f", &f, State::Scanned)]).unwrap();
                c = Some(t);
            }
        }
        let mut roots = vec![
            root("/v/h", "/v/h", RootStatus::Scanned, h),
            root("/h", "/h", RootStatus::Duplicate, h),
            root("/fw/c", "/fw/c", RootStatus::Scanned, c),
            root("/h/d", "/h/d", RootStatus::Duplicate, c),
            root("/h/c", "/h/c", RootStatus::Duplicate, c),
            root("/fw/c", "/fw/c", RootStatus::Duplicate, c),
        ];
        if order[0] == 1 {
            roots.reverse();
        }
        b.finish(roots, ScanInfo::default())
    }

    /// An attachment by paths: tree, anchor, representation, alias.
    type Canon = (Vec<u8>, String, Option<Vec<u8>>, bool);

    #[test]
    fn aliases_on_both_sides_give_every_relationship_once() {
        let mut seen: Option<Vec<Canon>> = None;
        for order in [[0, 1], [1, 0]] {
            let res = aliased(order);
            let (h, c) = (find(&res, b"/v/h").unwrap(), find(&res, b"/fw/c").unwrap());
            assert_eq!(find(&res, b"/h/c"), Some(c), "the alias names the tree");
            let att = attachments(&res);
            let of_c: Vec<&Attachment> = att.iter().filter(|a| a.tree == c).collect();
            // `/h/c` and `/h/d`: two relationships, both through the
            // enclosing tree's alias `/h`; the repeated stored spelling
            // and the duplicate record add nothing.
            assert_eq!(of_c.len(), 2, "{of_c:?}");
            for a in &of_c {
                assert_eq!(a.anchor, Anchor::At(h));
                assert!(a.alias);
                let r = a.representation.unwrap();
                assert_eq!(tree_of(&res, r), h);
                assert_eq!(res.node(r).state(), State::Excluded);
            }
            assert_ne!(of_c[0].representation, of_c[1].representation);
            let of_h: Vec<&Attachment> = att.iter().filter(|a| a.tree == h).collect();
            assert_eq!(of_h.len(), 1);
            assert_eq!(of_h[0].anchor, Anchor::Detached);
            // Grouped by tree, in tree order.
            let order_of: Vec<NodeId> = att.iter().map(|a| a.tree).collect();
            let mut grouped = order_of.clone();
            grouped.dedup();
            assert_eq!(grouped, res.trees());
            // Independent of tree and record order (compared by path).
            let canon: Vec<Canon> = att
                .iter()
                .map(|a| {
                    let anchor = match a.anchor {
                        Anchor::At(x) => format!("at {:?}", path_of(&res, x)),
                        Anchor::Below(x) => format!("below {:?}", path_of(&res, x)),
                        Anchor::Detached => "detached".into(),
                    };
                    (
                        path_of(&res, a.tree),
                        anchor,
                        a.representation.map(|r| path_of(&res, r)),
                        a.alias,
                    )
                })
                .collect();
            match &seen {
                None => seen = Some(canon),
                Some(s) => assert_eq!(s, &canon),
            }
        }
    }

    #[test]
    fn an_alias_inside_its_own_tree_is_not_a_relationship() {
        // A tree recorded under a spelling inside itself (`/t/self` is an
        // alias of `/t`): entry points of the tree itself are skipped, so
        // it is not attached to itself.
        let mut b = ScanBuilder::new();
        let t = b
            .add_tree(b"/t", &m(Kind::Dir, 1, 1), State::Scanned)
            .unwrap();
        let s = m(Kind::Dir, 1, 2);
        b.add_children(t, [spec(b"self", &s, State::Excluded)])
            .unwrap();
        let roots = vec![
            root("/t", "/t", RootStatus::Scanned, Some(t)),
            root("/t/self", "/t/self", RootStatus::Duplicate, Some(t)),
        ];
        let res = b.finish(roots, ScanInfo::default());
        let att = attachments(&res);
        assert_eq!(att.len(), 1);
        assert_eq!(att[0].anchor, Anchor::Detached);
        assert_eq!(att[0].representation, None);
    }
}
