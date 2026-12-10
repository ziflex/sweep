use super::*;
use crate::classify::fixture::{Fx, HOME, build_trees, build_with_roots, locations, run};
use crate::classify::{Locations, classify};
use crate::platform::Kind;
use crate::storage::{RootStatus, ScanBuilder, ScanInfo};
use std::cell::Cell;
use std::path::Path;

fn cargo(f: &mut Fx, project: &str) {
    let tag = format!("{project}/target/CACHEDIR.TAG");
    f.file(format!("{project}/Cargo.toml").as_bytes(), 1)
        .file(tag.as_bytes(), 0);
    f.at(tag.as_bytes()).nlink = Some(1);
}

fn build(scan: &ScanResult) -> Plan<'_> {
    Plan::build(scan, &run(scan), &|| false).unwrap()
}

fn item<'p>(plan: &'p Plan<'_>, p: &str) -> &'p Candidate {
    plan.candidates()
        .iter()
        .find(|i| i.path == Path::new(p))
        .unwrap_or_else(|| panic!("missing {p}"))
}

#[test]
fn pl1_to_pl4_requires_direct_corroborated_cargo_evidence() {
    let mut fx = Fx::new(HOME);
    cargo(&mut fx, "good");
    cargo(&mut fx, "ambiguous");
    fx.file(b"good/target/debug/app", 800)
        .dir(b"bare/target")
        .file(b"inferred/Cargo.toml", 3)
        .dir(b"inferred/target")
        .file(b"ambiguous/pom.xml", 1)
        .dir(b"ambiguous/target/classes");
    fx.at(b"good/target/debug/app").nlink = Some(1);
    let scan = fx.build();
    let plan = build(&scan);
    assert_eq!(plan.counts().potential, 1);
    let good = item(&plan, "/Users/u/good/target");
    assert_eq!(
        good.assessment().scope,
        UnitScope::Observed(CleanupUnit::Artifact)
    );
    assert_eq!(good.status(), Status::Potential);
    assert_eq!(good.estimate.unwrap().eligible_observed_bytes, 800);
    for p in ["/Users/u/inferred/target", "/Users/u/ambiguous/target"] {
        assert_eq!(item(&plan, p).status(), Status::Blocked);
    }
    assert!(
        !plan
            .candidates()
            .iter()
            .any(|c| c.path.ends_with("bare/target")
                || c.path.ends_with("debug")
                || c.path.ends_with("app"))
    );
    assert_eq!(plan.selection().totals(&plan, &|| false).unwrap().units, 0);

    let mut narrow = Fx::new(b"/Users/u/good/target/debug");
    narrow.file(b"app", 800);
    assert_eq!(build(&narrow.build()).counts().potential, 0);
}

fn relocated_codex(path: &[u8]) -> Locations {
    let mut loc = locations();
    let codex = loc
        .targets
        .iter_mut()
        .find(|(id, ..)| *id == "ai.codex.home")
        .unwrap();
    codex.1 = path.to_vec();
    loc
}

#[test]
fn pl5_and_pl13_protected_descendants_dominate_even_in_separate_trees() {
    let mut outer = Fx::new(HOME);
    cargo(&mut outer, "p");
    let path = b"/Users/u/p/target/agent";
    let loc = relocated_codex(path);
    outer.file(b"p/target/agent/auth.json", 8);
    let single = outer.build();

    let mut outer = Fx::new(HOME);
    cargo(&mut outer, "p");
    outer
        .dir(b"p/target/agent")
        .state(b"p/target/agent", State::Excluded);
    let mut nested = Fx::new(path);
    nested.file(b"auth.json", 8);
    let separate = build_trees(&mut [&mut nested, &mut outer], Vec::new());

    for scan in [&single, &separate] {
        let classification = classify(scan, &loc, 0, &|| false).unwrap();
        let plan = Plan::build(scan, &classification, &|| false).unwrap();
        let target = item(&plan, "/Users/u/p/target");
        assert_eq!(target.status(), Status::Blocked);
        assert_eq!(target.assessment().disposition, Disposition::Protected);
        assert!(target.display.assessment.reasons.iter().any(|r| matches!(
            r,
            Reason::Descendants {
                strictest: Disposition::Protected,
                ..
            }
        )));
        assert!(matches!(
            plan.selection().select(&plan, target.id()),
            Err(Error::CannotSelect)
        ));
    }
}

