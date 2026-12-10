//! `sweep artifacts`: the classification report. A view model built from an
//! immutable scan result, its [`Classification`] and [`Summary`]; it reads
//! only those and performs no I/O.
//!
//! Vocabulary note: every figure is a measurement. There is no field that
//! says what may be deleted (docs/classification.md, *Safety contract*).

use super::units::{format_bytes, format_ucount, go_duration, round_ns, safe};
use super::{
    Meta, Presentation, ScanSection, SortKey, TextOptions, ToolInfo, Totals, b64, is_false,
    is_zero, issues_of, json_string, presentation, scan_section, system_ns, tool, totals_of, units,
};
use crate::classify::{
    Acc, Classification, ComputeError, Confidence, Evidence, Group, GroupBy, Selector, Summary,
    Via, unclassified_locations,
};
use crate::storage::{NodeId, ScanResult};
use serde::Serialize;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;

/// What to show; never what to scan.
#[derive(Debug, Clone)]
pub struct ArtifactOptions {
    /// Rows listed (0 = unlimited).
    pub top: usize,
    /// Hides artifacts (and unclassified locations) whose allocated size is
    /// smaller, except those whose size is uncertain.
    pub min_size: u64,
    pub sort: SortKey,
    pub group_by: GroupBy,
    pub selector: Selector,
    /// List where unclassified storage sits instead of the artifacts.
    pub unclassified: bool,
}

/// Echo of the classification parameters.
#[derive(Debug, Serialize)]
pub struct ClassificationSection {
    /// Version of the rule set's semantics.
    pub ruleset_version: u32,
    pub rules: usize,
    pub group_by: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ecosystems: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<&'static str>,
    #[serde(skip_serializing_if = "is_false")]
    pub unclassified_only: bool,
    /// Wall-clock time of classification and grouping (milliseconds).
    pub classify_ms: u64,
}

/// Exclusive figures of a set of entries.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct Figures {
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub unique_bytes: u64,
    pub entries: u64,
    /// Unreadable or not-scanned entries: the byte figures are minimums.
    #[serde(skip_serializing_if = "is_zero")]
    pub incomplete: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub skipped: u64,
    pub lower_bound: bool,
}

fn figures(a: &Acc) -> Figures {
    Figures {
        allocated_bytes: a.allocated,
        logical_bytes: a.logical,
        unique_bytes: a.unique,
        entries: a.entries,
        incomplete: a.incomplete,
        skipped: a.skipped,
        lower_bound: a.lower_bound(),
    }
}

/// One group of the chosen partition.
#[derive(Debug, Serialize)]
pub struct GroupRow {
    pub key: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ecosystem: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<&'static str>,
    /// Exclusive: entries attributed to this group by their primary label.
    #[serde(flatten)]
    pub exclusive: Figures,
    /// Subtree size of the group's artifact roots in this report, each
    /// nested root counted once; overlaps other groups, never summed.
    pub inclusive_allocated_bytes: u64,
    /// Artifact roots of this group in this report (by their own label).
    pub artifacts: u64,
    /// Labelled entries the exclusive figures come from (structural ones
    /// included; for confidence groups, every provider of entries at that
    /// effective confidence).
    pub contributors: u64,
}

fn group_row(g: &Group) -> GroupRow {
    GroupRow {
        key: g.key.clone(),
        label: g.label.clone(),
        ecosystem: g.ecosystem.map(|e| e.as_str()),
        kind: g.kind.map(|k| k.as_str()),
        confidence: g.confidence.map(|c| c.as_str()),
        exclusive: figures(&g.exclusive),
        inclusive_allocated_bytes: g.inclusive_allocated,
        artifacts: g.artifacts,
        contributors: g.contributors,
    }
}

/// How the groups relate to the scan.
#[derive(Debug, Serialize)]
pub struct Accounting {
    /// `exclusive`: each entry's own bytes are counted in exactly one group.
    pub attribution: &'static str,
    /// The groups plus `unclassified` add up to the scan totals (always
    /// true without an ecosystem or kind filter; the figures are then a
    /// part of the partition).
    pub reconciles: bool,
    pub partition_complete: bool,
    pub scan_allocated_bytes: u64,
    pub attributed_allocated_bytes: u64,
    /// Present without a filter: storage no label describes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unclassified: Option<Figures>,
    pub groups: Vec<GroupRow>,
}

