//! Plain-text renderers.

use super::units::{format_bytes, format_ucount, go_duration, round_ns, safe};
use super::{
    AgeSource, DiskReport, Entry, FilesReport, Issues, Root, ScanReport, ScanSection,
    TargetsReport, TextOptions,
};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;

/// Safe and compact for a terminal: control characters escaped, home
/// directory abbreviated to `~` at a `/` boundary.
pub(super) fn display_path(home: Option<&[u8]>, s: &[u8]) -> String {
    if let Some(h) = home.filter(|h| !h.is_empty())
        && (s == h || (s.starts_with(h) && s.get(h.len()) == Some(&b'/')))
    {
        let mut v = b"~".to_vec();
        v.extend_from_slice(&s[h.len()..]);
        return safe(&v);
    }
    safe(s)
}

struct T<'a, W: Write> {
    w: W,
    home: Option<&'a [u8]>,
}

impl<W: Write> T<'_, W> {
    /// Safe and compact for a terminal: control characters escaped, home
    /// directory abbreviated to `~` at a `/` boundary.
    fn display(&self, s: &[u8]) -> String {
        display_path(self.home, s)
    }
}

fn size_cell(n: u64, lower_bound: bool) -> String {
    let s = format_bytes(n);
    if lower_bound { format!("≥ {s}") } else { s }
}

fn state_tag(state: &str) -> String {
    match state {
        "scanned" | "" => String::new(),
        "unreadable" => "  [unreadable]".into(),
        "not_scanned" => "  [not scanned]".into(),
        "excluded" => "  [excluded]".into(),
        "other_filesystem" => "  [other filesystem]".into(),
        "already_visited" => "  [already visited]".into(),
        s => format!("  [{s}]"),
    }
}

pub(super) fn status_line(interrupted: bool, complete: bool) -> &'static str {
    if interrupted {
        "INTERRUPTED - partial results"
    } else if !complete {
        "INCOMPLETE - some locations could not be read"
    } else {
        "complete"
    }
}

fn home_bytes(o: &TextOptions) -> Option<&[u8]> {
    o.home.as_deref().map(|h| h.as_os_str().as_bytes())
}

fn write_age(w: &mut impl Write, p: &super::Presentation, scan: &ScanSection) -> io::Result<()> {
    let tree = p.age_source == Some(AgeSource::Tree);
    let label = if tree { "Tree" } else { "Own" };

    if p.age_source.is_some() {
        writeln!(
            w,
            "Tree modified includes the entry and scanned descendants. Partial means an unseen entry may be newer."
        )?;
        writeln!(
            w,
            "Modification times cannot establish last access, use or whether to delete."
        )?;
    }

    if p.older_than.is_none() && p.newer_than.is_none() {
        if let Some(source) = p.age_source {
            writeln!(w, "Age source {} · no bounds", source.label())?;
        }

        return Ok(());
    }

    write!(
        w,
        "{label} modification time at scan start {}",
        scan.started_at
    )?;

    if let Some(bound) = &p.older_than {
        write!(w, " · older than {bound}")?;
    }

    if let Some(bound) = &p.newer_than {
        write!(w, " · newer than {bound}")?;
    }

    if tree {
        writeln!(
            w,
            " · indeterminate: {} unknown, {} partial",
            p.unknown_tree_mtime, p.partial_tree_mtime
        )
    } else {
        writeln!(w, " · {} unknown", p.unknown_mtime)
    }
}

