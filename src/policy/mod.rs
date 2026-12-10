//! Cleanup policy: the *consequences, units and capability* of removing a
//! classified artifact. Never a decision and never a permission.
//!
//! ```text
//! ScanResult ─▶ classify() ─▶ Classification ─┐
//!                            Registry (static) ─┼─▶ Assessor::assess(node) ─▶ Assessment
//!                            ToolContext ───────┘     disposition, capability, unit,
//!                                                     effects, impacts,
//!                                                     preconditions, reasons
//! ```
//!
//! Measurement says how big an entry is, classification says what it
//! appears to be, and this layer says what removing it would cost, what one
//! removable unit is, whether sweep has an understood approach of its own
//! (it never delegates cleanup to a tool), and what live qualification must
//! establish first. It is pure: no filesystem access, no process, no
//! thread, no mutation of the scan or the index. Policies bind to
//! classification *rule ids*, never to kinds; a rule without a policy
//! resolves to `unknown`. See docs/policy.md.

#![forbid(unsafe_code)]

pub mod evidence;
pub mod model;
pub mod registry;
pub mod resolve;
mod table;

/// Revision of the built-in cleanup policy and its interpretation.
pub const POLICY_VERSION: u32 = 1;

pub use model::{
    Applicability, Capability, Claim, Claims, Correspondence, Disposition, Effect, Effects,
    EvidenceRef, EvidenceStatus, Impact, Impacts, Lifecycle, LifecycleKind, Member, Names, Policy,
    PolicyId, Precondition, Preconditions, Release, Token, UnitModel, Version,
};
pub use registry::{Registry, RegistryError};
pub use resolve::{
    Applied, AssessError, Assessment, Assessor, Boundary, CleanupUnit, Reason, Role, ToolContext,
    ToolRelease,
};

#[cfg(test)]
mod tests;
