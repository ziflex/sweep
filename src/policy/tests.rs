//! Behavioural tests of policy resolution on in-memory scan results
//! (`classify::fixture`): no filesystem access, no processes. The P-numbers
//! refer to the scenarios of docs/policy.md, *Test matrix*.

use super::model::Claim::{Consequences, Layout, Regeneration, RemovalScope};
use super::model::Disposition::*;
use super::model::EvidenceStatus::{Conventional, Documented};
use super::model::Precondition as P;
use super::*;
use crate::classify::fixture::*;
use crate::classify::model::{Kind, Provenance};
use crate::classify::{Classification, Locations, classify, find_node, rules};

/// The fixture locations with target `id` moved to `at`.
fn moved(id: &'static str, at: &[u8]) -> Locations {
    let mut l = locations();
    l.targets.retain(|(t, _, _)| *t != id);
    l.targets
        .push((id, at.to_vec(), crate::targets::Source::Env));
    l
}

fn claude_home_at(at: &[u8]) -> Locations {
    moved("ai.claude.home", at)
}
use crate::storage::{NodeId, ScanResult, State};

// ---------------------------------------------------------------------
// Helpers

fn builtin() -> Registry {
    // The built-in table is fixed. Give each fixture its own lookup vector
    // without revalidating the same rule bindings for every assessment.
    static TEMPLATE: std::sync::LazyLock<Registry> =
        std::sync::LazyLock::new(|| Registry::builtin().expect("valid built-in table"));
    TEMPLATE.clone()
}

fn assessor<'a>(
    res: &'a ScanResult,
    c: &'a Classification,
    reg: &'a Registry,
    tools: &'a ToolContext,
) -> Assessor<'a> {
    Assessor::new(res, c, reg, tools, &cancel_never).unwrap()
}

/// Assessment of `path` with the built-in registry and unknown versions.
fn assess(res: &ScanResult, path: &str) -> Assessment {
    let c = run(res);
    let reg = builtin();
    let tools = ToolContext::unknown();
    assessor(res, &c, &reg, &tools).assess(node(res, path))
}

fn assess_in(res: &ScanResult, c: &Classification, reg: &Registry, path: &str) -> Assessment {
    let tools = ToolContext::unknown();
    assessor(res, c, reg, &tools).assess(node(res, path))
}

fn has(a: &Assessment, f: impl Fn(&Reason) -> bool) -> bool {
    a.reasons.iter().any(f)
}

fn policy_ids(reg: &Registry, a: &Assessment) -> Vec<&'static str> {
    a.applied.iter().map(|x| reg.get(x.policy).id).collect()
}

fn rule(id: &str) -> crate::classify::model::RuleId {
    rules::by_id(id).unwrap_or_else(|| panic!("no rule {id}"))
}

/// Documented, release-independent evidence of every claim.
const DOC: EvidenceRef = EvidenceRef::new(
    Documented,
    "cargo-book",
    &[Layout, Consequences, Regeneration, RemovalScope],
)
.applies(Applicability::Independent {
    basis: "cargo-book",
});
const CONV: EvidenceRef =
    EvidenceRef::new(Conventional, "electron-convention", &[Layout, Consequences]);

/// Every affirmative assessment carries live revalidation, none is without
/// preconditions, and a native capability needs everything the invariants
/// of docs/policy.md list (resolved unit, local effects, affirmative and
/// fully qualified evidence, complete observation).
fn check_invariants(a: &Assessment) {
    if a.disposition.is_affirmative() {
        assert!(!a.preconditions.is_empty(), "{a:?}");
        assert!(a.preconditions.contains(P::IdentityRevalidated), "{a:?}");
    }
    if a.impacts.has_loss() {
        assert!(a.preconditions.contains(P::LossAcknowledged), "{a:?}");
    }
    if a.disposition == Unknown {
        assert!(a.impacts.contains(Impact::UnknownConsequences), "{a:?}");
    }
    if !a.unit.is_resolved() {
        assert_eq!(a.capability, Capability::Unsupported, "{a:?}");
        assert!(a.effects.contains(Effect::Unbounded), "{a:?}");
    }
    if matches!(a.disposition, Protected | Unknown) {
        assert_eq!(a.capability, Capability::Unsupported, "{a:?}");
    }
    if a.disposition == Retain {
        assert_ne!(a.capability, Capability::Native, "{a:?}");
    }
    if a.capability == Capability::Native {
        assert!(a.disposition.is_affirmative(), "{a:?}");
        assert!(a.unit.is_resolved(), "{a:?}");
        assert!(a.effects.is_local(), "{a:?}");
        assert!(a.preconditions.contains(P::IdentityRevalidated), "{a:?}");
        assert!(!a.applied.is_empty(), "{a:?}");
        let member = matches!(a.unit, CleanupUnit::File | CleanupUnit::Subtree);
        for r in &a.reasons {
            let bad = match r {
                Reason::Inherited { .. } => !member,
                Reason::Incomplete
                | Reason::NotExamined { .. }
                | Reason::NoMetadata
                | Reason::MountPoint
                | Reason::Inferred { .. }
                | Reason::Ambiguous { .. }
                | Reason::Contextual { .. }
                | Reason::WeakEvidence { .. }
                | Reason::UnknownVersion { .. }
                | Reason::VersionUnqualified { .. }
                | Reason::NoReleaseCorrespondence { .. }
                | Reason::EnclosingUnit { .. }
                | Reason::DuplicateObservation { .. }
                | Reason::InconsistentAttachment { .. }
                | Reason::FilesystemBoundary { .. }
                | Reason::NoPolicy { .. }
                | Reason::Unclassified => true,
                _ => false,
            };
            assert!(!bad, "native despite {r:?}: {a:?}");
        }
    }
}

fn rust_target(fx: &mut Fx, at: &str, signed: bool) {
    fx.file(format!("{at}/Cargo.toml").as_bytes(), 1)
        .file(format!("{at}/target/debug/app").as_bytes(), 900);
    if signed {
        fx.file(format!("{at}/target/CACHEDIR.TAG").as_bytes(), 1)
            .file(format!("{at}/target/.rustc_info.json").as_bytes(), 1);
    }
}

// ---------------------------------------------------------------------
// P1–P16

#[test]
fn p1_recognized_artifact_without_policy_is_unknown() {
    let mut fx = Fx::new(HOME);
    fx.file(b".claude/mystery/x", 5)
        .file(b".cargo/registry/cache/c.crate", 50);
    let res = fx.build();
    for (path, r) in [
        ("/Users/u/.claude", "claude.home"),
        ("/Users/u/.cargo/registry", "rust.registry"),
    ] {
        let a = assess(&res, path);
        assert_eq!(a.disposition, Unknown, "{path}");
        assert!(
            has(&a, |x| *x == Reason::NoPolicy { rule: rule(r) }),
            "{a:?}"
        );
        assert!(a.impacts.contains(Impact::UnknownConsequences));
        check_invariants(&a);
    }
    // Negative control: the same recognized entry with a qualified policy
    // is assessed by that policy, so it was the absence of a policy that
    // made it unknown.
    static T: &[Policy] = &[Policy::new("t", &["claude.home"], Regenerable)
        .requires(&[P::IdentityRevalidated])
        .evidence(&[DOC])];
    let reg = Registry::new(T).unwrap();
    let c = run(&res);
    let a = assess_in(&res, &c, &reg, "/Users/u/.claude");
    assert_eq!(a.disposition, Regenerable);
    check_invariants(&a);
}

#[test]
fn p2_qualified_regenerable_artifact() {
    let mut fx = Fx::new(HOME);
    rust_target(&mut fx, "p", true);
    let res = fx.build();
    let a = assess(&res, "/Users/u/p/target");
    assert_eq!(a.disposition, Regenerable, "{a:?}");
    assert_eq!(a.capability, Capability::Native, "{a:?}");
    assert_eq!(a.unit, CleanupUnit::Artifact);
    assert!(a.preconditions.contains(P::IdentityRevalidated));
    assert!(a.preconditions.contains(P::AppStopped));
    assert!(a.impacts.contains(Impact::ExpensiveRecomputation));
    check_invariants(&a);
    // Negative control: without the tool's own signature files the label is
    // only inferred, and so is the assessment.
    let mut fx = Fx::new(HOME);
    rust_target(&mut fx, "p", false);
    let res = fx.build();
    let a = assess(&res, "/Users/u/p/target");
    assert_eq!(a.disposition, Conditional, "{a:?}");
    assert!(a.preconditions.contains(P::ClassificationConfirmed));
    assert!(has(&a, |r| matches!(r, Reason::Inferred { .. })));
    assert_eq!(a.capability, Capability::Unsupported);
    check_invariants(&a);
}

#[test]
fn p3_protected_credentials_and_configuration() {
    let mut fx = Fx::new(HOME);
    fx.file(b".claude/.credentials.json", 1)
        .file(b".claude/settings.json", 1)
        .file(b".claude/debug/s.txt", 10)
        .file(b".codex/auth.json", 1)
        .file(b".codex/config.toml", 1);
    let res = fx.build();
    for p in [
        "/Users/u/.claude/.credentials.json",
        "/Users/u/.claude/settings.json",
        "/Users/u/.codex/auth.json",
        "/Users/u/.codex/config.toml",
    ] {
        let a = assess(&res, p);
        assert_eq!(a.disposition, Protected, "{p}");
        assert!(a.preconditions.contains(P::LossAcknowledged));
        assert_eq!(a.capability, Capability::Unsupported);
        check_invariants(&a);
    }
    // The tool home has no policy of its own, but its protected contents
    // make it protected, with the first of them in path order as example.
    let a = assess(&res, "/Users/u/.claude");
    assert_eq!(a.disposition, Protected);
    let ex = node(&res, "/Users/u/.claude/.credentials.json");
    assert!(
        has(&a, |r| matches!(
            r,
            Reason::Descendants { strictest: Protected, count: 2, example } if *example == ex
        )),
        "{a:?}"
    );
}

#[test]
fn personal_folders_named_by_user_dirs_are_protected_on_linux() {
    let mut fx = Fx::new(LINUX_HOME);
    fx.file(b"Docs/report.txt", 4)
        .file(b"Bilder/a.png", 4)
        .file(b"Documents/notes.txt", 4)
        .file(b".cache/app/blob", 4);
    let res = fx.build();
    let c = classify(&res, &linux_locations(), 1, &cancel_never).unwrap();
    let reg = builtin();
    for p in ["/home/u/Docs", "/home/u/Bilder"] {
        let a = assess_in(&res, &c, &reg, p);
        assert_eq!(a.disposition, Protected, "{p}: {a:?}");
        assert_eq!(policy_ids(&reg, &a), ["personal-data.xdg"], "{p}");
        assert!(a.preconditions.contains(P::LossAcknowledged));
        assert_eq!(a.capability, Capability::Unsupported);
        check_invariants(&a);
    }
    // The home directory holds them, so it is protected too.
    let a = assess_in(&res, &c, &reg, "/home/u");
    assert_eq!(a.disposition, Protected, "{a:?}");
    // Negative controls: a folder with a macOS personal name is not
    // personal on Linux without user-dirs.dirs, and the XDG cache has no
    // policy.
    for p in ["/home/u/Documents", "/home/u/.cache"] {
        let a = assess_in(&res, &c, &reg, p);
        assert_eq!(a.disposition, Unknown, "{p}: {a:?}");
        assert!(policy_ids(&reg, &a).is_empty(), "{p}");
        check_invariants(&a);
    }
}

#[test]
fn p4_ambiguous_classification_is_never_affirmative() {
    let mut fx = Fx::new(HOME);
    fx.file(b"mix/Cargo.toml", 1)
        .file(b"mix/pom.xml", 1)
        .file(b"mix/target/CACHEDIR.TAG", 1)
        .file(b"mix/target/z", 30)
        .file(b"loose/node_modules/x/index.js", 3);
    let res = fx.build();
    for p in ["/Users/u/mix/target", "/Users/u/loose/node_modules"] {
        let a = assess(&res, p);
        assert_eq!(a.disposition, Unknown, "{p}: {a:?}");
        check_invariants(&a);
    }
    // Even when every alternative is bound to a regenerable policy, the
    // ambiguity keeps the assessment unknown.
    static T: &[Policy] = &[
        Policy::new("t", &["rust.target", "jvm.maven-target"], Regenerable)
            .requires(&[P::IdentityRevalidated])
            .evidence(&[DOC]),
    ];
    let reg = Registry::new(T).unwrap();
    let c = run(&res);
    let a = assess_in(&res, &c, &reg, "/Users/u/mix/target");
    assert_eq!(a.disposition, Unknown, "{a:?}");
    assert!(has(&a, |r| matches!(r, Reason::Ambiguous { .. })));
}

#[test]
fn p5_conflicting_policies_resolve_conservatively() {
    let mut fx = Fx::new(HOME);
    fx.file(b"mix/Cargo.toml", 1)
        .file(b"mix/pom.xml", 1)
        .file(b"mix/target/z", 30);
    let res = fx.build();
    static T: &[Policy] = &[
        Policy::new("a", &["rust.target"], Regenerable)
            .capability(Capability::Native)
            .requires(&[P::IdentityRevalidated])
            .evidence(&[DOC]),
        Policy::new("b", &["jvm.maven-target"], Conditional)
            .capability(Capability::Native)
            .requires(&[P::IdentityRevalidated])
            .evidence(&[DOC]),
    ];
    let reg = Registry::new(T).unwrap();
    let c = run(&res);
    let a = assess_in(&res, &c, &reg, "/Users/u/mix/target");
    assert_eq!(a.disposition, Unknown);
    assert!(has(&a, |r| matches!(r, Reason::Conflict { .. })), "{a:?}");
    assert_eq!(a.capability, Capability::Unsupported);

    // Complementary labels (a build directory inside an agent worktree):
    // the stricter one wins, and the build directory is a unit of its own
    // inside the worktree unit: never native.
    let mut fx = Fx::new(HOME);
    fx.file(b"repo/Cargo.toml", 1)
        .file(b"repo/.claude/worktrees/w/.git", 1)
        .file(b"repo/.claude/worktrees/w/Cargo.toml", 1)
        .file(b"repo/.claude/worktrees/w/target/CACHEDIR.TAG", 1)
        .file(b"repo/.claude/worktrees/w/target/.rustc_info.json", 1)
        .file(b"repo/.claude/worktrees/w/target/debug/x", 10);
    let res = fx.build();
    let a = assess(&res, "/Users/u/repo/.claude/worktrees/w/target");
    assert_eq!(a.disposition, Conditional, "{a:?}");
    assert_ne!(a.capability, Capability::Native, "{a:?}");
    assert_eq!(a.unit, CleanupUnit::Artifact);
    let w = node(&res, "/Users/u/repo/.claude/worktrees/w");
    assert!(
        has(&a, |r| *r == Reason::EnclosingUnit { unit: w }),
        "{a:?}"
    );
    assert!(has(&a, |r| matches!(r, Reason::Conflict { .. })));
    assert!(a.preconditions.contains(P::WorktreeClean));
    check_invariants(&a);
}

#[test]
fn p6_inherited_classification_is_never_regenerable() {
    let mut fx = Fx::new(HOME);
    rust_target(&mut fx, "p", true);
    let res = fx.build();
    let reg = builtin();
    let c = run(&res);
    for p in ["/Users/u/p/target/debug", "/Users/u/p/target/debug/app"] {
        let a = assess_in(&res, &c, &reg, p);
        assert_eq!(a.disposition, Conditional, "{p}: {a:?}");
        assert!(has(&a, |r| matches!(r, Reason::Inherited { .. })));
        // A part of a whole artifact: removing it alone can leave the tool
        // inconsistent.
        assert!(a.impacts.contains(Impact::ApplicationInconsistency));
        assert_eq!(policy_ids(&reg, &a), vec!["rust.target"]);
        // ... and never a unit of its own (A7).
        let target = node(&res, "/Users/u/p/target");
        assert_eq!(
            a.unit,
            CleanupUnit::Unresolved(Boundary::WithinUnit { unit: target })
        );
        assert_eq!(a.capability, Capability::Unsupported);
        check_invariants(&a);
    }
    // An inherited label from an inferred provider needs confirmation too.
    let mut fx = Fx::new(HOME);
    rust_target(&mut fx, "p", false);
    let res = fx.build();
    let a = assess(&res, "/Users/u/p/target/debug/app");
    assert!(
        a.preconditions.contains(P::ClassificationConfirmed),
        "{a:?}"
    );
}

#[test]
fn p7_contextual_labels_never_qualify_the_enclosing_artifact() {
    // Scans rooted inside, and at, a regenerable location whose anchor is
    // outside the scan.
    for root in [
        &b"/Users/u/.codex/cache/codex_apps_tools"[..],
        &b"/Users/u/.codex/cache"[..],
    ] {
        let mut fx = Fx::new(root);
        fx.file(b"t.json", 4);
        let res = fx.build();
        let p = std::str::from_utf8(root).unwrap();
        let c = run(&res);
        let e = c.primary(&res, node(&res, p)).unwrap().unwrap();
        assert_ne!(e.provenance, Provenance::Observed, "{p}");
        let reg = builtin();
        let a = assess_in(&res, &c, &reg, p);
        assert_eq!(a.disposition, Unknown, "{p}: {a:?}");
        assert!(has(&a, |r| matches!(r, Reason::Contextual { .. })));
        check_invariants(&a);
    }
    // Restrictive policies still apply to context: a transcript scanned
    // alone is retained.
    let mut fx = Fx::new(b"/Users/u/.codex/sessions/2026");
    fx.file(b"r.jsonl", 4);
    let res = fx.build();
    let a = assess(&res, "/Users/u/.codex/sessions/2026");
    assert_eq!(a.disposition, Retain, "{a:?}");
}

/// Evidence read for exactly one pre-release of a tool (`cargo
/// 1.2.0-beta.3`), establishing every claim.
const BETA: Applicability = Applicability::Exact {
    tool: "cargo",
    releases: &[Release::pre(Version::new(1, 2, 0), "beta.3")],
};

