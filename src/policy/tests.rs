//! Behavioural tests of policy resolution on in-memory scan results
//! (`classify::fixture`): no filesystem access, no processes. The P-numbers
//! refer to the scenarios of docs/policy.md, *Test matrix*.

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
    l.targets.retain(|(t, _)| *t != id);
    l.targets.push((id, at.to_vec()));
    l
}

fn claude_home_at(at: &[u8]) -> Locations {
    moved("ai.claude.home", at)
}
use crate::storage::{NodeId, ScanResult, State};

// ---------------------------------------------------------------------
// Helpers

fn builtin() -> Registry {
    Registry::builtin().unwrap_or_else(|e| panic!("built-in table: {e}"))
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

const DOC: EvidenceRef = EvidenceRef {
    status: Documented,
    source: "cargo-book",
};
const CONV: EvidenceRef = EvidenceRef {
    status: Conventional,
    source: "electron-convention",
};

/// Every affirmative assessment carries live revalidation, and none is
/// without preconditions (invariants 1 and 7).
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
    if a.mechanism.is_some() {
        assert!(a.disposition.is_affirmative(), "{a:?}");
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
        .evidence(&[DOC])
        .versions(Versions::Stable)];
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
    assert_eq!(a.mechanism, Some(Mechanism::Command("cargo clean")));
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
        assert_eq!(a.mechanism, None);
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
            .evidence(&[DOC])
            .versions(Versions::Stable),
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
            .requires(&[P::IdentityRevalidated])
            .evidence(&[DOC])
            .versions(Versions::Stable)
            .mechanism(Mechanism::Command("cargo clean")),
        Policy::new("b", &["jvm.maven-target"], ToolManaged)
            .requires(&[P::IdentityRevalidated])
            .evidence(&[DOC])
            .versions(Versions::Stable)
            .mechanism(Mechanism::Command("mvn clean")),
    ];
    let reg = Registry::new(T).unwrap();
    let c = run(&res);
    let a = assess_in(&res, &c, &reg, "/Users/u/mix/target");
    assert_eq!(a.disposition, Unknown);
    assert!(has(&a, |r| matches!(r, Reason::Conflict { .. })), "{a:?}");
    assert_eq!(a.mechanism, None);

    // Complementary labels (a build directory inside an agent worktree):
    // the stricter one wins, and differing mechanisms cancel out.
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
    assert_eq!(a.mechanism, None);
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
        let e = c.primary(&res, node(&res, p)).unwrap();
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

#[test]
fn p8_unknown_tool_version_requires_establishing_it() {
    let mut fx = Fx::new(HOME);
    fx.file(b".codex/cache/codex_apps_tools/t.json", 4);
    let res = fx.build();
    let c = run(&res);
    let reg = builtin();
    let n = node(&res, "/Users/u/.codex/cache");
    let unknown = ToolContext::unknown();
    let a = assessor(&res, &c, &reg, &unknown).assess(n);
    assert_eq!(a.disposition, Conditional, "{a:?}");
    assert!(a.preconditions.contains(P::ToolVersionEstablished));
    assert!(has(&a, |r| matches!(r, Reason::UnknownVersion { .. })));
    check_invariants(&a);

    let inside = ToolContext::unknown().with_version("codex", Version::new(0, 174, 0));
    let a = assessor(&res, &c, &reg, &inside).assess(n);
    assert_eq!(a.disposition, Regenerable, "{a:?}");
    assert!(!a.preconditions.contains(P::ToolVersionEstablished));
    check_invariants(&a);

    let later = ToolContext::unknown().with_version("codex", Version::new(0, 175, 0));
    let a = assessor(&res, &c, &reg, &later).assess(n);
    assert_eq!(a.disposition, Unknown, "{a:?}");
    assert!(has(&a, |r| matches!(r, Reason::VersionOutOfRange { .. })));
    let earlier = ToolContext::unknown().with_version("codex", Version::new(0, 173, 9));
    assert_eq!(
        assessor(&res, &c, &reg, &earlier).assess(n).disposition,
        Unknown
    );
}

