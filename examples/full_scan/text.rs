//! What the prototype tells a person (study SCOPE.2). Everything is written
//! to the caller's streams, so that tests can check the exact text.

use crate::pass::Pass;
use crate::plan::Planned;
use crate::scope::{Plan, Reason};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use sweep::report::{format_bytes, format_ucount, safe};
use sweep::storage::{RootStatus, ScanResult};

#[cfg(target_os = "macos")]
const ACCESS: &str = "macOS may ask for access to protected folders and other apps' data.";
#[cfg(target_os = "linux")]
const ACCESS: &str = "Linux shows no access prompts.";

/// Unexplained boundaries to list by path. Snapshots can be numerous.
const SHOWN: usize = 10;

/// The planned roots, each followed by a NUL byte. Only they go to `out`:
/// what limits the plan goes to `err`.
pub fn print0(out: &mut impl Write, err: &mut impl Write, planned: &Planned) -> io::Result<()> {
    warnings(err, planned)?;

    for path in planned.plan.paths() {
        out.write_all(path.as_os_str().as_bytes())?;
        out.write_all(b"\0")?;
    }

    Ok(())
}

/// What a scan would cover, and why it leaves the rest out.
pub fn preview(out: &mut impl Write, planned: &Planned) -> io::Result<()> {
    let plan = &planned.plan;
    writeln!(out, "Full local scan (prototype, read-only)\n\nScans")?;

    for r in &plan.roots {
        writeln!(
            out,
            "  {}  {}, {}",
            shown(&r.path),
            r.fs_type,
            safe(r.device.as_bytes())
        )?;
    }

    warnings(out, planned)?;
    writeln!(out, "\nLeaves out")?;
    let mut idle = 0;

    for s in &plan.skipped {
        if s.reason == Reason::Virtual {
            idle += 1;
            continue;
        }

        let hint = if s.reason.can_be_named() {
            ". Name its path to scan it"
        } else {
            ""
        };

        writeln!(
            out,
            "  {}  {}, {}{hint}",
            shown(&s.path),
            s.fs_type,
            s.reason
        )?;
    }

    writeln!(out, "  {idle} mounts that hold no disk storage")?;
    writeln!(
        out,
        "\n{ACCESS} Folders your account cannot read count as gaps."
    )
}

/// What keeps this plan from standing for the whole machine.
fn warnings(out: &mut impl Write, planned: &Planned) -> io::Result<()> {
    let plan = &planned.plan;

    if !plan.covers_root() {
        writeln!(
            out,
            "  The root filesystem is NOT included. This is not a full scan."
        )?;
    }

    if let Err(why) = &planned.home {
        writeln!(
            out,
            "  The home filesystem is not known: {why}. It gets no exception from the rules."
        )?;
    } else if let Some(home) = plan.home.as_deref().filter(|_| plan.leaves_out_home()) {
        writeln!(
            out,
            "  The home filesystem at {} is NOT included.",
            shown(home)
        )?;
    }

    match plan.unseen() {
        0 => Ok(()),
        n => writeln!(
            out,
            "  Mounts that could not be examined: {n}. What they hold is not known."
        ),
    }
}

/// What pass `number` found, counted from 1.
pub fn results(out: &mut impl Write, plan: &Plan, pass: &Pass, number: usize) -> io::Result<()> {
    if number == 1 {
        writeln!(out, "\nFound")?;
    } else {
        writeln!(out, "\nFound again, with the first result still held")?;
    }

    for root in &pass.withheld {
        writeln!(
            out,
            "  {}  not scanned, its filesystem changed or could not be confirmed",
            shown(&root.path)
        )?;
    }

    let Some(result) = &pass.result else {
        return writeln!(out, "  No filesystem was scanned");
    };

    for (root, record) in pass.scanned(plan) {
        if pass.changed.contains(root) {
            writeln!(
                out,
                "  {}  no figures, its filesystem changed during the scan",
                shown(&root.path)
            )?;
            continue;
        }

        if pass.uncertain.contains(root) {
            writeln!(
                out,
                "  {}  no figures, nothing shows that its directory was read",
                shown(&root.path)
            )?;
            continue;
        }

        let Some(node) = record.node.map(|id| result.node(id)) else {
            writeln!(out, "  {}  {}", shown(&root.path), record.status.as_str())?;
            continue;
        };

        if record.status != RootStatus::Scanned {
            writeln!(
                out,
                "  {}  the same directory as {}, counted there",
                shown(&root.path),
                shown(&node.path())
            )?;
            continue;
        }

        let s = node.stats();
        let bound = if s.complete() { "" } else { "at least " };
        writeln!(
            out,
            "  {}  {bound}{}, {} entries, {} unreadable, {} skipped",
            shown(&root.path),
            format_bytes(s.unique),
            format_ucount(s.entries()),
            format_ucount(s.unreadable),
            format_ucount(s.skipped)
        )?;
    }

    let missed = plan.unexplained(result);

    for path in missed.iter().take(SHOWN) {
        writeln!(
            out,
            "  {}  not measured, another filesystem that no mount explains",
            shown(path)
        )?;
    }

    if missed.len() > SHOWN {
        writeln!(out, "  and {} more like it", missed.len() - SHOWN)?;
    }

    if pass.confirmed() {
        let gaps = !result.complete() || !missed.is_empty() || plan.unseen() > 0;
        total(out, result, gaps)?;
    } else {
        let s = pass.unaffected(plan);
        writeln!(
            out,
            "  No total. The other roots hold at least {}, {} entries",
            format_bytes(s.unique),
            format_ucount(s.entries())
        )?;
    }

    timing(out, result)
}

fn total(out: &mut impl Write, result: &ScanResult, gaps: bool) -> io::Result<()> {
    let t = result.totals();

    let quality = match (result.info().interrupted, gaps) {
        (true, _) => "interrupted",
        (false, true) => "with gaps",
        (false, false) => "complete for these roots",
    };

    writeln!(
        out,
        "  Total unique {}, {} entries, {quality}",
        format_bytes(t.unique),
        format_ucount(t.entries())
    )
}

fn timing(out: &mut impl Write, result: &ScanResult) -> io::Result<()> {
    write!(
        out,
        "  {:.3} s with {} workers, result {}",
        result.info().duration.as_secs_f64(),
        result.info().workers,
        format_bytes(result.memory_usage().total() as u64)
    )?;

    match peak_memory() {
        Some(bytes) => writeln!(out, ", peak memory {}", format_bytes(bytes)),
        None => writeln!(out),
    }
}

/// The process's largest resident size so far. macOS has no equivalent
/// file: measure the process from outside with `/usr/bin/time -l`.
fn peak_memory() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find_map(|l| l.strip_prefix("VmHWM:"))?;
    let kib: u64 = line.trim().strip_suffix(" kB")?.parse().ok()?;
    kib.checked_mul(1024)
}

fn shown(path: &Path) -> String {
    safe(path.as_os_str().as_bytes())
}