#[test]
fn p8_unknown_tool_version_requires_establishing_it() {
    static T: &[Policy] = &[Policy::new("t", &["rust.target"], Regenerable)
        .requires(&[P::IdentityRevalidated])
        .evidence(&[EvidenceRef::new(
            Documented,
            "cargo-book",
            &[Layout, Consequences, Regeneration],
        )
        .applies(BETA)])];
    let reg = Registry::new(T).unwrap();
    let mut fx = Fx::new(HOME);
    rust_target(&mut fx, "p", true);
    let res = fx.build();
    let c = run(&res);
    let n = node(&res, "/Users/u/p/target");
    let unknown = ToolContext::unknown();
    let a = assessor(&res, &c, &reg, &unknown).assess(n);
    assert_eq!(a.disposition, Conditional, "{a:?}");
    assert!(a.preconditions.contains(P::ToolVersionEstablished));
    assert!(has(&a, |r| matches!(r, Reason::UnknownVersion { .. })));
    check_invariants(&a);

    // Exactly the release the evidence applies to (A14): regenerable, but
    // no native approach, since nothing establishes the removal scope (A1).
    let inside = ToolContext::unknown()
        .with_release("cargo", ToolRelease::pre(Version::new(1, 2, 0), "beta.3"));
    let a = assessor(&res, &c, &reg, &inside).assess(n);
    assert_eq!(a.disposition, Regenerable, "{a:?}");
    assert_eq!(a.capability, Capability::Unsupported, "{a:?}");
    assert!(!a.preconditions.contains(P::ToolVersionEstablished));
    check_invariants(&a);

    // Neighbouring releases are not the observed one.
    for other in [
        ToolRelease::new(Version::new(1, 2, 0)),
        ToolRelease::new(Version::new(1, 2, 1)),
        ToolRelease::pre(Version::new(1, 2, 0), "beta.4"),
        ToolRelease::new(Version::new(1, 3, 0)),
        ToolRelease::new(Version::new(1, 1, 9)),
    ] {
        let t = ToolContext::unknown().with_release("cargo", other.clone());
        let a = assessor(&res, &c, &reg, &t).assess(n);
        assert_eq!(a.disposition, Unknown, "{other:?}: {a:?}");
        assert!(has(&a, |r| matches!(r, Reason::VersionUnqualified { .. })));
        assert_eq!(a.capability, Capability::Unsupported);
        check_invariants(&a);
    }
}

#[test]
fn b5_source_without_release_correspondence_never_qualifies_a_release() {
    // The Codex research was read at a revision that no release is
    // established to correspond to: whatever release is installed, the
    // regenerable cache policy stays conditional and has no native
    // approach, and the reason says why (not "unknown version").
    let mut fx = Fx::new(HOME);
    fx.file(b".codex/cache/codex_apps_tools/t.json", 4)
        .file(b".codex/skills/.system/s/SKILL.md", 4);
    let res = fx.build();
    let c = run(&res);
    let reg = builtin();
    for t in [
        ToolContext::unknown(),
        codex_release(),
        ToolContext::unknown().with_version("codex", Version::new(0, 174, 0)),
    ] {
        for path in ["/Users/u/.codex/cache", "/Users/u/.codex/skills/.system"] {
            let a = assessor(&res, &c, &reg, &t).assess(node(&res, path));
            assert_eq!(a.disposition, Conditional, "{path} {t:?}: {a:?}");
            assert_eq!(a.capability, Capability::Unsupported, "{path}: {a:?}");
            assert!(
                has(&a, |r| matches!(r, Reason::NoReleaseCorrespondence { .. })),
                "{path}: {a:?}"
            );
            assert!(!has(&a, |r| matches!(r, Reason::UnknownVersion { .. })));
            check_invariants(&a);
        }
    }
    // The table states the artifact's assessment and keeps it apart from
    // capability: still regenerable, no approach of sweep's own.
    let p = reg.policy_for(rule("codex.system-skills")).unwrap().1;
    assert_eq!(
        (p.disposition, p.capability),
        (Regenerable, Capability::Unsupported)
    );
}

// ---------------------------------------------------------------------
// Joint evidence qualification (B1–B4): an individual item must establish
// the claim, for the rule's family, strongly enough and for the
// established release, all at once.

const CARGO_A: Applicability = Applicability::Exact {
    tool: "cargo",
    releases: &[Release::new(Version::new(1, 0, 0))],
};
const CARGO_B: Applicability = Applicability::Exact {
    tool: "cargo",
    releases: &[Release::new(Version::new(2, 0, 0))],
};
const ALL_CLAIMS: &[super::model::Claim] = &[Layout, Consequences, Regeneration, RemovalScope];

fn cargo_at(v: Version) -> ToolContext {
    ToolContext::unknown().with_version("cargo", v)
}

fn target_with(reg: &Registry, tools: &ToolContext) -> Assessment {
    let mut fx = Fx::new(HOME);
    rust_target(&mut fx, "p", true);
    let res = fx.build();
    let c = run(&res);
    let a = assessor(&res, &c, reg, tools).assess(node(&res, "/Users/u/p/target"));
    check_invariants(&a);
    a
}

#[test]
fn b1_strong_evidence_for_the_established_release_qualifies() {
    static T: &[Policy] = &[Policy::new("t", &["rust.target"], Regenerable)
        .capability(Capability::Native)
        .requires(&[P::IdentityRevalidated])
        .evidence(&[EvidenceRef::new(Documented, "cargo-book", ALL_CLAIMS).applies(CARGO_A)])];
    let reg = Registry::new(T).unwrap();
    let a = target_with(&reg, &cargo_at(Version::new(1, 0, 0)));
    assert_eq!(
        (a.disposition, a.capability),
        (Regenerable, Capability::Native),
        "{a:?}"
    );
    // Negative control: the same item for another release qualifies nothing.
    let a = target_with(&reg, &cargo_at(Version::new(2, 0, 0)));
    assert_eq!(a.disposition, Unknown, "{a:?}");
    assert!(has(&a, |r| matches!(r, Reason::VersionUnqualified { .. })));
}

#[test]
fn b2_strong_inapplicable_and_weak_applicable_evidence_do_not_combine() {
    static T: &[Policy] = &[Policy::new("t", &["rust.target"], Regenerable)
        .capability(Capability::Native)
        .requires(&[P::IdentityRevalidated])
        .evidence(&[
            EvidenceRef::new(Documented, "cargo-book", ALL_CLAIMS).applies(CARGO_A),
            EvidenceRef::new(Conventional, "electron-convention", ALL_CLAIMS).applies(CARGO_B),
        ])];
    let reg = Registry::new(T).unwrap();
    // Release B: the strong item is for A, the item for B is weak. Before
    // Task 4b this was regenerable and native.
    let a = target_with(&reg, &cargo_at(Version::new(2, 0, 0)));
    assert_ne!(a.capability, Capability::Native, "{a:?}");
    assert_eq!(a.disposition, Unknown, "{a:?}");
    // Known, but no strong item applies: the diagnosis is the release.
    assert!(
        has(&a, |r| matches!(r, Reason::VersionUnqualified { .. })),
        "{a:?}"
    );
    // Release A: the strong item applies on its own.
    let a = target_with(&reg, &cargo_at(Version::new(1, 0, 0)));
    assert_eq!(a.capability, Capability::Native, "{a:?}");
    // Unknown release: the strong item cannot be applied.
    let a = target_with(&reg, &ToolContext::unknown());
    assert!(
        has(&a, |r| matches!(r, Reason::UnknownVersion { .. })),
        "{a:?}"
    );
    assert!(a.preconditions.contains(P::ToolVersionEstablished));
    assert_eq!(a.capability, Capability::Unsupported);
}

#[test]
fn b3_applicable_evidence_for_another_claim_does_not_qualify_removal_scope() {
    // For release A only layout and consequences are established; the
    // removal scope is established for release B. Native needs the removal
    // scope from one item that applies to A.
    static T: &[Policy] = &[Policy::new("t", &["rust.target"], Conditional)
        .capability(Capability::Native)
        .requires(&[P::IdentityRevalidated])
        .evidence(&[
            EvidenceRef::new(Documented, "cargo-book", &[Layout, Consequences]).applies(CARGO_A),
            EvidenceRef::new(Documented, "cargo-book", &[RemovalScope]).applies(CARGO_B),
        ])];
    let reg = Registry::new(T).unwrap();
    let a = target_with(&reg, &cargo_at(Version::new(1, 0, 0)));
    assert_eq!(a.disposition, Conditional, "{a:?}");
    assert_eq!(a.capability, Capability::Unsupported, "{a:?}");
    assert!(
        has(&a, |r| matches!(r, Reason::VersionUnqualified { .. })),
        "{a:?}"
    );
    // Release B has the removal scope but not the consequences: the
    // disposition itself is unqualified.
    let a = target_with(&reg, &cargo_at(Version::new(2, 0, 0)));
    assert_eq!(a.disposition, Unknown, "{a:?}");
    assert_eq!(a.capability, Capability::Unsupported);
}

#[test]
fn b4_evidence_of_another_tool_family_does_not_qualify() {
    // Strong, applicable evidence about Claude Code rules says nothing
    // about a Rust rule; only the conventional item speaks about it.
    static T: &[Policy] = &[Policy::new("t", &["rust.target"], Conditional)
        .requires(&[P::IdentityRevalidated])
        .evidence(&[
            EvidenceRef::new(Documented, "cargo-book", ALL_CLAIMS)
                .family(crate::classify::model::Ecosystem::Claude)
                .applies(CARGO_A),
            EvidenceRef::new(Conventional, "electron-convention", &[Layout, Consequences]),
        ])];
    let reg = Registry::new(T).unwrap();
    let a = target_with(&reg, &cargo_at(Version::new(1, 0, 0)));
    assert!(
        has(&a, |r| matches!(r, Reason::WeakEvidence { .. })),
        "{a:?}"
    );
    assert!(a.preconditions.contains(P::LayoutVerified));
    assert_eq!(a.capability, Capability::Unsupported);
    // The registry refuses a native capability on that basis.
    static N: &[Policy] = &[Policy::new("t", &["rust.target"], Conditional)
        .capability(Capability::Native)
        .requires(&[P::IdentityRevalidated])
        .evidence(&[
            EvidenceRef::new(Documented, "cargo-book", ALL_CLAIMS)
                .family(crate::classify::model::Ecosystem::Claude)
                .applies(CARGO_A),
            EvidenceRef::new(Conventional, "electron-convention", &[Layout, Consequences]),
        ])];
    assert!(matches!(
        Registry::new(N).unwrap_err(),
        RegistryError::NativeWithoutRemovalEvidence { .. }
    ));
}

#[test]
fn registry_judges_strength_and_applicability_on_the_same_item() {
    // Strong removal-scope evidence without stated applicability next to
    // weak evidence with it: rejected for native.
    static A: &[Policy] = &[Policy::new("t", &["rust.target"], Conditional)
        .capability(Capability::Native)
        .requires(&[P::IdentityRevalidated])
        .evidence(&[
            EvidenceRef::new(Documented, "cargo-book", ALL_CLAIMS),
            EvidenceRef::new(Conventional, "electron-convention", ALL_CLAIMS).applies(CARGO_B),
        ])];
    assert!(matches!(
        Registry::new(A).unwrap_err(),
        RegistryError::NativeWithoutRemovalEvidence { .. }
    ));
    // A source revision without established correspondence never
    // qualifies a release, so it cannot carry a native capability.
    static B: &[Policy] = &[Policy::new("t", &["rust.target"], Conditional)
        .capability(Capability::Native)
        .requires(&[P::IdentityRevalidated])
        .evidence(&[EvidenceRef::new(
            super::model::EvidenceStatus::SourceConfirmed,
            "cargo-book",
            ALL_CLAIMS,
        )
        .applies(Applicability::Pinned {
            tool: "cargo",
            revision: "0000000",
            correspondence: Correspondence::Unestablished,
        })])];
    assert!(matches!(
        Registry::new(B).unwrap_err(),
        RegistryError::NativeWithoutRemovalEvidence { .. }
    ));
    // An established correspondence (a release record among the policy's
    // own evidence) does.
    static C: &[Policy] = &[Policy::new("t", &["rust.target"], Conditional)
        .capability(Capability::Native)
        .requires(&[P::IdentityRevalidated])
        .evidence(&[EvidenceRef::new(
            super::model::EvidenceStatus::SourceConfirmed,
            "cargo-book",
            ALL_CLAIMS,
        )
        .applies(Applicability::Pinned {
            tool: "cargo",
            revision: "0000000",
            correspondence: Correspondence::Established {
                releases: &[Release::new(Version::new(1, 0, 0))],
                basis: "cargo-book",
            },
        })])];
    let reg = Registry::new(C).unwrap();
    let a = target_with(&reg, &cargo_at(Version::new(1, 0, 0)));
    assert_eq!(a.capability, Capability::Native, "{a:?}");
    let a = target_with(&reg, &cargo_at(Version::new(1, 0, 1)));
    assert_eq!(a.capability, Capability::Unsupported, "{a:?}");
    // A basis that is not among the policy's evidence.
    static D: &[Policy] = &[Policy::new("t", &["rust.target"], Conditional)
        .requires(&[P::IdentityRevalidated])
        .evidence(&[EvidenceRef::new(Documented, "cargo-book", ALL_CLAIMS)
            .applies(Applicability::Independent { basis: "npm-docs" })])];
    assert!(matches!(
        Registry::new(D).unwrap_err(),
        RegistryError::UnknownBasis { .. }
    ));
    // A regenerable disposition needs one strong regeneration item with
    // stated applicability.
    static E: &[Policy] = &[Policy::new("t", &["rust.target"], Regenerable)
        .requires(&[P::IdentityRevalidated])
        .evidence(&[
            EvidenceRef::new(Documented, "cargo-book", ALL_CLAIMS),
            EvidenceRef::new(Conventional, "electron-convention", ALL_CLAIMS).applies(CARGO_B),
        ])];
    assert!(matches!(
        Registry::new(E).unwrap_err(),
        RegistryError::WeakRegenerable { .. }
    ));
}

#[test]
fn p9_unverified_layouts_stay_conditional_or_restrictive() {
    let home = b"/Users/u/Library/Application Support/Claude";
    let mut fx = Fx::new(HOME);
    fx.file(b"Library/Application Support/Claude/Cache/data_0", 40)
        .file(b".codex/prompts/p.md", 1);
    let res = fx.build();
    let mut locs = locations();
    locs.targets.push((
        "ai.claude.app-support",
        home.to_vec(),
        crate::targets::Source::Default,
    ));
    let c = classify(&res, &locs, 1, &cancel_never).unwrap();
    let reg = builtin();
    let a = assess_in(
        &res,
        &c,
        &reg,
        "/Users/u/Library/Application Support/Claude/Cache",
    );
    assert_eq!(a.disposition, Conditional, "{a:?}");
    assert!(a.preconditions.contains(P::LayoutVerified));
    assert!(a.preconditions.contains(P::ClassificationConfirmed));
    assert!(has(&a, |r| matches!(r, Reason::WeakEvidence { .. })));
    check_invariants(&a);
    // An unverified rule's restrictive policy still protects.
    let a = assess_in(&res, &c, &reg, "/Users/u/.codex/prompts");
    assert_eq!(a.disposition, Protected);
    // A regenerable policy on a convention alone is rejected outright.
    static WEAK: &[Policy] = &[Policy::new("w", &["claude-desktop.cache"], Regenerable)
        .requires(&[P::IdentityRevalidated])
        .evidence(&[CONV])];
    assert!(matches!(
        Registry::new(WEAK).unwrap_err(),
        RegistryError::WeakRegenerable { policy: "w", .. }
    ));
}

#[test]
fn p10_incomplete_observation_cannot_establish_absence_of_protected_content() {
    for (state, why) in [
        (State::Unreadable, "unreadable"),
        (State::NotScanned, "not scanned"),
        (State::Excluded, "excluded"),
        (State::OtherFs, "other filesystem"),
    ] {
        let mut fx = Fx::new(HOME);
        rust_target(&mut fx, "p", true);
        fx.dir(b"p/target/release")
            .state(b"p/target/release", state);
        let res = fx.build();
        let a = assess(&res, "/Users/u/p/target");
        assert_eq!(a.disposition, Conditional, "{why}: {a:?}");
        assert!(a.preconditions.contains(P::ObservationComplete), "{why}");
        assert!(a.preconditions.contains(P::NoProtectedDescendants), "{why}");
        assert!(has(&a, |r| *r == Reason::Incomplete), "{why}");
        check_invariants(&a);
    }
    // A placeholder root itself is not examined at all.
    let mut fx = Fx::new(HOME);
    rust_target(&mut fx, "p", true);
    fx.dir(b"p/target/ext")
        .state(b"p/target/ext", State::OtherFs);
    let res = fx.build();
    let a = assess(&res, "/Users/u/p/target/ext");
    assert_eq!(a.disposition, Unknown, "{a:?}");
    assert!(has(&a, |r| matches!(r, Reason::NotExamined { .. })));
    // Negative control: the complete subtree.
    let mut fx = Fx::new(HOME);
    rust_target(&mut fx, "p", true);
    let res = fx.build();
    assert_eq!(assess(&res, "/Users/u/p/target").disposition, Regenerable);
}

