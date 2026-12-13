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
//! ([`crate::policy`], which depends on this module and never the reverse)
//! states what removal would cost and what must be established first, and
//! never authorizes anything. This module reads the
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
pub use engine::{Locations, RegistryContext, classify, classify_registry, find_node};
pub use index::{BuildStats, Classification, Effective, Evidence, IndexMemory, Label, Tag, Via};
pub use model::{
    Basis, Confidence, Ecosystem, Evid, Expect, Kind, Layer, Marker, Place, Provenance, Rule,
    RuleId, Scope,
};
pub use summary::{
    Acc, ArtifactRoot, ComputeError, Contribution, Group, GroupBy, GroupKey, Selector, Summary,
    UnclassifiedDir, unclassified_locations,
};

#[cfg(test)]
pub(crate) mod fixture;
#[cfg(test)]
mod tests;
