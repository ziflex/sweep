//! Turns a [`ScanResult`] into presentable reports: a view model plus text
//! and JSON renderers. Performs no I/O of its own beyond writing to the
//! given writer.
//!
//! The JSON documents keep the Go prototype's schema version 1, field names
//! and field order (docs/json-output.md); additions are optional fields or new enum values.

pub mod age;
mod age_tree;
mod artifacts;
mod json;
pub(crate) mod plan;
mod text;
mod tree_time;
pub mod units;

pub use age::{AgeFilter, AgeSource};
pub use json::write_json;
pub use plan::{PlanOptions, PlanReport, build_plan, write_plan_text};
pub use tree_time::{TreeStatus, TreeTime, TreeTimes};
pub use units::{format_bytes, format_count, format_size, format_ucount, parse_size, safe};

use crate::platform::Volume;
use crate::storage::{Issue, NodeId, ScanResult, Stats};
use crate::targets::{Presence, Target};
use serde::Serialize;
use std::collections::BTreeMap;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;

/// Version of the JSON output schema. Changes only on incompatible changes;
/// additive fields and enum values keep the version.
pub const SCHEMA_VERSION: u32 = 1;

/// The issue list embedded in reports is capped; totals stay exact.
pub const MAX_ISSUES: usize = 200;

/// Primary ordering of entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SortKey {
    #[default]
    Allocated,
    Logical,
    #[serde(rename = "tree-modified")]
    TreeModified,
}

impl SortKey {
    /// The files and artifacts builders support size order only.
    fn size_order(self) -> Self {
        match self {
            Self::TreeModified => Self::Allocated,
            size => size,
        }
    }
}

impl std::str::FromStr for SortKey {
    type Err = String;
    fn from_str(s: &str) -> Result<SortKey, String> {
        match s {
            "allocated" | "" => Ok(SortKey::Allocated),
            "logical" => Ok(SortKey::Logical),
            "tree-modified" => Ok(SortKey::TreeModified),
            _ => Err(format!(
                "invalid --sort {} (use allocated, logical or tree-modified)",
                units::quote(s.as_bytes())
            )),
        }
    }
}

/// Presentation options. They never influence what is scanned.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// Directory levels shown beneath each root.
    pub depth: usize,
    /// Entries listed per directory (0 = unlimited).
    pub top: usize,
    /// Minimum allocated size. The scan tree keeps incomplete entries
    /// visible, while the files report ranks only measured regular files.
    pub min_size: u64,
    pub age: AgeFilter,
    pub sort: SortKey,
}

impl Options {
    fn needs_tree_times(self) -> bool {
        self.age.source() == AgeSource::Tree || self.sort == SortKey::TreeModified
    }
}

/// How the scan was configured (echoed in JSON).
#[derive(Debug, Clone, Default)]
pub struct ScanParams {
    pub cross_devices: bool,
    pub exclude: Vec<String>,
    pub workers: usize,
}

/// Registry data attached to a requested root.
#[derive(Debug, Clone, Default)]
pub struct RootLabel {
    pub id: String,
    pub name: String,
    pub category: String,
    pub notes: String,
}

/// Everything a builder needs besides the scan result.
#[derive(Debug, Clone)]
pub struct Meta {
    pub version: String,
    pub now: SystemTime,
    pub params: ScanParams,
    /// Parallel to `ScanResult::roots`; may be empty.
    pub labels: Vec<RootLabel>,
    pub not_present: Vec<String>,
    /// The roots are the default targets: a `missing` root is reported in
    /// `targets_not_present` (by label id) instead of as a root or issue,
    /// and does not make the scan incomplete.
    pub default_targets: bool,
}

impl Meta {
    /// Whether root `r` is reported as a root (see [`Meta::default_targets`]).
    fn shows(&self, r: &crate::storage::RootRecord) -> bool {
        !(self.default_targets && r.status == crate::storage::RootStatus::Missing)
    }