#[test]
fn pl6_incomplete_units_are_blocked_locally() {
    let mut fx = Fx::new(HOME);
    cargo(&mut fx, "good");
    cargo(&mut fx, "partial");
    cargo(&mut fx, "skipped");
    fx.nometa(b"partial/target/noaccess", Kind::File)
        .state(b"skipped/target/build", State::Excluded);
    let scan = fx.build();
    assert!(!scan.complete());
    let plan = build(&scan);
    assert_eq!(plan.counts().potential, 1);
    for p in ["partial", "skipped"] {
        let bad = item(&plan, &format!("/Users/u/{p}/target"));
        assert_eq!(bad.status(), Status::Blocked);
        assert!(!bad.display.complete);
        assert!(bad.estimate.is_none());
    }
}

#[test]
fn pl7_and_pl8_even_fully_observed_mounts_block_the_unit() {
    for (dev, flag) in [(2, false), (1, true)] {
        let mut fx = Fx::new(HOME);
        cargo(&mut fx, "p");
        fx.file(b"p/target/debug/nested/file", 10)
            .mount(b"p/target/debug/nested", dev, flag);
        let scan = fx.build();
        assert!(scan.complete());
        let plan = build(&scan);
        let target = item(&plan, "/Users/u/p/target");
        assert_eq!(target.status(), Status::Blocked);
        assert!(
            target
                .display
                .findings
                .contains(&Finding::FilesystemBoundary)
        );
        assert!(target.qualifications.contains(&Qualification {
            requirement: Requirement::FilesystemBoundaryAbsent,
            state: QualificationState::Unsatisfied,
        }));
    }
}

#[test]
fn pl9_to_pl11_matching_requested_roots_never_duplicate_a_candidate() {
    let mut fx = Fx::new(HOME);
    cargo(&mut fx, "p");
    let base = fx.build();
    let roots = [
        (
            "/Users/u/p/target",
            RootStatus::Covered,
            "/Users/u/p/target",
        ),
        (
            "/Users/u/p/TARGET",
            RootStatus::Duplicate,
            "/Users/u/p/target",
        ),
        ("/Users/u", RootStatus::Scanned, "/Users/u"),
        (
            "/Users/u/p/target",
            RootStatus::Duplicate,
            "/Users/u/p/target",
        ),
        ("/Users/u/p", RootStatus::Covered, "/Users/u/p"),
    ];
    let aliased = build_with_roots(&mut [&mut fx], &roots);
    assert_eq!(
        build(&base).all_potential(),
        build(&aliased).all_potential()
    );
    assert_eq!(build(&aliased).counts().potential, 1);
}

#[test]
fn pl12_competing_observations_and_missing_attachment_paths_are_blocked() {
    for missing_intermediate in [false, true] {
        let mut a = Fx::new(HOME);
        cargo(&mut a, "p");
        let path = b"/Users/u/p/target/sub/child";
        if !missing_intermediate {
            a.dir(b"p/target/sub/child");
        }
        let mut b = Fx::new(path);
        b.file(b"e", 64);
        let scan = build_trees(&mut [&mut a, &mut b], Vec::new());
        let plan = build(&scan);
        let c = item(&plan, "/Users/u/p/target");
        assert_eq!(c.status(), Status::Blocked);
        assert!(c.qualifications.contains(&Qualification {
            requirement: Requirement::FilesystemBoundaryAbsent,
            state: QualificationState::Indeterminate,
        }));
        assert!(
            c.display
                .findings
                .iter()
                .any(|f| matches!(f, Finding::IndependentTree { .. }))
        );
        if !missing_intermediate {
            assert!(
                c.display
                    .findings
                    .iter()
                    .any(|f| matches!(f, Finding::CompetingObservation { .. }))
            );
        }
    }
}

