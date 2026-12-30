//! The in-memory storage model: the single source of truth produced by the
//! scanner and consumed by every presentation layer.
//!
//! Construction and publication are separate types:
//!
//! * [`ScanBuilder`] is mutable construction state. It is owned by exactly one
//!   thread (the scan coordinator) and is never shared.
//! * [`ScanBuilder::finish`] consumes the builder, runs the deterministic
//!   aggregation pass and returns a [`ScanResult`].
//! * [`ScanResult`] has no mutating methods. It is `Send + Sync`, so any number
//!   of readers (a report, a future TUI) can explore it concurrently, and no
//!   worker can reach it: workers only ever own their own listings.
//!
//! Entries are stored in an index-based arena (see [`builder`]). Nothing in
//! this module touches the filesystem.

mod builder;
pub mod locate;
mod result;

pub use builder::{CapacityError, ChildSpec, ScanBuilder};
pub use locate::{EntryPoint, EntryPoints, Lookup};
pub(crate) use result::DarwinTemp;
pub use result::{AllocId, LinkGroup, MemoryUsage, Node, ScanIdentity, ScanInfo, ScanResult};

use crate::platform::{ErrClass, FsError};
use std::path::PathBuf;

/// Index of an entry in a [`ScanResult`]. Valid only for the result (or
/// builder) that produced it; ids are assigned in discovery order, which
/// depends on scheduling, so they are not stable across scans. Everything
/// observable is ordered by name, not by id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub(crate) u32);

impl NodeId {
    /// Position in the arena.
    pub fn index(self) -> usize {
        self.0 as usize
    }

    /// The id at arena position `i`. Ids are meaningful only within the
    /// builder or result that produced them; children of one parent occupy
    /// consecutive positions starting at the id `add_children` returned.
    pub fn from_index(i: usize) -> NodeId {
        NodeId(u32::try_from(i).expect("node index fits in u32"))
    }
}

/// What the scanner did with an entry. Uncertainty is explicit: an
/// unreadable or unscanned directory is *unknown*, never "empty".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum State {
    /// Examined normally; for a directory, its listing was committed.
    Scanned = 0,
    /// Contents or metadata could not be read. Totals above are lower bounds.
    Unreadable = 1,
    /// Not read because the scan was cancelled. This is also the state of
    /// every directory between discovery and the commit of its listing, so an
    /// interrupted scan can never present unread work as complete.
    NotScanned = 2,
    /// Matched an exclusion pattern (policy).
    Excluded = 3,
    /// Mount point of another filesystem, not entered (policy).
    OtherFs = 4,
    /// A directory whose identity was already reached at another path
    /// (aliases, or a rename during the scan); not entered twice (policy).
    AlreadyVisited = 5,
}

impl State {
    /// JSON / text name (compatible with the Go prototype).
    pub fn as_str(self) -> &'static str {
        match self {
            State::Scanned => "scanned",
            State::Unreadable => "unreadable",
            State::NotScanned => "not_scanned",
            State::Excluded => "excluded",
            State::OtherFs => "other_filesystem",
            State::AlreadyVisited => "already_visited",
        }
    }

    /// Deliberate policy skip: keeps its own metadata for display but
    /// contributes no size and is not counted as content.
    pub fn skipped(self) -> bool {
        matches!(
            self,
            State::Excluded | State::OtherFs | State::AlreadyVisited
        )
    }

    /// Makes the containing subtree incomplete.
    pub fn incomplete(self) -> bool {
        matches!(self, State::Unreadable | State::NotScanned)
    }

    pub(crate) fn from_u8(v: u8) -> State {
        match v {
            0 => State::Scanned,
            1 => State::Unreadable,
            3 => State::Excluded,
            4 => State::OtherFs,
            5 => State::AlreadyVisited,
            _ => State::NotScanned,
        }
    }
}

/// The scanner step an issue is attached to (`issues[].op` in JSON).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum IssueOp {
    /// Resolving a requested root.
    Resolve,
    /// Reading an entry's metadata.
    Lstat,
    /// Opening or listing a directory.
    Readdir,
}

impl IssueOp {
    pub fn as_str(self) -> &'static str {
        match self {
            IssueOp::Resolve => "resolve",
            IssueOp::Lstat => "lstat",
            IssueOp::Readdir => "readdir",
        }
    }
}

