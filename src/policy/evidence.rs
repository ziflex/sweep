//! The one evidence-qualification contract (docs/policy.md, *Evidence*).
//!
//! A claim about a rule is qualified only by an **individual** item of
//! evidence that, at the same time, speaks about the rule's tool family,
//! establishes the claim, is at least as strong as required, comes from the
//! required source (when one is required) and applies to the established
//! release. Items are never combined: the strength of one item and the
//! applicability of another qualify nothing. Registry validation and
//! resolution both go through this module.

use super::model::{Applicability, Claim, Correspondence, EvidenceRef, EvidenceStatus, Policy};
use super::model::{Release, Version};
use crate::classify::model::Rule;

/// One identified release of a tool as a caller established it (a future
/// version probe), pre-release tag included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRelease {
    pub version: Version,
    pub pre: Option<Box<str>>,
}

impl ToolRelease {
    pub fn new(version: Version) -> ToolRelease {
        ToolRelease { version, pre: None }
    }

    pub fn pre(version: Version, tag: &str) -> ToolRelease {
        ToolRelease {
            version,
            pre: Some(tag.into()),
        }
    }

    /// The same release, pre-release identity included.
    pub fn is(&self, r: &Release) -> bool {
        self.version == r.version && self.pre.as_deref() == r.pre
    }
}

/// Tool releases known to the caller (from a future version probe). Policy
/// evaluation never determines a version itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolContext {
    releases: Vec<(&'static str, ToolRelease)>,
}

impl ToolContext {
    /// Nothing is known: every version-specific policy requires the version
    /// to be established.
    pub fn unknown() -> ToolContext {
        ToolContext::default()
    }

    /// A final release of `tool`.
    pub fn with_version(self, tool: &'static str, v: Version) -> ToolContext {
        self.with_release(tool, ToolRelease::new(v))
    }

    pub fn with_release(mut self, tool: &'static str, r: ToolRelease) -> ToolContext {
        self.releases.retain(|(t, _)| *t != tool);
        self.releases.push((tool, r));
        self.releases.sort_by_key(|(t, _)| *t);
        self
    }

    pub fn release(&self, tool: &str) -> Option<&ToolRelease> {
        self.releases
            .iter()
            .find(|(t, _)| *t == tool)
            .map(|(_, r)| r)
    }
}

/// What one item's applicability says about the established release.
/// Ordered from the least to the most useful diagnosis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Applies {
    /// The release is known and outside what the item applies to.
    Unqualified,
    /// The item describes a source revision that no release is established
    /// to correspond to.
    NoCorrespondence,
    /// The release is not established (or the item states nothing).
    Unknown,
    Qualified,
}

/// How a claim about a rule stands, after joint qualification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Standing {
    /// No item establishes the claim for the rule (from the required
    /// source).
    Missing,
    /// Items establish the claim, none of them strongly enough.
    Weak,
    /// Strong items exist; the best of them cannot be applied because the
    /// release is not established.
    VersionUnknown,
    /// Strong items exist; the best of them describes a source revision
    /// without an established correspondence to any release.
    NoCorrespondence,
    /// Strong items exist; the release is known and none of them applies to
    /// it.
    VersionUnqualified,
    /// One item satisfies every requirement at once.
    Qualified,
}

/// What a claim must satisfy.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Requirement<'s> {
    pub claim: Claim,
    pub min: EvidenceStatus,
    /// Only items from this evidence key count (a membership format's
    /// basis).
    pub source: Option<&'s str>,
}

impl Requirement<'static> {
    /// `claim`, at least a controlled observation, from any source.
    pub const fn qualified(claim: Claim) -> Requirement<'static> {
        Requirement {
            claim,
            min: EvidenceStatus::ExperimentallyObserved,
            source: None,
        }
    }
}

