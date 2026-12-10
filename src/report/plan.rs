//! Shared view model for the read-only planning command.

use super::{
    Issues, Meta, SCHEMA_VERSION, ScanSection, TextOptions, ToolInfo, b64, issues_from,
    json_string, scan_section, system_ns, tool, units,
};
use crate::plan::{Candidate, Error, Estimate, Finding, Plan, Selection, Status, Totals};
use crate::policy::{Applicability, Boundary, Claim, CleanupUnit, Correspondence, Reason, Role};
use crate::storage::{AllocId, NodeId, ScanResult, Stats};
use serde::Serialize;
use std::collections::BTreeSet;
use std::io::{self, Write};

const LIMITATION: &str = "Snapshot estimates use observed non-directory allocations. Clones, snapshots and filesystem metadata can change how much physical space becomes available.";

#[derive(Debug, Clone, Copy)]
pub struct PlanOptions {
    pub top: usize,
    pub min_size: u64,
}

#[derive(Debug, Serialize)]
struct PathFields {
    path: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    path_b64: String,
    #[serde(skip)]
    raw: Vec<u8>,
}

impl PathFields {
    fn new(raw: Vec<u8>) -> Self {
        Self {
            path: json_string(&raw),
            path_b64: b64(&raw),
            raw,
        }
    }

    fn node(scan: &ScanResult, id: NodeId) -> Self {
        Self::new(crate::storage::locate::path_of(scan, id))
    }

    fn text(&self, o: &TextOptions) -> String {
        super::text::display_path(
            o.home.as_deref().map(|p| p.as_os_str().as_encoded_bytes()),
            &self.raw,
        )
    }
}

#[derive(Debug, Serialize)]
struct Scope {
    requested: PathFields,
    resolved: Option<PathFields>,
    status: &'static str,
}

#[derive(Debug, Serialize)]
struct Measurement {
    logical_bytes: u64,
    allocated_bytes: u64,
    scan_unique_bytes: u64,
    lower_bound: bool,
}

impl Measurement {
    fn new(s: Stats, lower_bound: bool) -> Self {
        Self {
            logical_bytes: s.logical,
            allocated_bytes: s.allocated,
            scan_unique_bytes: s.unique,
            lower_bound,
        }
    }
}

#[derive(Debug, Serialize)]
struct Savings {
    eligible_observed_bytes: u64,
    observed_file_allocation_upper_bound_bytes: Option<u64>,
    observed_surviving_allocations: u64,
    inferred_unobserved_allocations: u64,
    indeterminate_allocations: u64,
    indeterminate_entries: u64,
}

impl From<Estimate> for Savings {
    fn from(e: Estimate) -> Self {
        Self {
            eligible_observed_bytes: e.eligible_observed_bytes,
            observed_file_allocation_upper_bound_bytes: e
                .observed_file_allocation_upper_bound_bytes,
            observed_surviving_allocations: e.observed_surviving_allocations,
            inferred_unobserved_allocations: e.inferred_unobserved_allocations,
            indeterminate_allocations: e.indeterminate_allocations,
            indeterminate_entries: e.indeterminate_entries,
        }
    }
}

#[derive(Debug, Serialize)]
struct Aggregate {
    units: usize,
    measured: Measurement,
    savings: Savings,
}

impl From<Totals> for Aggregate {
    fn from(t: Totals) -> Self {
        Self {
            units: t.units,
            measured: Measurement::new(t.measured, false),
            savings: t.estimate.into(),
        }
    }
}

#[derive(Debug, Serialize)]
struct Identity {
    device: u64,
    inode: u64,
    birth_time_ns: i64,
}

impl From<AllocId> for Identity {
    fn from(id: AllocId) -> Self {
        Self {
            device: id.dev,
            inode: id.ino,
            birth_time_ns: id.btime,
        }
    }
}

#[derive(Debug, Serialize)]
struct EvidenceRef {
    rule: &'static str,
    label: &'static str,
    source: &'static str,
    confidence: &'static str,
    provenance: &'static str,
    direct: bool,
    from: PathFields,
}

#[derive(Debug, Serialize)]
struct PolicySource {
    source: &'static str,
    status: &'static str,
    claims: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    family: Option<&'static str>,
    applicability: ReleaseScope,
}

