//! Opt-in Darwin observations for Task 7a.D. Each test owns all names it changes.
#![cfg(target_os = "macos")]
#![forbid(unsafe_code)]

use rustix::fs::{AtFlags, RenameFlags, renameat_with, unlinkat};
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, symlink};
use std::process::Command;
use std::sync::Arc;
use sweep::{
    classify::{RegistryContext, classify_registry},
    plan::{Plan, QualificationState as Q, Requirement, Status},
    platform::darwin::{Backend, Darwin, config, live::Live},
    policy::Precondition as P,
    qualify::{
        Coverage, Index, Outcome, ProcessObserver, Reason, RegistryStatus, Request, ResourceUse,
    },
    scanner::{CancelToken, Engine, ScanOptions},
    targets,
};
use tempfile::TempDir;

fn scratch() -> TempDir {
    let tmp = std::env::temp_dir();
    let parent = if tmp.starts_with("/private/tmp") {
        tmp.as_path()
    } else {
        std::path::Path::new("/private/tmp")
    };
    tempfile::tempdir_in(parent).unwrap()
}

// From the macOS 27.2 SDK sys/fcntl.h. A declaration does not imply kernel support.
const NOFOLLOW: AtFlags = AtFlags::from_bits_retain(0x0800);
const BENEATH: AtFlags = AtFlags::from_bits_retain(0x2000);
const BUSY: AtFlags = AtFlags::from_bits_retain(0x4000);
const UNIQUE: AtFlags = AtFlags::from_bits_retain(0x8000);

#[test]
#[ignore = "Darwin research, observe installed kernel and filesystem"]
#[allow(clippy::disallowed_methods)]
fn removal_flags() {
    let tmp = scratch();
    let p = tmp.path();
    let dir = File::open(p).unwrap();
    for (name, flags) in [
        ("plain", AtFlags::empty()),
        ("busy", BUSY),
        ("unique", UNIQUE),
        ("nofollow", NOFOLLOW),
        ("beneath", BENEATH),
        ("combined", NOFOLLOW | BENEATH | BUSY | UNIQUE),
    ] {
        for case in ["closed", "read", "write", "hardlink", "symlink", "open-dir"] {
            let sub = tempfile::tempdir_in(p).unwrap();
            let d = File::open(sub.path()).unwrap();
            let item = sub.path().join("item");
            let other = sub.path().join("other");
            let mut op = flags;
            let held = match case {
                "symlink" => {
                    fs::write(&other, b"x").unwrap();
                    symlink("other", &item).unwrap();
                    None
                }
                "open-dir" => {
                    fs::create_dir(&item).unwrap();
                    op |= AtFlags::REMOVEDIR;
                    Some(File::open(&item).unwrap())
                }
                _ => {
                    fs::write(&item, b"x").unwrap();
                    match case {
                        "read" => Some(File::open(&item).unwrap()),
                        "write" => Some(File::options().write(true).open(&item).unwrap()),
                        "hardlink" => {
                            fs::hard_link(&item, &other).unwrap();
                            None
                        }
                        _ => None,
                    }
                }
            };
            let result = unlinkat(&d, "item", op);
            println!(
                "{name}/{case} errno={}",
                result.err().map_or(0, |e| e.raw_os_error())
            );
            match fs::symlink_metadata(&item) {
                Ok(_) => assert!(result.is_err()),
                Err(e) => {
                    assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
                    assert!(result.is_ok());
                }
            }
            if matches!(case, "symlink" | "hardlink") {
                assert_eq!(fs::read(&other).unwrap(), b"x");
            }
            if let Some(fd) = held {
                let m = fd.metadata().unwrap();
                if case != "open-dir" {
                    assert_eq!(m.nlink(), u64::from(result.is_err()));
                }
            }
        }
    }
    fs::create_dir(p.join("real")).unwrap();
    fs::write(p.join("real/x"), b"x").unwrap();
    symlink("real", p.join("alias")).unwrap();
    let intermediate = unlinkat(&dir, "alias/x", NOFOLLOW).unwrap_err();
    assert!(p.join("real/x").try_exists().unwrap());
    println!("intermediate symlink errno={}", intermediate.raw_os_error());
    unlinkat(&dir, "real/x", NOFOLLOW).unwrap();

    // XNU has a conditional AppleDouble exception. Exercise its name shape separately.
    for flags in [AtFlags::empty(), NOFOLLOW | BENEATH | BUSY | UNIQUE] {
        for name in ["._late", "._._late", "._open", "._linked", "late"] {
            let sub = tempfile::tempdir_in(p).unwrap();
            assert_eq!(fs::read_dir(sub.path()).unwrap().count(), 0);
            let item = sub.path().join(name);
            fs::write(&item, b"x").unwrap();
            let held = (name == "._open").then(|| File::open(&item).unwrap());
            let outside = p.join(format!("alias-{}", flags.bits()));
            if name == "._linked" {
                fs::hard_link(&item, &outside).unwrap();
            }
            let result = unlinkat(
                &dir,
                sub.path().file_name().unwrap(),
                flags | AtFlags::REMOVEDIR,
            );
            println!(
                "{flags:?}/{name} result={result:?} child remains={}",
                item.try_exists().unwrap()
            );
            if let Some(fd) = held {
                println!("held links={}", fd.metadata().unwrap().nlink());
            }
            if name == "._linked" {
                println!("outside links={}", outside.metadata().unwrap().nlink());
            }
        }
    }
}