    fn complete(&self, res: &ScanResult) -> bool {
        res.complete_with(self.default_targets)
    }
}

impl Meta {
    pub fn new(version: impl Into<String>, now: SystemTime) -> Meta {
        Meta {
            version: version.into(),
            now,
            params: ScanParams::default(),
            labels: Vec::new(),
            not_present: Vec::new(),
            default_targets: false,
        }
    }
}

// ---------------------------------------------------------------- JSON model

fn is_false(b: &bool) -> bool {
    !*b
}
fn is_zero(n: &u64) -> bool {
    *n == 0
}
fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}
fn is_zero_usize(n: &usize) -> bool {
    *n == 0
}

#[derive(Debug, Serialize)]
pub struct ToolInfo {
    pub name: &'static str,
    pub version: String,
}

/// Echo of the scan run (`scan` object).
#[derive(Debug, Serialize)]
pub struct ScanSection {
    pub started_at: String,
    pub duration_ms: u64,
    pub complete: bool,
    pub interrupted: bool,
    pub entries: u64,
    pub cross_devices: bool,
    /// Always `false`: symbolic links are never followed (kept for schema
    /// compatibility with the Go prototype).
    pub follow_symlinks: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    pub workers: usize,
}

#[derive(Debug, Serialize)]
pub struct Presentation {
    pub depth: usize,
    pub top: usize,
    pub min_size_bytes: u64,
    pub sort: SortKey,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub older_than: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newer_than: Option<String>,
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub unknown_mtime: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub age_source: Option<AgeSource>,
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub unknown_tree_mtime: usize,
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub partial_tree_mtime: usize,
}

/// Aggregates of distinct roots; overlapping roots are counted once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Totals {
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub unique_bytes: u64,
    pub files: u64,
    pub dirs: u64,
    pub symlinks: u64,
    pub others: u64,
    pub unreadable: u64,
    pub not_scanned: u64,
    pub skipped: u64,
    pub warnings: u64,
    pub errors: u64,
    /// True when the scan was incomplete: byte counts are then minimums.
    pub lower_bound: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct IssueItem {
    pub path: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path_b64: String,
    pub op: &'static str,
    pub class: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "is_false")]
    pub warning: bool,
    /// Raw path bytes for text rendering.
    #[serde(skip)]
    pub raw_path: Vec<u8>,
}

#[derive(Debug, Default, Serialize)]
pub struct Issues {
    pub total: usize,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub by_class: BTreeMap<&'static str, usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<IssueItem>,
    #[serde(skip_serializing_if = "is_false")]
    pub truncated: bool,
}

/// One filesystem entry in the reported tree.
#[derive(Debug, Serialize)]
pub struct Entry<'a> {
    pub name: String,
    pub path: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path_b64: String,
    pub kind: &'static str,
    pub state: &'static str,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub unique_bytes: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub files: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub dirs: u64,
    pub complete: bool,
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub nlink: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tree_modified: Option<TreeTime<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accessed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(skip_serializing_if = "Children::is_empty")]
    pub children: Children<'a>,
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub children_omitted: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub omitted_allocated_bytes: u64,
    /// A retained root or ancestor outside the requested age range.
    #[serde(skip_serializing_if = "is_false")]
    pub age_context: bool,
    /// Raw name bytes for text rendering.
    #[serde(skip)]
    pub raw_name: Vec<u8>,
}

/// The listed children of a directory in display order. Each entry is built
/// from the scan result when it is visited: a prebuilt tree takes several
/// times the memory of the result it copies.
pub struct Children<'a> {
    ctx: Ctx<'a>,
    /// Directory levels shown beneath these children.
    depth: usize,
    shown: Vec<NodeId>,
}

impl<'a> Children<'a> {
    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    /// Builds each entry on demand. For a directory within the depth limit,
    /// this includes filtering and sorting its children. Each pass repeats
    /// that work so the report never needs to cache the expanded tree.
    pub fn iter(&self) -> impl Iterator<Item = Entry<'a>> {
        self.shown
            .iter()
            .map(|&id| self.ctx.entry(id, self.depth, false))
    }
}

