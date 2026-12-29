//! Presentation options and small state types shared by the application
//! state, the queries and the views. Nothing here changes a scan result:
//! measures, sorting and filters only decide what is shown and in which order.

use crate::classify::{Ecosystem, Kind as Role, Tag};
use crate::platform::Kind;
use crate::report::{AgeFilter, AgeSource, TreeTime};
use crate::storage::{Node, Stats};

/// Which size the explorer shows, bars, sorts and filters by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Measure {
    /// `st_blocks × 512`, hard links counted per path (what `du` shows).
    #[default]
    Allocated,
    /// Apparent length (`st_size`).
    Logical,
    /// Allocated with each allocation identity attributed to its first path
    /// in the scan (scan-global attribution; docs/accounting.md).
    Unique,
}

impl Measure {
    pub fn next(self) -> Measure {
        match self {
            Measure::Allocated => Measure::Logical,
            Measure::Logical => Measure::Unique,
            Measure::Unique => Measure::Allocated,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Measure::Allocated => "allocated",
            Measure::Logical => "logical",
            Measure::Unique => "unique",
        }
    }

    /// The value of a subtree's statistics in this measure.
    pub fn of(self, s: &Stats) -> u64 {
        match self {
            Measure::Allocated => s.allocated,
            Measure::Logical => s.logical,
            Measure::Unique => s.unique,
        }
    }
}

/// Sort keys. Ties are always broken by name bytes (determinism).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SortKey {
    #[default]
    Size,
    Name,
    Modified,
    TreeModified,
    Entries,
    Kind,
}

impl SortKey {
    /// Directory listings and global queries rank the same visible stats.
    /// A stable sort preserves the original name order on ties.
    #[inline]
    pub(super) fn value(
        self,
        n: &Node<'_>,
        stats: &Stats,
        measure: Measure,
        tree: Option<TreeTime<'_>>,
    ) -> u64 {
        match self {
            Self::Size => measure.of(stats),
            Self::Name => 0,
            Self::Modified => n.mtime_ns() as u64 ^ (1 << 63), // preserve signed order
            Self::TreeModified => tree.map_or(0, TreeTime::rank),
            Self::Entries => stats.entries(),
            Self::Kind => u64::from(kind_rank(n.kind())),
        }
    }

    pub fn next(self) -> SortKey {
        match self {
            SortKey::Size => SortKey::Name,
            SortKey::Name => SortKey::Modified,
            SortKey::Modified => SortKey::TreeModified,
            SortKey::TreeModified => SortKey::Entries,
            SortKey::Entries => SortKey::Kind,
            SortKey::Kind => SortKey::Size,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SortKey::Size => "size",
            SortKey::Name => "name",
            SortKey::Modified => "modified",
            SortKey::TreeModified => "tree modified",
            SortKey::Entries => "entries",
            SortKey::Kind => "type",
        }
    }

    /// The natural direction when the key is selected: largest, newest and
    /// fullest first; names and types ascending.
    pub fn default_desc(self) -> bool {
        matches!(
            self,
            SortKey::Size | SortKey::Modified | SortKey::TreeModified | SortKey::Entries
        )
    }
}

/// A sort key and direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Sort {
    pub key: SortKey,
    pub desc: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Sort {
            key: SortKey::Size,
            desc: true,
        }
    }
}

impl Sort {
    pub(super) fn needs_tree(self, age: AgeFilter) -> bool {
        self.key == SortKey::TreeModified || age.source() == AgeSource::Tree
    }

    pub fn cycled(self) -> Sort {
        let key = self.key.next();
        Sort {
            key,
            desc: key.default_desc(),
        }
    }

    pub fn reversed(self) -> Sort {
        Sort {
            desc: !self.desc,
            ..self
        }
    }

    pub(super) fn cycled_files(self) -> Sort {
        let next = self.cycled();

        if next.key == SortKey::TreeModified {
            next.cycled()
        } else {
            next
        }
    }

    pub fn label(self) -> String {
        format!("{} {}", self.key.label(), if self.desc { "↓" } else { "↑" })
    }
}

/// Entry types a filter or search can be restricted to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TypeFilter {
    #[default]
    All,
    Dirs,
    Files,
    Other,
}

impl TypeFilter {
    pub fn next(self) -> TypeFilter {
        match self {
            TypeFilter::All => TypeFilter::Dirs,
            TypeFilter::Dirs => TypeFilter::Files,
            TypeFilter::Files => TypeFilter::Other,
            TypeFilter::Other => TypeFilter::All,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TypeFilter::All => "all",
            TypeFilter::Dirs => "directories",
            TypeFilter::Files => "files",
            TypeFilter::Other => "other",
        }
    }

    pub fn accepts(self, k: Kind) -> bool {
        match self {
            TypeFilter::All => true,
            TypeFilter::Dirs => k == Kind::Dir,
            TypeFilter::Files => k == Kind::File,
            TypeFilter::Other => !matches!(k, Kind::Dir | Kind::File),
        }
    }
}