#[test]
fn pl14_to_pl16_selection_counts_all_links_once_and_ignores_attribution_owner() {
    let mut fx = Fx::new(HOME);
    cargo(&mut fx, "a");
    cargo(&mut fx, "b");
    fx.link(b"a/target/one", 110, 8)
        .link(b"a/target/two", 110, 8)
        .link(b"a/target/shared", 111, 16)
        .link(b"b/target/shared", 111, 16)
        .link(b"0-outside", 112, 32)
        .link(b"b/target/survives", 112, 32);
    let scan = fx.build();
    let plan = build(&scan);
    let a = item(&plan, "/Users/u/a/target");
    let b = item(&plan, "/Users/u/b/target");
    assert_eq!(
        a.estimate
            .unwrap()
            .observed_file_allocation_upper_bound_bytes,
        Some(8)
    );
    assert_eq!(
        b.estimate
            .unwrap()
            .observed_file_allocation_upper_bound_bytes,
        Some(0)
    );
    assert_eq!(b.display.measured.unique, b.display.measured.allocated - 48);
    let mut selection = plan.selection();
    for (ids, expected) in [
        (vec![a.id()], 8),
        (vec![b.id()], 0),
        (vec![a.id(), b.id()], 24),
        (vec![], 0),
    ] {
        selection.replace(&plan, ids).unwrap();
        let totals = selection.totals(&plan, &|| false).unwrap();
        assert_eq!(totals.estimate.eligible_observed_bytes, expected);
        assert_eq!(
            totals.estimate.eligible_observed_bytes,
            reference_bytes(&plan, &selection)
        );
    }
    assert_eq!(
        plan.all_potential().estimate.observed_surviving_allocations,
        1
    );
}

fn reference_bytes(plan: &Plan<'_>, selection: &Selection) -> u64 {
    // Deliberately rebuild the full list of names and group by identity,
    // independently of LinkGroup and the planner's compact contributions.
    let mut paths = BTreeMap::<AllocId, Vec<(bool, u32, u64)>>::new();
    let scan = plan.scan();
    let selected: Vec<_> = plan
        .candidates()
        .iter()
        .filter(|c| selection.contains(c.id()))
        .map(Candidate::node)
        .collect();
    for &root in scan.trees() {
        scan.walk(root, |n| {
            if let Some(id) = n
                .alloc_id()
                .filter(|id| !id.weak() && !n.has_weak_allocation_peer())
            {
                let inside = selected
                    .iter()
                    .any(|&r| n.id() == r || crate::storage::locate::is_below(scan, n.id(), r));
                paths
                    .entry(id)
                    .or_default()
                    .push((inside, n.nlink(), n.allocated()));
            }
            true
        });
    }
    paths
        .into_values()
        .filter_map(|group| {
            let bytes = group[0].2;
            group
                .iter()
                .all(|&(selected, nlink, size)| {
                    selected && nlink as usize == group.len() && size == bytes
                })
                .then_some(bytes)
        })
        .sum()
}

#[test]
fn pl17_and_pl18_outside_links_and_conflicting_identity_have_no_precise_bound() {
    let mut fx = Fx::new(HOME);
    cargo(&mut fx, "p");
    fx.link(b"p/target/unobserved", 110, 128)
        .link(b"p/target/count1", 111, 64)
        .link(b"p/target/count2", 111, 64)
        .link(b"p/target/size1", 112, 32)
        .link(b"p/target/size2", 112, 40)
        .link(b"p/target/weak", 113, 16)
        .link(b"p/target/strong", 113, 16)
        .file(b"p/target/unknown-links", 8)
        .file(b"p/target/ordinary", 4);
    fx.at(b"p/target/count1").nlink = Some(1);
    fx.at(b"p/target/weak").btime = Some(0);
    fx.at(b"p/target/strong").nlink = Some(1);
    fx.at(b"p/target/unknown-links").nlink = Some(0);
    fx.at(b"p/target/ordinary").nlink = Some(1);
    let scan = fx.build();
    let plan = build(&scan);
    let savings = plan.all_potential().estimate;
    assert_eq!(savings.eligible_observed_bytes, 4);
    assert_eq!(savings.observed_file_allocation_upper_bound_bytes, None);
    assert_eq!(savings.inferred_unobserved_allocations, 1);
    assert_eq!(savings.indeterminate_allocations, 2);
    assert_eq!(savings.indeterminate_entries, 3);
}