impl std::fmt::Debug for Children<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Children")
            .field("len", &self.len())
            .field("depth", &self.depth)
            .finish()
    }
}

impl Serialize for Children<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(self.iter())
    }
}

/// One requested scan root, optionally labelled with registry data.
#[derive(Debug, Serialize)]
pub struct Root<'a> {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub category: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    pub requested: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path_b64: String,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<IssueItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<Entry<'a>>,
    /// Raw bytes of the resolved path, or of the request if unresolved.
    #[serde(skip)]
    pub raw_label: Vec<u8>,
}

/// The document produced by `sweep scan`.
#[derive(Debug, Serialize)]
pub struct ScanReport<'a> {
    pub schema_version: u32,
    pub kind: &'static str,
    pub tool: ToolInfo,
    pub generated_at: String,
    pub scan: ScanSection,
    pub presentation: Presentation,
    pub totals: Totals,
    pub roots: Vec<Root<'a>>,
    pub issues: Issues,
    /// Default targets that do not exist on this machine.
    #[serde(rename = "targets_not_present", skip_serializing_if = "Vec::is_empty")]
    pub not_present: Vec<String>,
}

/// One row of `sweep files`.
#[derive(Debug, Serialize)]
pub struct File {
    pub path: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path_b64: String,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub nlink: u32,
    /// Second and later paths of a hard-linked file: their bytes are
    /// attributed to another path.
    #[serde(skip_serializing_if = "is_false")]
    pub duplicate_link: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<String>,
    /// Not serialized: modification time for the local-date text column.
    #[serde(skip)]
    pub mtime_ns: i64,
    #[serde(skip)]
    pub raw_path: Vec<u8>,
}

#[derive(Debug, Serialize)]
pub struct FilesMatched {
    pub count: usize,
    pub allocated_bytes: u64,
}

/// The document produced by `sweep files`.
#[derive(Debug, Serialize)]
pub struct FilesReport {
    pub schema_version: u32,
    pub kind: &'static str,
    pub tool: ToolInfo,
    pub generated_at: String,
    pub scan: ScanSection,
    pub presentation: Presentation,
    pub matched: FilesMatched,
    pub files: Vec<File>,
    pub issues: Issues,
}

/// One row of `sweep targets`.
#[derive(Debug, Serialize)]
pub struct TargetInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub path: String,
    /// `env`, `config`, `tool` or `default`.
    pub source: &'static str,
    /// `present`, `missing` or `inaccessible` (the system refused to answer:
    /// the location may exist).
    pub status: &'static str,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub notes: &'static str,
    /// Why discovery abandoned a configuration file of this target
    /// (`targets::ConfigError::as_str`). Absent when every file it tried
    /// was read. With a gap, `path` and `source` are a fallback.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discovery_gap: Option<&'static str>,
}

/// The document produced by `sweep targets`.
#[derive(Debug, Serialize)]
pub struct TargetsReport {
    pub schema_version: u32,
    pub kind: &'static str,
    pub tool: ToolInfo,
    pub generated_at: String,
    pub targets: Vec<TargetInfo>,
    /// Selects the wording of the text notes; not part of the JSON.
    #[serde(skip)]
    pub platform: crate::platform::Platform,
}

impl TargetsReport {
    /// Records discovery gaps, one per target in order
    /// (`targets::Resolution::target_gaps`).
    pub fn with_discovery_gaps(mut self, gaps: &[Option<crate::targets::ConfigError>]) -> Self {
        for (target, gap) in self.targets.iter_mut().zip(gaps) {
            target.discovery_gap = gap.as_ref().map(|e| e.as_str());
        }

        self
    }
}

/// A float encoded like Go's `encoding/json` (integers without `.0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GoFloat(pub f64);