/// A label other than the row's own on the same entry.
#[derive(Debug, Serialize)]
pub struct AlsoItem {
    pub rule: &'static str,
    pub label: &'static str,
    pub ecosystem: &'static str,
    pub kind: &'static str,
    pub confidence: &'static str,
    pub layer: &'static str,
    pub via: &'static str,
    /// `observed`, `anchor-outside-scan` or `location-outside-scan`.
    pub provenance: &'static str,
    /// The entry whose rule produced it, when inherited.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub from: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub from_b64: String,
}

/// One recognized artifact: the entry a rule matched directly.
#[derive(Debug, Serialize)]
pub struct ArtifactRow {
    pub path: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path_b64: String,
    pub rule: &'static str,
    pub label: &'static str,
    pub ecosystem: &'static str,
    pub kind: &'static str,
    pub confidence: &'static str,
    /// Evidence: which kind of evidence matched, and its source key
    /// (docs/classification.md, *Source and evidence inventory*).
    pub basis: &'static str,
    pub source: &'static str,
    pub scope: &'static str,
    pub layer: &'static str,
    /// `observed`; `anchor-outside-scan` when the registered anchor of the
    /// location was not in the scan; `location-outside-scan` when the scan
    /// is rooted inside the location (docs/classification.md, *Registered
    /// locations and narrow scans*).
    pub provenance: &'static str,
    /// Subtree figures (they include nested entries of other groups).
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub unique_bytes: u64,
    /// Bytes attributed to this label's group (entries below it that carry
    /// a nearer label belong to that label).
    pub exclusive_allocated_bytes: u64,
    /// `exclusive_allocated_bytes` split by the effective confidence of the
    /// entries: the root at its own confidence, the entries inheriting its
    /// label at most `inferred`. What this root contributes to each
    /// confidence group.
    pub attributed_by_confidence: ByConfidence,
    pub entries: u64,
    pub complete: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<AlsoItem>,
    #[serde(skip)]
    pub raw_path: Vec<u8>,
}

/// Allocated bytes per effective confidence (zeros omitted).
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct ByConfidence {
    #[serde(skip_serializing_if = "is_zero")]
    pub recognized: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub inferred: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub ambiguous: u64,
}

/// A directory where unclassified storage sits.
#[derive(Debug, Serialize)]
pub struct UnclassifiedRow {
    pub path: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path_b64: String,
    pub unclassified_allocated_bytes: u64,
    pub allocated_bytes: u64,
    pub complete: bool,
    #[serde(skip)]
    pub raw_path: Vec<u8>,
}

#[derive(Debug, Serialize)]
pub struct ArtifactsMatched {
    pub count: usize,
    pub omitted: usize,
}

/// The document produced by `sweep artifacts`.
#[derive(Debug, Serialize)]
pub struct ArtifactsReport {
    pub schema_version: u32,
    pub kind: &'static str,
    pub tool: ToolInfo,
    pub generated_at: String,
    pub scan: ScanSection,
    pub presentation: Presentation,
    pub classification: ClassificationSection,
    pub totals: Totals,
    pub accounting: Accounting,
    pub matched: ArtifactsMatched,
    pub artifacts: Vec<ArtifactRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unclassified_locations: Vec<UnclassifiedRow>,
    pub issues: super::Issues,
}

fn via_name(v: Via) -> &'static str {
    match v {
        Via::Direct => "direct",
        Via::Inherited { .. } => "inherited",
    }
}

fn also_item(res: &ScanResult, e: &Evidence) -> AlsoItem {
    let r = e.rule();
    let mut from = Vec::new();
    if let Via::Inherited { from: f, .. } = e.via {
        res.node(f).path_bytes(&mut from);
    }
    AlsoItem {
        rule: r.id,
        label: r.label,
        ecosystem: r.ecosystem.as_str(),
        kind: r.kind.as_str(),
        confidence: e.confidence.as_str(),
        layer: r.layer().as_str(),
        via: via_name(e.via),
        provenance: e.provenance.as_str(),
        from: json_string(&from),
        from_b64: b64(&from),
    }
}