#[test]
fn pl19_to_pl21_foreign_inputs_are_rejected_and_bulk_selection_is_atomic() {
    let mut fx = Fx::new(HOME);
    cargo(&mut fx, "a");
    fx.file(b"b/Cargo.toml", 1).dir(b"b/target");
    let scan = fx.build();
    let foreign = fx.build();
    assert!(matches!(
        Plan::build(&scan, &run(&foreign), &|| false),
        Err(Error::ForeignClassification)
    ));
    let plan = build(&scan);
    let this = item(&plan, "/Users/u/a/target").id();
    let blocked = item(&plan, "/Users/u/b/target").id();
    let second = build(&scan);
    let other = item(&second, "/Users/u/a/target").id();
    assert_ne!(this, other);
    let mut s = plan.selection();
    assert!(matches!(
        s.select(&plan, other),
        Err(Error::ForeignSelection)
    ));
    assert!(matches!(
        s.totals(&second, &|| false),
        Err(Error::ForeignSelection)
    ));
    assert!(matches!(s.select(&plan, blocked), Err(Error::CannotSelect)));
    assert!(s.select(&plan, this).unwrap());
    assert!(!s.select(&plan, this).unwrap());
    assert!(matches!(
        s.replace(&plan, [other]),
        Err(Error::ForeignSelection)
    ));
    assert!(s.contains(this));
    s.replace(&plan, [this, this]).unwrap();
    assert_eq!(s.totals(&plan, &|| false).unwrap().units, 1);
    assert!(s.deselect(&plan, this).unwrap());
    assert!(!s.deselect(&plan, this).unwrap());
    s.select(&plan, this).unwrap();
    s.clear();
    assert_eq!(s.totals(&plan, &|| false).unwrap().units, 0);
}

#[test]
fn pl22_and_pl23_unsupported_policies_and_outstanding_live_requirements() {
    let mut fx = Fx::new(HOME);
    cargo(&mut fx, "a");
    fx.file(b".codex/cache/file", 1024)
        .file(b".codex/auth.json", 64)
        .file(b".codex/state_5.sqlite", 64)
        .file(b".claude/debug/123.txt", 64);
    let scan = fx.build();
    let plan = build(&scan);
    let target = item(&plan, "/Users/u/a/target");
    for req in [
        Requirement::Policy(Precondition::AppStopped),
        Requirement::Policy(Precondition::IdentityRevalidated),
        Requirement::NoActiveWriter,
    ] {
        assert!(target.qualifications.contains(&Qualification {
            requirement: req,
            state: QualificationState::NotEvaluated,
        }));
    }
    assert!(
        target
            .qualifications
            .iter()
            .all(|q| q.state != QualificationState::Satisfied)
    );
    let cache = item(&plan, "/Users/u/.codex/cache");
    assert_eq!(cache.status(), Status::Unsupported);
    assert!(cache.display.assessment.reasons.iter().any(|r| matches!(
        r,
        Reason::UnknownVersion { .. } | Reason::NoReleaseCorrespondence { .. }
    )));
    let summaries = plan.diagnostic_summaries();
    for reason in [
        DiagnosticReason::UnsupportedProfile,
        DiagnosticReason::UnsupportedCapability,
    ] {
        assert!(
            summaries.iter().any(|s| s.profile.is_none()
                && s.status == Status::Unsupported
                && s.reason == reason)
        );
    }
    assert!(summaries.iter().any(|s| s.profile.is_none()
        && s.status == Status::Unsupported
        && matches!(
            s.reason,
            DiagnosticReason::UnknownVersion | DiagnosticReason::NoReleaseCorrespondence
        )));
    assert_eq!(
        item(&plan, "/Users/u/.codex/auth.json").status(),
        Status::Blocked
    );
    assert_eq!(plan.counts().potential, 1);
}

#[test]
fn pl24_cancellation_discards_every_in_progress_plan() {
    let mut fx = Fx::new(HOME);
    cargo(&mut fx, "p");
    fx.file(b"p/target/file", 1024);
    let scan = fx.build();
    let cls = run(&scan);
    let polls = Cell::new(0);
    Plan::build(&scan, &cls, &|| {
        polls.set(polls.get() + 1);
        false
    })
    .unwrap();
    for cancel_at in 1..=polls.get() {
        let n = Cell::new(0);
        let result = Plan::build(&scan, &cls, &|| {
            n.set(n.get() + 1);
            n.get() == cancel_at
        });
        assert!(
            matches!(result, Err(Error::Cancelled)),
            "published at poll {cancel_at}"
        );
    }
    let interrupted = ScanBuilder::new().finish(
        Vec::new(),
        ScanInfo {
            interrupted: true,
            ..ScanInfo::default()
        },
    );
    assert!(matches!(
        Plan::build(&interrupted, &run(&interrupted), &|| false),
        Err(Error::InterruptedScan)
    ));
}