impl Serialize for GoFloat {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let v = self.0;
        if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
            s.serialize_i64(v as i64)
        } else {
            s.serialize_f64(v)
        }
    }
}

/// One filesystem in `sweep disk`.
#[derive(Debug, Serialize)]
pub struct VolumeInfo {
    pub mount_point: String,
    pub device: String,
    pub fs_type: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub used_percent: GoFloat,
    pub read_only: bool,
    pub local: bool,
    /// Explanatory text only. JSON v1 reports filesystem block counts.
    #[serde(skip)]
    pub important_estimate: Option<String>,
}

/// The document produced by `sweep disk`.
#[derive(Debug, Serialize)]
pub struct DiskReport {
    pub schema_version: u32,
    pub kind: &'static str,
    pub tool: ToolInfo,
    pub generated_at: String,
    pub volumes: Vec<VolumeInfo>,
    /// What the figures do not include.
    pub notes: Vec<&'static str>,
    /// Selects the wording of the text notes; not part of the JSON.
    #[serde(skip)]
    pub platform: crate::platform::Platform,
}

/// Part of the JSON v1 contract. Human output has its own wording below.
pub const DISK_NOTES: [&str; 2] = [
    "Figures come from statfs(2) and describe the whole APFS container's free space as seen by an unprivileged user.",
    "Purgeable space (local snapshots, evictable caches) is not included; macOS Finder may report more available space.",
];

/// The Linux notes of the JSON document (`statvfs` figures).
pub const LINUX_DISK_NOTES: [&str; 3] = [
    "Figures come from statvfs(3) for the filesystem containing each path, as seen by an unprivileged user: blocks reserved for the superuser are not available.",
    "User and group quotas are not reflected; an ext4 project quota on a named directory can lower its figures.",
    "Mounts of the same filesystem (bind mounts, Btrfs subvolumes) report the same space; on copy-on-write filesystems such as Btrfs free space is an estimate.",
];

pub(crate) const FREE_NOW: &str = "Free now shows filesystem space available to your account.";
pub(crate) const LINUX_SPACE: &str =
    "Space reserved for the superuser is in neither Free now nor Used.";
pub(crate) const QUOTA_SPACE: &str = "User and group quotas are not reflected.";
/// Two listed mounts are of one block device (bind mounts, Btrfs
/// subvolumes), so their figures describe the same space.
pub(crate) fn shares_a_device<'a>(devices: impl IntoIterator<Item = &'a str>) -> bool {
    let mut seen = std::collections::HashSet::new();
    devices
        .into_iter()
        .filter(|d| d.starts_with("/dev/"))
        .any(|d| !seen.insert(d))
}

pub(crate) const SHARED_SPACE: &str =
    "Mounts of the same device share space. Do not add their figures.";
pub(crate) const BTRFS_SPACE: &str =
    "Btrfs free space is an estimate: subvolumes and snapshots share it.";
pub(crate) const MACOS_SPACE: &str =
    "macOS may count purgeable space, like caches it clears automatically.";
pub(crate) const IMPORTANT_LABEL: &str = "Estimated for important writes";
pub(crate) const IMPORTANT_SPACE: &str =
    "The estimate includes Free now and space macOS may free. Do not add the two.";
pub(crate) const APFS_SPACE: &str =
    "APFS volumes in the same container share space. Do not add their figures.";

/// Suppress a second number that would look identical at display precision.
pub(crate) fn important_estimate(v: &Volume) -> Option<String> {
    let bytes = v.checked_important(v.important)?;
    let estimate = format_bytes(bytes);
    (estimate != format_bytes(v.available)).then_some(estimate)
}

// ---------------------------------------------------------------- helpers

/// JSON strings cannot carry arbitrary bytes. Like Go's `encoding/json`,
/// every byte of an invalid UTF-8 sequence becomes U+FFFD; the exact bytes
/// are carried separately in `path_b64`.
pub fn json_string(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len());
    for chunk in b.utf8_chunks() {
        out.push_str(chunk.valid());
        for _ in chunk.invalid() {
            out.push('\u{FFFD}');
        }
    }
    out
}