#[test]
fn p11_protected_descendant_inside_a_regenerable_directory() {
    let mut fx = Fx::new(HOME);
    rust_target(&mut fx, "p", true);
    fx.file(b"p/target/tool/.claude/.credentials.json", 1)
        .file(b"q/Cargo.toml", 1)
        .file(b"q/target/CACHEDIR.TAG", 1)
        .file(b"q/target/.rustc_info.json", 1)
        .file(b"q/target/x/.cargo/registry/cache/c.crate", 1)
        .dir(b"r/target/unread")
        .file(b"r/Cargo.toml", 1)
        .file(b"r/target/CACHEDIR.TAG", 1)
        .file(b"r/target/.rustc_info.json", 1)
        .file(b"r/target/tool/.claude/.credentials.json", 1)
        .state(b"r/target/unread", State::Unreadable);
    let res = fx.build();
    let c = classify(
        &res,
        &claude_home_at(b"/Users/u/p/target/tool/.claude"),
        1,
        &cancel_never,
    )
    .unwrap();
    let reg = builtin();
    let a = assess_in(&res, &c, &reg, "/Users/u/p/target");
    assert_eq!(a.disposition, Protected, "{a:?}");
    let ex = node(&res, "/Users/u/p/target/tool/.claude/.credentials.json");
    assert!(has(&a, |r| matches!(
        r,
        Reason::Descendants { strictest: Protected, example, .. } if *example == ex
    )));
    // Incompleteness elsewhere never lowers it.
    let cr = classify(
        &res,
        &claude_home_at(b"/Users/u/r/target/tool/.claude"),
        1,
        &cancel_never,
    )
    .unwrap();
    let a = assess_in(&res, &cr, &reg, "/Users/u/r/target");
    assert_eq!(a.disposition, Protected, "{a:?}");
    assert!(has(&a, |r| *r == Reason::Incomplete));
    // An unqualified nested artifact makes the enclosing one unknown, not
    // regenerable.
    let cq = classify(
        &res,
        &moved("rust.cargo", b"/Users/u/q/target/x/.cargo"),
        1,
        &cancel_never,
    )
    .unwrap();
    let a = assess_in(&res, &cq, &reg, "/Users/u/q/target");
    assert_eq!(a.disposition, Unknown, "{a:?}");
    assert!(has(&a, |r| matches!(
        r,
        Reason::Descendants {
            strictest: Unknown,
            ..
        }
    )));
    // The ancestors of the regenerable directory see the same content.
    assert_eq!(
        assess_in(&res, &c, &reg, "/Users/u/p").disposition,
        Protected
    );
}

#[test]
fn p12_conditional_worktree_policy() {
    let tree = |fx: &mut Fx| {
        fx.file(b"repo/Cargo.toml", 1)
            .file(b"repo/.git/HEAD", 1)
            .file(b"repo/.claude/worktrees/w/.git", 1)
            .file(b"repo/.claude/worktrees/w/Cargo.toml", 1)
            .file(b"repo/.claude/worktrees/w/src/lib.rs", 40)
            .file(b".codex/worktrees/ab12/repo/.git", 1)
            .file(b".codex/worktrees/ab12/repo/go.mod", 1)
            .file(b".codex/worktrees/ab12/repo/main.go", 9);
    };
    let mut fx = Fx::new(HOME);
    tree(&mut fx);
    let res = fx.build();
    let reg = builtin();
    let c = run(&res);
    for p in [
        "/Users/u/repo/.claude/worktrees",
        "/Users/u/.codex/worktrees",
        "/Users/u/.codex/worktrees/ab12/repo",
        "/Users/u/repo/.claude/worktrees/w",
    ] {
        let a = assess_in(&res, &c, &reg, p);
        assert_eq!(a.disposition, Conditional, "{p}: {a:?}");
        for pre in [
            P::WorktreeClean,
            P::OwnershipEstablished,
            P::NoActiveSession,
            P::LossAcknowledged,
            P::IdentityRevalidated,
        ] {
            assert!(a.preconditions.contains(pre), "{p}: {pre:?}");
        }
        assert!(a.impacts.contains(Impact::UncommittedChangesLoss));
        assert!(policy_ids(&reg, &a).contains(&"ai.worktrees"), "{p}");
        check_invariants(&a);
    }
    let a = assess_in(&res, &c, &reg, "/Users/u/repo/.claude/worktrees/w");
    assert!(has(&a, |r| matches!(r, Reason::Covered { .. })), "{a:?}");
    // The repository's own `.git` is not covered by anything.
    assert_eq!(
        assess_in(&res, &c, &reg, "/Users/u/repo/.git").disposition,
        Retain
    );
    // Negative control: without `covers`, the nested repository data is
    // retained and the project structure has no policy.
    static NOCOVER: &[Policy] = &[
        Policy::new("w", &["claude.project-worktrees"], Conditional)
            .requires(&[P::IdentityRevalidated])
            .evidence(&[DOC]),
        Policy::new("g", &["git.repository"], Retain).evidence(&[DOC]),
    ];
    let reg = Registry::new(NOCOVER).unwrap();
    let a = assess_in(&res, &c, &reg, "/Users/u/repo/.claude/worktrees");
    assert!(!a.disposition.is_affirmative(), "{a:?}");
    assert!(has(&a, |r| matches!(r, Reason::Descendants { .. })));
}

#[test]
fn p13_lifecycle_is_evidence_never_an_operation() {
    let mut fx = Fx::new(HOME);
    fx.file(b".claude/file-history/s/a@v1", 10)
        .file(b".codex/plugins/cache/p/x", 1);
    let res = fx.build();
    let c = run(&res);
    let reg = builtin();
    // What Claude Code does itself (its retention setting) is recorded on
    // the policy, and does not make the artifact anything but conditional.
    let fh = reg.policy_for(rule("claude.file-history")).unwrap().1;
    assert!(!fh.lifecycle.is_empty());
    let a = assess_in(&res, &c, &reg, "/Users/u/.claude/file-history");
    assert_eq!(a.disposition, Conditional, "{a:?}");
    assert!(a.impacts.contains(Impact::RecoveryCheckpointLoss));
    assert_eq!(a.capability, Capability::Unsupported, "version unknown");
    check_invariants(&a);
    // With the release established, the documentation still does not name
    // the checkpoint directories, so none is established as a member.
    let t = ToolContext::unknown().with_version("claude-code", Version::new(2, 1, 335));
    let ax = assessor(&res, &c, &reg, &t);
    let a = ax.assess(node(&res, "/Users/u/.claude/file-history/s"));
    assert!(
        matches!(
            a.unit,
            CleanupUnit::Unresolved(Boundary::MembershipUnestablished { .. })
        ),
        "{a:?}"
    );
    assert_eq!(a.capability, Capability::Unsupported, "{a:?}");
    check_invariants(&a);
    // Where research names them (a test table), a checkpoint directory is a
    // member, and still only coordinated: transcripts refer to it.
    static FH: &[Policy] = &[Policy::new("t.fh", &["claude.file-history"], Conditional)
        .capability(Capability::Coordinated)
        .unit(UnitModel::Members(Member::Directory(Names::Format {
            patterns: &[&[Token::Uuid]],
            basis: "claude-code-docs",
        })))
        .effects(&[Effect::UnitContents, Effect::ApplicationIndex])
        .requires(&[P::IdentityRevalidated])
        .evidence(&[
            EvidenceRef::new(Documented, "claude-code-docs", &[Layout, Consequences])
                .family(crate::classify::model::Ecosystem::Claude)
                .applies(CLAUDE_EXACT),
        ])];
    let session = "2d7e9f30-4b5c-4d6e-8f01-2b3c4d5e6f70";
    let mut fx2 = Fx::new(HOME);
    fx2.file(
        format!(".claude/file-history/{session}/a@v1").as_bytes(),
        10,
    );
    let res2 = fx2.build();
    let c2 = run(&res2);
    let fh_reg = Registry::new(FH).unwrap();
    let a = assessor(&res2, &c2, &fh_reg, &t).assess(node(
        &res2,
        &format!("/Users/u/.claude/file-history/{session}"),
    ));
    assert_eq!(a.unit, CleanupUnit::Subtree, "{a:?}");
    assert_eq!(a.capability, Capability::Coordinated, "{a:?}");
    assert!(a.effects.contains(Effect::ApplicationIndex));
    check_invariants(&a);
    // A plugin's removal effects are not established.
    let a = assess_in(&res, &c, &reg, "/Users/u/.codex/plugins");
    assert_eq!(a.disposition, Conditional, "{a:?}");
    assert!(a.effects.contains(Effect::Unbounded));
    assert_ne!(a.capability, Capability::Native);
    // Negative control: lifecycle evidence must be one of the policy's own
    // sources.
    static T: &[Policy] = &[Policy::new("a", &["claude.file-history"], Conditional)
        .requires(&[P::IdentityRevalidated])
        .evidence(&[DOC])
        .lifecycle(&[Lifecycle::new(
            LifecycleKind::Command,
            "x",
            &[Effect::UnitContents],
            "claude-code-docs",
        )])];
    assert!(matches!(
        Registry::new(T).unwrap_err(),
        RegistryError::LifecycleWithoutEvidence("a")
    ));
}

/// Layout-independent form of an assessment: node ids become paths.
fn canonical(res: &ScanResult, reg: &Registry, a: &Assessment) -> String {
    let path = |n: NodeId| res.node(n).path().display().to_string();
    let applied: Vec<String> = a
        .applied
        .iter()
        .map(|x| {
            format!(
                "{}:{}:{}:{}:{}",
                reg.get(x.policy).id,
                x.rule.rule().id,
                match x.role {
                    Role::Direct => "direct".to_string(),
                    Role::Inherited { from } => path(from),
                    Role::Companion { of } => format!("companion {}", path(of)),
                },
                x.contribution.as_str(),
                x.capability.as_str()
            )
        })
        .collect();
    let reasons: Vec<String> = a
        .reasons
        .iter()
        .map(|r| match *r {
            Reason::Inherited { rule, from } => {
                format!("inherited {} {}", rule.rule().id, path(from))
            }
            Reason::Descendants {
                strictest,
                count,
                example,
            } => format!(
                "descendants {} {count} {}",
                strictest.as_str(),
                path(example)
            ),
            Reason::EnclosingUnit { unit } => format!("enclosing {}", path(unit)),
            Reason::NestedTree { tree } => format!("nested {}", path(tree)),
            Reason::CompanionOf { unit } => format!("companion {}", path(unit)),
            Reason::DuplicateObservation { tree } => format!("duplicate {}", path(tree)),
            Reason::InconsistentAttachment { tree } => format!("inconsistent {}", path(tree)),
            other => format!("{other:?}"),
        })
        .collect();
    let unit = match a.unit {
        CleanupUnit::Unresolved(b) => match b {
            Boundary::WithinUnit { unit } => format!("within {}", path(unit)),
            Boundary::NotAMember { collection } => format!("not-a-member {}", path(collection)),
            Boundary::UnrecognizedMember { collection } => {
                format!("unrecognized-member {}", path(collection))
            }
            Boundary::MembershipUnestablished { collection } => {
                format!("membership-unestablished {}", path(collection))
            }
            Boundary::CrossTree { anchor } => format!("cross-tree {}", path(anchor)),
            Boundary::ConflictingRepresentation { other } => {
                format!("conflicting {}", path(other))
            }
            Boundary::IrregularCompanion { entry } => format!("irregular {}", path(entry)),
            Boundary::InconsistentAttachment { tree } => format!("inconsistent {}", path(tree)),
            other => format!("{other:?}"),
        },
        u => format!("{u:?}"),
    };
    format!(
        "{} {} {unit} {:?} {:?} {:?} {applied:?} {reasons:?}",
        a.disposition.as_str(),
        a.capability.as_str(),
        a.effects.iter().collect::<Vec<_>>(),
        a.impacts.iter().collect::<Vec<_>>(),
        a.preconditions.iter().collect::<Vec<_>>(),
    )
}

fn rich(fx: &mut Fx) {
    rust_target(fx, "p", true);
    fx.file(b"p/target/tool/.claude/.credentials.json", 1)
        .file(b".claude/projects/-w/s.jsonl", 100)
        .file(b".claude/projects/-w/memory/MEMORY.md", 3)
        .file(b".claude/file-history/s/a", 3)
        .file(b".claude/shell-snapshots/x.sh", 1)
        .file(b".codex/state_5.sqlite", 7)
        .file(b".codex/auth.json", 1)
        .file(b".codex/AGENTS.md", 1)
        .file(b".codex/cache/a/b", 2)
        .file(b".codex/worktrees/ab12/repo/.git", 1)
        .file(b".codex/worktrees/ab12/repo/Cargo.toml", 1)
        .file(b".codex/worktrees/ab12/repo/target/CACHEDIR.TAG", 1)
        .file(b"repo/Cargo.toml", 1)
        .file(b"repo/.claude/worktrees/w/.git", 1)
        .file(b"repo/.claude/worktrees/w/package.json", 1)
        .file(
            b"repo/.claude/worktrees/w/node_modules/.package-lock.json",
            1,
        )
        .file(b"mix/Cargo.toml", 1)
        .file(b"mix/pom.xml", 1)
        .file(b"mix/target/z", 3)
        .file(b"loose/node_modules/a/i.js", 3)
        .file(b"random/a/b", 5)
        .link(b"links/one", 4242, 10)
        .link(b"links/two", 4242, 10)
        .symlink(b"p/target/latest")
        .dir(b"p/target/ext")
        .state(b"p/target/ext", State::OtherFs);
}

#[test]
fn p14_resolution_is_deterministic() {
    let mut fx = Fx::new(HOME);
    rich(&mut fx);
    let (r1, r2) = (fx.build(), fx.build_depth_first());
    let (c1, c2) = (run(&r1), run(&r2));
    let reg = builtin();
    let tools = ToolContext::unknown();
    let (a1, a2) = (
        assessor(&r1, &c1, &reg, &tools),
        assessor(&r2, &c2, &reg, &tools),
    );
    let mut moved = 0;
    for i in 0..r1.len() {
        let id = NodeId::from_index(i);
        let p = r1.node(id).path();
        let id2 = find_node(&r2, p.as_os_str().as_encoded_bytes()).unwrap();
        moved += usize::from(id != id2);
        let (x, y) = (a1.assess(id), a2.assess(id2));
        assert_eq!(
            canonical(&r1, &reg, &x),
            canonical(&r2, &reg, &y),
            "{}",
            p.display()
        );
        // Repeated evaluation gives the same result.
        assert_eq!(x, a1.assess(id));
        check_invariants(&x);
    }
    assert!(moved > 0);
    // Tool context order does not matter.
    let t1 = ToolContext::unknown()
        .with_version("codex", Version::new(0, 174, 1))
        .with_version("claude-code", Version::new(2, 1, 340));
    let t2 = ToolContext::unknown()
        .with_version("claude-code", Version::new(2, 1, 340))
        .with_version("codex", Version::new(0, 174, 1));
    assert_eq!(t1, t2);
}

#[test]
fn p15_unknown_policy_fallback() {
    let mut fx = Fx::new(HOME);
    rich(&mut fx);
    let res = fx.build();
    let a = assess(&res, "/Users/u/random/a/b");
    assert_eq!(a.disposition, Unknown);
    assert!(has(&a, |r| *r == Reason::Unclassified));
    assert!(a.impacts.contains(Impact::UnknownConsequences));
    // With no policies at all, nothing in the scan is affirmative.
    static EMPTY: &[Policy] = &[];
    let reg = Registry::new(EMPTY).unwrap();
    let c = run(&res);
    let tools = ToolContext::unknown();
    let ax = assessor(&res, &c, &reg, &tools);
    for i in 0..res.len() {
        let a = ax.assess(NodeId::from_index(i));
        assert!(!a.disposition.is_affirmative(), "{a:?}");
        assert_eq!(a.capability, Capability::Unsupported);
    }
}

#[test]
fn p16_evaluation_performs_no_io_and_no_mutation() {
    // Paths that exist nowhere: any filesystem access would fail or differ.
    let mut fx = Fx::new(b"/nonexistent/sweep-policy/u");
    fx.file(b"p/Cargo.toml", 1)
        .file(b"p/target/CACHEDIR.TAG", 1)
        .file(b"p/target/.rustc_info.json", 1)
        .file(b"p/target/debug/x", 9)
        // B20: boundaries are read from the result, never probed.
        .file(b"q/Cargo.toml", 1)
        .file(b"q/target/CACHEDIR.TAG", 1)
        .file(b"q/target/.rustc_info.json", 1)
        .file(b"q/target/vol/x", 9)
        .mount(b"q/target/vol", 7, true);
    let res = fx.build();
    let c = run(&res);
    let (before_res, before_c) = (format!("{res:?}"), format!("{c:?}"));
    let reg = builtin();
    let tools = ToolContext::unknown();
    let ax = assessor(&res, &c, &reg, &tools);
    let mut seen = Vec::new();
    for i in 0..res.len() {
        seen.push(ax.assess(NodeId::from_index(i)));
    }
    assert_eq!(
        seen[node(&res, "/nonexistent/sweep-policy/u/p/target").index()].disposition,
        Regenerable
    );
    let q = &seen[node(&res, "/nonexistent/sweep-policy/u/q/target").index()];
    assert!(
        has(q, |r| *r == Reason::FilesystemBoundary { count: 1 }),
        "{q:?}"
    );
    drop(ax);
    assert_eq!(format!("{res:?}"), before_res);
    assert_eq!(format!("{c:?}"), before_c);
}

// ---------------------------------------------------------------------
// Invariants over every entry, against a naive reference

#[test]
fn protected_content_always_dominates_every_ancestor() {
    let mut fx = Fx::new(HOME);
    rich(&mut fx);
    let res = fx.build();
    let c = classify(
        &res,
        &claude_home_at(b"/Users/u/p/target/tool/.claude"),
        1,
        &cancel_never,
    )
    .unwrap();
    let reg = builtin();
    let tools = ToolContext::unknown();
    let ax = assessor(&res, &c, &reg, &tools);
    // Reference: entries carrying any label bound to a protected policy.
    let protected: Vec<NodeId> = (0..res.len())
        .map(NodeId::from_index)
        .filter(|&n| {
            let e = c.effective(&res, n).unwrap();
            e.primary.iter().chain(e.also.iter()).any(|x| {
                x.is_direct()
                    && reg
                        .policy_for(x.rule)
                        .is_some_and(|(_, p)| p.disposition == Protected)
            })
        })
        .collect();
    assert!(protected.len() >= 3);
    for i in 0..res.len() {
        let n = NodeId::from_index(i);
        let below = protected
            .iter()
            .any(|&p| p == n || crate::storage::locate::is_below(&res, p, n));
        let a = ax.assess(n);
        check_invariants(&a);
        if below {
            assert_eq!(a.disposition, Protected, "{}", res.node(n).path().display());
        }
        // Incomplete subtrees are never regenerable.
        let st = res.node(n).stats();
        if !st.complete() || st.skipped > 0 {
            assert_ne!(a.disposition, Regenerable);
        }
    }
}