#[test]
fn pa1_to_pa10_competing_cargo_views_preserve_the_restrictive_assessment() {
    use crate::policy::Impact;
    let mut prior = None;
    for reversed_display in [false, true] {
        for reversed_trees in [false, true] {
            let (native_path, protected_path): (&str, &str) = if reversed_display {
                ("/b", "/a")
            } else {
                ("/a", "/b")
            };
            let mut native = Fx::new(native_path.as_bytes());
            let mut protected = Fx::new(protected_path.as_bytes());
            for fx in [&mut native, &mut protected] {
                cargo(fx, "p");
                fx.at(b"p/target").ino = Some(70);
            }
            cargo(&mut native, "independent");
            native.file(b"independent/target/file", 120);
            native.at(b"independent/target/file").nlink = Some(1);
            protected
                .file(b"p/target/agent/auth.json", 8192)
                .file(b"p/target/agent/state_5.sqlite", 1024)
                .nometa(b"p/target/unreadable", Kind::File)
                .mount(b"p/target/mounted", 1, true);
            let alias = ("/native-alias", RootStatus::Duplicate, native_path);
            let n = (native_path, RootStatus::Scanned, native_path);
            let p = (protected_path, RootStatus::Scanned, protected_path);
            let scan = if reversed_trees {
                build_with_roots(&mut [&mut protected, &mut native], &[p, alias, n])
            } else {
                build_with_roots(&mut [&mut native, &mut protected], &[n, p, alias])
            };
            let loc = relocated_codex(format!("{protected_path}/p/target/agent").as_bytes());
            let cls = classify(&scan, &loc, 0, &|| false).unwrap();
            let plan = Plan::build(&scan, &cls, &|| false).unwrap();
            let row = item(&plan, "/a/p/target");
            assert_eq!(row.status(), Status::Blocked);
            assert_eq!(row.profile(), Some(Profile::CargoBuildOutput));
            let effective = row.assessment();
            assert_eq!(effective.disposition, Disposition::Protected);
            assert_eq!(effective.capability, Capability::Unsupported);
            assert_eq!(effective.scope, UnitScope::CompetingObservations);
            assert!(effective.impacts.contains(Impact::ExpensiveRecomputation));
            assert!(effective.impacts.contains(Impact::PermanentInformationLoss));
            assert!(effective.effects.contains(Effect::ApplicationIndex));
            for reason in [
                DiagnosticReason::CoordinationRequired,
                DiagnosticReason::UnsupportedCapability,
            ] {
                assert!(plan.diagnostic_summaries().contains(&DiagnosticSummary {
                    profile: row.profile(),
                    status: Status::Blocked,
                    reason,
                    candidate_count: 1,
                    observation_count: 1,
                }));
            }
            assert!(
                effective
                    .preconditions
                    .contains(Precondition::LossAcknowledged)
            );
            let views: Vec<_> = row.observations().collect();
            assert_eq!(views.len(), 2);
            let native_obs = views
                .iter()
                .find(|v| v.assessment.capability == Capability::Native)
                .unwrap();
            assert_eq!(native_obs.assessment.disposition, Disposition::Regenerable);
            assert!(native_obs.complete);
            let protected_obs = views
                .iter()
                .find(|v| v.assessment.disposition == Disposition::Protected)
                .unwrap();
            assert!(!protected_obs.complete);
            assert!(protected_obs.observed_filesystem_boundary);
            assert!(!native_obs.observed_filesystem_boundary);
            assert_ne!(
                protected_obs.measured.allocated,
                native_obs.measured.allocated
            );
            for view in views {
                assert!(effective.effects.includes(view.assessment.effects));
                assert!(effective.impacts.includes(view.assessment.impacts));
                assert!(
                    effective
                        .preconditions
                        .includes(view.assessment.preconditions)
                );
            }
            for (requirement, state) in [
                (
                    Requirement::Policy(Precondition::NoProtectedDescendants),
                    QualificationState::Unsatisfied,
                ),
                (
                    Requirement::FilesystemBoundaryAbsent,
                    QualificationState::Unsatisfied,
                ),
                (
                    Requirement::Policy(Precondition::ObservationComplete),
                    QualificationState::Indeterminate,
                ),
                (
                    Requirement::Policy(Precondition::IdentityRevalidated),
                    QualificationState::NotEvaluated,
                ),
                (
                    Requirement::Policy(Precondition::AppStopped),
                    QualificationState::NotEvaluated,
                ),
            ] {
                assert!(
                    row.qualifications
                        .contains(&Qualification { requirement, state })
                );
            }
            let invariant = (
                effective,
                row.qualifications.clone(),
                plan.diagnostic_summaries().to_vec(),
            );
            if let Some(previous) = &prior {
                assert_eq!(previous, &invariant);
            } else {
                prior = Some(invariant);
            }
            assert!(row.single_observation().is_none());
            assert!(row.estimate.is_none());
            let mut selection = plan.selection();
            let independent = item(&plan, &format!("{native_path}/independent/target"));
            selection.select(&plan, independent.id()).unwrap();
            assert!(matches!(
                selection.replace(&plan, [row.id()]),
                Err(Error::CannotSelect)
            ));
            assert!(selection.contains(independent.id()));
            assert_eq!(
                selection.totals(&plan, &|| false).unwrap(),
                plan.all_potential()
            );
            assert_eq!(plan.all_potential().units, 1);
            assert_eq!(plan.all_potential().estimate.eligible_observed_bytes, 120);

            if !reversed_display && !reversed_trees {
                let report = crate::report::build_plan(
                    &plan,
                    &selection,
                    crate::report::PlanOptions {
                        top: 0,
                        min_size: u64::MAX,
                    },
                    &crate::report::Meta::new("test", std::time::SystemTime::UNIX_EPOCH),
                    &|| false,
                )
                .unwrap();
                let json = serde_json::to_value(report).unwrap();
                let conflict = json["candidates"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|v| v["path"] == "/a/p/target")
                    .unwrap();
                assert_eq!(conflict["authority"], "unestablished");
                assert_eq!(
                    conflict["unit"]["boundary"]["code"],
                    "competing-observation"
                );
                assert_eq!(conflict["savings"], serde_json::Value::Null);
                assert!(conflict.get("measured").is_none() && conflict.get("identity").is_none());
                let views = conflict["observations"].as_array().unwrap();
                assert_eq!(views[0]["capability"], "native");
                assert_eq!(views[0]["measured"]["lower_bound"], false);
                assert_eq!(views[1]["disposition"], "protected");
                assert_eq!(views[1]["measured"]["lower_bound"], true);
                assert!(!views[1]["policies"].as_array().unwrap().is_empty());
            }
        }
    }
}