fn context(entry: &Entry<'_>) -> &'static str {
    if !entry.age_context {
        ""
    } else if entry.children.ctx.o.age.source() == AgeSource::Entry && entry.modified_at.is_none() {
        "  [context, modification time unknown]"
    } else {
        "  [context]"
    }
}

fn tree_time(entry: &Entry<'_>, home: Option<&[u8]>) -> String {
    let Some(time) = entry.tree_modified else {
        return String::new();
    };
    let Some(node) = time.contributor else {
        return "  [tree modified: unknown]".into();
    };
    let mut path = Vec::new();
    node.path_bytes(&mut path);
    format!(
        "  [tree modified: {} {} · {}]",
        time.status.label(),
        super::units::rfc3339_utc(node.mtime_ns()),
        display_path(home, &path)
    )
}

/// Renders a scan report for people.
pub fn write_scan_text<W: Write>(r: &ScanReport<'_>, w: W, o: &TextOptions) -> io::Result<()> {
    let mut t = T {
        w,
        home: home_bytes(o),
    };
    let tot = &r.totals;
    let dur = round_ns(r.scan.duration_ms.saturating_mul(1_000_000), 10_000_000);
    writeln!(
        t.w,
        "Scanned {} entries in {} ({})\n",
        format_ucount(tot.files + tot.dirs + tot.symlinks + tot.others),
        go_duration(dur),
        status_line(r.scan.interrupted, r.scan.complete)
    )?;
    write_age(&mut t.w, &r.presentation, &r.scan)?;
    writeln!(
        t.w,
        "{:>11} {:>11} {:>10}  LOCATION",
        "ALLOCATED", "LOGICAL", "FILES"
    )?;
    let mut last_cat = "";
    for root in &r.roots {
        if !root.category.is_empty() && root.category != last_cat {
            writeln!(t.w, "{}", root.category)?;
            last_cat = &root.category;
        }
        write_root(&mut t, root)?;
    }
    if !r.not_present.is_empty() {
        writeln!(
            t.w,
            "\n{} default targets not present on this machine (see `sweep targets`).",
            r.not_present.len()
        )?;
    }
    let lb = tot.lower_bound;
    writeln!(
        t.w,
        "\n{:>11} {:>11} {:>10}  TOTAL (overlapping locations counted once)",
        size_cell(tot.allocated_bytes, lb),
        size_cell(tot.logical_bytes, lb),
        format_ucount(tot.files)
    )?;
    if tot.unique_bytes != tot.allocated_bytes {
        writeln!(
            t.w,
            "{:>11} {:>11} {:>10}  of which unique (hard links counted once)",
            size_cell(tot.unique_bytes, lb),
            "",
            ""
        )?;
    }
    write_issues(t.w, o, &r.issues, &r.scan)
}

fn write_root<W: Write>(t: &mut T<'_, W>, root: &Root<'_>) -> io::Result<()> {
    let mut label = t.display(&root.raw_label);
    if !root.name.is_empty() {
        label = format!("{}  {label}", root.name);
    }
    match root.status {
        "missing" => {
            return writeln!(
                t.w,
                "{:>11} {:>11} {:>10}  {label}  [missing]",
                "-", "-", "-"
            );
        }
        "inaccessible" => {
            return writeln!(
                t.w,
                "{:>11} {:>11} {:>10}  {label}  [inaccessible: size unknown]",
                "?", "?", "?"
            );
        }
        _ => {}
    }
    let suffix = match root.status {
        "covered" => "  [inside another requested location]",
        "duplicate" => "  [same as an earlier location]",
        _ => "",
    };
    let Some(e) = &root.entry else {
        // Not resolved before cancellation: size unknown.
        return writeln!(
            t.w,
            "{:>11} {:>11} {:>10}  {label}{}",
            "?",
            "?",
            "?",
            state_tag(root.status)
        );
    };
    writeln!(
        t.w,
        "{:>11} {:>11} {:>10}  {label}{}{suffix}{}{}",
        size_cell(e.allocated_bytes, !e.complete),
        size_cell(e.logical_bytes, !e.complete),
        format_ucount(e.files),
        state_tag(e.state),
        context(e),
        tree_time(e, t.home)
    )?;
    write_children(t, e, 1)
}

fn write_children<W: Write>(t: &mut T<'_, W>, e: &Entry<'_>, level: usize) -> io::Result<()> {
    let indent = "  ".repeat(level);

    for c in e.children.iter() {
        let files = if c.kind == "dir" {
            format_ucount(c.files)
        } else {
            String::new()
        };
        writeln!(
            t.w,
            "{:>11} {:>11} {:>10}  {indent}{}{}{}{}",
            size_cell(c.allocated_bytes, !c.complete),
            size_cell(c.logical_bytes, !c.complete),
            files,
            safe(&c.raw_name),
            state_tag(c.state),
            context(&c),
            tree_time(&c, t.home)
        )?;
        write_children(t, &c, level + 1)?;
    }

    if e.children_omitted > 0 {
        let filters = if e.children.ctx.age.is_some() {
            "--top / --min-size / modification age"
        } else {
            "--top / --min-size"
        };

        writeln!(
            t.w,
            "{:>11} {:>11} {:>10}  {indent}... {} more (hidden by {filters})",
            format_bytes(e.omitted_allocated_bytes),
            "",
            "",
            e.children_omitted
        )?;
    }
    Ok(())
}

fn class_hint(class: &str) -> &str {
    match class {
        "operation_not_permitted" => {
            "operation not permitted (EPERM) - possible sandbox, privacy or other system restriction"
        }
        "permission_denied" => {
            "permission denied (EACCES) - check file and parent directory permissions or access rules"
        }
        "vanished" => "path does not exist (or disappeared during the scan)",
        "changed" => {
            "changed during the scan (replaced, renamed or turned into a symbolic link); not followed"
        }
        "warning" => {
            "warnings (for example files that disappeared during the scan); these do not affect completeness"
        }
        c => c,
    }
}

pub(super) fn write_classes(w: &mut impl Write, is: &Issues) -> io::Result<()> {
    if is.by_class.contains_key("operation_not_permitted")
        || is.by_class.contains_key("permission_denied")
    {
        writeln!(
            w,
            "  Try a narrower scan first. Sweep never requests elevated privileges."
        )?;
    }
    for (c, n) in &is.by_class {
        writeln!(w, "  {n:>5}  {}", class_hint(c))?;
    }
    Ok(())
}

pub(super) fn write_issues<W: Write>(
    w: W,
    o: &TextOptions,
    is: &Issues,
    scan: &ScanSection,
) -> io::Result<()> {
    let mut t = T {
        w,
        home: home_bytes(o),
    };
    if !scan.complete {
        writeln!(
            t.w,
            "\n{} scan. Missing measurements are unknown. Figures marked ≥ are lower bounds.",
            if scan.interrupted {
                "Partial"
            } else {
                "Incomplete"
            }
        )?;
    }
    write_classes(&mut t.w, is)?;
    let mut shown = 0;
    for it in &is.items {
        if it.warning || shown >= 5 {
            continue;
        }
        writeln!(t.w, "  e.g. {}: {}", t.display(&it.raw_path), it.message)?;
        shown += 1;
    }
    if is.truncated {
        writeln!(
            t.w,
            "  (--json lists the first {} issues of {})",
            is.items.len(),
            is.total
        )?;
    } else if is.total > shown {
        writeln!(t.w, "  (use --json for the full list)")?;
    }
    Ok(())
}

/// Local calendar date of a timestamp (UTC where local time is unavailable).
fn local_date(ns: i64) -> String {
    let secs = ns.div_euclid(1_000_000_000);
    #[cfg(unix)]
    if let Some(d) = crate::platform::localtime::local_date(secs) {
        return d;
    }
    super::units::utc_date(secs)
}

/// Renders a files report.
pub fn write_files_text<W: Write>(r: &FilesReport, w: W, o: &TextOptions) -> io::Result<()> {
    let mut t = T {
        w,
        home: home_bytes(o),
    };
    writeln!(
        t.w,
        "{} measured file{} of at least {} allocated ({} total), scan {}\n",
        format_ucount(r.matched.count as u64),
        if r.matched.count == 1 { "" } else { "s" },
        format_bytes(r.presentation.min_size_bytes),
        format_bytes(r.matched.allocated_bytes),
        status_line(r.scan.interrupted, r.scan.complete)
    )?;
    write_age(&mut t.w, &r.presentation, &r.scan)?;

    if !r.files.is_empty() {
        writeln!(
            t.w,
            "{:>11} {:>11}  {:<10}  PATH",
            "ALLOCATED", "LOGICAL", "MODIFIED"
        )?;
    }
    for f in &r.files {
        let modified = if f.modified_at.is_some() {
            local_date(f.mtime_ns)
        } else {
            "-".into()
        };
        let extra = if f.duplicate_link {
            "  [hard link, bytes counted at another path]"
        } else {
            ""
        };
        writeln!(
            t.w,
            "{:>11} {:>11}  {:<10}  {}{extra}",
            format_bytes(f.allocated_bytes),
            format_bytes(f.logical_bytes),
            modified,
            t.display(&f.raw_path)
        )?;
    }
    if r.matched.count > r.files.len() {
        writeln!(
            t.w,
            "... {} more (raise --top to see them)",
            r.matched.count - r.files.len()
        )?;
    }
    write_issues(t.w, o, &r.issues, &r.scan)
}

/// Renders a targets report.
pub fn write_targets_text<W: Write>(r: &TargetsReport, w: W, o: &TextOptions) -> io::Result<()> {
    let mut t = T {
        w,
        home: home_bytes(o),
    };
    let mut last = "";
    for x in &r.targets {
        if x.category != last {
            writeln!(t.w, "{}", x.category)?;
            last = x.category;
        }
        let path = t.display(x.path.as_bytes());
        let gap = x
            .discovery_gap
            .map(|why| format!("  [not read: {why}]"))
            .unwrap_or_default();
        writeln!(
            t.w,
            "  {:<36} {:<12} {:<8} {path}{gap}",
            x.id, x.status, x.source
        )?;
    }
    let note = match r.platform {
        crate::platform::Platform::Darwin => {
            "'inaccessible' means macOS refused to answer (for example privacy protection): the location may exist."
        }
        crate::platform::Platform::Linux => {
            "'inaccessible' means the system refused to answer (for example permissions): the location may exist."
        }
    };

    writeln!(t.w, "\n{note}")?;

    if r.targets.iter().any(|x| x.discovery_gap.is_some()) {
        writeln!(
            t.w,
            "'not read' means sweep could not read that location's settings: the path shown is a fallback."
        )?;
    }

    Ok(())
}

/// Renders a disk report.
pub fn write_disk_text<W: Write>(r: &DiskReport, w: W, o: &TextOptions) -> io::Result<()> {
    let mut t = T {
        w,
        home: home_bytes(o),
    };
    writeln!(
        t.w,
        "{:>11} {:>11} {:>11} {:>5}  {:<8} MOUNTED ON",
        "FREE NOW", "SIZE", "USED", "USE%", "TYPE"
    )?;
    for v in &r.volumes {
        let mp = t.display(v.mount_point.as_bytes());
        writeln!(
            t.w,
            "{:>11} {:>11} {:>11} {:>4.0}%  {:<8} {mp}",
            format_bytes(v.available_bytes),
            format_bytes(v.total_bytes),
            format_bytes(v.used_bytes),
            v.used_percent.0,
            safe(v.fs_type.as_bytes())
        )?;
        if let Some(estimate) = &v.important_estimate {
            writeln!(t.w, "  {} {estimate}", super::IMPORTANT_LABEL)?;
        }
    }
    writeln!(t.w, "\n{}", super::FREE_NOW)?;
    if r.platform == crate::platform::Platform::Linux {
        writeln!(t.w, "{}", super::LINUX_SPACE)?;
        writeln!(t.w, "{}", super::QUOTA_SPACE)?;
        if super::shares_a_device(r.volumes.iter().map(|v| v.device.as_str())) {
            writeln!(t.w, "{}", super::SHARED_SPACE)?;
        }
        if r.volumes.iter().any(|v| v.fs_type == "btrfs") {
            writeln!(t.w, "{}", super::BTRFS_SPACE)?;
        }
        return Ok(());
    }
    writeln!(t.w, "{}", super::MACOS_SPACE)?;
    if r.volumes.iter().any(|v| v.important_estimate.is_some()) {
        writeln!(t.w, "{}", super::IMPORTANT_SPACE)?;
    }
    if r.volumes.iter().any(|v| v.fs_type == "apfs") {
        writeln!(t.w, "{}", super::APFS_SPACE)?;
    }
    Ok(())
}