#[test]
fn assessor_rejects_foreign_indexes_and_honours_cancellation() {
    let mut fx = Fx::new(HOME);
    rich(&mut fx);
    let res = fx.build();
    let mut other = Fx::new(HOME);
    other.file(b"x", 1);
    let res2 = other.build();
    let c2 = run(&res2);
    let reg = builtin();
    let tools = ToolContext::unknown();
    assert_eq!(
        Assessor::new(&res, &c2, &reg, &tools, &cancel_never).unwrap_err(),
        AssessError::Mismatch
    );
    let c = run(&res);
    assert_eq!(
        Assessor::new(&res, &c, &reg, &tools, &|| true).unwrap_err(),
        AssessError::Cancelled
    );
    let ax = assessor(&res, &c, &reg, &tools);
    assert!(ax.memory_usage() > 0);
    assert!(ax.memory_usage() <= c.direct_len() * 128 + res.trees().len() * 64 + 256);
}

#[test]
fn hard_links_symlinks_and_shared_storage_are_reported() {
    let mut fx = Fx::new(HOME);
    rich(&mut fx);
    let res = fx.build();
    let a = assess(&res, "/Users/u/links/one");
    assert!(has(&a, |r| *r == Reason::SharedAllocations), "{a:?}");
    let a = assess(&res, "/Users/u/p/target/latest");
    assert!(has(&a, |r| *r == Reason::SymbolicLink));
    // A symbolic link only inherits: never regenerable.
    assert_ne!(a.disposition, Regenerable);
}

// ---------------------------------------------------------------------
// Registry

#[test]
fn builtin_registry_is_valid_and_binds_existing_rules() {
    let reg = Registry::builtin().expect("valid built-in table");
    assert!(!reg.all().is_empty());
    for p in reg.all() {
        for r in p.rules {
            let (_, q) = reg.policy_for(rule(r)).unwrap();
            assert_eq!(q.id, p.id);
        }
    }
    // Most rules deliberately have no policy.
    let copy = builtin();
    let mut bound = 0;
    for r in rules::all() {
        let id = rule(r.id);
        let binding = reg.policy_for(id).map(|p| p.0);
        assert_eq!(copy.policy_for(id).map(|p| p.0), binding, "{}", r.id);
        bound += usize::from(binding.is_some());
    }
    assert!(bound < rules::all().len() / 2);
    assert!(reg.memory_usage() <= rules::all().len() * 2 + 64);
}

#[test]
fn registry_rejects_tables_that_would_weaken_an_invariant() {
    macro_rules! rejects {
        ($err:pat, [$($p:expr),+ $(,)?]) => {{
            static T: &[Policy] = &[$($p),+];
            let e = Registry::new(T).unwrap_err();
            assert!(matches!(e, $err), "{e:?}");
        }};
    }
    const OK: Policy = Policy::new("ok", &["rust.target"], Conditional)
        .requires(&[P::IdentityRevalidated])
        .evidence(&[DOC]);
    rejects!(
        RegistryError::UnknownRule { .. },
        [Policy::new("x", &["no.such"], Retain).evidence(&[DOC])]
    );
    rejects!(
        RegistryError::DuplicateBinding { .. },
        [
            OK,
            Policy::new("y", &["rust.target"], Retain).evidence(&[DOC])
        ]
    );
    rejects!(
        RegistryError::DuplicateId(_),
        [
            OK,
            Policy::new("ok", &["claude.home"], Retain).evidence(&[DOC])
        ]
    );
    rejects!(
        RegistryError::DeclaredUnknown(_),
        [Policy::new("x", &["claude.home"], Unknown).evidence(&[DOC])]
    );
    rejects!(
        RegistryError::NoEvidence(_),
        [Policy::new("x", &["claude.home"], Retain)]
    );
    rejects!(
        RegistryError::NoRules(_),
        [Policy::new("x", &[], Retain).evidence(&[DOC])]
    );
    rejects!(
        RegistryError::MissingRevalidation(_),
        [Policy::new("x", &["claude.home"], Conditional).evidence(&[DOC])]
    );
    rejects!(
        RegistryError::MissingAcknowledgement(_),
        [Policy::new("x", &["claude.home"], Retain)
            .impacts(&[Impact::SessionHistoryLoss])
            .evidence(&[DOC])]
    );
    // Evidence is per claim (A16).
    rejects!(
        RegistryError::NoConsequenceEvidence { .. },
        [
            Policy::new("x", &["claude.home"], Retain).evidence(&[EvidenceRef::new(
                Documented,
                "cargo-book",
                &[Layout]
            )])
        ]
    );
    rejects!(
        RegistryError::NoConsequenceEvidence { .. },
        [Policy::new("x", &["claude.home"], Retain)
            .evidence(&[DOC.family(crate::classify::model::Ecosystem::Rust)])]
    );
    rejects!(
        RegistryError::WeakRegenerable { .. },
        [Policy::new("x", &["rust.target"], Regenerable)
            .requires(&[P::IdentityRevalidated])
            .evidence(&[EvidenceRef::new(Documented, "cargo-book", &[Consequences])])]
    );
    // Native needs an affirmative disposition, resolved units, local
    // effects and qualified, version-applicable removal-scope evidence.
    rejects!(
        RegistryError::NativeNotAffirmative(_),
        [Policy::new("x", &["rust.target"], Retain)
            .capability(Capability::Native)
            .evidence(&[DOC])]
    );
    rejects!(
        RegistryError::NativeUnresolvedUnit(_),
        [Policy::new("x", &["rust.target"], Conditional)
            .capability(Capability::Native)
            .unit(UnitModel::Unresolved)
            .requires(&[P::IdentityRevalidated])
            .evidence(&[DOC])]
    );
    rejects!(
        RegistryError::NativeEffectsNotLocal(_),
        [Policy::new("x", &["rust.target"], Conditional)
            .capability(Capability::Native)
            .effects(&[Effect::UnitContents, Effect::SharedConfiguration])
            .requires(&[P::IdentityRevalidated])
            .evidence(&[DOC])]
    );
    rejects!(
        RegistryError::NativeWithoutRemovalEvidence { .. },
        [Policy::new("x", &["rust.target"], Conditional)
            .capability(Capability::Native)
            .requires(&[P::IdentityRevalidated])
            .evidence(&[
                EvidenceRef::new(Documented, "cargo-book", &[Layout, Consequences]).applies(
                    Applicability::Independent {
                        basis: "cargo-book"
                    }
                )
            ])]
    );
    rejects!(
        RegistryError::NativeWithoutRemovalEvidence { .. },
        [Policy::new("x", &["rust.target"], Conditional)
            .capability(Capability::Native)
            .requires(&[P::IdentityRevalidated])
            .evidence(&[EvidenceRef::new(
                Documented,
                "cargo-book",
                &[Consequences, RemovalScope]
            )])]
    );
    rejects!(
        RegistryError::NativeWithoutRemovalEvidence { .. },
        [Policy::new("x", &["rust.target"], Conditional)
            .capability(Capability::Native)
            .requires(&[P::IdentityRevalidated])
            .evidence(&[EvidenceRef::new(
                super::model::EvidenceStatus::UncontrolledObservation,
                "codex-experiment",
                &[Consequences, RemovalScope]
            )
            .applies(Applicability::Independent {
                basis: "codex-experiment"
            })])]
    );
    rejects!(
        RegistryError::UnitModelMismatch { .. },
        [Policy::new("x", &["codex.state-db"], Retain)
            .unit(UnitModel::Members(Member::File(Names::Unestablished)))
            .evidence(&[DOC])]
    );
    rejects!(
        RegistryError::UnitModelMismatch { .. },
        [Policy::new("x", &["codex.state-db"], Retain)
            .unit(UnitModel::WithCompanions(super::model::SQLITE_COMPANIONS))
            .evidence(&[DOC])]
    );
    rejects!(
        RegistryError::NoEffects(_),
        [Policy::new("x", &["claude.home"], Retain)
            .effects(&[])
            .evidence(&[DOC])]
    );
    // Coverage only from a collection of qualified members.
    rejects!(
        RegistryError::InvalidCover { .. },
        [Policy::new("w", &["claude.project-worktrees"], Conditional)
            .requires(&[P::IdentityRevalidated])
            .evidence(&[DOC])
            .covers(&["project.rust"])]
    );
    // Covers: protected content, a non-structural rule without policy, and
    // a coverer that does not state the covered consequences.
    rejects!(
        RegistryError::InvalidCover { .. },
        [
            Policy::new("w", &["claude.project-worktrees"], Conditional)
                .unit(UnitModel::Members(Member::LinkedWorktree))
                .requires(&[P::IdentityRevalidated])
                .evidence(&[DOC])
                .covers(&["claude.credentials"]),
            Policy::new("c", &["claude.credentials"], Protected).evidence(&[DOC]),
        ]
    );
    rejects!(
        RegistryError::InvalidCover { .. },
        [Policy::new("w", &["claude.project-worktrees"], Conditional)
            .unit(UnitModel::Members(Member::LinkedWorktree))
            .requires(&[P::IdentityRevalidated])
            .evidence(&[DOC])
            .covers(&["node.node-modules"])]
    );
    rejects!(
        RegistryError::InvalidCover { .. },
        [
            Policy::new("w", &["claude.project-worktrees"], Conditional)
                .unit(UnitModel::Members(Member::LinkedWorktree))
                .requires(&[P::IdentityRevalidated])
                .evidence(&[DOC])
                .covers(&["git.repository"]),
            Policy::new("g", &["git.repository"], Retain)
                .impacts(&[Impact::UncommittedChangesLoss])
                .requires(&[P::LossAcknowledged])
                .evidence(&[DOC]),
        ]
    );
}

#[test]
fn policies_follow_the_kind_of_what_they_describe() {
    // Binding is by rule id; these checks keep the inventory consistent
    // with what the rules say the entries are.
    let reg = builtin();
    for r in rules::all() {
        let p = reg.policy_for(rule(r.id)).map(|(_, p)| p);
        match r.kind {
            Kind::Credentials
            | Kind::Mail
            | Kind::Messages
            | Kind::Backup
            | Kind::Documents
            | Kind::Cloud => {
                assert_eq!(p.map(|p| p.disposition), Some(Protected), "{}", r.id);
            }
            Kind::Session | Kind::History | Kind::Memory | Kind::Config | Kind::Workspace => {
                if let Some(p) = p {
                    assert_ne!(p.disposition, Regenerable, "{}", r.id);
                }
            }
            _ => {}
        }
        if r.kind == Kind::Memory
            && let Some(p) = p
        {
            assert!(p.disposition.is_restrictive(), "{}", r.id);
        }
    }
}

#[test]
fn no_policy_text_claims_permission() {
    const BANNED: &[&str] = &[
        "safe",
        "safely",
        "disposable",
        "junk",
        "stale",
        "unused",
        "reclaim",
        "reclaimable",
        "eligible",
        "allowed",
        "approved",
        "permitted",
        "recommended",
        "authorized",
    ];
    let reg = builtin();
    for p in reg.all() {
        let mut texts = vec![p.id, p.explanation];
        texts.extend(p.lifecycle.iter().map(|l| l.describes));
        for t in texts {
            for w in t
                .split(|c: char| !c.is_ascii_alphanumeric())
                .map(str::to_ascii_lowercase)
            {
                assert!(!BANNED.contains(&w.as_str()), "{}: {w}", p.id);
            }
        }
        assert!(!p.explanation.is_empty(), "{}", p.id);
    }
    for d in Disposition::ALL {
        assert!(!BANNED.contains(&d.as_str()));
    }
    for c in Capability::ALL {
        assert!(!BANNED.contains(&c.as_str()));
    }
}

#[test]
fn policies_are_documented() {
    let doc = include_str!("../../docs/policy.md");
    for p in builtin().all() {
        let row = format!("| `{}` |", p.id);
        let line = doc
            .lines()
            .find(|l| l.starts_with(&row))
            .unwrap_or_else(|| panic!("{} is not in docs/policy.md", p.id));
        assert!(
            line.contains(&format!("| {} |", p.disposition.as_str())),
            "{}: documented disposition differs",
            p.id
        );
        assert!(
            line.contains(&format!("| {} |", p.capability.as_str())),
            "{}: documented capability differs",
            p.id
        );
        assert!(
            line.contains(&format!("| {} |", p.unit.as_str())),
            "{}: documented unit model differs",
            p.id
        );
        for r in p.rules {
            assert!(
                line.contains(&format!("`{r}`")),
                "{}: rule {r} undocumented",
                p.id
            );
        }
    }
}

#[test]
fn policy_sources_are_inventoried() {
    let doc = include_str!("../../docs/research/sources.md");
    for p in builtin().all() {
        for e in p.evidence {
            let row = format!("| `{}` |", e.source);
            let line = doc
                .lines()
                .find(|l| l.starts_with(&row))
                .unwrap_or_else(|| panic!("{} not in docs/research/sources.md", e.source));
            assert!(
                line.contains(&format!("| {} |", e.status.as_str())),
                "{}: status differs from the inventory",
                e.source
            );
        }
        for e in p.evidence {
            match e.applies {
                Applicability::Independent { basis } | Applicability::Range { basis, .. } => {
                    assert!(doc.contains(&format!("| `{basis}` |")), "{basis}");
                }
                _ => {}
            }
            if let Some(tool) = e.applies.tool() {
                assert!(doc.contains(&format!("`{tool}`")), "{tool}");
            }
        }
        for l in p.lifecycle {
            assert!(doc.contains(&format!("| `{}` |", l.source)), "{}", l.source);
        }
    }
}

// ---------------------------------------------------------------------
// A1–A16: native-only cleanup, units, identity, nested trees, versions
// (docs/policy.md, *Test matrix*). A17 and A18 live in tests/policy.rs and
// tests/readonly.rs.

fn claude_release() -> ToolContext {
    ToolContext::unknown().with_version("claude-code", Version::new(2, 1, 335))
}

fn codex_release() -> ToolContext {
    ToolContext::unknown().with_release(
        "codex",
        ToolRelease::pre(Version::new(0, 174, 0), "alpha.17"),
    )
}

fn assess_with(res: &ScanResult, tools: &ToolContext, path: &str) -> Assessment {
    let c = run(res);
    let reg = builtin();
    let a = assessor(res, &c, &reg, tools).assess(node(res, path));
    check_invariants(&a);
    a
}

#[test]
fn a1_a2_disposition_and_capability_are_separate() {
    let mut fx = Fx::new(HOME);
    rust_target(&mut fx, "p", true);
    let res = fx.build();
    let c = run(&res);
    // A1: regenerable, without any approach of sweep's own.
    static NONE: &[Policy] = &[Policy::new("t", &["rust.target"], Regenerable)
        .requires(&[P::IdentityRevalidated, P::AppStopped])
        .evidence(&[DOC])];
    let reg = Registry::new(NONE).unwrap();
    let a = assess_in(&res, &c, &reg, "/Users/u/p/target");
    assert_eq!(
        (a.disposition, a.capability),
        (Regenerable, Capability::Unsupported)
    );
    check_invariants(&a);
    // A2: the built-in Cargo policy is native, and still requires the
    // application to be stopped and the identity to be revalidated.
    let a = assess(&res, "/Users/u/p/target");
    assert_eq!(
        (a.disposition, a.capability),
        (Regenerable, Capability::Native)
    );
    assert!(a.preconditions.contains(P::AppStopped));
    assert!(a.preconditions.contains(P::IdentityRevalidated));
    assert_eq!(a.effects, Effects::of(&[Effect::UnitContents]));
    check_invariants(&a);
}

#[test]
fn a3_tool_lifecycle_effects_beyond_the_unit_are_never_native() {
    let mut fx = Fx::new(HOME);
    fx.file(b".claude/projects/-w/s.jsonl", 10)
        .file(b".claude/debug/a.txt", 3);
    let res = fx.build();
    let reg = builtin();
    let p = reg.policy_for(rule("claude.sessions")).unwrap().1;
    // The tool's own removal edits shared history and configuration.
    assert!(p.lifecycle.iter().any(|l| !l.effects.is_local()));
    assert!(!p.effects.is_local());
    for path in [
        "/Users/u/.claude/projects",
        "/Users/u/.claude/projects/-w/s.jsonl",
    ] {
        let a = assess_with(&res, &claude_release(), path);
        assert_eq!(a.disposition, Retain, "{path}: {a:?}");
        assert_ne!(a.capability, Capability::Native, "{path}");
        assert!(!a.effects.is_local(), "{path}: {a:?}");
    }
    // Negative control: a collection member whose name format and per-file
    // removal are established for the release is native (test table).
    let mut fx = Fx::new(HOME);
    fx.file(format!(".claude/debug/{LOG}").as_bytes(), 3);
    let res = fx.build();
    let c = run(&res);
    let reg = Registry::new(DEBUG_TABLE).unwrap();
    let a = assessor(&res, &c, &reg, &claude_release())
        .assess(node(&res, &format!("/Users/u/.claude/debug/{LOG}")));
    assert_eq!(a.capability, Capability::Native, "{a:?}");
    check_invariants(&a);
}

