#![cfg(target_os = "macos")]
#![allow(clippy::disallowed_methods)] // Disposable home and Cargo fixtures only.
use std::{fs, path::Path, process::Command, sync::Arc, time::Instant};
use sweep::{
    classify::{RegistryContext, classify_registry},
    plan::{Plan, QualificationState as Q, Requirement, Status},
    platform::darwin::{Backend, Darwin, live::Live},
    policy::Precondition,
    qualify::*,
    scanner::{CancelToken, Engine, ScanOptions},
    targets,
};
struct Quiet;
impl ProcessObserver for Quiet {
    fn observe(
        &self,
        _: &Index,
        _: &dyn Fn() -> bool,
        _: &mut dyn FnMut(usize, ResourceUse),
    ) -> Coverage {
        Coverage {
            unavailable: true,
            ..Default::default()
        }
    }
}
#[test]
fn registry_workflow() {
    let Some(case) = std::env::var_os("SWEEP_R1_CASE") else {
        run_isolated_cases();
        return;
    };
    let case = case.to_str().unwrap();
    let h = std::env::var_os("HOME").unwrap();
    let home = Path::new(&h);
    assert_eq!(home.parent(), Some(Path::new("/private/tmp")));
    assert_eq!(std::env::current_dir().unwrap(), home);
    let projects = home.join("projects");
    fs::create_dir(&projects).unwrap();
    for i in 0..6 {
        let p = projects.join(i.to_string());
        fs::create_dir_all(p.join("target/debug")).unwrap();
        for file in ["Cargo.toml", "target/CACHEDIR.TAG", "target/debug/out"] {
            fs::write(p.join(file), b"fixture").unwrap();
        }
    }
    let resolved = targets::resolve_observed(
        home.to_owned(),
        &|k| {
            if case == "env" && k == "GOCACHE" {
                Some("/previous".into())
            } else {
                std::env::var_os(k)
            }
        },
        &sweep::platform::darwin::config::discover,
        (case == "tool").then_some(
            &(|name: &str, _: &[&str]| (name == "npm").then(|| "/fixture/tool".into()))
                as &targets::ProbeFn<'_>,
        ),
        &|| false,
    );
    let locations = Arc::new(RegistryContext::from(&resolved));
    let mut roots = vec![projects.clone()];
    if case == "multi" {
        roots.push(projects.clone());
    }
    let scan = Arc::new(
        Engine::new(Darwin::new(Backend::Bulk), 2)
            .scan(&ScanOptions::new(roots), &CancelToken::new(), None)
            .unwrap(),
    );
    let labels = classify_registry(&scan, locations.clone(), 0, &|| false).unwrap();
    let plan = Arc::new(Plan::build_shared(scan, &labels, &|| false).unwrap());
    for n in [1, 3, 6] {
        let mut selection = plan.selection();
        for c in plan
            .candidates()
            .iter()
            .filter(|c| c.status() == Status::Potential)
            .take(n)
        {
            selection.select(&plan, c.id()).unwrap();
        }
        let request = Request::new(&plan, &selection, 1).unwrap();
        let inspect = || request.inspect(&Live, &Quiet, &|| false, &|_| {});
        if matches!(case, "multi" | "tool" | "env" | "linked") {
            let r = inspect();
            let unit = &r.units()[0];
            match case {
                "multi" => {
                    assert_eq!(unit.registry, RegistryStatus::Equivalent);
                    assert!(
                        unit.checks
                            .iter()
                            .any(|c| c.source == Source::PolicyContext
                                && c.state == Q::Indeterminate)
                    );
                }
                "tool" => {
                    assert_eq!(unit.registry, RegistryStatus::Incomplete);
                    assert!(
                        unit.findings
                            .iter()
                            .any(|f| f.reason == Reason::ToolContext)
                    );
                }
                "env" => {
                    assert_eq!(unit.registry, RegistryStatus::Changed);
                    assert_eq!(unit.outcome, Outcome::Blocked);
                }
                _ => {
                    assert_eq!(unit.registry, RegistryStatus::Equivalent);
                    fs::remove_file(home.join(".npmrc")).unwrap();
                    std::os::unix::fs::symlink("dotfiles/second", home.join(".npmrc")).unwrap();
                    assert_eq!(inspect().units()[0].registry, RegistryStatus::Changed);
                }
            }
            return;
        }
        let mut times = Vec::new();
        let mut regs = Vec::new();
        for _ in 0..11 {
            let start = Instant::now();
            for _ in 0..n {
                std::hint::black_box(Live.live_registry(&|| false));
            }
            regs.push(start.elapsed().as_micros());
            let r = request.inspect(&Live, &Quiet, &|| false, &|_| {});
            assert_eq!(r.units().len(), n);
            for u in r.units() {
                let check = u
                    .checks
                    .iter()
                    .find(|c| {
                        c.requirement == Requirement::Policy(Precondition::NoProtectedDescendants)
                    })
                    .unwrap();
                assert_eq!(check.state, Q::Satisfied, "{case} {u:?}");
                assert_eq!(u.registry, RegistryStatus::Equivalent);
                assert_eq!(u.outcome, Outcome::Insufficient);
            }
            times.push(r.elapsed().as_micros());
        }
        times.sort();
        regs.sort();
        println!("R1 {case} n={n} registry={} total={}", regs[5], times[5]);
        if n == 6 && case == "both" {
            let before = selection.totals(&plan, &|| false).unwrap();
            let npm = home.join(".npmrc");
            let replacement = home.join("replacement");
            let secret = "R1_SYNTHETIC_PRIVATE_VALUE";
            fs::write(
                &replacement,
                format!(
                    "cache=~/cache\nstore-dir=/fixture/store\n//fixture/:_authToken={secret}\n"
                ),
            )
            .unwrap();
            fs::rename(replacement, &npm).unwrap();
            let r = inspect();
            assert!(
                r.units()
                    .iter()
                    .all(|u| u.registry == RegistryStatus::Equivalent)
            );
            assert!(!format!("{r:?}").contains(secret));
            let delta = std::cell::Cell::new(false);
            let r = request.inspect(&Live, &Quiet, &|| false, &|progress| {
                if matches!(progress, Progress::Filesystem { unit: 2, .. }) {
                    fs::write(&npm, "cache=/fixture/changed").unwrap();
                    delta.set(true);
                }
            });
            assert!(delta.get());
            assert_eq!(r.units()[0].registry, RegistryStatus::Equivalent);
            for u in &r.units()[1..] {
                assert_eq!(u.registry, RegistryStatus::Changed);
                assert!(u.needs_new_plan);
            }
            fs::write(&npm, [255u8]).unwrap();
            let r = inspect();
            assert!(r.units().iter().all(|u| {
                u.registry == RegistryStatus::Incomplete
                    && u.findings
                        .iter()
                        .any(|f| f.reason == Reason::ConfigRejected)
            }));
            fs::write(
                home.join("Library/Application Support/go/env"),
                "GOCACHE=/fixture/changed",
            )
            .unwrap();
            let r = inspect();
            for u in r.units() {
                assert_eq!(u.outcome, Outcome::Blocked);
                assert!(
                    u.findings
                        .iter()
                        .any(|f| f.reason == Reason::ConfigRejected)
                );
                assert!(u.findings.iter().any(|f| f.reason == Reason::PolicyChanged));
            }
            let polls = std::cell::Cell::new(0);
            let r = request.inspect(
                &Live,
                &Quiet,
                &|| {
                    polls.set(polls.get() + 1);
                    polls.get() >= 20
                },
                &|_| {},
            );
            assert!(r.units().iter().all(|u| u.outcome == Outcome::Cancelled));
            assert_eq!(selection.totals(&plan, &|| false).unwrap(), before);
        }
    }
}

