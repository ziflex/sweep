//! Scans planned roots and checks what was actually read (study SCOPE.2).
//!
//! The scanner takes paths, not mounts, and measures whatever a path means
//! when it opens it. A pass therefore plans again right before and right
//! after the scan, and compares each directory the scanner read with the
//! planned one.
//!
//! Two planned mounts can show one directory. The scanner reads it once and
//! calls the other root covered or a duplicate. That word is no evidence: the
//! root counts as read only if the same result holds the planned directory
//! and read it, and its bytes are counted there and nowhere else.
//!
//! This is detection, not protection. A root replaced between the first
//! check and the scanner's lookup is still read, and only then rejected.
//! Preventing that needs a check at the scanner's own open (see
//! docs/research/full-scan/README.md, *Before shipping*).

use crate::scope::{Plan, Root};
use std::collections::HashSet;
use sweep::platform::Provider;
use sweep::scanner::{CancelToken, Engine, ScanError, ScanOptions};
use sweep::storage::{NodeId, RootRecord, RootStatus, ScanResult, State, Stats};

/// One scan of a plan.
#[derive(Debug)]
pub struct Pass {
    /// Planned roots the check before the scan could not confirm. They were
    /// not read.
    pub withheld: Vec<Root>,
    /// Roots that were read, or should have been, but not as planned. Their
    /// figures describe something else.
    pub changed: Vec<Root>,
    /// Roots that nothing contradicts and nothing proves either: the
    /// directory they share with another root was not read. They have no
    /// figures.
    pub uncertain: Vec<Root>,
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
        self.confirmed() && !self.interrupted()
    }

    /// Whether every root was read as planned, or would have been without an
    /// interruption. Only then does the result have a total.
    pub fn confirmed(&self) -> bool {
        self.withheld.is_empty() && self.changed.is_empty() && self.uncertain.is_empty()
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

    /// Whether `root`, which was scanned, was read as planned.
    pub fn holds(&self, root: &Root) -> bool {
        !self.changed.contains(root) && !self.uncertain.contains(root)
    }

    /// The sum over the roots that were read as planned. A directory that
    /// two of them show, or that lies inside another one, is counted once,
    /// in whatever order they come. A lower bound: what such a root shares
    /// with a changed one may be counted in the other.
    pub fn unaffected(&self, plan: &Plan) -> Stats {
        let mut sum = Stats::default();
        let Some(result) = &self.result else {
            return sum;
        };

        let nodes: HashSet<NodeId> = self
            .scanned(plan)
            .filter(|(root, _)| self.holds(root))
            .filter_map(|(_, record)| record.node)
            .collect();

        let covered = |id: NodeId| {
            std::iter::successors(result.node(id).parent(), |&up| result.node(up).parent())
                .any(|up| nodes.contains(&up))
        };

        for &id in nodes.iter().filter(|&&id| !covered(id)) {
            sum.add(&result.node(id).stats());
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
            uncertain: Vec::new(),
            result: None,
        });
    }

    let paths = kept.iter().map(|r| r.path.clone()).collect();
    let result = engine.scan(&ScanOptions::new(paths), cancel, None)?;
    let later = replan();
    let lost = plan.lost_in(&later);
    let mut changed = Vec::new();
    let mut uncertain = Vec::new();

    for (root, record) in kept.into_iter().zip(result.roots()) {
        match read(&result, root, record) {
            Read::AsPlanned if !lost.contains(&root) => {}
            Read::Unproven if !lost.contains(&root) => uncertain.push(root.clone()),
            _ => changed.push(root.clone()),
        }
    }

    Ok(Pass {
        withheld,
        changed,
        uncertain,
        result: Some(result),
    })
}

/// What a result says about one planned root.
enum Read {
    AsPlanned,
    Unproven,
    Changed,
}

/// Compares what was read for `root` with the plan. The scanner opens a
/// directory only if it is the one it resolved or listed, so the identity in
/// the result is that of the directory it read.
fn read(result: &ScanResult, root: &Root, record: &RootRecord) -> Read {
    let Some(node) = record.node.map(|id| result.node(id)) else {
        return match record.status {
            // Cancelled before the path was looked up: nothing was read.
            RootStatus::NotScanned if result.info().interrupted => Read::AsPlanned,
            RootStatus::NotScanned => Read::Unproven,
            // Gone or unverifiable.
            _ => Read::Changed,
        };
    };

    match node.object_id() {
        Some(id) if id == root.id => {}
        Some(_) => return Read::Changed,
        None => return Read::Unproven,
    }

    match record.status {
        // A tree of its own. What could not be read in it, itself included,
        // is a gap that the result reports.
        RootStatus::Scanned => Read::AsPlanned,
        // Another root stands for this one, and is itself judged elsewhere.
        // Here only its own directory counts, and it has to have been read.
        RootStatus::Covered | RootStatus::Duplicate
            if node.is_dir() && node.state() == State::Scanned =>
        {
            Read::AsPlanned
        }
        _ => Read::Unproven,
    }
}