#[test]
fn a4_assessments_carry_no_tool_operation() {
    let mut fx = Fx::new(HOME);
    rich(&mut fx);
    let res = fx.build();
    let c = run(&res);
    let reg = builtin();
    let tools = claude_release();
    let ax = assessor(&res, &c, &reg, &tools);
    let texts: Vec<&str> = reg
        .all()
        .iter()
        .flat_map(|p| p.lifecycle.iter().map(|l| l.describes))
        .collect();
    assert!(!texts.is_empty());
    for i in 0..res.len() {
        let a = ax.assess(NodeId::from_index(i));
        let dbg = format!("{a:?}");
        for t in &texts {
            assert!(!dbg.contains(t), "{dbg}");
        }
        for w in [
            "purge",
            "uninstall",
            "clean",
            "prune",
            "Command",
            "lifecycle",
        ] {
            assert!(!dbg.contains(w), "{w} in {dbg}");
        }
    }
}

#[test]
fn a5_a6_the_assessor_is_bound_to_exactly_one_scan_result() {
    let mut fx = Fx::new(HOME);
    rich(&mut fx);
    let (r1, r2, r3) = (fx.build(), fx.build(), fx.build_depth_first());
    // Same paths, same counts, same generation: still different results.
    assert_eq!(r1.len(), r2.len());
    let (c1, c2) = (run(&r1), run(&r2));
    assert_eq!(c1.generation(), c2.generation());
    assert_eq!(c1.entries(), c2.entries());
    let reg = builtin();
    let tools = ToolContext::unknown();
    for (res, c) in [(&r1, &c2), (&r2, &c1), (&r3, &c1)] {
        assert_eq!(
            Assessor::new(res, c, &reg, &tools, &cancel_never).unwrap_err(),
            AssessError::Mismatch
        );
    }
    // Identical root paths with a different observation.
    let mut other = Fx::new(HOME);
    rich(&mut other);
    other.file(b"random/a/b", 6);
    let r4 = other.build();
    assert_eq!(r4.len(), r1.len());
    assert!(Assessor::new(&r4, &c1, &reg, &tools, &cancel_never).is_err());
    // Valid sharing and cloning keep the binding (A6).
    let shared = std::sync::Arc::new(fx.build());
    let cs = run(&shared);
    let held = std::sync::Arc::clone(&shared);
    let cloned = cs.clone();
    let ax = Assessor::new(&held, &cloned, &reg, &tools, &cancel_never).unwrap();
    assert_eq!(ax.scan(), shared.identity());
    let timed = fx.build();
    let ct = run(&timed);
    let timed = timed.with_timing(std::time::SystemTime::UNIX_EPOCH, std::time::Duration::ZERO);
    assert!(Assessor::new(&timed, &ct, &reg, &tools, &cancel_never).is_ok());
}

// ---------------------------------------------------------------------
// Evidence-backed collection membership (A8, B6–B9). A member must be one
// structurally (kind, position, metadata), belong to the tool's artifact
// family (a name of the researched format) and have that membership
// qualified (the format's evidence, for the release).

/// A per-session log name of the test format `<uuid>.txt`.
const LOG: &str = "0b5c7d1e-2f3a-4b5c-8d9e-0f1a2b3c4d5e.txt";
const LOG2: &str = "1c6d8e2f-3a4b-4c5d-9e0f-1a2b3c4d5e6f.txt";

const CLAUDE_EXACT: Applicability = Applicability::Exact {
    tool: "claude-code",
    releases: &[Release::new(Version::new(2, 1, 335))],
};

/// A hypothetical table in which research states the names (`<uuid>.txt`)
/// and the per-file removal of Claude Code's debug logs for 2.1.335. The
/// built-in table does not: the documentation names no format.
static DEBUG_TABLE: &[Policy] = &[Policy::new("t.debug", &["claude.debug"], Conditional)
    .capability(Capability::Native)
    .unit(UnitModel::Members(Member::File(Names::Format {
        patterns: &[&[Token::Uuid, Token::Lit(".txt")]],
        basis: "claude-code-docs",
    })))
    .impacts(&[Impact::PermanentInformationLoss])
    .requires(&[
        P::NoActiveSession,
        P::LossAcknowledged,
        P::IdentityRevalidated,
    ])
    .evidence(&[EvidenceRef::new(
        Documented,
        "claude-code-docs",
        &[Layout, Consequences, RemovalScope],
    )
    .family(crate::classify::model::Ecosystem::Claude)
    .applies(CLAUDE_EXACT)])];

fn debug_assess(res: &ScanResult, tools: &ToolContext, rel: &str) -> Assessment {
    let c = run(res);
    let reg = Registry::new(DEBUG_TABLE).unwrap();
    let a =
        assessor(res, &c, &reg, tools).assess(node(res, &format!("/Users/u/.claude/debug/{rel}")));
    check_invariants(&a);
    a
}

#[test]
fn b6_a_qualified_member_is_individually_removable() {
    let mut fx = Fx::new(HOME);
    fx.file(format!(".claude/debug/{LOG}").as_bytes(), 3)
        .file(format!(".claude/debug/{LOG2}").as_bytes(), 3);
    let res = fx.build();
    let t = claude_release();
    let a = debug_assess(&res, &t, LOG);
    assert_eq!(a.unit, CleanupUnit::File, "{a:?}");
    assert_eq!(a.capability, Capability::Native);
    assert_eq!(a.disposition, Conditional);
    // Every entry a member: the collection itself is resolved.
    let a = debug_assess(&res, &t, "");
    assert_eq!(a.unit, CleanupUnit::Collection { members: 2 }, "{a:?}");
    // Unknown release: never native (A15).
    let a = debug_assess(&res, &ToolContext::unknown(), LOG);
    assert_eq!(a.capability, Capability::Unsupported);
    assert!(a.preconditions.contains(P::ToolVersionEstablished));
    // The built-in table: Claude Code's documentation does not name the
    // files, so membership is not established and nothing is native.
    let a = assess_with(&res, &t, &format!("/Users/u/.claude/debug/{LOG}"));
    assert_eq!(
        a.unit,
        CleanupUnit::Unresolved(Boundary::MembershipUnestablished {
            collection: node(&res, "/Users/u/.claude/debug")
        }),
        "{a:?}"
    );
    assert_eq!(a.capability, Capability::Unsupported);
    assert_eq!(
        a.disposition, Conditional,
        "the artifact's assessment stays"
    );
}

#[test]
fn b7_an_arbitrary_regular_file_in_a_collection_is_not_a_member() {
    // Before Task 4b `notes.db` was a native `File` member.
    let mut fx = Fx::new(HOME);
    fx.file(b".claude/debug/notes.db", 3);
    let res = fx.build();
    let debug = node(&res, "/Users/u/.claude/debug");
    for reg in [Registry::new(DEBUG_TABLE).unwrap(), builtin()] {
        let c = run(&res);
        let a = assessor(&res, &c, &reg, &claude_release())
            .assess(node(&res, "/Users/u/.claude/debug/notes.db"));
        check_invariants(&a);
        assert_ne!(a.capability, Capability::Native, "{a:?}");
        assert!(
            matches!(
                a.unit,
                CleanupUnit::Unresolved(
                    Boundary::UnrecognizedMember { collection } | Boundary::MembershipUnestablished { collection }
                ) if collection == debug
            ),
            "{a:?}"
        );
    }
}

#[test]
fn b8_misleading_names_and_kinds_are_not_members() {
    let upper = LOG.to_uppercase().replace(".TXT", ".txt");
    let names = [
        format!("{LOG}.bak"),
        LOG.replace(".txt", ".TXT"),
        upper,
        LOG.replace(".txt", ".log"),
        format!("x{LOG}"),
        LOG[1..].to_owned(),
        LOG.replace('-', ""),
        "latest.txt".to_owned(),
        "0b5c7d1e-2f3a-4b5c-8d9e-0f1a2b3c4d5g.txt".to_owned(),
    ];
    let t = claude_release();
    for n in &names {
        let mut fx = Fx::new(HOME);
        fx.file(format!(".claude/debug/{n}").as_bytes(), 3);
        let res = fx.build();
        let a = debug_assess(&res, &t, n);
        assert!(
            matches!(
                a.unit,
                CleanupUnit::Unresolved(Boundary::UnrecognizedMember { .. })
            ),
            "{n}: {a:?}"
        );
        assert_eq!(a.capability, Capability::Unsupported, "{n}");
    }
    // A member name on the wrong kind of entry, or without metadata.
    let mut fx = Fx::new(HOME);
    fx.symlink(format!(".claude/debug/{LOG}").as_bytes())
        .dir(format!(".claude/debug/{LOG2}").as_bytes());
    let res = fx.build();
    for n in [LOG, LOG2] {
        let a = debug_assess(&res, &t, n);
        assert!(
            matches!(a.unit, CleanupUnit::Unresolved(Boundary::NotAMember { .. })),
            "{n}: {a:?}"
        );
        assert_ne!(a.capability, Capability::Native);
    }
    let mut fx = Fx::new(HOME);
    fx.nometa(
        format!(".claude/debug/{LOG}").as_bytes(),
        crate::platform::Kind::File,
    );
    let res = fx.build();
    let a = debug_assess(&res, &t, LOG);
    assert!(!a.unit.is_resolved(), "{a:?}");
    assert_ne!(a.capability, Capability::Native);
    // A member name nested deeper is inside no member.
    let mut fx = Fx::new(HOME);
    fx.file(format!(".claude/debug/sub/{LOG}").as_bytes(), 3);
    let res = fx.build();
    let a = debug_assess(&res, &t, &format!("sub/{LOG}"));
    assert!(!a.unit.is_resolved(), "{a:?}");
    assert_ne!(a.capability, Capability::Native);
}

#[test]
fn b9_known_members_stay_assessable_but_the_collection_takes_in_nothing_unknown() {
    let mut fx = Fx::new(HOME);
    fx.file(format!(".claude/debug/{LOG}").as_bytes(), 3)
        .file(b".claude/debug/backup.zip", 3)
        .symlink(b".claude/debug/latest");
    let res = fx.build();
    let t = claude_release();
    let debug = node(&res, "/Users/u/.claude/debug");
    let a = debug_assess(&res, &t, LOG);
    assert_eq!(
        (a.unit, a.capability),
        (CleanupUnit::File, Capability::Native),
        "{a:?}"
    );
    let a = debug_assess(&res, &t, "backup.zip");
    assert_eq!(
        a.unit,
        CleanupUnit::Unresolved(Boundary::UnrecognizedMember { collection: debug })
    );
    let a = debug_assess(&res, &t, "latest");
    assert_eq!(
        a.unit,
        CleanupUnit::Unresolved(Boundary::NotAMember { collection: debug })
    );
    // The collection is not a unit of qualified members.
    let a = debug_assess(&res, &t, "");
    assert!(!a.unit.is_resolved(), "{a:?}");
    assert_eq!(a.capability, Capability::Unsupported);
    // An incomplete collection is unresolved; its known member is still
    // judged on its own observation.
    let mut fx = Fx::new(HOME);
    fx.file(format!(".claude/debug/{LOG}").as_bytes(), 3)
        .nometa(b".claude/debug/gone", crate::platform::Kind::File);
    let res = fx.build();
    let a = debug_assess(&res, &t, "");
    assert_eq!(
        a.unit,
        CleanupUnit::Unresolved(Boundary::Incomplete),
        "{a:?}"
    );
    assert_eq!(a.capability, Capability::Unsupported);
    let a = debug_assess(&res, &t, LOG);
    assert_eq!(a.capability, Capability::Native, "{a:?}");
}

#[test]
fn membership_needs_its_format_evidence_qualified_for_the_release() {
    // Level three: the format is stated by evidence for 2.1.335 only, the
    // consequences and removal scope are release-independent. Another
    // release keeps the member's structure and name but not its
    // qualification.
    static T: &[Policy] = &[Policy::new("t.debug", &["claude.debug"], Conditional)
        .capability(Capability::Native)
        .unit(UnitModel::Members(Member::File(Names::Format {
            patterns: &[&[Token::Uuid, Token::Lit(".txt")]],
            basis: "claude-code-docs",
        })))
        .requires(&[P::IdentityRevalidated])
        .evidence(&[
            EvidenceRef::new(Documented, "claude-code-docs", &[Layout]).applies(CLAUDE_EXACT),
            EvidenceRef::new(Documented, "cargo-book", &[Consequences, RemovalScope]).applies(
                Applicability::Independent {
                    basis: "cargo-book",
                },
            ),
        ])];
    let reg = Registry::new(T).unwrap();
    let mut fx = Fx::new(HOME);
    fx.file(format!(".claude/debug/{LOG}").as_bytes(), 3);
    let res = fx.build();
    let c = run(&res);
    let n = node(&res, &format!("/Users/u/.claude/debug/{LOG}"));
    let collection_node = node(&res, "/Users/u/.claude/debug");
    let good_collection = assessor(&res, &c, &reg, &claude_release()).assess(collection_node);
    assert_eq!(
        good_collection.capability,
        Capability::Native,
        "{good_collection:?}"
    );
    let a = assessor(&res, &c, &reg, &claude_release()).assess(n);
    assert_eq!(a.capability, Capability::Native, "{a:?}");
    let other = ToolContext::unknown().with_version("claude-code", Version::new(2, 1, 336));
    let collection = assessor(&res, &c, &reg, &other).assess(node(&res, "/Users/u/.claude/debug"));
    assert_eq!(
        collection.capability,
        Capability::Unsupported,
        "{collection:?}"
    );
    let a = assessor(&res, &c, &reg, &other).assess(n);
    check_invariants(&a);
    assert_eq!(a.unit, CleanupUnit::File);
    assert_eq!(a.capability, Capability::Unsupported, "{a:?}");
    assert!(
        has(&a, |r| matches!(r, Reason::MembershipUnqualified { .. })),
        "{a:?}"
    );
    let unknown = ToolContext::unknown();
    let collection = assessor(&res, &c, &reg, &unknown).assess(collection_node);
    assert_eq!(
        collection.capability,
        Capability::Unsupported,
        "{collection:?}"
    );
    // A format resting on an uncontrolled observation (the built-in
    // `.claude.json` backups) never qualifies; the registry refuses it for
    // a native capability, and one that states no format at all.
    static U: &[Policy] = &[Policy::new("t", &["claude.backups"], Conditional)
        .capability(Capability::Native)
        .unit(UnitModel::Members(Member::File(Names::Format {
            patterns: &[&[Token::Lit(".claude.json.backup."), Token::Digits]],
            basis: "claude-code-experiment",
        })))
        .requires(&[P::IdentityRevalidated])
        .evidence(&[
            DOC,
            EvidenceRef::new(
                super::model::EvidenceStatus::UncontrolledObservation,
                "claude-code-experiment",
                &[Layout],
            )
            .applies(CLAUDE_EXACT),
        ])];
    assert!(matches!(
        Registry::new(U).unwrap_err(),
        RegistryError::NativeUnqualifiedMembership { .. }
    ));
    static V: &[Policy] = &[Policy::new("t", &["claude.debug"], Conditional)
        .capability(Capability::Native)
        .unit(UnitModel::Members(Member::File(Names::Unestablished)))
        .requires(&[P::IdentityRevalidated])
        .evidence(&[DOC])];
    assert!(matches!(
        Registry::new(V).unwrap_err(),
        RegistryError::NativeUnestablishedMembership(_)
    ));
    static W: &[Policy] = &[Policy::new("t", &["claude.debug"], Conditional)
        .unit(UnitModel::Members(Member::File(Names::Format {
            patterns: &[&[Token::Uuid]],
            basis: "npm-docs",
        })))
        .requires(&[P::IdentityRevalidated])
        .evidence(&[DOC])];
    assert!(matches!(
        Registry::new(W).unwrap_err(),
        RegistryError::MembershipBasisMissing { .. }
    ));
}

#[test]
fn every_collection_policy_states_its_member_qualification() {
    // The inventory audit: no built-in collection of files or directories
    // is native unless its names rest on evidence that can qualify, and
    // the families keep their own requirements.
    let reg = builtin();
    for p in reg.all() {
        let UnitModel::Members(m) = p.unit else {
            continue;
        };
        if p.capability == Capability::Native {
            assert!(
                m.names().is_none_or(|n| n != Names::Unestablished),
                "{}",
                p.id
            );
        }
    }
    let unit = |id: &str| reg.policy_for(rule(id)).unwrap().1.unit;
    for id in [
        "claude.debug",
        "claude.shell-snapshots",
        "claude.file-history",
    ] {
        let UnitModel::Members(m) = unit(id) else {
            panic!("{id}")
        };
        assert_eq!(m.names(), Some(Names::Unestablished), "{id}");
    }
    assert!(matches!(
        unit("codex.shell-snapshots"),
        UnitModel::Members(Member::File(Names::Format {
            basis: "codex-source",
            ..
        }))
    ));
    assert!(matches!(
        unit("claude.backups"),
        UnitModel::Members(Member::File(Names::Format {
            basis: "claude-code-experiment",
            ..
        }))
    ));
    assert_eq!(
        unit("codex.worktrees"),
        UnitModel::Members(Member::LinkedWorktree)
    );
    // Codex snapshots of the documented format are members by name, but the
    // revision's format has no release correspondence: never native.
    let u = "019b0c4e-1a2b-7c3d-8e4f-0123456789ab";
    let mut fx = Fx::new(HOME);
    fx.file(format!(".codex/shell_snapshots/{u}.1765.sh").as_bytes(), 1)
        .file(b".codex/shell_snapshots/notes.sh", 1);
    let res = fx.build();
    let a = assess_with(
        &res,
        &codex_release(),
        &format!("/Users/u/.codex/shell_snapshots/{u}.1765.sh"),
    );
    assert_eq!(a.unit, CleanupUnit::File, "{a:?}");
    assert_eq!(a.capability, Capability::Unsupported);
    let a = assess_with(
        &res,
        &codex_release(),
        "/Users/u/.codex/shell_snapshots/notes.sh",
    );
    assert!(
        matches!(
            a.unit,
            CleanupUnit::Unresolved(Boundary::UnrecognizedMember { .. })
        ),
        "{a:?}"
    );
}