/// Builds the artifacts report. `elapsed_ms` is the time spent classifying.
/// The classification and the summary must both belong to `res`
/// ([`ComputeError::Mismatch`] otherwise).
pub fn build_artifacts(
    res: &ScanResult,
    cls: &Classification,
    sum: &Summary,
    o: &ArtifactOptions,
    m: &Meta,
    elapsed_ms: u64,
) -> Result<ArtifactsReport, ComputeError> {
    let bound = cls.bind(res)?;
    if !sum.belongs_to(res) {
        return Err(ComputeError::Mismatch);
    }
    let filtered = !o.selector.is_empty();
    let groups: Vec<GroupRow> = sum
        .groups_where(o.group_by, &o.selector)
        .iter()
        .map(group_row)
        .collect();
    let attributed = sum.attributed();
    let reconciles = attributed.allocated == res.totals().allocated
        && attributed.logical == res.totals().logical
        && attributed.unique == res.totals().unique;

    // Artifact rows.
    let mut roots: Vec<_> = sum
        .artifacts()
        .iter()
        .filter(|r| {
            o.selector.participates(r)
                && (r.inclusive.allocated >= o.min_size || !r.inclusive.complete())
        })
        .collect();
    let key = |r: &&crate::classify::ArtifactRoot| match o.sort {
        SortKey::Allocated => (r.inclusive.allocated, r.inclusive.logical),
        SortKey::Logical => (r.inclusive.logical, r.inclusive.allocated),
    };
    let mut paths: std::collections::HashMap<u32, Vec<u8>> = std::collections::HashMap::new();
    let mut path_of = |n: NodeId| -> Vec<u8> {
        paths
            .entry(n.0)
            .or_insert_with(|| {
                let mut b = Vec::new();
                res.node(n).path_bytes(&mut b);
                b
            })
            .clone()
    };
    roots.sort_by(|a, b| {
        key(b)
            .cmp(&key(a))
            .then_with(|| path_of(a.node).cmp(&path_of(b.node)))
            .then_with(|| a.rule.cmp(&b.rule))
    });
    let matched = roots.len();
    if o.top > 0 && roots.len() > o.top && !o.unclassified {
        roots.truncate(o.top);
    }
    let artifacts: Vec<ArtifactRow> = if o.unclassified {
        Vec::new()
    } else {
        roots
            .iter()
            .map(|r| {
                let rule = r.rule.rule();
                let path = path_of(r.node);
                let eff = bound.effective(r.node);
                let also = eff
                    .primary
                    .iter()
                    .chain(eff.also.iter())
                    .filter(|e| !(e.rule == r.rule && e.is_direct()))
                    .map(|e| also_item(res, e))
                    .collect();
                ArtifactRow {
                    path: json_string(&path),
                    path_b64: b64(&path),
                    rule: rule.id,
                    label: rule.label,
                    ecosystem: rule.ecosystem.as_str(),
                    kind: rule.kind.as_str(),
                    confidence: r.confidence.as_str(),
                    basis: rule.basis().as_str(),
                    source: rule.source,
                    scope: rule.scope.as_str(),
                    layer: r.layer.as_str(),
                    provenance: r.provenance.as_str(),
                    allocated_bytes: r.inclusive.allocated,
                    logical_bytes: r.inclusive.logical,
                    unique_bytes: r.inclusive.unique,
                    exclusive_allocated_bytes: r.exclusive.allocated,
                    attributed_by_confidence: ByConfidence {
                        recognized: r.by_confidence[Confidence::Recognized as usize].allocated,
                        inferred: r.by_confidence[Confidence::Inferred as usize].allocated,
                        ambiguous: r.by_confidence[Confidence::Ambiguous as usize].allocated,
                    },
                    entries: r.exclusive.entries,
                    complete: r.inclusive.complete(),
                    also,
                    raw_path: path,
                }
            })
            .collect()
    };

    // Unclassified discovery.
    let mut unclassified_rows = Vec::new();
    let mut unclassified_matched = 0;
    if o.unclassified
        && let Ok(rows) = unclassified_locations(res, cls, o.min_size, &|| false)
    {
        unclassified_matched = rows.len();
        for r in rows
            .iter()
            .take(if o.top == 0 { usize::MAX } else { o.top })
        {
            let mut p = Vec::new();
            res.node(r.node).path_bytes(&mut p);
            unclassified_rows.push(UnclassifiedRow {
                path: json_string(&p),
                path_b64: b64(&p),
                unclassified_allocated_bytes: r.unclassified_allocated,
                allocated_bytes: r.inclusive.allocated,
                complete: r.inclusive.complete(),
                raw_path: p,
            });
        }
    }
    let shown = if o.unclassified {
        unclassified_rows.len()
    } else {
        artifacts.len()
    };
    let total_matched = if o.unclassified {
        unclassified_matched
    } else {
        matched
    };

    Ok(ArtifactsReport {
        schema_version: super::SCHEMA_VERSION,
        kind: "artifacts",
        tool: tool(m),
        generated_at: units::rfc3339_utc(system_ns(m.now)),
        scan: scan_section(res, m),
        presentation: presentation(&super::Options {
            depth: 0,
            top: o.top,
            min_size: o.min_size,
            sort: o.sort,
        }),
        classification: ClassificationSection {
            ruleset_version: crate::classify::rules::RULESET_VERSION,
            rules: crate::classify::rules::all().len(),
            group_by: o.group_by.as_str(),
            ecosystems: o.selector.ecosystems.iter().map(|e| e.as_str()).collect(),
            kinds: o.selector.kinds.iter().map(|k| k.as_str()).collect(),
            unclassified_only: o.unclassified,
            classify_ms: elapsed_ms,
        },
        totals: totals_of(res.totals(), m.complete(res)),
        accounting: Accounting {
            attribution: "exclusive",
            reconciles: reconciles && !filtered,
            partition_complete: !filtered,
            scan_allocated_bytes: res.totals().allocated,
            attributed_allocated_bytes: if filtered {
                groups.iter().map(|g| g.exclusive.allocated_bytes).sum()
            } else {
                attributed.allocated
            },
            unclassified: (!filtered).then(|| figures(sum.unclassified())),
            groups,
        },
        matched: ArtifactsMatched {
            count: total_matched,
            omitted: total_matched.saturating_sub(shown),
        },
        artifacts,
        unclassified_locations: unclassified_rows,
        issues: issues_of(res, m),
    })
}