#[test]
fn directory_identity_conflicts_produce_one_blocked_row_with_all_views() {
    let mut left = Fx::new(b"/a");
    let mut right = Fx::new(b"/b");
    cargo(&mut left, "p");
    cargo(&mut right, "p");
    for fx in [&mut left, &mut right] {
        fx.at(b"p/target").ino = Some(70);
        fx.nometa(b"p/target/unreadable", Kind::File);
    }
    let scan = build_trees(&mut [&mut right, &mut left], Vec::new());
    let plan = build(&scan);
    assert_eq!(plan.counts().potential, 0);
    assert_eq!(plan.counts().blocked, 1);
    let candidate = item(&plan, "/a/p/target");
    assert_eq!(candidate.observations().count(), 2);
    assert_eq!(
        scan.node(candidate.observations().last().unwrap().assessment.node)
            .path(),
        Path::new("/b/p/target")
    );
    assert_eq!(candidate.status(), Status::Blocked);
    assert!(
        candidate
            .findings()
            .iter()
            .any(|why| matches!(why, Finding::CompetingObservation { .. }))
    );
    for reason in [
        DiagnosticReason::CompetingObservation,
        DiagnosticReason::IncompleteObservation,
        DiagnosticReason::UnsupportedCapability,
    ] {
        assert!(plan.diagnostic_summaries().contains(&DiagnosticSummary {
            profile: Some(Profile::CargoBuildOutput),
            status: Status::Blocked,
            reason,
            candidate_count: 1,
            observation_count: 2,
        }));
    }
    assert!(plan.diagnostic_summaries().contains(&DiagnosticSummary {
        profile: Some(Profile::CargoBuildOutput),
        status: Status::Blocked,
        reason: DiagnosticReason::UnresolvedUnit,
        candidate_count: 1,
        observation_count: 0,
    }));
}

