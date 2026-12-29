//! The explorer's view of one directory: its children filtered and sorted
//! for presentation. Built once per change of directory, result, measure,
//! sort, filter or name query and then only read by rendering, so frames
//! never sort. Holds node ids (4 bytes per row), never copies of entries.

use super::Projection;
use super::state::{Filter, Measure, Sort, SortKey, contains_folded, fold};
use crate::classify::{Classification, Tag};
use crate::report::{TreeTimes, age::Indeterminate};
use crate::storage::{NodeId, ScanResult};

/// What a listing was built from; a listing is reused while this is equal.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ListingKey {
    /// Identity of the scan result (its generation).
    pub generation: u64,
    pub dir: NodeId,
    pub measure: Measure,
    pub sort: Sort,
    pub filter: Filter,
    /// Present only for tree filtering or sorting on the installed scan.
    pub tree: Option<TreeTimes>,
    pub query: String,
    /// The classification the label filters were applied with.
    pub classified: bool,
}

/// Rows of one directory.
#[derive(Debug, Clone)]
pub struct Listing {
    pub key: ListingKey,
    pub rows: Vec<NodeId>,
    /// The directory's own subtree value in the measure (bar and % base).
    pub total: u64,
    /// Children hidden by the filter or query, and their value.
    pub hidden: usize,
    /// Otherwise eligible children hidden for missing modification times.
    pub unknown_mtime: usize,
    pub partial_mtime: usize,
    pub hidden_value: u64,
}

impl Listing {
    pub fn build(res: &ScanResult, key: ListingKey, cls: Option<&Classification>) -> Listing {
        Self::projected(res, key, cls, &Projection::default())
    }

    pub(super) fn projected(
        res: &ScanResult,
        key: ListingKey,
        cls: Option<&Classification>,
        projection: &Projection,
    ) -> Listing {
        let dir = res.node(key.dir);
        let m = key.measure;
        let total = m.of(&projection.stats(&dir));
        let q = fold(&key.query);
        let age = key.filter.age.at(res.info().started);
        let mut counts = Indeterminate::default();
        let mut hidden = 0;
        let mut hidden_value = 0;
        // (primary key, id); children are stored in name order, so a stable
        // sort keeps name order among equal keys.
        let mut keyed: Vec<(u64, NodeId)> = Vec::with_capacity(dir.child_count());
        // Primary labels of the children, in child order, only when a
        // label filter needs them (resolved in bulk: unlabelled children
        // share what they inherit).
        let mut tags: Vec<Option<Tag>> = Vec::new();
        // A classification of another result is never applied.
        let label_filter = key.filter.needs_labels()
            && cls.is_some_and(|cls| {
                tags.reserve(dir.child_count());
                cls.child_tags(res, key.dir, |_, t| tags.push(t)).is_ok()
            });

        for (i, c) in dir.children().enumerate() {
            if projection.hidden(c) {
                continue;
            }

            let n = res.node(c);
            let st = projection.stats(&n);
            let time = key.tree.as_ref().and_then(|t| t.get(res, c));

            if !key.filter.accepts(&n, &st, m)
                || !contains_folded(n.name_bytes(), &q)
                || (label_filter && !key.filter.accepts_label(tags[i]))
                || !age.accepts(&n, time, &mut counts)
            {
                hidden += 1;
                hidden_value += m.of(&st);
                continue;
            }

            keyed.push((key.sort.key.value(&n, &st, m, time), c));
        }

        sort_keyed(&mut keyed, key.sort, |id| {
            if key.sort.key == SortKey::Kind {
                m.of(&projection.stats(&res.node(id)))
            } else {
                0
            }
        });
        Listing {
            rows: keyed.into_iter().map(|(_, id)| id).collect(),
            total,
            hidden,
            unknown_mtime: counts.unknown,
            partial_mtime: counts.partial,
            hidden_value,
            key,
        }
    }

    /// Position of `id` in the rows.
    pub fn position(&self, id: NodeId) -> Option<usize> {
        self.rows.iter().position(|r| *r == id)
    }
}