/// Standard base64 of `b` when it is not valid UTF-8, otherwise empty.
pub fn b64(b: &[u8]) -> String {
    if std::str::from_utf8(b).is_ok() {
        String::new()
    } else {
        base64(b)
    }
}

pub(crate) fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn ts(ns: i64) -> Option<String> {
    (ns != 0).then(|| units::rfc3339_utc(ns))
}

fn system_ns(t: SystemTime) -> i64 {
    age::timestamp_ns(t).clamp(-i128::from(i64::MAX), i128::from(i64::MAX)) as i64
}

fn tool(m: &Meta) -> ToolInfo {
    ToolInfo {
        name: "sweep",
        version: m.version.clone(),
    }
}

fn totals_of(s: &crate::storage::Stats, complete: bool) -> Totals {
    Totals {
        logical_bytes: s.logical,
        allocated_bytes: s.allocated,
        unique_bytes: s.unique,
        files: s.files,
        dirs: s.dirs,
        symlinks: s.symlinks,
        others: s.others,
        unreadable: s.unreadable,
        not_scanned: s.not_scanned,
        skipped: s.skipped,
        warnings: s.warnings,
        errors: s.errors,
        lower_bound: !complete,
    }
}

fn scan_section(res: &ScanResult, m: &Meta) -> ScanSection {
    let info = res.info();
    ScanSection {
        started_at: units::rfc3339_utc(system_ns(info.started)),
        duration_ms: u64::try_from(info.duration.as_millis()).unwrap_or(u64::MAX),
        complete: m.complete(res),
        interrupted: info.interrupted,
        entries: res.totals().entries(),
        cross_devices: m.params.cross_devices,
        follow_symlinks: false,
        exclude: m.params.exclude.clone(),
        workers: m.params.workers,
    }
}

fn presentation(o: &Options, counts: age::Indeterminate) -> Presentation {
    let tree_filter = o.age.source() == AgeSource::Tree;
    Presentation {
        depth: o.depth,
        top: o.top,
        min_size_bytes: o.min_size,
        sort: o.sort,
        older_than: o.age.older_than(),
        newer_than: o.age.newer_than(),
        unknown_mtime: if tree_filter { 0 } else { counts.unknown },
        age_source: o.needs_tree_times().then_some(o.age.source()),
        unknown_tree_mtime: if tree_filter { counts.unknown } else { 0 },
        partial_tree_mtime: counts.partial,
    }
}

fn issue_item(path: &[u8], is: &Issue) -> IssueItem {
    IssueItem {
        path: json_string(path),
        path_b64: b64(path),
        op: is.op.as_str(),
        class: is.class().as_str(),
        message: is.message(),
        warning: is.warning,
        raw_path: path.to_vec(),
    }
}

fn class_label(is: &Issue) -> &'static str {
    if is.warning {
        "warning"
    } else {
        is.class().as_str()
    }
}

fn issues_of(res: &ScanResult, m: &Meta) -> Issues {
    match issues_from(res, m, res.issues_in_order(), &|| {
        Ok::<_, std::convert::Infallible>(())
    }) {
        Ok(issues) => issues,
        Err(never) => match never {},
    }
}