#[test]
fn sparse_enumeration_agrees_with_assessing_every_entry_of_a_single_tree() {
    let mut fx = Fx::new(HOME);
    cargo(&mut fx, "a");
    cargo(&mut fx, "b");
    cargo(&mut fx, "incomplete");
    cargo(&mut fx, "mount");
    fx.file(b"misc/target/file", 3000)
        .nometa(b"incomplete/target/damage", Kind::File)
        .mount(b"mount/target/other", 1, true);
    let scan = fx.build();
    let cls = run(&scan);
    let reg = Registry::builtin().unwrap();
    let tools = ToolContext::default();
    let assay = Assessor::new(&scan, &cls, &reg, &tools, &|| false).unwrap();
    let expected: BTreeSet<_> = (0..scan.len())
        .map(NodeId::from_index)
        .filter(|&node| {
            let a = assay.assess(node);
            a.capability == Capability::Native
                && a.unit == CleanupUnit::Artifact
                && a.applied.iter().any(|policy| {
                    policy.rule.rule().id == "rust.target" && policy.role == Role::Direct
                })
        })
        .collect();
    let plan = Plan::build(&scan, &cls, &|| false).unwrap();
    let actual = plan
        .candidates()
        .iter()
        .filter(|item| item.status() == Status::Potential)
        .map(Candidate::node)
        .collect::<BTreeSet<_>>();
    assert_eq!(actual, expected);
    assert_eq!(actual.len(), 2);
    assert!(plan.assessments_performed() < scan.len());
}

#[test]
fn shared_plan_retains_one_arena_and_handles_do_not_retain_it() {
    let mut fx = Fx::new(HOME);
    cargo(&mut fx, "p");
    let scan = Arc::new(fx.build());
    let cls = run(&scan);
    let weak = Arc::downgrade(&scan);
    let plan = Plan::build_shared(scan.clone(), &cls, &|| false).unwrap();
    assert!(std::ptr::eq(plan.scan(), scan.as_ref()));
    assert_eq!(Arc::strong_count(&scan), 2);
    let handle = plan.candidates()[0].id().clone();
    let identity = plan.identity();
    let selection = plan.selection();
    drop(scan);
    assert!(weak.upgrade().is_some());
    drop(plan);
    assert!(weak.upgrade().is_none());
    drop((handle, identity, selection));
}
#[test]
fn atomic_extension_checks_all_handles_before_adding() {
    let mut fx = Fx::new(HOME);
    cargo(&mut fx, "a");
    cargo(&mut fx, "b");
    let scan = fx.build();
    let p = build(&scan);
    let other = build(&scan);
    let mut s = p.selection();
    s.select(&p, p.candidates()[0].id()).unwrap();
    let before = s.clone();
    assert!(matches!(
        s.extend(&p, [p.candidates()[1].id(), other.candidates()[0].id()]),
        Err(Error::ForeignSelection)
    ));
    assert_eq!(s, before);
    s.extend(&p, p.candidates().iter().map(Candidate::id))
        .unwrap();
    assert_eq!(s.ids(&p).unwrap().count(), s.len());
    assert_eq!(s.len(), 2);
}
#[test]
fn consolidated_unsupported_reason_does_not_claim_native_observations() {
    let mut a = Fx::new(b"/a");
    let mut b = Fx::new(b"/b");
    for f in [&mut a, &mut b] {
        cargo(f, "p");
        f.at(b"p/target").ino = Some(70);
    }
    let scan = build_trees(&mut [&mut a, &mut b], Vec::new());
    let p = build(&scan);
    let c = &p.candidates()[0];
    assert_eq!(c.assessment().capability, Capability::Unsupported);
    assert!(
        c.observations()
            .all(|o| o.assessment.capability == Capability::Native)
    );
    assert!(
        c.diagnostic_reasons(&|| false)
            .unwrap()
            .contains(&(DiagnosticReason::UnsupportedCapability, 0))
    );
    assert!(
        p.diagnostic_summaries()
            .iter()
            .any(|d| d.reason == DiagnosticReason::UnsupportedCapability
                && d.candidate_count == 1
                && d.observation_count == 0)
    );
}