#[derive(Debug, Serialize)]
#[serde(tag = "scope", rename_all = "kebab-case")]
enum ReleaseScope {
    Unknown,
    Independent {
        basis: &'static str,
    },
    Exact {
        tool: &'static str,
        releases: Vec<String>,
    },
    Pinned {
        tool: &'static str,
        revision: &'static str,
        releases: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        correspondence_basis: Option<&'static str>,
    },
    Range {
        tool: &'static str,
        from: String,
        until: String,
        basis: &'static str,
    },
}

impl From<Applicability> for ReleaseScope {
    fn from(a: Applicability) -> Self {
        match a {
            Applicability::Unknown => Self::Unknown,
            Applicability::Independent { basis } => Self::Independent { basis },
            Applicability::Exact { tool, releases } => Self::Exact {
                tool,
                releases: releases.iter().map(ToString::to_string).collect(),
            },
            Applicability::Pinned {
                tool,
                revision,
                correspondence,
            } => {
                let (releases, correspondence_basis) = match correspondence {
                    Correspondence::Unestablished => (Vec::new(), None),
                    Correspondence::Established { releases, basis } => (
                        releases.iter().map(ToString::to_string).collect(),
                        Some(basis),
                    ),
                };
                Self::Pinned {
                    tool,
                    revision,
                    releases,
                    correspondence_basis,
                }
            }
            Applicability::Range {
                tool,
                from,
                until,
                basis,
            } => Self::Range {
                tool,
                from: from.to_string(),
                until: until.to_string(),
                basis,
            },
        }
    }
}

#[derive(Debug, Serialize)]
struct PolicyRef {
    id: &'static str,
    rule: &'static str,
    role: &'static str,
    disposition: &'static str,
    capability: &'static str,
    explanation: &'static str,
    evidence: Vec<PolicySource>,
}

#[derive(Debug, Serialize)]
struct Diagnostic {
    code: &'static str,
    message: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    witness: Option<PathFields>,
    #[serde(skip_serializing_if = "Option::is_none")]
    count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<&'static str>,
}

impl Diagnostic {
    fn new(code: &'static str, message: &'static str) -> Self {
        Self {
            code,
            message,
            witness: None,
            count: None,
            detail: None,
        }
    }

    fn at(mut self, scan: &ScanResult, id: NodeId) -> Self {
        self.witness = Some(PathFields::node(scan, id));
        self
    }

    fn counted(mut self, count: u32) -> Self {
        self.count = Some(count);
        self
    }

    fn detail(mut self, detail: &'static str) -> Self {
        self.detail = Some(detail);
        self
    }
}

#[derive(Debug, Serialize)]
struct Unit {
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    boundary: Option<Diagnostic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    members: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    companions: Option<u32>,
}

#[derive(Debug, Serialize)]
struct QualificationRow {
    requirement: &'static str,
    state: &'static str,
}

#[derive(Debug, Serialize)]
struct Row {
    id: usize,
    #[serde(flatten)]
    path: PathFields,
    identity: Option<Identity>,
    status: &'static str,
    selected: bool,
    classification: Vec<EvidenceRef>,
    policies: Vec<PolicyRef>,
    disposition: &'static str,
    capability: &'static str,
    unit: Unit,
    effects: Vec<&'static str>,
    impacts: Vec<&'static str>,
    measured: Measurement,
    savings: Option<Savings>,
    qualification: Vec<QualificationRow>,
    diagnostics: Vec<Diagnostic>,
    assessment_reasons: Vec<Diagnostic>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    competing_observations: Vec<CompetingObservation>,
}

#[derive(Debug, Serialize)]
struct CompetingObservation {
    #[serde(flatten)]
    path: PathFields,
    identity: Option<Identity>,
    disposition: &'static str,
    capability: &'static str,
    measured: Measurement,
    classification: Vec<EvidenceRef>,
    assessment_reasons: Vec<Diagnostic>,
}

#[derive(Debug, Serialize)]
struct Presentation {
    min_size_bytes: u64,
    top: usize,
    omitted_by_min_size: usize,
    omitted_by_top: usize,
}

#[derive(Debug, Serialize)]
struct Counts {
    potential: usize,
    blocked: usize,
    unsupported: usize,
    excluded: usize,
}