/// Something that went wrong (or looked odd) while scanning an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Issue {
    pub op: IssueOp,
    pub err: FsError,
    /// Warnings (an entry vanishing mid-scan, an alias already visited, a
    /// root symlink not followed) do not make the scan incomplete.
    pub warning: bool,
}

impl Issue {
    pub fn class(&self) -> ErrClass {
        self.err.class
    }

    pub fn message(&self) -> String {
        self.err.message()
    }
}

/// Aggregated statistics of a subtree. Size fields include the node itself;
/// the per-kind counters count descendants only. Policy-skipped nodes
/// contribute no size and are counted only in `skipped`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    pub files: u64,
    pub dirs: u64,
    pub symlinks: u64,
    pub others: u64,
    /// Sum of apparent sizes.
    pub logical: u64,
    /// Sum of allocated sizes, hard links counted per path.
    pub allocated: u64,
    /// Allocated size with each file identity counted once per scan.
    pub unique: u64,
    /// Nodes (including the node itself) that are unreadable.
    pub unreadable: u64,
    /// Nodes not reached because the scan was cancelled.
    pub not_scanned: u64,
    /// Nodes skipped by policy.
    pub skipped: u64,
    pub warnings: u64,
    pub errors: u64,
}

impl Stats {
    /// Number of descendants.
    pub fn entries(&self) -> u64 {
        self.files + self.dirs + self.symlinks + self.others
    }

    /// Every part of the subtree was examined (policy skips do not count).
    pub fn complete(&self) -> bool {
        self.unreadable == 0 && self.not_scanned == 0
    }

    /// Adds `o`. Byte totals saturate instead of wrapping: two sparse
    /// files can each report a logical size near the largest value, and a
    /// wrapped sum would show a small exact number (docs/accounting.md).
    /// The counts cannot overflow: an arena holds fewer than 2³² entries.
    pub fn add(&mut self, o: &Stats) {
        self.files += o.files;
        self.dirs += o.dirs;
        self.symlinks += o.symlinks;
        self.others += o.others;
        self.logical = self.logical.saturating_add(o.logical);
        self.allocated = self.allocated.saturating_add(o.allocated);
        self.unique = self.unique.saturating_add(o.unique);
        self.unreadable += o.unreadable;
        self.not_scanned += o.not_scanned;
        self.skipped += o.skipped;
        self.warnings += o.warnings;
        self.errors += o.errors;
    }
}

/// How a requested root was handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RootStatus {
    /// Has its own tree.
    Scanned,
    /// Lies inside another requested root's tree (matched by identity) and
    /// was not traversed a second time.
    Covered,
    /// Same entry as an earlier root.
    Duplicate,
    /// Does not exist.
    Missing,
    /// Exists but could not be examined. Size unknown, not zero.
    Inaccessible,
    /// The scan was cancelled before the root was resolved.
    NotScanned,
}

impl RootStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            RootStatus::Scanned => "scanned",
            RootStatus::Covered => "covered",
            RootStatus::Duplicate => "duplicate",
            RootStatus::Missing => "missing",
            RootStatus::Inaccessible => "inaccessible",
            RootStatus::NotScanned => "not_scanned",
        }
    }
}

/// A disagreement between an explicit root and the tree that absorbed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RootConflict {
    /// Missing samples or different depths prevent aligning the chains.
    Incomplete,
    /// Parent steps to the highest disagreement, zero for the root alone.
    At(usize),
}

/// A requested root and how it maps onto the storage model. Requested names
/// and aliases are kept here, separate from the entries themselves.
#[derive(Debug, Clone)]
pub struct RootRecord {
    /// As given by the caller.
    pub requested: PathBuf,
    /// Absolute path with the parent's symbolic links resolved; `None` if
    /// resolution failed before a path was known.
    pub path: Option<PathBuf>,
    pub status: RootStatus,
    /// Entry this root refers to (shared by covered / duplicate roots).
    pub node: Option<NodeId>,
    /// Why the root is missing / inaccessible, or a note (symlink root).
    pub issue: Option<Issue>,
}

#[cfg(test)]
mod tests;