#[test]
#[ignore = "Darwin research, fixed interleavings inside a fresh fixture"]
#[allow(clippy::disallowed_methods)]
fn bindings_and_partial_effects() {
    let tmp = scratch();
    let p = tmp.path();
    let dir = File::open(p).unwrap();
    let mut staged = File::create(p.join("item")).unwrap();
    let original = staged.metadata().unwrap().ino();
    fs::rename(p.join("item"), p.join("old")).unwrap();
    fs::write(p.join("item"), b"replacement").unwrap();
    assert_ne!(original, fs::metadata(p.join("item")).unwrap().ino());
    let op = NOFOLLOW | BENEATH | BUSY | UNIQUE;
    let result = unlinkat(&dir, "item", op);
    println!("substitution {op:?} = {result:?}");
    result.unwrap();
    assert!(!p.join("item").try_exists().unwrap());
    assert_eq!(original, fs::metadata(p.join("old")).unwrap().ino());
    staged.write_all(b"still open").unwrap();
    assert_eq!(fs::read(p.join("old")).unwrap(), b"still open");

    fs::create_dir(p.join("unit")).unwrap();
    let unit = File::open(p.join("unit")).unwrap();
    fs::write(p.join("unit/a"), b"one").unwrap();
    fs::write(p.join("unit/b"), b"two").unwrap();
    let mut held = File::options().append(true).open(p.join("unit/b")).unwrap();
    fs::create_dir(p.join("stage")).unwrap();
    assert_eq!(
        renameat_with(&dir, "unit", &dir, "stage", RenameFlags::NOREPLACE),
        Err(rustix::io::Errno::EXIST)
    );
    renameat_with(&dir, "unit", &dir, "moved", RenameFlags::NOREPLACE).unwrap();
    fs::create_dir(p.join("unit")).unwrap();
    fs::write(p.join("unit/a"), b"new").unwrap();
    held.write_all(b"+").unwrap();
    assert_eq!(fs::read(p.join("moved/b")).unwrap(), b"two+");
    unlinkat(&unit, "a", AtFlags::empty()).unwrap();
    assert!(!p.join("moved/a").try_exists().unwrap());
    assert_eq!(fs::read(p.join("unit/a")).unwrap(), b"new");
    // Cooperative cancellation between two independent calls leaves b untouched.
    let token = CancelToken::new();
    token.cancel();
    if !token.is_cancelled() {
        unlinkat(&unit, "b", AtFlags::empty()).unwrap();
    }
    assert_eq!(fs::read(p.join("moved/b")).unwrap(), b"two+");

    assert_eq!(fs::read_dir(p.join("stage")).unwrap().count(), 0);
    fs::write(p.join("stage/late"), b"x").unwrap();
    let err = unlinkat(&dir, "stage", AtFlags::REMOVEDIR).unwrap_err();
    assert_eq!(err, rustix::io::Errno::NOTEMPTY);
    assert!(p.join("stage/late").try_exists().unwrap());
    fs::create_dir(p.join("empty")).unwrap();
    unlinkat(&dir, "empty", AtFlags::REMOVEDIR).unwrap();
    println!(
        "parent moved, writer retained, cancellation left b, late entry errno={}",
        err.raw_os_error()
    );
}