fn issues_from<E>(
    res: &ScanResult,
    m: &Meta,
    records: impl IntoIterator<Item = (NodeId, Issue)>,
    check: &impl Fn() -> Result<(), E>,
) -> Result<Issues, E> {
    let mut all: Vec<(Vec<u8>, Issue)> = Vec::new();
    let mut buf = Vec::new();
    for (id, is) in records {
        check()?;
        buf.clear();
        res.node(id).path_bytes(&mut buf);
        all.push((buf.clone(), is));
    }
    for r in res.roots().iter().filter(|r| m.shows(r)) {
        check()?;
        if let Some(is) = r.issue {
            let p = r
                .path
                .as_deref()
                .unwrap_or(Path::new(""))
                .as_os_str()
                .as_bytes()
                .to_vec();
            all.push((p, is));
        }
    }
    let mut out = Issues {
        total: all.len(),
        ..Issues::default()
    };
    if all.is_empty() {
        return Ok(out);
    }
    for (_, is) in &all {
        *out.by_class.entry(class_label(is)).or_default() += 1;
    }
    // Errors before warnings, then path order: deterministic and useful.
    all.sort_by(|a, b| a.1.warning.cmp(&b.1.warning).then_with(|| a.0.cmp(&b.0)));
    if all.len() > MAX_ISSUES {
        all.truncate(MAX_ISSUES);
        out.truncated = true;
    }
    out.items = all.iter().map(|(p, is)| issue_item(p, is)).collect();
    check()?;
    Ok(out)
}

// ---------------------------------------------------------------- builders

fn passes_size(stats: Stats, minimum: u64) -> bool {
    stats.allocated >= minimum || !stats.complete()
}

#[derive(Clone)]
struct Ctx<'a> {
    res: &'a ScanResult,
    o: Options,
    age: Option<Arc<age_tree::AgeTree>>,
    times: Option<TreeTimes>,
}

impl<'a> Ctx<'a> {
    fn tree_time(&self, id: NodeId) -> Option<TreeTime<'a>> {
        self.times.as_ref()?.get(self.res, id)
    }

    fn key(&self, id: NodeId, st: Stats) -> (u64, u64) {
        match self.o.sort {
            SortKey::Logical => (st.logical, st.allocated),
            SortKey::Allocated => (st.allocated, st.logical),
            SortKey::TreeModified => (self.tree_time(id).map_or(0, TreeTime::rank), 0),
        }
    }

    fn entry(&self, id: NodeId, depth: usize, root: bool) -> Entry<'a> {
        let n = self.res.node(id);
        let st = n.stats();
        let mut path = Vec::new();
        n.path_bytes(&mut path);
        let name = if root {
            json_string(&path)
        } else {
            json_string(n.name_bytes())
        };
        let mut e = Entry {
            name,
            path: json_string(&path),
            path_b64: b64(&path),
            kind: n.kind().as_str(),
            state: n.state().as_str(),
            logical_bytes: st.logical,
            allocated_bytes: st.allocated,
            unique_bytes: st.unique,
            files: st.files,
            dirs: st.dirs,
            complete: st.complete(),
            // Directory link counts are omitted (deviation from Go): their
            // meaning differs by filesystem and metadata backend.
            nlink: if n.nlink() > 1 && !n.is_dir() {
                n.nlink()
            } else {
                0
            },
            modified_at: ts(n.mtime_ns()),
            tree_modified: self.tree_time(id),
            accessed_at: ts(n.atime_ns()),
            created_at: ts(n.btime_ns()),
            children: Children {
                ctx: self.clone(),
                depth: depth.saturating_sub(1),
                shown: Vec::new(),
            },
            children_omitted: 0,
            omitted_allocated_bytes: 0,
            age_context: self.age.as_ref().is_some_and(|tree| tree.context(id)),
            raw_name: if root {
                path.clone()
            } else {
                n.name_bytes().to_vec()
            },
        };

        if depth == 0 || n.child_count() == 0 {
            return e;
        }

        let mut shown: Vec<(NodeId, (u64, u64))> = Vec::new();

        for c in n.children() {
            let cs = self.res.node(c).stats();

            if !passes_size(cs, self.o.min_size)
                || self
                    .age
                    .as_ref()
                    .is_some_and(|tree| !tree.visible(c, depth - 1))
            {
                e.children_omitted += 1;
                e.omitted_allocated_bytes = e.omitted_allocated_bytes.saturating_add(cs.allocated);
                continue;
            }

            shown.push((c, self.key(c, cs)));
        }

        // Largest or newest first, then name bytewise (stable sort).
        shown.sort_by_key(|a| std::cmp::Reverse(a.1));
        if self.o.top > 0 && shown.len() > self.o.top {
            for (c, _) in &shown[self.o.top..] {
                e.children_omitted += 1;
                e.omitted_allocated_bytes = e
                    .omitted_allocated_bytes
                    .saturating_add(self.res.node(*c).stats().allocated);
            }
            shown.truncate(self.o.top);
        }

        e.children.shown = shown.iter().map(|&(c, _)| c).collect();
        e
    }
}