/// Whether `a` applies to the release `tools` establish.
pub(crate) fn applies(a: &Applicability, tools: &ToolContext) -> Applies {
    let exact = |tool: &str, releases: &[Release]| match tools.release(tool) {
        None => Applies::Unknown,
        Some(r) if releases.iter().any(|x| r.is(x)) => Applies::Qualified,
        Some(_) => Applies::Unqualified,
    };
    match *a {
        Applicability::Unknown => Applies::Unknown,
        Applicability::Independent { .. } => Applies::Qualified,
        Applicability::Exact { tool, releases } => exact(tool, releases),
        Applicability::Pinned {
            correspondence: Correspondence::Unestablished,
            ..
        } => Applies::NoCorrespondence,
        Applicability::Pinned {
            tool,
            correspondence: Correspondence::Established { releases, .. },
            ..
        } => exact(tool, releases),
        Applicability::Range {
            tool, from, until, ..
        } => match tools.release(tool) {
            None => Applies::Unknown,
            Some(r) if r.pre.is_none() && r.version >= from && r.version < until => {
                Applies::Qualified
            }
            Some(_) => Applies::Unqualified,
        },
    }
}

/// Whether `a` could apply to *some* release: the release-agnostic form
/// used to validate a table. Unknown applicability, an empty release list,
/// an empty range and a source revision without established
/// correspondence never can.
pub(crate) fn could_qualify(a: &Applicability) -> bool {
    match *a {
        Applicability::Unknown => false,
        Applicability::Independent { .. } => true,
        Applicability::Exact { releases, .. } => !releases.is_empty(),
        Applicability::Pinned { correspondence, .. } => match correspondence {
            Correspondence::Unestablished => false,
            Correspondence::Established { releases, .. } => !releases.is_empty(),
        },
        Applicability::Range { from, until, .. } => from < until,
    }
}

/// The evidence keys an applicability rests on besides the item's own
/// source (a documented range, a release record).
pub(crate) fn basis(a: &Applicability) -> Option<&'static str> {
    match *a {
        Applicability::Independent { basis } | Applicability::Range { basis, .. } => Some(basis),
        Applicability::Pinned {
            correspondence: Correspondence::Established { basis, .. },
            ..
        } => Some(basis),
        _ => None,
    }
}

/// The items that speak about `rule`, establish `req.claim` and come from
/// `req.source` (strength and applicability not yet considered).
fn candidates<'a>(
    p: &'a Policy,
    rule: &'a Rule,
    req: Requirement<'a>,
) -> impl Iterator<Item = &'a EvidenceRef> + 'a {
    p.evidence_for(rule, req.claim)
        .filter(move |e| req.source.is_none_or(|s| e.source == s))
}

/// How `req` stands for `rule` under `p`, for the releases in `tools`.
pub(crate) fn standing(
    p: &Policy,
    rule: &Rule,
    req: Requirement<'_>,
    tools: &ToolContext,
) -> Standing {
    let mut any = false;
    let mut best: Option<Applies> = None;
    for e in candidates(p, rule, req) {
        any = true;
        if e.status.strength() < req.min.strength() {
            continue;
        }
        let a = applies(&e.applies, tools);
        if a == Applies::Qualified {
            return Standing::Qualified;
        }
        best = Some(best.map_or(a, |b| b.max(a)));
    }
    match (any, best) {
        (false, _) => Standing::Missing,
        (true, None) => Standing::Weak,
        (_, Some(Applies::Unknown)) => Standing::VersionUnknown,
        (_, Some(Applies::NoCorrespondence)) => Standing::NoCorrespondence,
        (_, Some(_)) => Standing::VersionUnqualified,
    }
}

/// Whether one item could qualify `req` for `rule` for some release (table
/// validation): strong enough and with an applicability that can apply, on
/// the same item.
pub(crate) fn could_stand(p: &Policy, rule: &Rule, req: Requirement<'_>) -> bool {
    candidates(p, rule, req)
        .any(|e| e.status.strength() >= req.min.strength() && could_qualify(&e.applies))
}

/// Whether one item is strong enough for `req` and states its
/// applicability (not [`Applicability::Unknown`]), on the same item.
pub(crate) fn stated(p: &Policy, rule: &Rule, req: Requirement<'_>) -> bool {
    candidates(p, rule, req).any(|e| {
        e.status.strength() >= req.min.strength() && !matches!(e.applies, Applicability::Unknown)
    })
}