fn run_isolated_cases() {
    for case in [
        "absent", "npm", "go", "both", "large", "shadow", "brew", "linked", "multi", "env", "tool",
    ] {
        let tmp = tempfile::tempdir_in("/private/tmp").unwrap();
        let home = tmp.path();
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "registry_workflow", "--nocapture"])
            .env_clear()
            .env("HOME", home)
            .env("SWEEP_R1_CASE", case)
            .current_dir(home);
        if case != "brew" {
            cmd.env("HOMEBREW_CACHE", home.join("brew"));
        }
        if case == "linked" {
            fs::create_dir(home.join("dotfiles")).unwrap();
            for file in ["first", "second"] {
                fs::write(home.join("dotfiles").join(file), "cache=~/cache").unwrap();
            }
            std::os::unix::fs::symlink("dotfiles/first", home.join(".npmrc")).unwrap();
        }
        if case == "shadow" {
            cmd.env("GOENV", "off")
                .env("npm_config_cache", home.join("npm"))
                .env("PNPM_HOME", home.join("pnpm"));
        }
        if case == "brew" {
            fs::create_dir(home.join(".homebrew")).unwrap();
            fs::write(
                home.join(".homebrew/brew.env"),
                "HOMEBREW_CACHE=/fixture/cache\n",
            )
            .unwrap();
        }
        if matches!(case, "npm" | "both" | "large" | "shadow") {
            let mut config = String::from("cache=~/cache\nstore-dir=/fixture/store\n");
            if case == "large" {
                config.push('#');
                config.push_str(&"x".repeat(targets::CONFIG_LIMIT as usize - config.len()));
            }
            fs::write(home.join(".npmrc"), config).unwrap();
        }
        if matches!(case, "go" | "both") {
            let go = home.join("Library/Application Support/go");
            fs::create_dir_all(&go).unwrap();
            fs::write(
                go.join("env"),
                "GOPATH=/fixture/go\nGOCACHE=/fixture/build\n",
            )
            .unwrap();
        }
        assert!(cmd.status().unwrap().success());
    }
}
