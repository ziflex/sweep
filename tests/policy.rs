//! Cleanup policy over real scans (`Engine<MemFs>`): assessments do not
//! depend on the worker count or the order of requested roots, and the
//! filesystem edge cases a planner must care about (unreadable directories,
//! mount points, hard links, symbolic links) reach the assessment as typed
//! reasons instead of being lost. Policy assessment is pure; nothing here
//! touches the developer's filesystem.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use sweep::classify::{Classification, Locations, classify};
use sweep::policy::{
    AssessError, Assessment, Assessor, Disposition, Precondition, Reason, Registry, Role,
    ToolContext,
};
use sweep::scanner::{CancelToken, Engine, ScanOptions};
use sweep::storage::{NodeId, ScanResult};
use sweep::testkit::MemFs;

fn fixture() -> MemFs {
    let m = MemFs::new();
    m.file("/h/.claude/.credentials.json", 400, 4096)
        .file("/h/.claude/settings.json", 100, 4096)
        .file("/h/.claude/projects/p/s.jsonl", 50_000, 53_248)
        .file("/h/.claude/debug/d.txt", 9_000, 12_288)
        .file("/h/.claude/plugins/cache/m/p/x.js", 1_000, 4096)
        .file("/h/.codex/auth.json", 300, 4096)
        .file("/h/.codex/config.toml", 100, 4096)
        .file("/h/.codex/sessions/2026/12/01/r.jsonl", 70_000, 73_728)
        .file("/h/.codex/state_5.sqlite", 200_000, 200_704)
        .file("/h/.codex/shell_snapshots/s.sh", 2_000, 4096)
        .file("/h/.codex/worktrees/w/.git", 50, 4096)
        .file("/h/.codex/worktrees/w/Cargo.toml", 100, 4096)
        .file("/h/.codex/worktrees/w/src/main.rs", 100, 4096)
        .file("/h/.codex/worktrees/w/target/CACHEDIR.TAG", 10, 4096)
        .file("/h/.codex/worktrees/w/target/debug/w", 900_000, 901_120)
        .file("/h/work/app/Cargo.toml", 100, 4096)
        .file("/h/work/app/src/main.rs", 100, 4096)
        .file("/h/work/app/target/CACHEDIR.TAG", 10, 4096)
        .file("/h/work/app/target/debug/app", 2_000_000, 2_002_944)
        .file("/h/work/app/target/locked/x", 1, 4096)
        .fail_open("/h/work/app/target/locked", libc::EPERM)
        .file("/h/work/lib/Cargo.toml", 100, 4096)
        .file("/h/work/lib/target/CACHEDIR.TAG", 10, 4096)
        .file("/h/work/lib/target/release/lib", 500_000, 503_808)
        .symlink("/h/work/lib/target/release/alias", "/h/.claude")
        .file("/h/work/bin/Cargo.toml", 100, 4096)
        .file("/h/work/bin/target/CACHEDIR.TAG", 10, 4096)
        .file("/h/work/bin/target/debug/bin", 300_000, 303_104)
        .link("/h/work/bin/target/debug/bin", "/h/work/bin/installed")
        .file("/h/work/vol/Cargo.toml", 100, 4096)
        .file("/h/work/vol/target/CACHEDIR.TAG", 10, 4096)
        .file("/h/work/vol/target/disk/f", 1_000, 4096)
        .mount("/h/work/vol/target/disk", 9)
        .file("/h/work/web/package.json", 100, 4096)
        .file("/h/work/web/node_modules/dep/index.js", 40_000, 40_960);
    m
}

fn scan(fs: MemFs, roots: &[&str], workers: usize) -> ScanResult {
    let o = ScanOptions::new(roots.iter().map(PathBuf::from).collect());
    Engine::new(Arc::new(fs), workers)
        .scan(&o, &CancelToken::new(), None)
        .unwrap()
}

fn locations() -> Locations {
    let targets = sweep::targets::resolve(&sweep::targets::Env {
        home: PathBuf::from("/h"),
        getenv: &|_| None,
        read_file: &|_| None,
        probe: None,
    });
    Locations::from_targets(Path::new("/h"), &targets)
}

fn path(res: &ScanResult, id: NodeId) -> String {
    res.node(id).path().to_string_lossy().into_owned()
}

/// An assessment with node ids replaced by paths, so assessments of
/// different scans of the same filesystem compare equal.
fn render(res: &ScanResult, a: &Assessment) -> String {
    let applied: Vec<String> = a
        .applied
        .iter()
        .map(|p| {
            let role = match p.role {
                Role::Direct => "direct".to_owned(),
                Role::Inherited { from } => format!("inherited from {}", path(res, from)),
            };
            format!("{:?}/{:?} {role} -> {:?}", p.policy, p.rule, p.contribution)
        })
        .collect();
    let reasons: Vec<String> = a
        .reasons
        .iter()
        .map(|r| match *r {
            Reason::Inherited { rule, from } => {
                format!("Inherited {{ {rule:?}, from {} }}", path(res, from))
            }
            Reason::Descendants {
                strictest,
                count,
                example,
            } => format!(
                "Descendants {{ {strictest:?}, {count}, {} }}",
                path(res, example)
            ),
            other => format!("{other:?}"),
        })
        .collect();
    format!(
        "{:?} {:?} {:?} {:?} {applied:?} {reasons:?}",
        a.disposition, a.impacts, a.preconditions, a.mechanism
    )
}

/// Every entry of every tree, by path.
fn assess_all(res: &ScanResult, cls: &Classification) -> BTreeMap<String, Assessment> {
    let reg = Registry::builtin().unwrap();
    let tools = ToolContext::unknown();
    let a = Assessor::new(res, cls, &reg, &tools, &|| false).unwrap();
    let mut out = BTreeMap::new();
    for &t in res.trees() {
        res.walk(t, |n| {
            out.insert(path(res, n.id()), a.assess(n.id()));
            true
        });
    }
    out
}