#[test]
fn a9_linked_worktrees_are_the_members_not_their_buckets() {
    let mut fx = Fx::new(HOME);
    fx.file(b".codex/worktrees/ab12/repo/.git", 1)
        .file(b".codex/worktrees/ab12/repo/Cargo.toml", 1)
        .file(b".codex/worktrees/ab12/repo/src/main.rs", 4);
    let res = fx.build();
    let t = codex_release();
    let wt = node(&res, "/Users/u/.codex/worktrees");
    let repo = node(&res, "/Users/u/.codex/worktrees/ab12/repo");
    let a = assess_with(&res, &t, "/Users/u/.codex/worktrees/ab12/repo");
    assert_eq!(a.unit, CleanupUnit::Subtree, "{a:?}");
    // The Codex research has no established release correspondence: no
    // approach of sweep's own, even a coordinated one (B5).
    assert_eq!(a.capability, Capability::Unsupported);
    assert!(a.effects.contains(Effect::RepositoryMetadata));
    let a = assess_with(&res, &t, "/Users/u/.codex/worktrees/ab12");
    assert_eq!(
        a.unit,
        CleanupUnit::Unresolved(Boundary::NotAMember { collection: wt })
    );
    let a = assess_with(&res, &t, "/Users/u/.codex/worktrees/ab12/repo/src/main.rs");
    assert_eq!(
        a.unit,
        CleanupUnit::Unresolved(Boundary::WithinUnit { unit: repo })
    );
    let a = assess_with(&res, &t, "/Users/u/.codex/worktrees");
    assert_eq!(a.unit, CleanupUnit::Collection { members: 1 }, "{a:?}");
    // Negative control: a `.git` directory is a repository, not a linked
    // worktree's gitfile: nothing covers it, and it is retained.
    let mut fx = Fx::new(HOME);
    fx.file(b".codex/worktrees/cd34/repo/.git/HEAD", 1)
        .file(b".codex/worktrees/cd34/repo/Cargo.toml", 1);
    let res = fx.build();
    let wt = node(&res, "/Users/u/.codex/worktrees");
    let a = assess_with(&res, &t, "/Users/u/.codex/worktrees/cd34/repo/.git");
    assert_eq!(a.disposition, Retain, "{a:?}");
    assert!(!has(&a, |r| matches!(r, Reason::Covered { .. })));
    let a = assess_with(&res, &t, "/Users/u/.codex/worktrees/cd34/repo");
    assert_eq!(
        a.unit,
        CleanupUnit::Unresolved(Boundary::NotAMember { collection: wt })
    );
    assert_eq!(a.disposition, Retain, "{a:?}");
    assert_eq!(
        assess_with(&res, &t, "/Users/u/.codex/worktrees").disposition,
        Retain
    );
}

#[test]
fn a10_sqlite_database_and_companions_are_one_unit() {
    let mut fx = Fx::new(HOME);
    fx.file(b".codex/state_5.sqlite", 7)
        .file(b".codex/state_5.sqlite-wal", 3)
        .file(b".codex/state_5.sqlite-shm", 1)
        .file(b".codex/state_5.sqlite-old", 1);
    let res = fx.build();
    let t = codex_release();
    let db = node(&res, "/Users/u/.codex/state_5.sqlite");
    let a = assess_with(&res, &t, "/Users/u/.codex/state_5.sqlite");
    assert_eq!(
        a.unit,
        CleanupUnit::WithCompanions { companions: 2 },
        "{a:?}"
    );
    assert_eq!(a.disposition, Retain);
    assert!(a.effects.contains(Effect::CompanionFiles));
    for c in ["-wal", "-shm"] {
        let p = format!("/Users/u/.codex/state_5.sqlite{c}");
        let a = assess_with(&res, &t, &p);
        assert_eq!(
            a.unit,
            CleanupUnit::Unresolved(Boundary::WithinUnit { unit: db }),
            "{p}"
        );
        assert!(has(&a, |r| *r == Reason::CompanionOf { unit: db }));
        assert_eq!(a.disposition, Retain, "{p}: {a:?}");
        assert_eq!(a.capability, Capability::Unsupported);
    }
    // Negative control: another suffix is not a companion.
    let a = assess_with(&res, &t, "/Users/u/.codex/state_5.sqlite-old");
    assert!(!has(&a, |r| matches!(r, Reason::CompanionOf { .. })));
    // An irregular companion leaves the unit unresolved.
    let mut fx = Fx::new(HOME);
    fx.file(b".codex/state_5.sqlite", 7)
        .dir(b".codex/state_5.sqlite-wal");
    let res = fx.build();
    let wal = node(&res, "/Users/u/.codex/state_5.sqlite-wal");
    let a = assess_with(&res, &t, "/Users/u/.codex/state_5.sqlite");
    assert_eq!(
        a.unit,
        CleanupUnit::Unresolved(Boundary::IrregularCompanion { entry: wal })
    );
}

/// `/Users/u` with `.claude` as a placeholder of `state`, and
/// `/Users/u/.claude` scanned as its own tree (in the given order).
fn nested_claude(state: State, nested_first: bool) -> ScanResult {
    let mut home = Fx::new(HOME);
    home.file(b"p/x", 1)
        .dir(b".claude")
        .state(b".claude", state);
    let mut claude = Fx::new(b"/Users/u/.claude");
    claude.file(b".credentials.json", 1).file(b"debug/a.txt", 2);
    if nested_first {
        build_trees(&mut [&mut claude, &mut home], Vec::new())
    } else {
        build_trees(&mut [&mut home, &mut claude], Vec::new())
    }
}

#[test]
fn a11_protected_content_in_a_nested_root_dominates_its_logical_ancestors() {
    for state in [State::Excluded, State::OtherFs, State::AlreadyVisited] {
        for first in [false, true] {
            let res = nested_claude(state, first);
            assert_eq!(res.trees().len(), 2);
            let c = run(&res);
            let reg = builtin();
            let tools = ToolContext::unknown();
            let ax = assessor(&res, &c, &reg, &tools);
            let nested = res
                .trees()
                .iter()
                .copied()
                .find(|t| res.node(*t).name_bytes() == b"/Users/u/.claude")
                .unwrap();
            let home = res
                .trees()
                .iter()
                .copied()
                .find(|t| res.node(*t).name_bytes() == HOME)
                .unwrap();
            let placeholder = res.node(home).child(b".claude").unwrap();
            for n in [home, placeholder] {
                let a = ax.assess(n);
                check_invariants(&a);
                assert_eq!(a.disposition, Protected, "{state:?} {first}: {a:?}");
                assert_eq!(a.capability, Capability::Unsupported);
                assert!(has(&a, |r| *r == Reason::NestedTree { tree: nested }));
            }
        }
    }
    // Through an unrecorded intermediate directory.
    let mut home = Fx::new(HOME);
    home.dir(b"x").state(b"x", State::Excluded);
    let mut claude = Fx::new(b"/Users/u/x/y/.claude");
    claude.file(b".credentials.json", 1);
    let res = build_trees(&mut [&mut home, &mut claude], Vec::new());
    let c = classify(
        &res,
        &claude_home_at(b"/Users/u/x/y/.claude"),
        1,
        &cancel_never,
    )
    .unwrap();
    let reg = builtin();
    let a = assess_in(&res, &c, &reg, "/Users/u/x");
    assert_eq!(a.disposition, Protected, "{a:?}");
    // Negative control: without the nested tree, the home is not protected
    // (only not examined below).
    let mut home = Fx::new(HOME);
    home.file(b"p/x", 1)
        .dir(b".claude")
        .state(b".claude", State::Excluded);
    let res = home.build();
    let a = assess(&res, "/Users/u");
    assert_ne!(a.disposition, Protected, "{a:?}");
}

#[test]
fn a11_entries_of_a_nested_tree_see_the_enclosing_unit() {
    // `p/target` is excluded from the project scan and scanned on its own:
    // its files are still inside the target artifact.
    let mut proj = Fx::new(b"/Users/u/p");
    proj.file(b"Cargo.toml", 1)
        .file(b"target/CACHEDIR.TAG", 1)
        .file(b"target/.rustc_info.json", 1)
        .dir(b"target/debug")
        .state(b"target/debug", State::Excluded);
    let mut debug = Fx::new(b"/Users/u/p/target/debug");
    debug.file(b"app", 9);
    let res = build_trees(&mut [&mut proj, &mut debug], Vec::new());
    let target = node(&res, "/Users/u/p/target");
    let a = assess(&res, "/Users/u/p/target/debug/app");
    assert_eq!(
        a.unit,
        CleanupUnit::Unresolved(Boundary::CrossTree { anchor: target }),
        "{a:?}"
    );
    assert_eq!(a.capability, Capability::Unsupported);
    assert!(a.disposition.at_least(Conditional) == a.disposition);
    // The artifact itself is incomplete in its own tree: never native.
    let a = assess(&res, "/Users/u/p/target");
    assert_eq!(a.capability, Capability::Unsupported, "{a:?}");
    assert!(has(&a, |r| *r == Reason::Incomplete));
}

#[test]
fn a12_duplicate_and_covered_roots_are_counted_once() {
    let mut home = Fx::new(HOME);
    home.file(b".claude/.credentials.json", 1)
        .file(b".claude/settings.json", 1);
    let res = build_with_roots(
        &mut [&mut home],
        &[
            ("/Users/u", crate::storage::RootStatus::Scanned, "/Users/u"),
            (
                "/Users/u/.claude",
                crate::storage::RootStatus::Covered,
                "/Users/u/.claude",
            ),
            (
                "/Users/U",
                crate::storage::RootStatus::Duplicate,
                "/Users/u",
            ),
        ],
    );
    assert_eq!(res.trees().len(), 1);
    let a = assess(&res, "/Users/u");
    // The same as without the root records: nothing is counted twice.
    let mut plain = Fx::new(HOME);
    plain
        .file(b".claude/.credentials.json", 1)
        .file(b".claude/settings.json", 1);
    let b = assess(&plain.build(), "/Users/u");
    let count = |a: &Assessment| {
        a.reasons.iter().find_map(|r| match r {
            Reason::Descendants { count, .. } => Some(*count),
            _ => None,
        })
    };
    assert_eq!(count(&a), count(&b), "{a:?}");
    assert_eq!(a.disposition, Protected);
    assert!(!has(&a, |r| matches!(r, Reason::NestedTree { .. })));
}

#[test]
fn a13_coverage_is_hardened() {
    let worktree = |fx: &mut Fx| {
        fx.file(b"repo/Cargo.toml", 1)
            .file(b"repo/.claude/worktrees/w/.git", 1)
            .file(b"repo/.claude/worktrees/w/proj/Cargo.toml", 1);
    };
    // Negative control: plain project structure inside a linked worktree is
    // covered by the worktree policy.
    let mut fx = Fx::new(HOME);
    worktree(&mut fx);
    let res = fx.build();
    let a = assess(&res, "/Users/u/repo/.claude/worktrees/w");
    assert_eq!(a.disposition, Conditional, "{a:?}");
    // Protected content is never covered.
    let mut fx = Fx::new(HOME);
    worktree(&mut fx);
    fx.file(b"repo/.claude/worktrees/w/.claude/.credentials.json", 1);
    let res = fx.build();
    let c = classify(
        &res,
        &claude_home_at(b"/Users/u/repo/.claude/worktrees/w/.claude"),
        1,
        &cancel_never,
    )
    .unwrap();
    let reg = builtin();
    let a = assess_in(&res, &c, &reg, "/Users/u/repo/.claude/worktrees/w");
    assert_eq!(a.disposition, Protected, "{a:?}");
    // Ambiguous structure is never covered.
    let mut fx = Fx::new(HOME);
    worktree(&mut fx);
    fx.file(b"repo/.claude/worktrees/w/mix/Cargo.toml", 1)
        .file(b"repo/.claude/worktrees/w/mix/pom.xml", 1);
    let res = fx.build();
    let c = run(&res);
    let mix = c
        .effective(&res, node(&res, "/Users/u/repo/.claude/worktrees/w/mix"))
        .unwrap();
    if mix
        .primary
        .iter()
        .chain(mix.also.iter())
        .any(|e| e.is_direct() && e.confidence == crate::classify::model::Confidence::Ambiguous)
    {
        let a = assess_in(&res, &c, &reg, "/Users/u/repo/.claude/worktrees/w");
        assert!(!a.disposition.is_affirmative(), "{a:?}");
    }
    // Structure outside a qualified member (a worktree without a gitfile)
    // is not covered.
    let mut fx = Fx::new(HOME);
    fx.file(b"repo/Cargo.toml", 1)
        .file(b"repo/.claude/worktrees/w/proj/Cargo.toml", 1);
    let res = fx.build();
    let a = assess(&res, "/Users/u/repo/.claude/worktrees/w/proj");
    assert!(!has(&a, |r| matches!(r, Reason::Covered { .. })), "{a:?}");
    assert!(!a.disposition.is_affirmative(), "{a:?}");
}

// ---------------------------------------------------------------------
// Reference implementation and metamorphic tests

/// Naive reference: an entry is protected when it, or any entry whose path
/// lies below its path in *any* tree, carries a direct label bound to a
/// protected policy. Path prefixes, not arena parents; every protected path
/// is also spelled through each recorded alias of a tree root (repeatedly,
/// so aliases compose), the way the scanner established them.
fn reference_protected(res: &ScanResult, c: &Classification, reg: &Registry) -> Vec<Vec<u8>> {
    let mut aliases: Vec<(Vec<u8>, Vec<u8>)> = res
        .roots()
        .iter()
        .filter_map(|r| {
            let t = r.node?;
            if res.node(t).parent().is_some() {
                return None;
            }
            let s = r.path.as_ref()?.as_os_str().as_encoded_bytes().to_vec();
            Some((res.node(t).name_bytes().to_vec(), s))
        })
        .collect();
    // A scanner-established alias can express a protected observation from
    // either physical tree at the other spelling.
    let reverse: Vec<_> = aliases
        .iter()
        .map(|(a, b)| (b.clone(), a.clone()))
        .collect();
    aliases.extend(reverse);
    let mut out: Vec<Vec<u8>> = (0..res.len())
        .map(NodeId::from_index)
        .filter(|&n| {
            let e = c.effective(res, n).unwrap();
            e.primary.iter().chain(e.also.iter()).any(|x| {
                x.is_direct()
                    && reg
                        .policy_for(x.rule)
                        .is_some_and(|(_, p)| p.disposition == Protected)
            })
        })
        .map(|n| crate::storage::locate::path_of(res, n))
        .collect();
    for _ in 0..aliases.len() {
        let mut more = Vec::new();
        for p in &out {
            for (stored, alias) in &aliases {
                if let Some(rest) = crate::storage::locate::below(stored, p) {
                    let mut q = alias.clone();
                    q.extend_from_slice(rest);
                    if !out.contains(&q) && !more.contains(&q) {
                        more.push(q);
                    }
                }
            }
        }
        if more.is_empty() {
            break;
        }
        out.extend(more);
    }
    out
}

fn multi_tree(order: &[usize]) -> ScanResult {
    let mut home = Fx::new(HOME);
    rich(&mut home);
    // The placeholder holds nothing: the nested tree is the observation.
    home.top.kids.remove(b".claude".as_slice());
    home.dir(b".claude").state(b".claude", State::Excluded);
    home.dir(b"q/deep").state(b"q/deep", State::OtherFs);
    home.dir(b"q/alias").state(b"q/alias", State::Excluded);
    let mut claude = Fx::new(b"/Users/u/.claude");
    claude
        .file(b".credentials.json", 1)
        .file(b"debug/a.txt", 2)
        .file(b"projects/-w/s.jsonl", 3);
    let mut deep = Fx::new(b"/Users/u/q/deep/inner");
    deep.file(b".codex/auth.json", 1);
    // Related to the home only through a recorded alias.
    let mut aliased = Fx::new(b"/fw/aliased");
    aliased.file(b".codex/auth.json", 1);
    let mut all = [home, claude, deep, aliased];
    let mut picked: Vec<&mut Fx> = Vec::new();
    let mut rest: Vec<Option<&mut Fx>> = all.iter_mut().map(Some).collect();
    for &i in order {
        if let Some(f) = rest[i].take() {
            picked.push(f);
        }
    }
    build_with_roots(
        &mut picked,
        &[("/Users/u/q/alias", DUPLICATE, "/fw/aliased")],
    )
}

#[test]
fn assessments_agree_with_a_naive_reference_across_trees() {
    for order in [[0, 1, 2, 3], [3, 2, 1, 0], [1, 3, 0, 2]] {
        let res = multi_tree(&order);
        // The Codex home lies in the tree related to the home only
        // through its alias.
        let locs = moved("ai.codex.home", b"/Users/u/q/alias/.codex");
        let c = classify(&res, &locs, 1, &cancel_never).unwrap();
        let reg = builtin();
        let protected = reference_protected(&res, &c, &reg);
        assert!(protected.len() >= 3, "{protected:?}");
        assert!(
            protected
                .iter()
                .any(|p| p.as_slice() == b"/Users/u/q/alias/.codex/auth.json"),
            "{protected:?}"
        );
        let tools = ToolContext::unknown();
        let ax = assessor(&res, &c, &reg, &tools);
        for i in 0..res.len() {
            let n = NodeId::from_index(i);
            let p = crate::storage::locate::path_of(&res, n);
            let a = ax.assess(n);
            check_invariants(&a);
            let below = protected
                .iter()
                .any(|q| crate::storage::locate::below(&p, q).is_some());
            if below {
                assert_eq!(
                    a.disposition,
                    Protected,
                    "{order:?} {}",
                    String::from_utf8_lossy(&p)
                );
                assert_eq!(a.capability, Capability::Unsupported);
            }
        }
    }
}