#[test]
#[ignore = "Darwin research, advisory lock identity"]
#[allow(clippy::disallowed_methods)]
fn lock_replacement() {
    let tmp = scratch();
    let path = tmp.path().join(".cargo-lock");
    let first = File::create(&path).unwrap();
    first.try_lock().unwrap();
    let second = File::open(&path).unwrap();
    assert!(matches!(
        second.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    fs::write(&path, b"other writer").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"other writer");
    fs::rename(&path, tmp.path().join("old")).unwrap();
    let replacement = File::create(&path).unwrap();
    replacement.try_lock().unwrap();
    assert_ne!(
        first.metadata().unwrap().ino(),
        replacement.metadata().unwrap().ino()
    );
    assert!(matches!(
        second.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    first.unlock().unwrap();
    second.try_lock().unwrap();
}

struct NoInventory;
impl ProcessObserver for NoInventory {
    fn observe(
        &self,
        _: &Index,
        _: &dyn Fn() -> bool,
        _: &mut dyn FnMut(usize, ResourceUse),
    ) -> Coverage {
        Coverage {
            unavailable: true,
            ..Coverage::default()
        }
    }
}

#[test]
#[ignore = "Darwin research, synthetic homes only"]
#[allow(clippy::disallowed_methods)]
fn qualification_contexts() {
    const MODE: &str = "SWEEP_RESEARCH_CONTEXT";
    const CASES: &[&str] = &[
        "home",
        "project",
        "npm",
        "go",
        "both",
        "env-change",
        "tool",
        "disjoint",
        "covered",
        "duplicate",
        "bare",
        "unrelated",
        "after-review",
        "special",
        "protected",
        "sibling",
        "user-brew",
    ];
    let Ok(case) = std::env::var(MODE) else {
        for &case in CASES {
            let tmp = scratch();
            let mut child = Command::new(std::env::current_exe().unwrap());
            child
                .args([
                    "--ignored",
                    "--exact",
                    "qualification_contexts",
                    "--nocapture",
                ])
                .env_clear()
                .env("TMPDIR", tmp.path())
                .env("HOME", tmp.path().join("home"))
                .current_dir(tmp.path())
                .env(MODE, case);
            if case != "user-brew" {
                child.env("HOMEBREW_CACHE", "/fixture/brew");
            }
            assert!(child.status().unwrap().success(), "{case}");
        }
        return;
    };
    let case = case.as_str();
    assert!(CASES.contains(&case));
    assert!(std::env::vars_os().all(|(k, _)| {
        [
            MODE,
            "HOME",
            "TMPDIR",
            "HOMEBREW_CACHE",
            "__CF_USER_TEXT_ENCODING",
        ]
        .iter()
        .any(|s| k == *s)
    }));
    let tmp = std::env::current_dir().unwrap();
    assert!(tmp.starts_with("/private/tmp"));
    assert_eq!(tmp, std::env::temp_dir());
    let home = &tmp.join("home");
    assert_eq!(std::env::var_os("HOME").unwrap(), home.as_os_str());
    fs::create_dir(home).unwrap();
    if case == "user-brew" {
        // A winning user key keeps both native passes away from host /etc.
        fs::create_dir(home.join(".homebrew")).unwrap();
        fs::write(
            home.join(".homebrew/brew.env"),
            b"HOMEBREW_CACHE=/fixture/brew\n",
        )
        .unwrap();
    }
    let project = home.join("work/project");
    let target = project.join("target");
    fs::create_dir_all(target.join("debug")).unwrap();
    fs::create_dir(home.join("other")).unwrap();
    if matches!(case, "unrelated" | "after-review") {
        // Both cases also pass a simple cache signature check.
        fs::write(
            project.join("Cargo.toml"),
            b"[package]\nname=\"lab\"\nversion=\"0.1.0\"\n[lib]\npath=\"lib.rs\"\n",
        )
        .unwrap();
        fs::write(project.join("lib.rs"), b"").unwrap();
        fs::write(
            target.join("CACHEDIR.TAG"),
            b"Signature: 8a477f597d28d172789f06886806bc55\n",
        )
        .unwrap();
    } else {
        fs::write(project.join("Cargo.toml"), b"").unwrap();
        fs::write(target.join("CACHEDIR.TAG"), b"").unwrap();
    }
    fs::write(target.join("debug/out"), b"x").unwrap();
    if matches!(case, "go" | "both") {
        let go = home.join("Library/Application Support/go");
        fs::create_dir_all(&go).unwrap();
        fs::write(go.join("env"), b"GOCACHE=/fixture/cache\n").unwrap();
    }
    if matches!(case, "npm" | "both") {
        fs::write(home.join(".npmrc"), b"cache=/fixture/cache\n").unwrap();
    }
    match case {
        "unrelated" => fs::write(target.join("personal-notes"), b"x").unwrap(),
        "special" => symlink("debug/out", target.join("link")).unwrap(),
        "protected" => fs::write(target.join("auth.json"), b"").unwrap(),
        _ => (),
    }
    let resolved = targets::resolve_observed(
        sweep::platform::Platform::Darwin,
        home.to_owned(),
        &|key| match (case, key) {
            ("env-change", "GOCACHE") => Some("/fixture/previous".into()),
            ("protected", "CODEX_HOME") => Some(target.as_os_str().to_owned()),
            _ => std::env::var_os(key),
        },
        &config::discover,
        (case == "tool").then_some(
            &(|name: &str, _: &[&str]| (name == "npm").then(|| "/fixture/tool".into()))
                as &targets::ProbeFn<'_>,
        ),
        &|| false,
    );
    let registry = Arc::new(RegistryContext::from(&resolved));
    let roots = match case {
        "project" => vec![project.clone()],
        "disjoint" => vec![project.clone(), home.join("other")],
        "covered" => vec![home.to_owned(), project.clone()],
        "duplicate" => vec![project.clone(), project.clone()],
        "bare" => vec![target.clone()],
        _ => vec![home.to_owned()],
    };
    let scan = Arc::new(
        Engine::new(Darwin::new(Backend::Bulk), 2)
            .scan(&ScanOptions::new(roots), &CancelToken::new(), None)
            .unwrap(),
    );
    use sweep::storage::RootStatus;
    match case {
        "disjoint" => assert_eq!(scan.trees().len(), 2),
        "covered" => assert_eq!(scan.roots()[1].status, RootStatus::Covered),
        "duplicate" => assert_eq!(scan.roots()[1].status, RootStatus::Duplicate),
        _ => (),
    }
    let labels = classify_registry(&scan, registry, 0, &|| false).unwrap();
    let plan = Arc::new(Plan::build_shared(scan, &labels, &|| false).unwrap());
    let mut selection = plan.selection();
    for c in plan
        .candidates()
        .iter()
        .filter(|c| c.status() == Status::Potential)
    {
        selection.select(&plan, c.id()).unwrap();
    }
    let count = selection.ids(&plan).unwrap().count();
    println!("{case} potential={count}");
    if matches!(case, "bare" | "protected") {
        assert_eq!(count, 0);
        return;
    }
    assert_eq!(count, 1);
    let req = Request::new(&plan, &selection, 1).unwrap();
    match case {
        "after-review" => fs::write(target.join("personal-notes"), b"x").unwrap(),
        "sibling" => fs::write(home.join("new"), b"x").unwrap(),
        _ => (),
    }
    let report = req.inspect(&Live, &NoInventory, &|| false, &|_| {});
    let unit = &report.units()[0];
    let state = |req| {
        unit.checks
            .iter()
            .find(|c| c.requirement == req)
            .unwrap()
            .state
    };
    let nonprocess = [
        Requirement::Policy(P::IdentityRevalidated),
        Requirement::Policy(P::ObservationComplete),
        Requirement::FilesystemBoundaryAbsent,
        Requirement::Policy(P::NoProtectedDescendants),
    ]
    .map(state);
    println!(
        "{case} {nonprocess:?} {:?} {:?} {:?}",
        unit.registry,
        unit.outcome,
        unit.findings.iter().map(|f| &f.reason).collect::<Vec<_>>()
    );
    assert_eq!(state(Requirement::NoActiveWriter), Q::Indeterminate);
    assert_eq!(state(Requirement::Policy(P::AppStopped)), Q::Indeterminate);
    match case {
        "tool" => {
            assert_eq!(unit.registry, RegistryStatus::Incomplete);
            assert!(
                unit.findings
                    .iter()
                    .any(|f| f.reason == Reason::ToolContext)
            );
        }
        "env-change" => {
            assert_eq!(unit.registry, RegistryStatus::Changed);
            assert!(unit.needs_new_plan);
            assert!(
                unit.findings
                    .iter()
                    .any(|f| f.reason == Reason::PolicyChanged)
            );
        }
        _ => assert_eq!(unit.registry, RegistryStatus::Equivalent),
    }
    let expected = match case {
        "disjoint" | "duplicate" | "covered" => {
            assert_eq!(
                unit.root_context.status,
                sweep::qualify::RootContextStatus::Equivalent
            );
            [Q::Satisfied; 4]
        }
        "home" | "project" | "unrelated" | "npm" | "go" | "both" | "user-brew" => [Q::Satisfied; 4],
        "after-review" | "sibling" => [
            Q::Indeterminate,
            Q::Unsatisfied,
            Q::Indeterminate,
            Q::Indeterminate,
        ],
        _ => [Q::Satisfied, Q::Satisfied, Q::Satisfied, Q::Indeterminate],
    };
    assert_eq!(nonprocess, expected);
    assert_eq!(
        unit.outcome,
        if matches!(case, "after-review" | "sibling" | "env-change") {
            Outcome::Blocked
        } else {
            Outcome::Insufficient
        }
    );
}