/// Builds the scan report view model. Rows below the roots are expanded from
/// `res` while a renderer visits them.
pub fn build_scan<'a>(res: &'a ScanResult, o: Options, m: &Meta) -> ScanReport<'a> {
    let times = o.needs_tree_times().then(|| TreeTimes::build(res));

    let (age, counts) = if o.age.active() {
        let (tree, counts) = age_tree::AgeTree::build(res, o, times.as_ref());
        (Some(Arc::new(tree)), counts)
    } else {
        (None, age::Indeterminate::default())
    };

    let ctx = Ctx { res, o, age, times };
    let mut not_present = m.not_present.clone();
    let roots = res
        .roots()
        .iter()
        .enumerate()
        .filter(|(i, r)| {
            let shown = m.shows(r);
            if !shown && let Some(l) = m.labels.get(*i) {
                not_present.push(l.id.clone());
            }
            shown
        })
        .map(|(i, r)| {
            let path = r
                .path
                .as_deref()
                .map(|p| p.as_os_str().as_bytes())
                .unwrap_or_default();
            let label = m.labels.get(i).cloned().unwrap_or_default();
            Root {
                id: label.id,
                name: label.name,
                category: label.category,
                notes: label.notes,
                requested: json_string(r.requested.as_os_str().as_bytes()),
                path: json_string(path),
                path_b64: b64(path),
                status: r.status.as_str(),
                error: r.issue.as_ref().map(|is| issue_item(path, is)),
                entry: r.node.map(|n| ctx.entry(n, o.depth, true)),
                raw_label: if path.is_empty() {
                    r.requested.as_os_str().as_bytes().to_vec()
                } else {
                    path.to_vec()
                },
            }
        })
        .collect();
    ScanReport {
        schema_version: SCHEMA_VERSION,
        kind: "scan",
        tool: tool(m),
        generated_at: units::rfc3339_utc(system_ns(m.now)),
        scan: scan_section(res, m),
        presentation: presentation(&o, counts),
        totals: totals_of(res.totals(), m.complete(res)),
        roots,
        issues: issues_of(res, m),
        not_present,
    }
}

/// Lists the largest measured regular files. Skipped entries are not entered.
pub fn build_files(res: &ScanResult, o: Options, m: &Meta) -> FilesReport {
    struct Row {
        path: Vec<u8>,
        logical: u64,
        allocated: u64,
        nlink: u32,
        counted: bool,
        mtime: i64,
    }

    let o = Options {
        age: o.age.with_source(AgeSource::Entry),
        sort: o.sort.size_order(),
        ..o
    };
    let age = o.age.at(res.info().started);
    let mut counts = age::Indeterminate::default();
    let mut rows = Vec::new();
    let mut buf = Vec::new();

    for &t in res.trees() {
        res.walk(t, |n| {
            if n.state().skipped() {
                return false;
            }

            if n.is_measured_file()
                && n.allocated() >= o.min_size
                && age.accepts(&n, None, &mut counts)
            {
                buf.clear();
                n.path_bytes(&mut buf);
                rows.push(Row {
                    path: buf.clone(),
                    logical: n.logical(),
                    allocated: n.allocated(),
                    nlink: n.nlink(),
                    counted: n.counted(),
                    mtime: n.mtime_ns(),
                });
            }

            true
        });
    }

    rows.sort_by(|a, b| {
        let (ka, kb) = match o.sort {
            SortKey::Allocated | SortKey::TreeModified => {
                ((a.allocated, a.logical), (b.allocated, b.logical))
            }
            SortKey::Logical => ((a.logical, a.allocated), (b.logical, b.allocated)),
        };
        kb.cmp(&ka).then_with(|| a.path.cmp(&b.path))
    });
    let matched = FilesMatched {
        count: rows.len(),
        allocated_bytes: rows
            .iter()
            .map(|r| r.allocated)
            .fold(0, u64::saturating_add),
    };
    if o.top > 0 && rows.len() > o.top {
        rows.truncate(o.top);
    }
    let files = rows
        .into_iter()
        .map(|r| File {
            path: json_string(&r.path),
            path_b64: b64(&r.path),
            logical_bytes: r.logical,
            allocated_bytes: r.allocated,
            nlink: if r.nlink > 1 { r.nlink } else { 0 },
            duplicate_link: !r.counted,
            modified_at: ts(r.mtime),
            mtime_ns: r.mtime,
            raw_path: r.path,
        })
        .collect();
    FilesReport {
        schema_version: SCHEMA_VERSION,
        kind: "files",
        tool: tool(m),
        generated_at: units::rfc3339_utc(system_ns(m.now)),
        scan: scan_section(res, m),
        presentation: presentation(&o, counts),
        matched,
        files,
        issues: issues_of(res, m),
    }
}