#[test]
fn metamorphic_adding_protected_content_never_lowers_an_ancestor() {
    let mut fx = Fx::new(HOME);
    rich(&mut fx);
    let before = fx.build();
    fx.file(b"p/target/debug/.claude/.credentials.json", 1);
    let after = fx.build();
    let locs = moved("ai.claude.home", b"/Users/u/p/target/debug/.claude");
    let (cb, ca) = (
        classify(&before, &locs, 1, &cancel_never).unwrap(),
        classify(&after, &locs, 1, &cancel_never).unwrap(),
    );
    let reg = builtin();
    let tools = ToolContext::unknown();
    let (xb, xa) = (
        assessor(&before, &cb, &reg, &tools),
        assessor(&after, &ca, &reg, &tools),
    );
    for i in 0..before.len() {
        let n = NodeId::from_index(i);
        let path = before.node(n).path();
        let m = find_node(&after, path.as_os_str().as_encoded_bytes()).unwrap();
        let (b, a) = (xb.assess(n), xa.assess(m));
        assert!(
            a.disposition.restrictiveness() >= b.disposition.restrictiveness(),
            "{}",
            path.display()
        );
        assert!(
            a.capability.restrictiveness() >= b.capability.restrictiveness(),
            "{}",
            path.display()
        );
    }
}

#[test]
fn metamorphic_unrelated_trees_and_root_order_change_nothing() {
    let reg = builtin();
    let tools = claude_release();
    let canon_all = |res: &ScanResult| {
        let c = run(res);
        let ax = assessor(res, &c, &reg, &tools);
        let mut out: Vec<(Vec<u8>, String)> = (0..res.len())
            .map(NodeId::from_index)
            .map(|n| {
                (
                    crate::storage::locate::path_of(res, n),
                    canonical(res, &reg, &ax.assess(n)),
                )
            })
            .collect();
        out.sort();
        out
    };
    let mut home = Fx::new(HOME);
    rich(&mut home);
    let base = canon_all(&home.build());
    let mut other = Fx::new(b"/Volumes/elsewhere");
    other
        .file(b".claude/.credentials.json", 1)
        .file(b"x/Cargo.toml", 1);
    for res in [
        build_trees(&mut [&mut home, &mut other], Vec::new()),
        build_trees(&mut [&mut other, &mut home], Vec::new()),
    ] {
        let with: Vec<(Vec<u8>, String)> = canon_all(&res)
            .into_iter()
            .filter(|(p, _)| p.starts_with(HOME))
            .collect();
        assert_eq!(with, base);
    }
    // Root order of nested trees.
    let canon = |o: &[usize]| canon_all(&multi_tree(o));
    let first = canon(&[0, 1, 2, 3]);
    assert_eq!(canon(&[2, 0, 3, 1]), first);
    assert_eq!(canon(&[3, 1, 2, 0]), first);
}

#[test]
fn a12_a_location_observed_twice_with_content_is_unresolved() {
    let mut home = Fx::new(HOME);
    home.file(b".claude/debug/a.txt", 1);
    let mut claude = Fx::new(b"/Users/u/.claude");
    claude.file(b"debug/a.txt", 1);
    let res = build_trees(&mut [&mut home, &mut claude], Vec::new());
    let c = run(&res);
    let reg = builtin();
    let tools = claude_release();
    let ax = assessor(&res, &c, &reg, &tools);
    let home_claude = res.node(res.trees()[0]).child(b".claude").unwrap();
    for n in [home_claude, res.trees()[0], res.trees()[1]] {
        let a = ax.assess(n);
        check_invariants(&a);
        assert!(
            has(&a, |r| matches!(r, Reason::DuplicateObservation { .. })),
            "{a:?}"
        );
        assert_eq!(a.capability, Capability::Unsupported);
    }
}

// ---- alias-aware attachments (B10–B14)

const SCANNED: crate::storage::RootStatus = crate::storage::RootStatus::Scanned;
const DUPLICATE: crate::storage::RootStatus = crate::storage::RootStatus::Duplicate;

fn descendants(a: &Assessment) -> Option<u32> {
    a.reasons.iter().find_map(|r| match r {
        Reason::Descendants { count, .. } => Some(*count),
        _ => None,
    })
}