fn rendered(roots: &[&str], workers: usize) -> BTreeMap<String, String> {
    let res = scan(fixture(), roots, workers);
    let cls = classify(&res, &locations(), 1, &|| false).unwrap();
    assess_all(&res, &cls)
        .into_iter()
        .map(|(p, a)| (p, render(&res, &a)))
        .collect()
}

#[test]
fn assessments_do_not_depend_on_workers_or_root_order() {
    let one = rendered(&["/h"], 1);
    assert!(one.len() > 60, "fixture too small: {}", one.len());
    assert_eq!(one, rendered(&["/h"], 8));
    let a = rendered(&["/h/work", "/h", "/h/.codex"], 1);
    assert_eq!(a, rendered(&["/h/.codex", "/h", "/h/work"], 8));
    assert_eq!(a, one, "redundant nested roots change nothing");
}

#[test]
fn filesystem_edge_cases_reach_the_assessment() {
    let res = scan(fixture(), &["/h"], 4);
    let cls = classify(&res, &locations(), 4, &|| false).unwrap();
    let all = assess_all(&res, &cls);
    let at = |p: &str| {
        all.get(p)
            .unwrap_or_else(|| panic!("{p} not scanned: {:?}", all.keys()))
    };
    let has = |p: &str, r: Reason| at(p).reasons.contains(&r);

    // Fully observed build output with its signature: the least restrictive
    // disposition the table offers, and never without live revalidation.
    let lib = at("/h/work/lib/target");
    assert_eq!(lib.disposition, Disposition::Regenerable, "{lib:?}");
    assert!(
        lib.preconditions
            .contains(Precondition::IdentityRevalidated)
    );
    assert!(lib.mechanism.is_some());

    // Unreadable directory inside: the absence of protected content is not
    // established (invariant 5).
    let app = at("/h/work/app/target");
    assert!(has("/h/work/app/target", Reason::Incomplete), "{app:?}");
    assert!(app.disposition.at_least(Disposition::Conditional) == app.disposition);
    assert_ne!(app.disposition, Disposition::Regenerable);
    assert!(
        app.preconditions
            .contains(Precondition::ObservationComplete)
    );
    assert!(
        app.preconditions
            .contains(Precondition::NoProtectedDescendants)
    );
    // The unreadable directory itself has metadata (only its listing
    // failed): its inherited label is qualified, never regenerable.
    let locked = at("/h/work/app/target/locked");
    assert_eq!(locked.disposition, Disposition::Conditional, "{locked:?}");
    assert!(has("/h/work/app/target/locked", Reason::Incomplete));
    assert!(
        locked
            .preconditions
            .contains(Precondition::ObservationComplete)
    );

    // Another filesystem below: not examined, so not regenerable.
    let vol = at("/h/work/vol/target");
    assert_ne!(vol.disposition, Disposition::Regenerable, "{vol:?}");
    assert!(
        vol.preconditions
            .contains(Precondition::ObservationComplete)
    );
    let disk = at("/h/work/vol/target/disk");
    assert!(
        disk.reasons
            .iter()
            .any(|r| matches!(r, Reason::NotExamined { .. } | Reason::MountPoint)),
        "{disk:?}"
    );
    assert!(!disk.disposition.is_affirmative());

    // Hard link out of the build directory: removal may free less.
    assert!(
        has("/h/work/bin/target", Reason::SharedAllocations),
        "{:?}",
        at("/h/work/bin/target")
    );
    assert!(has(
        "/h/work/bin/target/debug/bin",
        Reason::SharedAllocations
    ));

    // A symbolic link describes only the link, never its target.
    assert!(has(
        "/h/work/lib/target/release/alias",
        Reason::SymbolicLink
    ));

    // Credentials are protected wherever they are, and so is every ancestor.
    for p in [
        "/h/.claude/.credentials.json",
        "/h/.claude",
        "/h/.codex/auth.json",
        "/h/.codex",
        "/h",
    ] {
        assert_eq!(at(p).disposition, Disposition::Protected, "{p}");
    }

    // The agent worktree is conditional on its git state, never more.
    let wt = at("/h/.codex/worktrees/w");
    assert_eq!(wt.disposition, Disposition::Conditional, "{wt:?}");
    assert!(wt.preconditions.contains(Precondition::WorktreeClean));
    assert!(wt.preconditions.contains(Precondition::LossAcknowledged));

    // Global invariants over every entry.
    for (p, a) in &all {
        if a.disposition.is_affirmative() {
            assert!(
                a.preconditions.contains(Precondition::IdentityRevalidated),
                "{p}"
            );
        } else {
            assert!(a.mechanism.is_none(), "{p}");
        }
        if a.impacts.has_loss() {
            assert!(
                a.preconditions.contains(Precondition::LossAcknowledged),
                "{p}"
            );
        }
        if a.disposition == Disposition::Unknown {
            assert!(!a.reasons.is_empty(), "{p}: unknown without a reason");
        }
    }
}

#[test]
fn a_classification_of_another_scan_is_rejected() {
    let a = scan(fixture(), &["/h"], 2);
    let b = scan(fixture(), &["/h/work"], 2);
    let cls = classify(&b, &locations(), 2, &|| false).unwrap();
    let reg = Registry::builtin().unwrap();
    let tools = ToolContext::unknown();
    assert_eq!(
        Assessor::new(&a, &cls, &reg, &tools, &|| false).err(),
        Some(AssessError::Mismatch)
    );
}