/// Presentation filters of the explorer. They never change totals.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Filter {
    pub age: crate::report::AgeFilter,
    /// Hide complete entries smaller than this (active measure). Incomplete
    /// entries are lower bounds and stay visible.
    pub min_size: u64,
    pub kind: TypeFilter,
    /// Hide names starting with `.`.
    pub hide_hidden: bool,
    /// Only entries whose subtree could not be read completely.
    pub incomplete_only: bool,
    /// Only entries whose primary label names this ecosystem. Applied once
    /// the classification exists; until then every entry passes.
    pub ecosystem: Option<Ecosystem>,
    /// Only entries whose primary label has this role.
    pub role: Option<Role>,
    /// Only entries no label describes.
    pub unclassified: bool,
}

impl Filter {
    pub fn is_active(&self) -> bool {
        *self != Filter::default()
    }

    /// Some filter needs the classification.
    pub fn needs_labels(&self) -> bool {
        self.ecosystem.is_some() || self.role.is_some() || self.unclassified
    }

    /// Whether an entry with primary label `tag` passes the label filters.
    pub fn accepts_label(&self, tag: Option<Tag>) -> bool {
        match tag {
            None => self.ecosystem.is_none() && self.role.is_none(),
            Some(t) => {
                !self.unclassified
                    && self.ecosystem.is_none_or(|e| t.rule().ecosystem == e)
                    && self.role.is_none_or(|k| t.rule().kind == k)
            }
        }
    }

    /// Check type, visibility and size before name, label and age filters.
    pub fn accepts(&self, n: &Node<'_>, st: &Stats, m: Measure) -> bool {
        if !self.kind.accepts(n.kind()) {
            return false;
        }
        if self.hide_hidden && n.name_bytes().first() == Some(&b'.') {
            return false;
        }
        if self.incomplete_only && st.complete() {
            return false;
        }
        if self.min_size > 0 && st.complete() && m.of(st) < self.min_size {
            return false;
        }
        true
    }
}

/// The next value of an optional selection over `all`: none → first → … →
/// last → none.
pub fn cycle_option<T: Copy + PartialEq>(cur: Option<T>, all: &[T]) -> Option<T> {
    match cur {
        None => all.first().copied(),
        Some(c) => all
            .iter()
            .position(|x| *x == c)
            .and_then(|i| all.get(i + 1))
            .copied(),
    }
}

/// ASCII case-insensitive substring test over raw bytes (names are not
/// necessarily UTF-8; non-ASCII bytes compare exactly). `needle` must be
/// lower-case ASCII-folded already.
pub fn contains_folded(hay: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if needle.len() > hay.len() {
        return false;
    }
    let first = needle[0];
    for i in 0..=hay.len() - needle.len() {
        if hay[i].to_ascii_lowercase() == first
            && hay[i..i + needle.len()]
                .iter()
                .zip(needle)
                .all(|(a, b)| a.to_ascii_lowercase() == *b)
        {
            return true;
        }
    }
    false
}

/// Lower-cases ASCII letters of a query.
pub fn fold(q: &str) -> Vec<u8> {
    q.bytes().map(|b| b.to_ascii_lowercase()).collect()
}

/// Short type label.
pub fn kind_label(k: Kind) -> &'static str {
    match k {
        Kind::Dir => "dir",
        Kind::File => "file",
        Kind::Symlink => "link",
        _ => "other",
    }
}

/// Ordering rank of a kind for the type sort.
pub fn kind_rank(k: Kind) -> u8 {
    match k {
        Kind::Dir => 0,
        Kind::File => 1,
        Kind::Symlink => 2,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folded_substring() {
        assert!(contains_folded(b"Node_Modules", b"node_m"));
        assert!(contains_folded(b"abc", b""));
        assert!(!contains_folded(b"ab", b"abc"));
        assert!(contains_folded(b"x\xffY", b"\xffy"));
        assert!(!contains_folded("Ä".as_bytes(), &fold("ä")));
    }

    #[test]
    fn cycles() {
        let mut s = Sort::default();
        let mut seen = Vec::new();

        for _ in 0..6 {
            seen.push(s.key);
            s = s.cycled();
        }
        assert_eq!(s, Sort::default());
        assert_eq!(seen.len(), 6);
        assert_eq!(seen[3], SortKey::TreeModified);

        for _ in 0..5 {
            s = s.cycled_files();
            assert_ne!(s.key, SortKey::TreeModified);
        }

        assert_eq!(s, Sort::default());
        assert!(!Sort::default().reversed().desc);
        assert_eq!(Measure::Unique.next(), Measure::Allocated);
        assert_eq!(TypeFilter::Other.next(), TypeFilter::All);
    }
}