/// `/Users/u` with an excluded `.claude`; the Claude home is scanned on its
/// own as `/fw/claude` and related to the home **only** through the
/// recorded alias `/Users/u/.claude` (the scanner matched that requested
/// root to `/fw/claude` by identity). `order` permutes trees and records.
fn alias_only(order: [usize; 2], extra: &[&'static str]) -> ScanResult {
    let mut home = Fx::new(HOME);
    home.file(b"p/x", 1)
        .dir(b".claude")
        .state(b".claude", State::Excluded);
    for e in extra {
        home.dir(e.as_bytes()).state(e.as_bytes(), State::Excluded);
    }
    let mut claude = Fx::new(b"/fw/claude");
    claude.file(b".credentials.json", 1).file(b"debug/a.txt", 2);
    let mut roots = vec![
        ("/Users/u", SCANNED, "/Users/u"),
        ("/fw/claude", SCANNED, "/fw/claude"),
        ("/Users/u/.claude", DUPLICATE, "/fw/claude"),
    ];
    let spelled: Vec<String> = extra.iter().map(|e| format!("/Users/u/{e}")).collect();
    for s in &spelled {
        roots.push((s.as_str(), DUPLICATE, "/fw/claude"));
    }
    if order[0] == 1 {
        roots.reverse();
        build_with_roots(&mut [&mut claude, &mut home], &roots)
    } else {
        build_with_roots(&mut [&mut home, &mut claude], &roots)
    }
}

#[test]
fn b10_a_nested_tree_related_only_through_its_alias_dominates_its_ancestors() {
    // Before Task 4b the home was `unknown` (the protected credentials of
    // the alias-only tree were dropped).
    for order in [[0, 1], [1, 0]] {
        let res = alias_only(order, &[]);
        let cred = assess(&res, "/fw/claude/.credentials.json");
        assert_eq!(cred.disposition, Protected, "{cred:?}");
        let claude = node(&res, "/fw/claude");
        let home = node(&res, "/Users/u");
        // The alias spelling resolves to the nested tree; the placeholder
        // is the home's own child.
        assert_eq!(node(&res, "/Users/u/.claude"), claude);
        let placeholder = res.node(home).child(b".claude").unwrap();
        let reg = builtin();
        let c = run(&res);
        let tools = ToolContext::unknown();
        let ax = assessor(&res, &c, &reg, &tools);
        for (p, n) in [("/Users/u", home), ("placeholder", placeholder)] {
            let a = ax.assess(n);
            check_invariants(&a);
            assert_eq!(a.disposition, Protected, "{order:?} {p}: {a:?}");
            assert_eq!(a.capability, Capability::Unsupported);
            assert!(
                has(&a, |r| *r == Reason::NestedTree { tree: claude }),
                "{a:?}"
            );
        }
        // Unrelated entries of the home are untouched.
        assert_ne!(assess(&res, "/Users/u/p").disposition, Protected);
    }
}

#[test]
fn b11_aliases_on_the_enclosing_side_and_on_both_sides() {
    // The home itself is stored under another spelling and recorded as
    // `/Users/u`; the nested tree is attached through the home's alias,
    // and (second case) through an alias of its own as well.
    for nested_alias in [false, true] {
        let mut home = Fx::new(b"/v/Users/u");
        home.file(b"p/x", 1)
            .dir(b".claude")
            .state(b".claude", State::Excluded);
        let stored: &[u8] = if nested_alias {
            b"/fw/claude"
        } else {
            b"/Users/u/.claude"
        };
        let mut claude = Fx::new(stored);
        claude.file(b".credentials.json", 1);
        let stored = std::str::from_utf8(stored).unwrap();
        let mut roots = vec![
            ("/v/Users/u", SCANNED, "/v/Users/u"),
            ("/Users/u", DUPLICATE, "/v/Users/u"),
            (stored, SCANNED, stored),
        ];
        if nested_alias {
            roots.push(("/Users/u/.claude", DUPLICATE, "/fw/claude"));
        }
        let res = build_with_roots(&mut [&mut home, &mut claude], &roots);
        let att = crate::storage::locate::attachments(&res);
        let t = node(&res, stored);
        let mine: Vec<_> = att.iter().filter(|a| a.tree == t).collect();
        assert_eq!(mine.len(), 1, "{mine:?}");
        assert_eq!(mine[0].alias, nested_alias);
        assert_eq!(
            mine[0].anchor,
            crate::storage::locate::Anchor::At(node(&res, "/v/Users/u"))
        );
        let a = assess(&res, "/v/Users/u");
        check_invariants(&a);
        assert_eq!(a.disposition, Protected, "{nested_alias}: {a:?}");
    }
}

#[test]
fn b12_several_relationships_count_each_tree_once() {
    // The same tree recorded under two spellings inside the home (and an
    // equivalent spelling that resolves to the same relationship): the
    // home's fold counts the nested content once, as with one relationship.
    let one = alias_only([0, 1], &[]);
    let two = alias_only([0, 1], &["alt"]);
    let claude = node(&two, "/fw/claude");
    let att = crate::storage::locate::attachments(&two);
    assert_eq!(
        att.iter().filter(|a| a.tree == claude).count(),
        2,
        "{att:?}"
    );
    let (a1, a2) = (assess(&one, "/Users/u"), assess(&two, "/Users/u"));
    check_invariants(&a2);
    assert_eq!(a2.disposition, Protected);
    assert!(descendants(&a1).is_some());
    assert_eq!(descendants(&a1), descendants(&a2), "{a1:?}\n{a2:?}");
    // Each placeholder sees the tree and counts it once.
    let c = run(&two);
    let reg = builtin();
    let tools = ToolContext::unknown();
    let ax = assessor(&two, &c, &reg, &tools);
    let home = node(&two, "/Users/u");
    let inner = ax.assess(claude);
    for p in [b".claude".as_slice(), b"alt"] {
        let a = ax.assess(two.node(home).child(p).unwrap());
        assert_eq!(a.disposition, Protected, "{p:?}");
        assert_eq!(descendants(&a), descendants(&inner).map(|n| n + 1), "{a:?}");
    }
}

#[test]
fn b13_transitive_and_conflicting_relationships() {
    // home ⊃ A (alias /Users/u/a) ⊃ B (alias /fw/a/b): B's protected
    // content reaches the home once, through two relationships.
    let mut home = Fx::new(HOME);
    home.dir(b"a").state(b"a", State::Excluded);
    let mut a = Fx::new(b"/fw/a");
    a.file(b"x", 1).dir(b"b").state(b"b", State::Excluded);
    let mut b = Fx::new(b"/fw/b");
    b.file(b".claude/.credentials.json", 1);
    let roots = [
        ("/Users/u", SCANNED, "/Users/u"),
        ("/fw/a", SCANNED, "/fw/a"),
        ("/fw/b", SCANNED, "/fw/b"),
        ("/Users/u/a", DUPLICATE, "/fw/a"),
        ("/fw/a/b", DUPLICATE, "/fw/b"),
    ];
    let locs = moved("ai.claude.home", b"/fw/b/.claude");
    let res = build_with_roots(&mut [&mut home, &mut a, &mut b], &roots);
    let c = classify(&res, &locs, 1, &cancel_never).unwrap();
    let reg = builtin();
    assert_eq!(
        assess_in(&res, &c, &reg, "/fw/b/.claude/.credentials.json").disposition,
        Protected
    );
    // B's restrictive entries (its Claude home and the credentials).
    let own = descendants(&assess_in(&res, &c, &reg, "/fw/b"));
    assert_eq!(own, Some(2));
    for p in ["/Users/u", "/Users/u/a", "/fw/a", "/fw/a/b"] {
        let x = assess_in(&res, &c, &reg, p);
        check_invariants(&x);
        assert_eq!(x.disposition, Protected, "{p}: {x:?}");
        assert_eq!(descendants(&x), own, "{p}: {x:?}");
        assert!(!has(&x, |r| matches!(
            r,
            Reason::InconsistentAttachment { .. }
        )));
    }
    // Conflicting: the alias spelling of A names an entry of the home with
    // content of its own (the same location observed twice).
    let mut home = Fx::new(HOME);
    home.file(b"a/other", 1);
    let mut a = Fx::new(b"/fw/a");
    a.file(b"x", 1);
    let res = build_with_roots(
        &mut [&mut home, &mut a],
        &[
            ("/Users/u", SCANNED, "/Users/u"),
            ("/fw/a", SCANNED, "/fw/a"),
            ("/Users/u/a", DUPLICATE, "/fw/a"),
        ],
    );
    for p in ["/Users/u", "/Users/u/a", "/fw/a"] {
        let x = assess(&res, p);
        check_invariants(&x);
        assert!(
            has(&x, |r| matches!(r, Reason::DuplicateObservation { .. })),
            "{p}: {x:?}"
        );
        assert_eq!(x.capability, Capability::Unsupported);
    }
}

#[test]
fn c8_empty_directory_competing_with_independent_tree_is_a_conflict() {
    let mut home = Fx::new(HOME);
    home.dir(b".claude/debug");
    let mut independent = Fx::new(b"/fw/debug");
    let res = build_with_roots(
        &mut [&mut home, &mut independent],
        &[
            ("/Users/u", SCANNED, "/Users/u"),
            ("/fw/debug", SCANNED, "/fw/debug"),
            ("/Users/u/.claude/debug", DUPLICATE, "/fw/debug"),
        ],
    );
    let a = assess(&res, "/Users/u/.claude/debug");
    assert!(
        has(&a, |r| matches!(r, Reason::DuplicateObservation { .. })),
        "{a:?}"
    );
    assert_eq!(a.capability, Capability::Unsupported);
}

#[test]
fn c17_conflict_is_deterministic_across_requested_root_order() {
    let make = |reverse: bool| {
        let mut home = Fx::new(HOME);
        home.dir(b".claude/debug");
        let mut independent = Fx::new(b"/fw/debug");
        let mut roots = vec![
            ("/Users/u", SCANNED, "/Users/u"),
            ("/fw/debug", SCANNED, "/fw/debug"),
            ("/Users/u/.claude/debug", DUPLICATE, "/fw/debug"),
        ];
        if reverse {
            roots.reverse();
        }
        build_with_roots(&mut [&mut home, &mut independent], &roots)
    };
    let a = make(false);
    let b = make(true);
    let x = assess(&a, "/Users/u/.claude/debug");
    let y = assess(&b, "/Users/u/.claude/debug");
    assert_eq!(x.disposition, y.disposition);
    assert_eq!(x.capability, y.capability);
    assert_eq!(x.unit, y.unit);
    assert_eq!(x.reasons, y.reasons);
}

#[test]
fn c7_c13_materialized_observations_and_placeholders() {
    let reg = builtin();
    let tools = ToolContext::unknown();
    for case in 0..6 {
        let mut home = Fx::new(HOME);
        let mut independent = Fx::new(b"/fw/debug");
        home.dir(b".claude/debug");
        match case {
            0 => {
                home.file(b".claude/debug/other", 1);
            }
            1 => {
                home.file(b".claude/debug", 1);
                independent.top.kind = Some(crate::platform::Kind::File);
            }
            2 => {
                home.at(b".claude/debug").ino = Some(77);
                independent.top.ino = Some(77);
            }
            3 => {
                home.nometa(b".claude/debug", crate::platform::Kind::Dir);
            }
            4 => {
                home.state(b".claude/debug", State::Excluded);
            }
            5 => {
                home.file(b".claude/debug/other", 1);
                independent.file(b"different", 1);
            }
            _ => unreachable!(),
        }
        let res = build_with_roots(
            &mut [&mut home, &mut independent],
            &[
                ("/Users/u", SCANNED, "/Users/u"),
                ("/fw/debug", SCANNED, "/fw/debug"),
                ("/Users/u/.claude/debug", DUPLICATE, "/fw/debug"),
            ],
        );
        let c = run(&res);
        let ax = assessor(&res, &c, &reg, &tools);
        let outer = ax.assess(node(&res, "/Users/u/.claude/debug"));
        let inner = ax.assess(node(&res, "/fw/debug"));
        let conflict =
            |a: &Assessment| has(a, |r| matches!(r, Reason::DuplicateObservation { .. }));
        assert_eq!(conflict(&outer), case != 4, "case {case}: {outer:?}");
        assert_eq!(conflict(&inner), case != 4, "case {case}: {inner:?}");
        if case != 4 {
            assert_eq!(outer.capability, Capability::Unsupported);
            assert_eq!(inner.capability, Capability::Unsupported);
        }
    }
}

#[test]
fn c15_c18_nested_conflict_stays_local_and_preserves_protection() {
    let mut home = Fx::new(HOME);
    rust_target(&mut home, "p", true);
    rust_target(&mut home, "q", true);
    home.state(b"p/target/debug", State::Excluded);
    let mut middle = Fx::new(b"/fw/debug");
    middle.dir(b"x");
    let mut inner = Fx::new(b"/fw/inner");
    inner.file(b".claude/.credentials.json", 1);
    let res = build_with_roots(
        &mut [&mut home, &mut middle, &mut inner],
        &[
            ("/Users/u", SCANNED, "/Users/u"),
            ("/fw/debug", SCANNED, "/fw/debug"),
            ("/fw/inner", SCANNED, "/fw/inner"),
            ("/Users/u/p/target/debug", DUPLICATE, "/fw/debug"),
            ("/fw/debug/x", DUPLICATE, "/fw/inner"),
        ],
    );
    let c = classify(
        &res,
        &moved("ai.claude.home", b"/fw/inner/.claude"),
        1,
        &cancel_never,
    )
    .unwrap();
    let reg = builtin();
    let p = assess_in(&res, &c, &reg, "/Users/u/p/target");
    assert_eq!(p.capability, Capability::Unsupported, "{p:?}");
    assert!(
        has(&p, |r| matches!(r, Reason::DuplicateObservation { .. })),
        "{p:?}"
    );
    assert_eq!(p.disposition, Protected, "{p:?}");
    let inner = assess_in(&res, &c, &reg, "/fw/inner/.claude/.credentials.json");
    assert_eq!(inner.disposition, Protected);
    assert!(
        has(&inner, |r| matches!(r, Reason::DuplicateObservation { .. })),
        "{inner:?}"
    );
    let q = assess_in(&res, &c, &reg, "/Users/u/q/target");
    assert_eq!(q.capability, Capability::Native, "{q:?}");
    assert!(!has(&q, |r| matches!(
        r,
        Reason::DuplicateObservation { .. }
    )));
}

#[test]
fn c6_collection_does_not_absorb_a_conflicting_member_label() {
    use crate::classify::index::{Direct, Label, NO_ALT};
    use crate::classify::model::Confidence;

    let mut fx = Fx::new(HOME);
    fx.file(format!(".claude/debug/{LOG}").as_bytes(), 3);
    let res = fx.build();
    let c = run(&res);
    let member = node(&res, &format!("/Users/u/.claude/debug/{LOG}"));
    let mut direct = c.directs().to_vec();
    direct.push(Direct {
        node: member.0,
        loc: Label::new(
            rule("claude.credentials"),
            Confidence::Recognized,
            Provenance::Observed,
        ),
        proj: Label::NONE,
        alt: NO_ALT,
    });
    direct.sort_by_key(|d| d.node);
    let c = Classification::new(
        res.identity().clone(),
        1,
        res.len(),
        direct,
        Vec::new(),
        Default::default(),
    );
    static T: &[Policy] = &[
        Policy::new("t.debug", &["claude.debug"], Conditional)
            .capability(Capability::Native)
            .unit(UnitModel::Members(Member::File(Names::Format {
                patterns: &[&[Token::Uuid, Token::Lit(".txt")]],
                basis: "claude-code-docs",
            })))
            .requires(&[P::IdentityRevalidated])
            .evidence(&[
                EvidenceRef::new(Documented, "claude-code-docs", &[Layout]).applies(CLAUDE_EXACT),
                EvidenceRef::new(Documented, "cargo-book", &[Consequences, RemovalScope]).applies(
                    Applicability::Independent {
                        basis: "cargo-book",
                    },
                ),
            ]),
        Policy::new("t.protected", &["claude.credentials"], Protected).evidence(&[DOC]),
    ];
    let reg = Registry::new(T).unwrap();
    let tools = claude_release();
    let a = assessor(&res, &c, &reg, &tools).assess(node(&res, "/Users/u/.claude/debug"));
    assert!(
        matches!(a.unit, CleanupUnit::Unresolved(Boundary::ConflictingModels)),
        "{a:?}"
    );
    assert_eq!(a.capability, Capability::Unsupported);
    assert_eq!(a.disposition, Protected);
}

/// `/x` and `/y`, each recorded (by alias) inside the other: relationships
/// no consistent scan can produce.
fn cyclic(order: [usize; 2]) -> ScanResult {
    let mut x = Fx::new(b"/x");
    x.file(b"f", 1).dir(b"y").state(b"y", State::Excluded);
    let mut y = Fx::new(b"/y");
    y.file(b".claude/.credentials.json", 1)
        .dir(b"x")
        .state(b"x", State::Excluded);
    let roots = [
        ("/x", SCANNED, "/x"),
        ("/y", SCANNED, "/y"),
        ("/x/y", DUPLICATE, "/y"),
        ("/y/x", DUPLICATE, "/x"),
    ];
    if order[0] == 0 {
        build_with_roots(&mut [&mut x, &mut y], &roots)
    } else {
        build_with_roots(&mut [&mut y, &mut x], &roots)
    }
}

#[test]
fn b14_cyclic_relationships_terminate_and_are_reported() {
    let locs = moved("ai.claude.home", b"/y/.claude");
    let reg = builtin();
    let tools = ToolContext::unknown();
    for order in [[0, 1], [1, 0]] {
        let res = cyclic(order);
        let c = classify(&res, &locs, 1, &cancel_never).unwrap();
        let ax = assessor(&res, &c, &reg, &tools);
        let first = node(&res, "/x");
        assert_eq!(
            ax.assess(node(&res, "/y/.claude/.credentials.json"))
                .disposition,
            Protected
        );
        let (x, y) = (node(&res, "/x"), node(&res, "/y"));
        let px = res.node(x).child(b"y").unwrap();
        let py = res.node(y).child(b"x").unwrap();
        for (p, n) in [("/x", x), ("/x/y", px), ("/y", y), ("/y/x", py)] {
            let a = ax.assess(n);
            check_invariants(&a);
            assert!(
                has(&a, |r| *r == Reason::InconsistentAttachment { tree: first }),
                "{order:?} {p}: {a:?}"
            );
            assert_eq!(a.capability, Capability::Unsupported);
            // Protected content still dominates, counted once.
            assert_eq!(a.disposition, Protected, "{p}: {a:?}");
            assert_eq!(descendants(&a), Some(2), "{p}: {a:?}");
        }
        // Every entry is assessable (the walks terminate).
        for i in 0..res.len() {
            check_invariants(&ax.assess(NodeId::from_index(i)));
        }
    }
}

#[test]
fn metamorphic_alias_order_and_equivalent_spellings_change_nothing() {
    let reg = builtin();
    let tools = claude_release();
    let canon_all = |res: &ScanResult| {
        let c = run(res);
        let ax = assessor(res, &c, &reg, &tools);
        let mut out: Vec<(Vec<u8>, String)> = (0..res.len())
            .map(NodeId::from_index)
            .map(|n| {
                (
                    crate::storage::locate::path_of(res, n),
                    canonical(res, &reg, &ax.assess(n)),
                )
            })
            .collect();
        out.sort();
        out
    };
    let base = canon_all(&alias_only([0, 1], &[]));
    assert_eq!(canon_all(&alias_only([1, 0], &[])), base);
    // An equivalent spelling (the stored path recorded again) adds no
    // relationship.
    let mut home = Fx::new(HOME);
    home.file(b"p/x", 1)
        .dir(b".claude")
        .state(b".claude", State::Excluded);
    let mut claude = Fx::new(b"/fw/claude");
    claude.file(b".credentials.json", 1).file(b"debug/a.txt", 2);
    let res = build_with_roots(
        &mut [&mut home, &mut claude],
        &[
            ("/Users/u", SCANNED, "/Users/u"),
            ("/fw/claude", SCANNED, "/fw/claude"),
            ("/Users/u/.claude", DUPLICATE, "/fw/claude"),
            ("/Users/u/.claude", DUPLICATE, "/fw/claude"),
            ("/fw/claude", DUPLICATE, "/fw/claude"),
        ],
    );
    assert_eq!(canon_all(&res), base);
}

// ---- filesystem boundaries (B15–B19; B20 in P16)

fn target_with_mount(m: Option<(u64, bool)>, at: &[u8]) -> ScanResult {
    let mut fx = Fx::new(HOME);
    rust_target(&mut fx, "p", true);
    if let Some((dev, flag)) = m {
        let mut f = at.to_vec();
        f.extend_from_slice(b"/f");
        fx.file(&f, 5).mount(at, dev, flag);
    }
    fx.build()
}

fn boundary_observed(res: &ScanResult, path: &str) -> bool {
    let cls = run(res);
    let reg = builtin();
    let tools = ToolContext::default();
    let assessor = Assessor::new(res, &cls, &reg, &tools, &|| false).unwrap();
    assessor
        .assess_stoppable(node(res, path), &|| false)
        .unwrap()
        .1
}

#[test]
fn b18_no_native_unit_spans_a_filesystem_boundary() {
    let reg = builtin();
    let tools = ToolContext::unknown();
    // Negative control: no boundary, native.
    let res = target_with_mount(None, b"");
    let c = run(&res);
    let ax = assessor(&res, &c, &reg, &tools);
    let target = node(&res, "/Users/u/p/target");
    let a = ax.assess(target);
    assert_eq!(a.capability, Capability::Native, "{a:?}");
    assert!(!ax.assess_stoppable(target, &cancel_never).unwrap().1);
    assert!(!has(&a, |r| matches!(r, Reason::FilesystemBoundary { .. })));
    // The mount flag on the same device (device ids alone would miss it),
    // a device change without the flag, and both, at any depth.
    for m in [(1, true), (9, false), (9, true)] {
        for at in [b"p/target/disk".as_slice(), b"p/target/debug/deep/disk"] {
            let res = target_with_mount(Some(m), at);
            let c = run(&res);
            let ax = assessor(&res, &c, &reg, &tools);
            let target = node(&res, "/Users/u/p/target");
            let a = ax.assess(target);
            check_invariants(&a);
            assert_eq!(a.disposition, Regenerable, "{m:?}: disposition unchanged");
            assert_eq!(a.unit, CleanupUnit::Artifact);
            assert_eq!(a.capability, Capability::Unsupported, "{m:?}: {a:?}");
            assert!(ax.assess_stoppable(target, &cancel_never).unwrap().1);
            assert!(
                has(&a, |r| *r == Reason::FilesystemBoundary { count: 1 }),
                "{a:?}"
            );
            // Ancestors see it too; the mount itself is a mount point.
            let p = ax.assess(node(&res, "/Users/u/p"));
            assert!(has(&p, |r| *r == Reason::FilesystemBoundary { count: 1 }));
            let mut path = b"/Users/u/".to_vec();
            path.extend_from_slice(at);
            let d = ax.assess(node(&res, std::str::from_utf8(&path).unwrap()));
            check_invariants(&d);
            assert!(has(&d, |r| *r == Reason::MountPoint), "{d:?}");
            assert_ne!(d.capability, Capability::Native);
            // Siblings outside the boundary are unaffected.
            let app = ax.assess(node(&res, "/Users/u/p/target/debug/app"));
            assert!(!has(&app, |r| matches!(
                r,
                Reason::FilesystemBoundary { .. }
            )));
        }
    }
}

#[test]
fn b19_boundaries_are_counted_once_and_compactly() {
    let mut fx = Fx::new(HOME);
    rust_target(&mut fx, "p", true);
    fx.file(b"p/target/a/f", 1)
        .mount(b"p/target/a", 9, true)
        .file(b"p/target/a/b/f", 1)
        .mount(b"p/target/a/b", 10, false)
        .dir(b"p/target/c")
        .state(b"p/target/c", State::OtherFs);
    let res = fx.build();
    let t = node(&res, "/Users/u/p/target");
    assert_eq!(res.node(t).fs_boundaries_below(), 3);
    assert_eq!(
        res.node(node(&res, "/Users/u/p/target/a"))
            .fs_boundaries_below(),
        1
    );
    assert!(res.node(node(&res, "/Users/u/p/target/c")).is_fs_boundary());
    let a = assess(&res, "/Users/u/p/target");
    assert!(
        has(&a, |r| *r == Reason::FilesystemBoundary { count: 3 }),
        "{a:?}"
    );
    // Without boundaries nothing is allocated for them.
    let plain = target_with_mount(None, b"");
    let one = target_with_mount(Some((9, true)), b"p/target/disk");
    let (mp, mo) = (plain.memory_usage(), one.memory_usage());
    assert!(mo.dir_stats > mp.dir_stats, "{mp:?} {mo:?}");
    assert_eq!(
        plain.node(node(&plain, "/Users/u")).fs_boundaries_below(),
        0
    );
}

#[test]
fn b17_a_nested_tree_attached_across_a_boundary_is_one() {
    // The home holds an `other-fs` placeholder for `p/target/disk`; the
    // mounted filesystem is scanned as its own tree (by its stored path, or
    // only through an alias): the boundary is counted once, where the
    // placeholder stands, and the target is not native.
    for alias in [false, true] {
        let mut home = Fx::new(HOME);
        rust_target(&mut home, "p", true);
        home.dir(b"p/target/disk")
            .state(b"p/target/disk", State::OtherFs);
        let stored: &[u8] = if alias {
            b"/Volumes/disk"
        } else {
            b"/Users/u/p/target/disk"
        };
        let mut disk = Fx::new(stored);
        disk.file(b"f", 1).mount(b"", 9, true);
        let stored = std::str::from_utf8(stored).unwrap();
        let mut roots = vec![("/Users/u", SCANNED, "/Users/u"), (stored, SCANNED, stored)];
        if alias {
            roots.push(("/Users/u/p/target/disk", DUPLICATE, "/Volumes/disk"));
        }
        let res = build_with_roots(&mut [&mut home, &mut disk], &roots);
        let a = assess(&res, "/Users/u/p/target");
        check_invariants(&a);
        assert_eq!(a.capability, Capability::Unsupported, "{a:?}");
        assert!(
            has(&a, |r| *r == Reason::FilesystemBoundary { count: 1 }),
            "{alias}: {a:?}"
        );
    }
    // A nested tree on another device whose representation is not a
    // boundary (an excluded placeholder): the attachment itself crosses.
    let mut home = Fx::new(HOME);
    rust_target(&mut home, "p", true);
    home.dir(b"p/target/disk")
        .state(b"p/target/disk", State::Excluded);
    let mut disk = Fx::new(b"/Users/u/p/target/disk");
    disk.file(b"f", 1).mount(b"", 9, false);
    let res = build_trees(&mut [&mut home, &mut disk], Vec::new());
    let a = assess(&res, "/Users/u/p/target");
    assert!(boundary_observed(&res, "/Users/u/p/target"));
    assert!(
        has(&a, |r| *r == Reason::FilesystemBoundary { count: 1 }),
        "{a:?}"
    );
    // Negative control: the same nested tree on the same device, not a
    // mount, adds no boundary (the excluded placeholder still makes the
    // target incomplete).
    let mut home = Fx::new(HOME);
    rust_target(&mut home, "p", true);
    home.dir(b"p/target/disk")
        .state(b"p/target/disk", State::Excluded);
    let mut disk = Fx::new(b"/Users/u/p/target/disk");
    disk.file(b"f", 1);
    let res = build_trees(&mut [&mut home, &mut disk], Vec::new());
    let a = assess(&res, "/Users/u/p/target");
    assert!(!boundary_observed(&res, "/Users/u/p/target"));
    assert!(
        !has(&a, |r| matches!(r, Reason::FilesystemBoundary { .. })),
        "{a:?}"
    );
}

#[test]
fn review_incomplete_attached_tree_limits_enclosing_unit() {
    for state in [State::Scanned, State::Unreadable, State::Excluded] {
        let mut home = Fx::new(HOME);
        rust_target(&mut home, "p", true);
        let mut inner = Fx::new(b"/Users/u/p/target/nested");
        inner.state(b"", state);
        let res = build_trees(&mut [&mut home, &mut inner], Vec::new());
        let a = assess(&res, "/Users/u/p/target");
        check_invariants(&a);
        if state == State::Scanned {
            assert_eq!(a.capability, Capability::Native);
        } else {
            assert_eq!(a.capability, Capability::Unsupported);
            assert_eq!(a.disposition, Conditional);
            assert!(a.reasons.contains(&Reason::Incomplete));
            assert!(a.preconditions.contains(P::ObservationComplete));
            assert!(a.preconditions.contains(P::NoProtectedDescendants));
        }
    }
}

#[test]
fn review_conflict_reaches_tree_attached_inside_either_view() {
    for inner_alias in ["/middle/nested", "/home/view/nested"] {
        let mut home = Fx::new(b"/home");
        home.dir(b"view/nested")
            .state(b"view/nested", State::Excluded);
        rust_target(&mut home, "sibling", true);
        let mut middle = Fx::new(b"/middle");
        middle.dir(b"nested").state(b"nested", State::Excluded);
        let mut inner = Fx::new(b"/inner");
        rust_target(&mut inner, "p", true);
        let res = build_with_roots(
            &mut [&mut home, &mut middle, &mut inner],
            &[
                ("/home/view", DUPLICATE, "/middle"),
                (inner_alias, DUPLICATE, "/inner"),
            ],
        );
        let a = assess(&res, "/inner/p/target");
        assert!(
            has(&a, |r| matches!(r, Reason::DuplicateObservation { .. })),
            "{a:?}"
        );
        assert_eq!(a.capability, Capability::Unsupported);
        assert!(!a.unit.is_resolved());
        assert_eq!(
            assess(&res, "/home/sibling/target").capability,
            Capability::Native
        );
    }
}

#[test]
fn review_competing_roots_share_protected_evidence() {
    for covering_has_credentials in [true, false] {
        for reverse in [true, false] {
            let mut home = Fx::new(b"/home");
            home.dir(b"view");
            let mut independent = Fx::new(b"/other");
            let (owner, path) = if covering_has_credentials {
                (&mut home, b"view/.codex/auth.json".as_slice())
            } else {
                (&mut independent, b".codex/auth.json".as_slice())
            };
            owner.file(path, 1);
            let mut trees = [&mut home, &mut independent];
            if reverse {
                trees.reverse();
            }
            let res = build_with_roots(
                &mut trees,
                &[
                    ("/home/view", DUPLICATE, "/other"),
                    ("/home/view", DUPLICATE, "/other"),
                ],
            );
            let locs = moved("ai.codex.home", b"/home/view/.codex");
            let c = classify(&res, &locs, 1, &cancel_never).unwrap();
            let reg = builtin();
            let tools = ToolContext::unknown();
            let ax = assessor(&res, &c, &reg, &tools);
            let home = node(&res, "/home");
            let rep = res.node(home).child(b"view").unwrap();
            let protected = reference_protected(&res, &c, &reg);
            for i in 0..res.len() {
                let id = NodeId::from_index(i);
                let path = crate::storage::locate::path_of(&res, id);
                let expected = protected
                    .iter()
                    .any(|p| crate::storage::locate::below(&path, p).is_some());
                assert_eq!(ax.assess(id).disposition == Protected, expected, "{path:?}");
            }
            let cred = ax.assess(node(&res, "/home/view/.codex/auth.json"));
            for id in [home, rep, node(&res, "/other")] {
                let a = ax.assess(id);
                check_invariants(&a);
                assert_eq!(a.disposition, Protected, "{a:?}");
                assert!(a.impacts.includes(cred.impacts));
                assert!(a.preconditions.includes(cred.preconditions));
                assert!(a.effects.includes(cred.effects));
                assert_eq!(descendants(&a), Some(2), "{a:?}");
            }
        }
    }
}