/// Sorts `(key, id)` pairs whose input order is name order. Name ties keep
/// that order in both directions; `secondary` (larger first) breaks ties of
/// the type sort.
pub fn sort_keyed(v: &mut [(u64, NodeId)], sort: Sort, secondary: impl Fn(NodeId) -> u64) {
    match sort.key {
        SortKey::Name => {
            if sort.desc {
                v.reverse();
            }
        }
        SortKey::Kind => {
            let mut sec: Vec<(u64, u64, usize, NodeId)> = v
                .iter()
                .enumerate()
                .map(|(i, (k, id))| (*k, secondary(*id), i, *id))
                .collect();
            sec.sort_by(|a, b| {
                let p = if sort.desc {
                    b.0.cmp(&a.0)
                } else {
                    a.0.cmp(&b.0)
                };
                p.then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2))
            });
            for (slot, (k, _, _, id)) in v.iter_mut().zip(sec) {
                *slot = (k, id);
            }
        }
        SortKey::TreeModified if !sort.desc => {
            // Unknown is rank zero and stays last in either direction.
            v.sort_by_key(|a| (a.0 == 0, a.0));
        }
        _ => {
            if sort.desc {
                v.sort_by_key(|a| std::cmp::Reverse(a.0));
            } else {
                v.sort_by_key(|a| a.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{Kind, Meta};
    use crate::storage::{ChildSpec, ScanBuilder, ScanInfo, State};

    fn meta(kind: Kind, ino: u64, alloc: u64, mtime: i64) -> Meta {
        Meta {
            kind,
            dev: 1,
            ino,
            nlink: 1,
            size: alloc * 2,
            allocated: alloc,
            mtime,
            btime: 1,
            ..Meta::default()
        }
    }

    /// /r with children (name order): .hid(file 5), a(file 30), b(dir 0 +
    /// child 10), c(file 30, unreadable), d(file 20)
    fn fixture() -> (ScanResult, NodeId) {
        let mut b = ScanBuilder::new();
        let root = b
            .add_tree(b"/r", &meta(Kind::Dir, 1, 0, 0), State::Scanned)
            .unwrap();
        let ms = [
            (
                b".hid".as_slice(),
                meta(Kind::File, 2, 5, 5),
                State::Scanned,
            ),
            (b"a", meta(Kind::File, 3, 30, 1), State::Scanned),
            (b"b", meta(Kind::Dir, 4, 0, 3), State::Scanned),
            (b"c", meta(Kind::File, 5, 30, 4), State::Unreadable),
            (b"d", meta(Kind::File, 6, 20, 2), State::Scanned),
        ];
        let first = b
            .add_children(
                root,
                ms.iter().map(|(n, m, s)| ChildSpec {
                    name: n,
                    meta: Some(m),
                    kind: m.kind,
                    state: *s,
                }),
            )
            .unwrap();
        let bdir = NodeId::from_index(first.index() + 2);
        let f = meta(Kind::File, 7, 10, 0);
        b.add_children(
            bdir,
            [ChildSpec {
                name: b"x",
                meta: Some(&f),
                kind: Kind::File,
                state: State::Scanned,
            }],
        )
        .unwrap();
        (b.finish(Vec::new(), ScanInfo::default()), root)
    }

    fn names(res: &ScanResult, l: &Listing) -> Vec<String> {
        l.rows
            .iter()
            .map(|id| String::from_utf8_lossy(res.node(*id).name_bytes()).into_owned())
            .collect()
    }

    fn key(root: NodeId) -> ListingKey {
        ListingKey {
            generation: 1,
            dir: root,
            measure: Measure::Allocated,
            sort: Sort::default(),
            filter: Filter::default(),
            tree: None,
            query: String::new(),
            classified: false,
        }
    }

    #[test]
    fn sorts_by_every_key_with_name_ties() {
        let (res, root) = fixture();
        let l = Listing::build(&res, key(root), None);
        assert_eq!(names(&res, &l), ["a", "c", "d", "b", ".hid"]);
        assert_eq!(l.total, 95);
        let mut k = key(root);
        k.sort = Sort::default().reversed();
        assert_eq!(
            names(&res, &Listing::build(&res, k.clone(), None)),
            [".hid", "b", "d", "a", "c"]
        );
        k.sort = Sort {
            key: SortKey::Name,
            desc: false,
        };
        assert_eq!(
            names(&res, &Listing::build(&res, k.clone(), None)),
            [".hid", "a", "b", "c", "d"]
        );
        k.sort = Sort {
            key: SortKey::Name,
            desc: true,
        };
        assert_eq!(
            names(&res, &Listing::build(&res, k.clone(), None)),
            ["d", "c", "b", "a", ".hid"]
        );
        k.sort = Sort {
            key: SortKey::Modified,
            desc: true,
        };
        assert_eq!(
            names(&res, &Listing::build(&res, k.clone(), None)),
            [".hid", "c", "b", "d", "a"]
        );
        k.sort = Sort {
            key: SortKey::Entries,
            desc: true,
        };
        assert_eq!(names(&res, &Listing::build(&res, k.clone(), None))[0], "b");
        k.sort = Sort {
            key: SortKey::Kind,
            desc: false,
        };
        assert_eq!(
            names(&res, &Listing::build(&res, k.clone(), None)),
            ["b", "a", "c", "d", ".hid"]
        );
    }

    #[test]
    fn measures_change_order_and_totals() {
        let (res, root) = fixture();
        let mut k = key(root);
        k.measure = Measure::Logical;
        let l = Listing::build(&res, k, None);
        assert_eq!(l.total, 190);
    }

    #[test]
    fn filters_hide_without_changing_totals() {
        let (res, root) = fixture();
        let mut k = key(root);
        k.filter.hide_hidden = true;
        k.filter.min_size = 25;
        let l = Listing::build(&res, k.clone(), None);
        // c (30, incomplete) stays; d (20) and b (10) and .hid hidden.
        assert_eq!(names(&res, &l), ["a", "c"]);
        assert_eq!((l.hidden, l.hidden_value, l.total), (3, 35, 95));
        k.filter = Filter {
            incomplete_only: true,
            ..Filter::default()
        };
        assert_eq!(names(&res, &Listing::build(&res, k.clone(), None)), ["c"]);
        k.filter = Filter {
            kind: super::super::state::TypeFilter::Dirs,
            ..Filter::default()
        };
        assert_eq!(names(&res, &Listing::build(&res, k.clone(), None)), ["b"]);
        k.filter = Filter::default();
        k.query = "D".into();
        assert_eq!(names(&res, &Listing::build(&res, k, None)), ["d", ".hid"]);
    }

    #[test]
    fn empty_directory() {
        let (res, root) = fixture();
        let a = res.node(root).child(b"a").unwrap();
        let l = Listing::build(
            &res,
            ListingKey {
                dir: a,
                ..key(root)
            },
            None,
        );
        assert!(l.rows.is_empty());
        assert_eq!(l.hidden, 0);
    }
}