/// Builds the targets report; `status` is parallel to `targets`.
pub fn build_targets(
    targets: &[Target],
    status: &[Presence],
    m: &Meta,
    platform: crate::platform::Platform,
) -> TargetsReport {
    TargetsReport {
        platform,
        schema_version: SCHEMA_VERSION,
        kind: "targets",
        tool: tool(m),
        generated_at: units::rfc3339_utc(system_ns(m.now)),
        targets: targets
            .iter()
            .zip(status)
            .map(|(t, s)| TargetInfo {
                id: t.id,
                name: t.name,
                category: t.category.as_str(),
                path: json_string(t.path.as_os_str().as_bytes()),
                source: t.source.as_str(),
                status: s.as_str(),
                notes: t.notes,
                discovery_gap: None,
            })
            .collect(),
    }
}

/// Builds the disk report; `platform` selects the notes.
pub fn build_disk(vols: &[Volume], m: &Meta, platform: crate::platform::Platform) -> DiskReport {
    DiskReport {
        schema_version: SCHEMA_VERSION,
        kind: "disk",
        tool: tool(m),
        generated_at: units::rfc3339_utc(system_ns(m.now)),
        volumes: vols
            .iter()
            .map(|v| {
                let pct = if v.total > 0 {
                    v.used as f64 / v.total as f64 * 100.0
                } else {
                    0.0
                };
                VolumeInfo {
                    mount_point: json_string(v.mount_point.as_os_str().as_bytes()),
                    device: v.device.clone(),
                    fs_type: v.fs_type.clone(),
                    total_bytes: v.total,
                    used_bytes: v.used,
                    available_bytes: v.available,
                    used_percent: GoFloat(((pct * 10.0 + 0.5) as i64) as f64 / 10.0),
                    read_only: v.read_only,
                    local: v.local,
                    important_estimate: important_estimate(v),
                }
            })
            .collect(),
        notes: match platform {
            crate::platform::Platform::Darwin => DISK_NOTES.to_vec(),
            crate::platform::Platform::Linux => LINUX_DISK_NOTES.to_vec(),
        },
        platform,
    }
}

/// Plain-text rendering options.
#[derive(Debug, Clone, Default)]
pub struct TextOptions {
    /// Abbreviated to `~` in displayed paths (at a `/` boundary).
    pub home: Option<std::path::PathBuf>,
}

pub use artifacts::{
    Accounting, AlsoItem, ArtifactOptions, ArtifactRow, ArtifactsMatched, ArtifactsReport,
    ClassificationSection, Figures, GroupRow, UnclassifiedRow, build_artifacts,
    write_artifacts_text,
};
pub use text::{write_disk_text, write_files_text, write_scan_text, write_targets_text};