#[derive(Debug, Serialize)]
pub struct PlanReport {
    schema_version: u32,
    kind: &'static str,
    tool: ToolInfo,
    generated_at: String,
    planning_version: u32,
    policy_version: u32,
    classification_ruleset_version: u32,
    read_only: bool,
    scan: ScanSection,
    roots: Vec<Scope>,
    scan_totals: super::Totals,
    presentation: Presentation,
    counts: Counts,
    assessed_entries: usize,
    all_potential: Aggregate,
    selection: Aggregate,
    outstanding_requirements: Vec<&'static str>,
    candidates: Vec<Row>,
    issues: Issues,
    estimate_limitation: &'static str,
}

pub fn build_plan(
    plan: &Plan<'_>,
    selection: &Selection,
    opts: PlanOptions,
    meta: &Meta,
    stop: &dyn Fn() -> bool,
) -> Result<PlanReport, Error> {
    let selection_totals = selection.totals(plan, stop)?;
    let scan = plan.scan();
    let mut rows = Vec::new();
    let mut requirements = BTreeSet::new();
    let mut omitted_by_min_size = 0;
    for item in plan.candidates() {
        check(stop)?;
        if item.status() == Status::Potential {
            requirements.extend(item.qualifications.iter().map(|q| q.requirement.as_str()));
        }
        if item.complete && item.measured.allocated < opts.min_size {
            omitted_by_min_size += 1;
        } else {
            rows.push(item);
        }
    }
    rows.sort_by(|a, b| {
        a.status()
            .cmp(&b.status())
            .then_with(|| b.measured.allocated.cmp(&a.measured.allocated))
            .then_with(|| a.id().number().cmp(&b.id().number()))
    });
    let mut omitted_by_top = 0;
    if opts.top != 0 && rows.len() > opts.top {
        omitted_by_top = rows.len() - opts.top;
        rows.truncate(opts.top);
    }
    let mut candidates = Vec::with_capacity(rows.len());
    for candidate in rows {
        check(stop)?;
        candidates.push(row(plan, selection, candidate));
    }
    let mut roots = Vec::with_capacity(scan.roots().len());
    for root in scan.roots() {
        check(stop)?;
        roots.push(Scope {
            requested: PathFields::new(root.requested.as_os_str().as_encoded_bytes().to_vec()),
            resolved: root
                .path
                .as_ref()
                .map(|p| PathFields::new(p.as_os_str().as_encoded_bytes().to_vec())),
            status: root.status.as_str(),
        });
    }
    roots.sort_by(|a, b| {
        a.requested
            .raw
            .cmp(&b.requested.raw)
            .then_with(|| a.status.cmp(b.status))
    });
    let scan_info = scan.info();
    let mut scan_section = scan_section(scan, meta);
    scan_section.complete = scan.complete() && scan.totals().skipped == 0;
    scan_section.workers = scan_info.workers;
    scan_section.cross_devices = scan_info.cross_devices;
    scan_section.exclude = scan_info.exclude.clone();
    let scan_totals = super::totals_of(scan.totals(), scan_section.complete);
    let issues = issues_from(scan, meta, scan.issue_records(), &|| check(stop))?;
    check(stop)?;
    let counts = plan.counts();
    Ok(PlanReport {
        schema_version: SCHEMA_VERSION,
        kind: "plan",
        tool: tool(meta),
        generated_at: units::rfc3339_utc(system_ns(meta.now)),
        planning_version: crate::plan::PLANNING_VERSION,
        policy_version: crate::policy::POLICY_VERSION,
        classification_ruleset_version: crate::classify::rules::RULESET_VERSION,
        read_only: true,
        scan: scan_section,
        roots,
        scan_totals,
        presentation: Presentation {
            min_size_bytes: opts.min_size,
            top: opts.top,
            omitted_by_min_size,
            omitted_by_top,
        },
        counts: Counts {
            potential: counts.potential,
            blocked: counts.blocked,
            unsupported: counts.unsupported,
            excluded: counts.excluded,
        },
        assessed_entries: plan.assessments_performed(),
        all_potential: plan.all_potential().into(),
        selection: selection_totals.into(),
        outstanding_requirements: requirements.into_iter().collect(),
        candidates,
        issues,
        estimate_limitation: LIMITATION,
    })
}