// ---------------------------------------------------------------- text

fn size_cell(n: u64, lower_bound: bool) -> String {
    let s = format_bytes(n);
    if lower_bound { format!("≥ {s}") } else { s }
}

fn display(home: Option<&[u8]>, s: &[u8]) -> String {
    super::text::display_path(home, s)
}

fn confidence_tag(c: &str) -> &str {
    match c {
        "recognized" => "recognized",
        "inferred" => "inferred",
        _ => "ambiguous",
    }
}

/// Renders the artifacts report for people.
pub fn write_artifacts_text<W: Write>(
    r: &ArtifactsReport,
    mut w: W,
    o: &TextOptions,
) -> io::Result<()> {
    let home = o.home.as_deref().map(|h| h.as_os_str().as_bytes());
    let tot = &r.totals;
    let dur = round_ns(r.scan.duration_ms.saturating_mul(1_000_000), 10_000_000);
    let status = if r.scan.interrupted {
        "INTERRUPTED - partial results"
    } else if !r.scan.complete {
        "INCOMPLETE - some locations could not be read"
    } else {
        "complete"
    };
    writeln!(
        w,
        "Scanned {} entries in {} ({}); classified with {} rules\n",
        format_ucount(tot.files + tot.dirs + tot.symlinks + tot.others),
        go_duration(dur),
        status,
        r.classification.rules
    )?;
    let acc = &r.accounting;
    let by = r.classification.group_by;
    let filtered = !acc.partition_complete;
    if !r.classification.unclassified_only {
        writeln!(
            w,
            "Storage by {by} (each entry's own bytes are counted in exactly one group)"
        )?;
        writeln!(
            w,
            "{:>11} {:>11} {:>9}  GROUP",
            "ALLOCATED", "LOGICAL", "ARTIFACTS"
        )?;
        for g in &acc.groups {
            let lb = g.exclusive.lower_bound;
            writeln!(
                w,
                "{:>11} {:>11} {:>9}  {}",
                size_cell(g.exclusive.allocated_bytes, lb),
                size_cell(g.exclusive.logical_bytes, lb),
                format_ucount(g.artifacts),
                safe(g.label.as_bytes())
            )?;
        }
    }
    if let Some(u) = &acc.unclassified {
        writeln!(
            w,
            "{:>11} {:>11} {:>9}  unclassified (no label describes it)",
            size_cell(u.allocated_bytes, u.lower_bound),
            size_cell(u.logical_bytes, u.lower_bound),
            ""
        )?;
    }
    if !filtered {
        writeln!(
            w,
            "{:>11} {:>11} {:>9}  TOTAL{}",
            size_cell(tot.allocated_bytes, tot.lower_bound),
            size_cell(tot.logical_bytes, tot.lower_bound),
            "",
            if acc.reconciles {
                " (equals the scan total)"
            } else {
                ""
            }
        )?;
    } else {
        writeln!(
            w,
            "\nFiltered: figures cover only the selected ecosystems and kinds."
        )?;
    }
    if tot.lower_bound {
        writeln!(
            w,
            "\n≥ marks figures that are minimums: some entries could not be read."
        )?;
    }

    if r.classification.unclassified_only {
        writeln!(
            w,
            "\nWhere unclassified storage sits ({} of {} shown)",
            r.unclassified_locations.len(),
            r.matched.count
        )?;
        writeln!(w, "{:>11} {:>11}  LOCATION", "UNCLASSIFIED", "ALLOCATED")?;
        for u in &r.unclassified_locations {
            writeln!(
                w,
                "{:>11} {:>11}  {}",
                size_cell(u.unclassified_allocated_bytes, !u.complete),
                size_cell(u.allocated_bytes, !u.complete),
                display(home, &u.raw_path)
            )?;
        }
    } else {
        writeln!(
            w,
            "\nArtifacts ({} of {} shown; subtree sizes, which can include nested artifacts)",
            r.artifacts.len(),
            r.matched.count
        )?;
        if r.artifacts.is_empty() {
            writeln!(w, "  none recognized with these filters")?;
        } else {
            writeln!(
                w,
                "{:>11}  {:<11} {:<16} PATH",
                "ALLOCATED", "CONFIDENCE", "ECOSYSTEM/KIND"
            )?;
        }
        for a in &r.artifacts {
            writeln!(
                w,
                "{:>11}  {:<11} {:<16} {}",
                size_cell(a.allocated_bytes, !a.complete),
                confidence_tag(a.confidence),
                format!("{}/{}", a.ecosystem, a.kind),
                display(home, &a.raw_path)
            )?;
            let mut ev = format!(
                "{:>11}  {} - {} evidence, rule {}, source {}",
                "", a.label, a.basis, a.rule, a.source
            );
            // A label that rests on a location outside the scan says so:
            // the figure above is what this scan observed, not the whole
            // enclosing artifact.
            match a.provenance {
                "anchor-outside-scan" => ev.push_str("; anchor outside the scan"),
                "location-outside-scan" => ev.push_str("; context only: location outside the scan"),
                _ => {}
            }
            for x in &a.also {
                let rel = if x.via == "direct" {
                    if x.confidence == "ambiguous" {
                        "conflicts with"
                    } else {
                        "also"
                    }
                } else {
                    "inside"
                };
                ev.push_str(&format!("; {rel} {} ({})", x.rule, x.confidence));
            }
            writeln!(w, "{}", safe(ev.as_bytes()))?;
        }
    }
    if r.matched.omitted > 0 {
        writeln!(
            w,
            "\n{} more not shown (use --top 0 for all).",
            r.matched.omitted
        )?;
    }
    writeln!(
        w,
        "\nLabels describe what a location is, with the evidence shown; they say nothing about whether it may be deleted."
    )?;
    Ok(())
}
