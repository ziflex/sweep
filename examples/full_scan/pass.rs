//! Scans planned roots and checks what was actually read (study SCOPE.2).
//!
//! The scanner takes paths, not mounts, and measures whatever a path means
//! when it opens it. A pass therefore plans again right before and right
//! after the scan, and compares each directory the scanner read with the
//! planned one.
//!
//! This is detection, not protection. A root replaced between the first
//! check and the scanner's lookup is still read, and only then rejected.
//! Preventing that needs a check at the scanner's own open (see
//! docs/research/full-scan/README.md, *Before shipping*).

use crate::scope::{Plan, Root};
use sweep::platform::Provider;
use sweep::scanner::{CancelToken, Engine, ScanError, ScanOptions};
use sweep::storage::{RootRecord, RootStatus, ScanResult, Stats};

/// One scan of a plan.
#[derive(Debug)]
pub struct Pass {
    /// Planned roots the check before the scan could not confirm. They were
    /// not read.
    pub withheld: Vec<Root>,
    /// Roots that were read, or should have been, but not as planned. Their
    /// figures describe something else.
    pub changed: Vec<Root>,
    /// `None` when no root was confirmed, so nothing was scanned.
    pub result: Option<ScanResult>,
}

impl Pass {
    pub fn interrupted(&self) -> bool {
        self.result.as_ref().is_some_and(|r| r.info().interrupted)
    }

    /// Whether the result describes the plan as far as the checks can tell.
    /// Unreadable folders are allowed: the result itself reports those.
    pub fn as_planned(&self) -> bool {
        self.withheld.is_empty() && self.changed.is_empty() && !self.interrupted()
    }

    /// Roots of `plan` that were scanned, each with its record.
    pub fn scanned<'a>(
        &'a self,
        plan: &'a Plan,
    ) -> impl Iterator<Item = (&'a Root, &'a RootRecord)> {
        plan.roots
            .iter()
            .filter(|r| !self.withheld.contains(r))
            .zip(self.result.iter().flat_map(ScanResult::roots))
    }

    /// The sum over the roots that were read as planned. A lower bound: what
    /// such a root shares with a changed one may be counted in the other.
    pub fn unaffected(&self, plan: &Plan) -> Stats {
        let mut sum = Stats::default();
        let Some(result) = &self.result else {
            return sum;
        };

        for (root, record) in self.scanned(plan) {
            if let Some(node) = record.node.filter(|_| !self.changed.contains(root)) {
                sum.add(&result.node(node).stats());
            }
        }

        sum
    }
}

/// How a run of one or more passes ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    AsPlanned,
    /// A root changed or could not be confirmed in some pass.
    Changed,
    /// Some pass was cancelled, whichever it was.
    Interrupted,
}

impl Outcome {
    pub fn of(passes: &[Pass]) -> Outcome {
        if passes.iter().any(Pass::interrupted) {
            Outcome::Interrupted
        } else if passes.iter().all(Pass::as_planned) {
            Outcome::AsPlanned
        } else {
            Outcome::Changed
        }
    }

    pub fn exit_code(self) -> u8 {
        match self {
            Outcome::AsPlanned => 0,
            Outcome::Changed => 1,
            Outcome::Interrupted => 130,
        }
    }
}

/// Scans `plan` once, or twice when `again` is set. Every earlier result
/// stays in memory, as it does while the explorer rescans. `replan`
/// describes the mounts as they are when it is called; an empty plan stands
/// for mounts that cannot be read. `each` sees a pass before the next starts.
pub fn run<P: Provider, E: From<ScanError>>(
    engine: &Engine<P>,
    plan: &Plan,
    replan: impl Fn() -> Plan,
    cancel: &CancelToken,
    again: bool,
    mut each: impl FnMut(&Pass) -> Result<(), E>,
) -> Result<Vec<Pass>, E> {
    let mut passes: Vec<Pass> = Vec::new();

    for _ in 0..=usize::from(again) {
        if passes.iter().any(Pass::interrupted) {
            break;
        }

        let pass = once(engine, plan, &replan, cancel)?;
        each(&pass)?;
        passes.push(pass);
    }

    Ok(passes)
}

fn once<P: Provider>(
    engine: &Engine<P>,
    plan: &Plan,
    replan: impl Fn() -> Plan,
    cancel: &CancelToken,
) -> Result<Pass, ScanError> {
    let withheld: Vec<Root> = plan.lost_in(&replan()).into_iter().cloned().collect();
    let kept: Vec<&Root> = plan
        .roots
        .iter()
        .filter(|r| !withheld.contains(r))
        .collect();

    if kept.is_empty() {
        return Ok(Pass {
            withheld,
            changed: Vec::new(),
            result: None,
        });
    }

    let paths = kept.iter().map(|r| r.path.clone()).collect();
    let result = engine.scan(&ScanOptions::new(paths), cancel, None)?;
    let later = replan();
    let lost = plan.lost_in(&later);
    let changed = kept
        .into_iter()
        .zip(result.roots())
        .filter(|(root, record)| lost.contains(root) || !read_as_planned(&result, root, record))
        .map(|(root, _)| root.clone())
        .collect();

    Ok(Pass {
        withheld,
        changed,
        result: Some(result),
    })
}

/// The scanner opens a directory only if it is the one it resolved, so the
/// identity in the result is that of the directory it read.
fn read_as_planned(result: &ScanResult, root: &Root, record: &RootRecord) -> bool {
    match (record.status, record.node) {
        (RootStatus::Scanned, Some(node)) => result.node(node).object_id() == Some(root.id),
        // Cancelled before the path was looked up: nothing was read.
        (RootStatus::NotScanned, _) => true,
        // Gone, unverifiable or, for a mount, part of another root's tree.
        _ => false,
    }
}
