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
        sweep::platform::Platform::Darwin,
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
    if case == "forest" {
        return native_forest(home, locations);
    }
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
                    assert_eq!(
                        plan.scan().roots()[1].status,
                        sweep::storage::RootStatus::Duplicate
                    );
                    for u in r.units() {
                        assert_eq!(u.registry, RegistryStatus::Equivalent);
                        assert_eq!(u.root_context.status, RootContextStatus::Equivalent);
                        assert_eq!(u.root_context.relevant, 2);
                        assert_eq!(u.outcome, Outcome::Insufficient);
                        for c in &u.checks {
                            assert_eq!(
                                c.state,
                                if c.source == Source::ProcessInventory {
                                    Q::Indeterminate
                                } else {
                                    Q::Satisfied
                                }
                            );
                        }
                    }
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
        "forest", "absent", "npm", "go", "both", "large", "shadow", "brew", "linked", "multi",
        "env", "tool",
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

// Count only calls made by qualification. The scanner's complete forest
// and registry resolution precede every timing window.
#[derive(Default)]
struct Meter {
    nanos: std::sync::atomic::AtomicU64,
    listings: std::sync::atomic::AtomicUsize,
}
impl Meter {
    fn timed<T>(&self, call: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let value = call();
        self.nanos.fetch_add(
            start.elapsed().as_nanos() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
        value
    }
}

impl FileObserver for Meter {
    fn root_binding(&self, path: &Path, stop: &dyn Fn() -> bool) -> Result<RootBinding, Reason> {
        self.timed(|| Live.root_binding(path, stop))
    }
    fn mounts(&self) -> Result<Mounts, i32> {
        self.timed(|| Live.mounts())
    }
    fn live_registry(&self, stop: &dyn Fn() -> bool) -> Option<RegistryContext> {
        self.timed(|| Live.live_registry(stop))
    }
    fn directory(
        &self,
        path: &Path,
        anchors: &[(std::path::PathBuf, sweep::storage::AllocId)],
        list: Option<usize>,
        unit: bool,
        stop: &dyn Fn() -> bool,
    ) -> Result<Directory, Reason> {
        if list.is_some() {
            self.listings
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        self.timed(|| Live.directory(path, anchors, list, unit, stop))
    }
}

fn native_forest(home: &Path, locations: Arc<RegistryContext>) {
    use std::sync::atomic::Ordering::Relaxed;
    use sweep::scanner::Exclude;
    use sweep::storage::RootStatus;
    let projects = home.join("projects");
    let first = projects.join("0");
    let large = home.join("large");
    fs::create_dir(&large).unwrap();
    for i in 0..4096 {
        fs::write(large.join(i.to_string()), []).unwrap();
    }
    let separate: Vec<_> = (0..64).map(|i| home.join(format!("other-{i}"))).collect();
    for p in &separate {
        fs::create_dir(p).unwrap();
    }
    let count = || fs::read_dir("/dev/fd").unwrap().count();
    for backend in [Backend::Bulk, Backend::Fstatat] {
        let engine = Engine::new(Darwin::new(backend), 2);
        for case in [
            "one",
            "two",
            "many",
            "duplicates",
            "six",
            "large",
            "home",
            "exact",
            "gap",
        ] {
            let mut roots = vec![first.clone()];
            match case {
                "one" => {}
                "two" => roots.push(separate[0].clone()),
                "many" => roots.extend_from_slice(&separate),
                "duplicates" => {
                    for _ in 0..32 {
                        roots.extend([first.clone(), first.join("target/debug")]);
                    }
                }
                "six" => roots.extend((1..6).map(|i| projects.join(i.to_string()))),
                "large" => roots.push(large.clone()),
                "home" => roots.extend([home.to_owned(), first.join("target"), large.clone()]),
                "exact" | "gap" => roots.push(home.to_owned()),
                _ => unreachable!(),
            }
            if matches!(backend, Backend::Fstatat) {
                roots.reverse();
            }
            let mut opts = ScanOptions::new(roots);
            if matches!(case, "exact" | "gap") {
                let skip = if case == "exact" { &first } else { &projects };
                opts.exclude = Exclude::new(&[skip.to_str().unwrap()]).unwrap();
            }
            let scan = Arc::new(engine.scan(&opts, &CancelToken::new(), None).unwrap());
            let labels = classify_registry(&scan, locations.clone(), 0, &|| false).unwrap();
            let plan = Arc::new(Plan::build_shared(scan.clone(), &labels, &|| false).unwrap());
            let mut selection = plan.selection();
            for c in plan
                .candidates()
                .iter()
                .filter(|c| c.status() == Status::Potential)
            {
                let node = c.single_observation().unwrap().assessment.node;
                if case == "six" || scan.node(node).path() == first.join("target") {
                    selection.select(&plan, c.id()).unwrap();
                }
            }
            let req = Request::new(&plan, &selection, 1).unwrap();
            let has = |s| scan.roots().iter().any(|r| r.status == s);
            if case == "duplicates" {
                assert!(has(RootStatus::Duplicate) && has(RootStatus::Covered));
            }
            if case == "home" {
                assert_eq!(scan.trees().len(), 1);
                assert!(has(RootStatus::Covered));
            }
            let count_before = count();
            let mut samples = [Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()];
            for iteration in 0..7 {
                let meter = Meter::default();
                let report = req.inspect(&meter, &Quiet, &|| false, &|_| {});
                assert_eq!(count(), count_before);
                let units = report.units();
                let n = units.len();
                assert_eq!(n, if case == "six" { 6 } else { 1 });
                let mut construct = report.topology_time();
                let mut project = std::time::Duration::ZERO;
                for unit in units {
                    let ctx = unit.root_context;
                    construct += ctx.construction_time;
                    project += ctx.projection_time;
                    assert_eq!(unit.registry, RegistryStatus::Equivalent);
                    assert_eq!(
                        ctx.attachments,
                        usize::from(matches!(case, "exact" | "gap"))
                    );
                    if case == "gap" {
                        assert_eq!(ctx.status, RootContextStatus::Incomplete, "{unit:?}");
                        assert!(
                            unit.findings
                                .iter()
                                .any(|f| f.reason == Reason::AttachmentIncomplete)
                        );
                        assert!(
                            unit.checks.iter().any(|c| c.source == Source::PolicyContext
                                && c.state == Q::Indeterminate)
                        );
                        continue;
                    }
                    assert_eq!(ctx.status, RootContextStatus::Equivalent, "{case} {unit:?}");
                    assert_eq!(unit.outcome, Outcome::Insufficient);
                    assert_eq!(ctx.relevant + ctx.separate + ctx.absent, scan.roots().len());
                    assert_eq!(
                        unit.checks
                            .iter()
                            .filter(|c| c.state == Q::Satisfied)
                            .count(),
                        4,
                        "{case} {unit:?}"
                    );
                    assert_eq!(
                        unit.checks
                            .iter()
                            .filter(|c| c.source == Source::ProcessInventory
                                && c.state == Q::Indeterminate)
                            .count(),
                        2
                    );
                    if !matches!(case, "home" | "exact") {
                        assert_eq!(ctx.projected_entries, 6);
                    }
                }
                let calls = meter.listings.load(Relaxed);
                let expected = match case {
                    "home" | "exact" => 5,
                    "gap" => 4,
                    _ => 3 * n,
                };
                assert_eq!(calls, expected, "{case}");
                let times = [
                    construct.as_micros(),
                    u128::from(meter.nanos.load(Relaxed)) / 1000,
                    project.as_micros(),
                    report.policy_time().saturating_sub(project).as_micros(),
                    report.elapsed().as_micros(),
                ];
                for (s, t) in samples.iter_mut().zip(times) {
                    s.push(t);
                }
                if iteration == 6 {
                    let medians = samples.each_mut().map(|s| {
                        s.sort_unstable();
                        s[3]
                    });
                    let ctx = units[0].root_context;
                    println!(
                        "R2 {backend:?} {case} roots={} trees={} selected={n} arena={} relevant={} attachments={} projected={} calls={calls} fds={count_before} retained={} us={medians:?}",
                        scan.roots().len(),
                        scan.trees().len(),
                        scan.len(),
                        ctx.relevant,
                        ctx.attachments,
                        ctx.projected_entries,
                        size_of::<RootContext>()
                    );
                }
            }
            if case == "many" {
                let polls = std::cell::Cell::new(0);
                let meter = Meter::default();
                let cancelled = req.inspect(
                    &meter,
                    &Quiet,
                    &|| {
                        polls.set(polls.get() + 1);
                        polls.get() >= 24
                    },
                    &|_| {},
                );
                assert_eq!(cancelled.units()[0].outcome, Outcome::Cancelled);
                assert_eq!(meter.nanos.load(Relaxed), 0);
                println!(
                    "R2 cancel polls={} elapsed={:?}",
                    polls.get(),
                    cancelled.elapsed()
                );
            }
            if case == "two" {
                let inspect = || req.inspect(&Live, &Quiet, &|| false, &|_| {});
                let other = &separate[0];
                let backup = home.join("aside");
                fs::rename(other, &backup).unwrap();
                assert_eq!(inspect().units()[0].root_context.absent, 1);
                fs::create_dir(other).unwrap();
                assert_eq!(inspect().units()[0].root_context.separate, 1);
                let config = home.join(".npmrc");
                fs::write(&config, [0xff]).unwrap();
                assert_eq!(inspect().units()[0].registry, RegistryStatus::Incomplete);
                let saved = home.join("saved");
                fs::rename(&first, &saved).unwrap();
                fs::create_dir(&first).unwrap();
                let changed = inspect();
                let unit = &changed.units()[0];
                assert_eq!(unit.outcome, Outcome::Blocked);
                assert!(unit.findings.iter().any(|f| f.reason == Reason::Replaced));
                assert_eq!(unit.registry, RegistryStatus::Incomplete);
                fs::remove_dir(&first).unwrap();
                fs::rename(saved, &first).unwrap();
                fs::remove_file(config).unwrap();
            }
        }
    }
}
