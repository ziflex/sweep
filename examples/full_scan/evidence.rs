//! Machine-readable evidence for this study's measurements (SCOPE.2). Not a
//! product format: only docs/research/full-scan/measure.py reads it, and
//! `sweep`'s JSON does not change.

use crate::pass::{Outcome, Pass};
use crate::plan::Planned;
use crate::scope::{Plan, Root};
use serde_json::{Value, json};
use std::path::Path;
use sweep::storage::{RootStatus, Stats};

/// The plan and every pass, with exact counts. A pass that scanned nothing
/// has no roots or figures.
pub fn document(planned: &Planned, passes: &[Pass]) -> Value {
    let plan = &planned.plan;
    let skipped: Vec<Value> = plan
        .skipped
        .iter()
        .map(|s| {
            json!({"path": path(&s.path), "fs_type": s.fs_type, "reason": s.reason.to_string()})
        })
        .collect();

    json!({
        "study": "SCOPE.2",
        "plan": {
            "roots": plan.roots.iter().map(root).collect::<Vec<_>>(),
            "skipped": skipped,
            "covers_root": plan.covers_root(),
            "leaves_out_home": plan.leaves_out_home(),
            "home_unknown": planned.home.as_ref().err().map(ToString::to_string),
            "unseen": plan.unseen(),
        },
        "passes": passes.iter().map(|p| pass(plan, p)).collect::<Vec<_>>(),
        "exit_code": Outcome::of(passes).exit_code(),
    })
}

fn pass(plan: &Plan, p: &Pass) -> Value {
    let paths = |roots: &[Root]| roots.iter().map(|r| path(&r.path)).collect::<Vec<_>>();
    let mut seen = json!({
        "interrupted": p.interrupted(),
        "as_planned": p.as_planned(),
        "withheld": paths(&p.withheld),
        "changed": paths(&p.changed),
        "uncertain": paths(&p.uncertain),
    });
    let Some(result) = &p.result else {
        return seen;
    };
    let roots: Vec<Value> = p
        .scanned(plan)
        .map(|(root, record)| {
            let node = record.node.map(|id| result.node(id));
            let own = record.status == RootStatus::Scanned;
            // A root without a tree of its own names the directory that was
            // read for it. Its figures are part of that one's.
            let at = node.filter(|_| !own && p.holds(root));

            json!({
                "path": path(&root.path),
                "status": record.status.as_str(),
                "state": node.map(|n| n.state().as_str()),
                "device": node.map(|n| n.file_id().dev),
                "inode": node.map(|n| n.file_id().ino),
                "measured_at": at.map(|n| path(&n.path())),
                "figures": node.filter(|_| own).map(|n| figures(&n.stats())),
            })
        })
        .collect();
    let gaps: Vec<Value> = plan
        .unexplained(result)
        .iter()
        .map(|gap| path(gap))
        .collect();

    seen["complete"] = json!(result.complete());
    seen["roots"] = json!(roots);
    seen["figures"] = figures(result.totals());
    seen["gaps"] = json!(gaps);
    seen
}

fn root(r: &Root) -> Value {
    json!({
        "path": path(&r.path),
        "fs_type": r.fs_type,
        "source": r.device,
        "mount": r.mount,
        "device": r.id.dev,
        "inode": r.id.ino,
    })
}

fn figures(s: &Stats) -> Value {
    json!({"entries": s.entries(), "unique_bytes": s.unique, "unreadable": s.unreadable})
}

/// A string, or the bytes of a name that is not UTF-8. Never an
/// approximation.
fn path(p: &Path) -> Value {
    match p.to_str() {
        Some(text) => json!(text),
        None => json!(p.as_os_str().as_encoded_bytes()),
    }
}