fn check(stop: &dyn Fn() -> bool) -> Result<(), Error> {
    if stop() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

fn row(plan: &Plan<'_>, selection: &Selection, c: &Candidate) -> Row {
    let scan = plan.scan();
    let a = &c.assessment;
    let mut unit = Unit {
        kind: a.unit.as_str(),
        boundary: None,
        members: None,
        companions: None,
    };
    match a.unit {
        CleanupUnit::Unresolved(b) => unit.boundary = Some(boundary(plan, b)),
        CleanupUnit::Collection { members } => unit.members = Some(members),
        CleanupUnit::WithCompanions { companions } => unit.companions = Some(companions),
        _ => {}
    }
    Row {
        id: c.id().number(),
        path: PathFields::new(c.path.as_os_str().as_encoded_bytes().to_vec()),
        identity: c.object.map(Into::into),
        status: c.status().as_str(),
        selected: selection.contains(c.id()),
        classification: evidence_refs(scan, c.node(), &c.evidence),
        policies: a
            .applied
            .iter()
            .map(|applied| {
                let p = plan.policy(applied.policy);
                PolicyRef {
                    id: p.id,
                    rule: applied.rule.rule().id,
                    role: match applied.role {
                        Role::Direct => "direct",
                        Role::Inherited { .. } => "inherited",
                        Role::Companion { .. } => "companion",
                    },
                    disposition: applied.contribution.as_str(),
                    capability: applied.capability.as_str(),
                    explanation: p.explanation,
                    evidence: p
                        .evidence
                        .iter()
                        .filter(|e| e.applies_to(applied.rule.rule()))
                        .filter_map(|e| {
                            let claims: Vec<_> = e
                                .supports
                                .iter()
                                .filter(|claim| *claim != Claim::Lifecycle)
                                .map(|claim| claim.as_str())
                                .collect();
                            (!claims.is_empty()).then(|| PolicySource {
                                source: e.source,
                                status: e.status.as_str(),
                                claims,
                                family: e.family.map(|family| family.as_str()),
                                applicability: e.applies.into(),
                            })
                        })
                        .collect(),
                }
            })
            .collect(),
        disposition: a.disposition.as_str(),
        capability: a.capability.as_str(),
        unit,
        effects: a.effects.iter().map(|v| v.as_str()).collect(),
        impacts: a.impacts.iter().map(|v| v.as_str()).collect(),
        measured: Measurement::new(c.measured, !c.complete),
        savings: c.estimate.map(Into::into),
        qualification: c
            .qualifications
            .iter()
            .map(|q| QualificationRow {
                requirement: q.requirement.as_str(),
                state: q.state.as_str(),
            })
            .collect(),
        diagnostics: c.findings.iter().map(|f| finding(scan, *f)).collect(),
        assessment_reasons: a.reasons.iter().map(|r| reason(plan, *r)).collect(),
        competing_observations: c
            .competing
            .iter()
            .map(|o| {
                let node = scan.node(o.assessment.node);
                CompetingObservation {
                    path: PathFields::node(scan, node.id()),
                    identity: node.object_id().map(Into::into),
                    disposition: o.assessment.disposition.as_str(),
                    capability: o.assessment.capability.as_str(),
                    measured: Measurement::new(node.stats(), true),
                    classification: evidence_refs(scan, node.id(), &o.evidence),
                    assessment_reasons: o
                        .assessment
                        .reasons
                        .iter()
                        .map(|r| reason(plan, *r))
                        .collect(),
                }
            })
            .collect(),
    }
}

fn evidence_refs(
    scan: &ScanResult,
    node: NodeId,
    evidence: &[crate::classify::Evidence],
) -> Vec<EvidenceRef> {
    evidence
        .iter()
        .map(|e| EvidenceRef {
            rule: e.rule().id,
            label: e.rule().label,
            source: e.rule().source,
            confidence: e.confidence.as_str(),
            provenance: e.provenance.as_str(),
            direct: e.is_direct(),
            from: PathFields::node(scan, e.provider(node)),
        })
        .collect()
}

fn finding(scan: &ScanResult, finding: Finding) -> Diagnostic {
    let d = Diagnostic::new;
    match finding {
        Finding::InsufficientCargoEvidence => d(
            "insufficient-cargo-evidence",
            "Cargo build output needs directly observed, recognized evidence.",
        ),
        Finding::IncompleteObservation => d(
            "incomplete-observation",
            "Some of the unit could not be examined.",
        ),
        Finding::ChangedDuringScan => d(
            "changed-during-scan",
            "The scanner reported a vanished or repeated entry inside the unit.",
        ),
        Finding::PolicyRestriction => d(
            "policy-restriction",
            "The policy assessment restricts consideration of this unit.",
        ),
        Finding::FilesystemBoundary => d(
            "filesystem-boundary",
            "The unit has a known or unresolved filesystem boundary.",
        ),
        Finding::IndependentTree { tree } => d(
            "independent-tree",
            "A separate observation prevents treating the contents as one scanned subtree.",
        )
        .at(scan, tree),
        Finding::CompetingObservation { other } => d(
            "competing-observation",
            "Distinct observations compete for this unit.",
        )
        .at(scan, other),
        Finding::Enclosed { unit } => d(
            "enclosing-unit",
            "This entry lies in an enclosing cleanup unit.",
        )
        .at(scan, unit),
        Finding::UnsupportedProfile => d(
            "unsupported-profile",
            "This artifact family is outside the Cargo build-output planning profile.",
        ),
    }
}

fn boundary(plan: &Plan<'_>, b: Boundary) -> Diagnostic {
    let d = Diagnostic::new;
    let scan = plan.scan();
    match b {
        Boundary::NoPolicy => d("no-policy", "No policy defines an independent unit."),
        Boundary::ModelUnresolved { policy } => d(
            "model-unresolved",
            "The policy leaves the unit boundaries unresolved.",
        )
        .detail(plan.policy(policy).id),
        Boundary::WithinUnit { unit } => {
            d("within-unit", "This entry lies within a unit.").at(scan, unit)
        }
        Boundary::NotAMember { collection } => d(
            "not-a-member",
            "The entry does not match the collection's member model.",
        )
        .at(scan, collection),
        Boundary::UnrecognizedMember { collection } => d(
            "unrecognized-member",
            "The entry does not have a recognized member name.",
        )
        .at(scan, collection),
        Boundary::MembershipUnestablished { collection } => d(
            "membership-unestablished",
            "The collection's membership could not be established.",
        )
        .at(scan, collection),
        Boundary::ConflictingModels => d(
            "conflicting-models",
            "Applicable policies define conflicting units.",
        ),
        Boundary::CrossTree { anchor } => d(
            "cross-tree-enclosure",
            "A unit from another scan tree encloses the entry.",
        )
        .at(scan, anchor),
        Boundary::ConflictingRepresentation { other } => d(
            "conflicting-representation",
            "Another materialized tree competes for this location.",
        )
        .at(scan, other),
        Boundary::InconsistentAttachment { tree } => d(
            "inconsistent-attachment",
            "The scan's tree relationships are inconsistent.",
        )
        .at(scan, tree),
        Boundary::IrregularCompanion { entry } => d(
            "irregular-companion",
            "A companion is expected to be a regular file.",
        )
        .at(scan, entry),
        Boundary::Incomplete => d("incomplete", "The unit was incompletely observed."),
    }
}

fn reason(plan: &Plan<'_>, r: Reason) -> Diagnostic {
    let d = Diagnostic::new;
    let scan = plan.scan();
    match r {
        Reason::Unclassified => d("unclassified", "The entry has no classification."),
        Reason::NoMetadata => d("no-metadata", "Entry metadata could not be read."),
        Reason::NotExamined { state } => {
            d("not-examined", "The entry was not examined.").detail(state.as_str())
        }
        Reason::NoPolicy { rule } => {
            d("no-policy", "The classification has no cleanup policy.").detail(rule.rule().id)
        }
        Reason::Ambiguous { rule } => {
            d("ambiguous", "Classification evidence is ambiguous.").detail(rule.rule().id)
        }
        Reason::Inferred { rule } => {
            d("inferred", "Classification evidence is inferred.").detail(rule.rule().id)
        }
        Reason::Inherited { rule, from } => d("inherited", "Evidence comes from an ancestor.")
            .detail(rule.rule().id)
            .at(scan, from),
        Reason::Contextual { rule, .. } => {
            d("contextual", "Evidence comes from outside the scan.").detail(rule.rule().id)
        }
        Reason::WeakEvidence { policy } => d(
            "weak-evidence",
            "Policy evidence does not establish the relevant claim.",
        )
        .detail(plan.policy(policy).id),
        Reason::UnknownVersion { policy } => d(
            "unknown-version",
            "The tool release has not been established.",
        )
        .detail(plan.policy(policy).id),
        Reason::VersionUnqualified { policy } => d(
            "version-unqualified",
            "Evidence does not apply to this release.",
        )
        .detail(plan.policy(policy).id),
        Reason::Conflict { first, .. } => {
            d("policy-conflict", "Applicable policies conflict.").detail(plan.policy(first).id)
        }
        Reason::Covered { rule, .. } => {
            d("covered", "An enclosing policy covers this label.").detail(rule.rule().id)
        }
        Reason::Incomplete => d("incomplete", "The subtree was incompletely observed."),
        Reason::Descendants {
            strictest,
            count,
            example,
        } => d(
            "descendants",
            "Descendant evidence restricts the assessment.",
        )
        .detail(strictest.as_str())
        .counted(count)
        .at(scan, example),
        Reason::SymbolicLink => d(
            "symbolic-link",
            "The assessment describes the symbolic link itself.",
        ),
        Reason::MountPoint => d("mount-point", "The entry is at a filesystem boundary."),
        Reason::SharedAllocations => d(
            "shared-allocations",
            "Scan accounting observed shared allocations.",
        ),
        Reason::EnclosingUnit { unit } => {
            d("enclosing-unit", "Another cleanup unit encloses the entry.").at(scan, unit)
        }
        Reason::NestedTree { tree } => d(
            "nested-tree",
            "An independently scanned tree lies inside this location.",
        )
        .at(scan, tree),
        Reason::CompanionOf { unit } => {
            d("companion-of", "The entry is another unit's companion.").at(scan, unit)
        }
        Reason::DuplicateObservation { tree } => d(
            "duplicate-observation",
            "Competing materializations describe this location.",
        )
        .at(scan, tree),
        Reason::NoReleaseCorrespondence { policy } => d(
            "no-release-correspondence",
            "A source revision has no established release correspondence.",
        )
        .detail(plan.policy(policy).id),
        Reason::MembershipUnqualified { policy } => d(
            "membership-unqualified",
            "Policy evidence cannot establish collection membership.",
        )
        .detail(plan.policy(policy).id),
        Reason::InconsistentAttachment { tree } => {
            boundary(plan, Boundary::InconsistentAttachment { tree })
        }
        Reason::FilesystemBoundary { count } => d(
            "filesystem-boundary",
            "Known or unresolved filesystem boundaries lie within the unit.",
        )
        .counted(count),
    }
}

pub fn write_plan_text<W: Write>(r: &PlanReport, mut w: W, o: &TextOptions) -> io::Result<()> {
    writeln!(w, "Cleanup candidates — read-only assessment")?;
    writeln!(
        w,
        "\nScan scope ({})",
        if r.scan.complete {
            "complete"
        } else {
            "incomplete"
        }
    )?;
    for root in &r.roots {
        let requested = root.requested.text(o);
        match &root.resolved {
            Some(resolved) if resolved.raw != root.requested.raw => {
                writeln!(w, "  {requested} → {} [{}]", resolved.text(o), root.status)?;
            }
            _ => writeln!(w, "  {requested} [{}]", root.status)?,
        }
    }
    if r.issues.total > 0 || r.scan_totals.skipped > 0 {
        writeln!(
            w,
            "  {} scan issues, {} skipped entries",
            r.issues.total, r.scan_totals.skipped
        )?;
        for issue in &r.issues.items {
            writeln!(
                w,
                "  {} [{}] {}",
                super::safe(&issue.raw_path),
                issue.class,
                issue.message
            )?;
        }
    }
    writeln!(
        w,
        "\nPotential candidates: {}   Blocked: {}   Unsupported: {}   Excluded: {}",
        r.counts.potential, r.counts.blocked, r.counts.unsupported, r.counts.excluded
    )?;
    if r.counts.potential == 0 {
        writeln!(
            w,
            "No potential cleanup units were established in this scan."
        )?;
    }
    for c in &r.candidates {
        writeln!(w, "\n#{} [{}] {}", c.id, c.status, c.path.text(o))?;
        for evidence in c.classification.iter().filter(|e| e.direct) {
            writeln!(
                w,
                "  {} ({}, {}, {})",
                evidence.label, evidence.rule, evidence.confidence, evidence.source
            )?;
        }
        writeln!(
            w,
            "  {} / {} / {}",
            c.disposition, c.capability, c.unit.kind
        )?;
        if let Some(boundary) = &c.unit.boundary {
            write_diagnostic(&mut w, boundary, o)?;
        }
        writeln!(
            w,
            "  Measured{}: {} logical, {} allocated, {} scan-unique",
            if c.measured.lower_bound {
                " lower bound"
            } else {
                ""
            },
            super::format_bytes(c.measured.logical_bytes),
            super::format_bytes(c.measured.allocated_bytes),
            super::format_bytes(c.measured.scan_unique_bytes)
        )?;
        if let Some(savings) = &c.savings {
            write_savings(&mut w, "  Potential file allocation release", savings)?;
        }
        if !c.effects.is_empty() {
            writeln!(w, "  Effects: {}", c.effects.join(", "))?;
        }
        if !c.impacts.is_empty() {
            writeln!(w, "  Impacts: {}", c.impacts.join(", "))?;
        }
        for policy in &c.policies {
            writeln!(w, "  {} — {}", policy.id, policy.explanation)?;
        }
        for diagnostic in c.diagnostics.iter().chain(&c.assessment_reasons) {
            write_diagnostic(&mut w, diagnostic, o)?;
        }
        for observation in &c.competing_observations {
            writeln!(
                w,
                "  Competing view {} [{}], {} allocated in this observation",
                observation.path.text(o),
                observation.disposition,
                super::format_bytes(observation.measured.allocated_bytes)
            )?;
        }
        for q in &c.qualification {
            writeln!(w, "  Requirement: {} [{}]", q.requirement, q.state)?;
        }
    }
    let omitted = r.presentation.omitted_by_min_size + r.presentation.omitted_by_top;
    if omitted > 0 {
        writeln!(w, "\n{omitted} rows omitted by presentation filters.")?;
    }
    if r.all_potential.units > 0 {
        write_savings(&mut w, "\nAll potential units", &r.all_potential.savings)?;
        writeln!(
            w,
            "Outstanding requirements: {}",
            r.outstanding_requirements.join(", ")
        )?;
    }
    writeln!(w, "Selected for review: {}", r.selection.units)?;
    if r.selection.units > 0 {
        write_savings(&mut w, "Selected units", &r.selection.savings)?;
    }
    writeln!(
        w,
        "\n{}\nNo files have been modified.",
        r.estimate_limitation
    )
}

fn write_diagnostic(w: &mut impl Write, d: &Diagnostic, o: &TextOptions) -> io::Result<()> {
    write!(w, "  {}", d.message)?;
    if let Some(detail) = d.detail {
        write!(w, " [{detail}]")?;
    }
    if let Some(path) = &d.witness {
        write!(w, " {}", path.text(o))?;
    }
    writeln!(w)
}

fn write_savings(w: &mut impl Write, label: &str, s: &Savings) -> io::Result<()> {
    if let Some(bound) = s.observed_file_allocation_upper_bound_bytes {
        writeln!(
            w,
            "{label}: up to {} in observed file allocations",
            super::format_bytes(bound)
        )?;
    } else {
        writeln!(
            w,
            "{label}: bound unknown ({} eligible in observed allocations)",
            super::format_bytes(s.eligible_observed_bytes)
        )?;
    }
    if s.observed_surviving_allocations
        + s.inferred_unobserved_allocations
        + s.indeterminate_allocations
        + s.indeterminate_entries
        > 0
    {
        writeln!(
            w,
            "  Surviving links: {} allocations. Inferred unobserved links: {} allocations. Indeterminate: {} allocations and {} entries.",
            s.observed_surviving_allocations,
            s.inferred_unobserved_allocations,
            s.indeterminate_allocations,
            s.indeterminate_entries
        )?;
    }
    Ok(())
}
