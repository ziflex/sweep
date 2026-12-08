//! Cleanup policy: the *consequences and prerequisites* of removing a
//! classified artifact. Never a decision and never a permission.
//!
//! ```text
//! ScanResult ─▶ classify() ─▶ Classification ─┐
//!                            Registry (static) ─┼─▶ Assessor::assess(node) ─▶ Assessment
//!                            ToolContext ───────┘     disposition, impacts,
//!                                                     preconditions, reasons
//! ```
//!
//! Measurement says how big an entry is, classification says what it
//! appears to be, and this layer says what removing it would cost and what
//! a future planner must establish first. It is pure: no filesystem access,
//! no process, no thread, no mutation of the scan or the index. Policies
//! bind to classification *rule ids*, never to kinds; a rule without a
//! policy resolves to `unknown`. See docs/policy.md.

#![forbid(unsafe_code)]

pub mod model;
pub mod registry;
pub mod resolve;
mod table;

pub use model::{
    Disposition, EvidenceRef, EvidenceStatus, Granularity, Impact, Impacts, Mechanism, Policy,
    PolicyId, Precondition, Preconditions, Version, Versions,
};
pub use registry::{Registry, RegistryError};
pub use resolve::{Applied, AssessError, Assessment, Assessor, Reason, Role, ToolContext};

#[cfg(test)]
mod tests;