#[test]
fn p9_unverified_layouts_stay_conditional_or_restrictive() {
    let home = b"/Users/u/Library/Application Support/Claude";
    let mut fx = Fx::new(HOME);
    fx.file(b"Library/Application Support/Claude/Cache/data_0", 40)
        .file(b".codex/prompts/p.md", 1);
    let res = fx.build();
    let mut locs = locations();
    locs.targets.push(("ai.claude.app-support", home.to_vec()));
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
    assert_eq!(
        Registry::new(WEAK).unwrap_err(),
        RegistryError::WeakRegenerable("w")
    );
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
fn p13_tool_managed_mechanism() {
    let mut fx = Fx::new(HOME);
    fx.file(b".claude/file-history/s/a@v1", 10)
        .file(b".codex/plugins/cache/p/x", 1);
    let res = fx.build();
    let a = assess(&res, "/Users/u/.claude/file-history");
    assert_eq!(a.disposition, ToolManaged, "{a:?}");
    assert_eq!(a.mechanism, Some(Mechanism::Setting("cleanupPeriodDays")));
    assert!(a.impacts.contains(Impact::RecoveryCheckpointLoss));
    check_invariants(&a);
    let a = assess(&res, "/Users/u/.codex/plugins");
    assert_eq!(
        a.mechanism,
        Some(Mechanism::Command("codex plugin uninstall"))
    );
    // Negative control: two policies naming different mechanisms give
    // none (P5 covers the complementary-label case).
    static T: &[Policy] = &[
        Policy::new("a", &["claude.file-history"], ToolManaged)
            .requires(&[P::IdentityRevalidated])
            .evidence(&[DOC])
            .versions(Versions::Stable)
            .mechanism(Mechanism::Command("one")),
        Policy::new("b", &["claude.home"], ToolManaged)
            .requires(&[P::IdentityRevalidated])
            .evidence(&[DOC])
            .versions(Versions::Stable)
            .mechanism(Mechanism::Command("two")),
    ];
    let reg = Registry::new(T).unwrap();
    let c = run(&res);
    let a = assess_in(&res, &c, &reg, "/Users/u/.claude/file-history/s");
    // Inherited from file-history; the home's label is not this entry's.
    assert_eq!(a.mechanism, Some(Mechanism::Command("one")));
    let a = assess_in(&res, &c, &reg, "/Users/u/.claude");
    assert_eq!(a.mechanism, Some(Mechanism::Command("two")));
}

/// Layout-independent form of an assessment: node ids become paths.
fn canonical(res: &ScanResult, reg: &Registry, a: &Assessment) -> String {
    let path = |n: NodeId| res.node(n).path().display().to_string();
    let applied: Vec<String> = a
        .applied
        .iter()
        .map(|x| {
            format!(
                "{}:{}:{}:{}",
                reg.get(x.policy).id,
                x.rule.rule().id,
                match x.role {
                    Role::Direct => "direct".to_string(),
                    Role::Inherited { from } => path(from),
                },
                x.contribution.as_str()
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
            other => format!("{other:?}"),
        })
        .collect();
    format!(
        "{} {:?} {:?} {:?} {applied:?} {reasons:?}",
        a.disposition.as_str(),
        a.impacts.iter().collect::<Vec<_>>(),
        a.preconditions.iter().collect::<Vec<_>>(),
        a.mechanism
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
        assert_eq!(a.mechanism, None);
    }
}

#[test]
fn p16_evaluation_performs_no_io_and_no_mutation() {
    // Paths that exist nowhere: any filesystem access would fail or differ.
    let mut fx = Fx::new(b"/nonexistent/sweep-policy/u");
    fx.file(b"p/Cargo.toml", 1)
        .file(b"p/target/CACHEDIR.TAG", 1)
        .file(b"p/target/.rustc_info.json", 1)
        .file(b"p/target/debug/x", 9);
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
            let e = c.effective(&res, n);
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
    assert!(ax.memory_usage() <= c.direct_len() * 128 + 64);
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
    let reg = builtin();
    assert!(!reg.all().is_empty());
    for p in reg.all() {
        for r in p.rules {
            let (_, q) = reg.policy_for(rule(r)).unwrap();
            assert_eq!(q.id, p.id);
        }
    }
    // Most rules deliberately have no policy.
    let bound = rules::all()
        .iter()
        .filter(|r| reg.policy_for(rule(r.id)).is_some())
        .count();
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
    rejects!(
        RegistryError::ToolManagedWithoutMechanism(_),
        [Policy::new("x", &["claude.home"], ToolManaged)
            .requires(&[P::IdentityRevalidated])
            .evidence(&[DOC])]
    );
    // Covers: protected content, a non-structural rule without policy, and
    // a coverer that does not state the covered consequences.
    rejects!(
        RegistryError::InvalidCover { .. },
        [
            Policy::new("w", &["claude.project-worktrees"], Conditional)
                .requires(&[P::IdentityRevalidated])
                .evidence(&[DOC])
                .covers(&["claude.credentials"]),
            Policy::new("c", &["claude.credentials"], Protected).evidence(&[DOC]),
        ]
    );
    rejects!(
        RegistryError::InvalidCover { .. },
        [Policy::new("w", &["claude.project-worktrees"], Conditional)
            .requires(&[P::IdentityRevalidated])
            .evidence(&[DOC])
            .covers(&["node.node-modules"])]
    );
    rejects!(
        RegistryError::InvalidCover { .. },
        [
            Policy::new("w", &["claude.project-worktrees"], Conditional)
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
        if let Some(
            Mechanism::Command(m)
            | Mechanism::Setting(m)
            | Mechanism::AppInterface(m)
            | Mechanism::Automatic(m),
        ) = p.mechanism
        {
            texts.push(m);
        }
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
        if let Versions::Range { tool, .. } = p.versions {
            assert!(doc.contains(&format!("`{tool}`")), "{tool}");
        }
    }
}
