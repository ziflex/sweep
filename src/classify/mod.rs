//! Storage classification: *what* an entry is, never *how big* it is and
//! never *whether it may be removed*.
//!
//! ```text
//! ScanResult (immutable) ──┐
//! targets::Target paths ───┴─▶ classify() ─▶ Classification (sparse index)
//!                                              │ effective(node)  labels + evidence
//!                                              └▶ Summary::compute  grouped accounting
//! ```
//!
//! Measurement ([`crate::storage`]) says how much storage an entry
//! occupies; classification says what it appears to be; cleanup policy
//! (not implemented) will decide what may be removed. This module reads the
//! in-memory result only: it performs no filesystem access, starts no
//! process, never reads file contents and has no side effects, so it can
//! run on any thread and be cancelled. See docs/classification.md.

pub mod analysis;
pub mod engine;
pub mod index;
pub mod model;
pub mod rules;
pub mod summary;

pub use analysis::Analysis;
pub use engine::{Locations, classify, find_node};
pub use index::{BuildStats, Classification, Effective, Evidence, IndexMemory, Label, Tag, Via};
pub use model::{
    Basis, Confidence, Ecosystem, Evid, Expect, Kind, Layer, Marker, Place, Provenance, Rule,
    RuleId, Scope,
};
pub use summary::{
    Acc, ArtifactRoot, Contribution, Group, GroupBy, GroupKey, Selector, Summary, UnclassifiedDir,
    unclassified_locations,
};

#[cfg(test)]
pub(crate) mod fixture;
#[cfg(test)]
mod tests;
