//! What a pass reports when the planned roots do not stay in place, and
//! which boundaries it can explain.

use super::{Disk, Facts, Look, Mount, Plan, Reason, table};
use crate::evidence;
use crate::pass::{self, Outcome, Pass};
use crate::plan::Planned;
use crate::scope;
use std::cell::Cell;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use sweep::platform::{Kind, Provider};
use sweep::scanner::{CancelToken, Engine, ScanError};
use sweep::storage::{AllocId, RootStatus, ScanResult, State};
use sweep::testkit::MemFs;

const MOUNTS: &str = "\
22 1 8:1 / / rw - ext4 /dev/sda1 rw
23 22 8:2 / /data rw - ext4 /dev/sda2 rw
";
const STABLE: u64 = 1 << 12;
const MINE: u64 = 1 << 13;
const EXCLUDED: u64 = 65_536;

/// Mount points as the scanned filesystem has them.
pub struct Points<'a>(pub &'a MemFs);

impl Facts for Points<'_> {
    fn disk(&self, _: &Mount) -> Disk {
        Disk::Internal
    }

    fn look(&self, mount: &Mount) -> Look {
        match self
            .0
            .lstat(Path::new(OsStr::from_bytes(&mount.mount_point)))
        {
            Ok(m) if m.kind == Kind::Dir => Look::Dir(AllocId {
                dev: m.dev,
                ino: m.ino,
                btime: m.btime,
            }),
            Ok(_) => Look::File,
            Err(e) => Look::Failed(e),
        }
    }
}

pub fn plan(fs: &MemFs) -> Plan {
    scope::linux(&table(MOUNTS), &Points(fs), None)
}

pub fn fixture() -> Arc<MemFs> {
    let fs = Arc::new(MemFs::new());
    fs.file("/etc/hosts", 1, STABLE);
    fs.mount("/data", 2);
    fs.file("/data/mine", 1, MINE);
    fs
}

/// Puts storage that no plan would include at `/data`.
fn replace(fs: &MemFs) {
    fs.rename("/data", "/parked");
    fs.mount("/data", 9);
    fs.file("/data/excluded", 1, EXCLUDED);
}

pub fn run(
    fs: &Arc<MemFs>,
    replan: impl Fn() -> Plan,
    again: bool,
    each: impl FnMut(&Pass),
) -> (Plan, Vec<Pass>) {
    let plan = plan(fs);
    let passes = run_plan(&Engine::new(fs.clone(), 2), &plan, replan, again, each);
    (plan, passes)
}

/// Runs the passes of `plan` as the prototype does.
pub fn run_plan<P: Provider>(
    engine: &Engine<P>,
    plan: &Plan,
    replan: impl Fn() -> Plan,
    again: bool,
    mut each: impl FnMut(&Pass),
) -> Vec<Pass> {
    pass::run(engine, plan, replan, &CancelToken::new(), again, |pass| {
        each(pass);
        Ok::<(), ScanError>(())
    })
    .unwrap()
}

pub fn result(pass: &Pass) -> &ScanResult {
    pass.result.as_ref().expect("a root was scanned")
}

pub fn paths(roots: &[scope::Root]) -> Vec<&Path> {
    roots.iter().map(|r| r.path.as_path()).collect()
}

const DATA: [&str; 1] = ["/data"];

#[test]
fn a_stable_plan_is_read_as_planned() {
    let fs = fixture();
    let (plan, passes) = run(&fs, || plan(&fs), true, |_| {});
    assert_eq!(Outcome::of(&passes), Outcome::AsPlanned);
    assert_eq!(passes.len(), 2);

    for pass in &passes {
        assert_eq!(result(pass).totals().unique, STABLE + MINE);
        assert_eq!(*result(pass).totals(), pass.unaffected(&plan));
    }
}

/// The race the prototype cannot close. `/data` is replaced after the check
/// and before the scanner looks it up, so the excluded bytes are read. The
/// pass must notice, name the root and keep only the other one's figures.
#[test]
fn replacement_before_the_scanner_resolves_a_root_is_noticed() {
    let fs = fixture();
    let mut gate = fs.gate_resolve("/data");
    let (plan, passes) = std::thread::scope(|s| {
        let fs = &fs;
        s.spawn(move || {
            gate.entered.recv().unwrap();
            replace(fs);
            gate.release();
        });
        run(fs, || plan(fs), false, |_| {})
    });
    let pass = &passes[0];

    // The scanner alone calls this a complete result.
    assert!(result(pass).complete());
    assert_eq!(result(pass).totals().unique, STABLE + EXCLUDED);

    assert!(pass.withheld.is_empty());
    assert_eq!(paths(&pass.changed), DATA.map(Path::new));
    assert_eq!(pass.unaffected(&plan).unique, STABLE);
    assert_eq!(Outcome::of(&passes), Outcome::Changed);
    assert_eq!(Outcome::Changed.exit_code(), 1);
}

/// The planned filesystem is back in place when the mounts are compared
/// again, so only the identity of what was read gives the swap away.
#[test]
fn a_replacement_that_is_undone_is_noticed() {
    let fs = fixture();
    let mut gate = fs.gate_resolve("/data");
    let calls = Cell::new(0);
    let (plan, passes) = std::thread::scope(|s| {
        let fs = &fs;
        s.spawn(move || {
            gate.entered.recv().unwrap();
            replace(fs);
            gate.release();
        });

        let replan = || {
            calls.set(calls.get() + 1);

            if calls.get() == 2 {
                fs.remove("/data");
                fs.rename("/parked", "/data");
            }

            plan(fs)
        };

        run(fs, replan, false, |_| {})
    });
    assert!(plan.lost_in(&self::plan(&fs)).is_empty(), "undone");
    assert_eq!(paths(&passes[0].changed), DATA.map(Path::new));
    assert_eq!(passes[0].unaffected(&plan).unique, STABLE);
}

/// The planned directory was read, but its filesystem is gone when the
/// mounts are compared again. Nothing shows how much was read in time.
#[test]
fn a_root_replaced_while_it_is_read_is_noticed() {
    let fs = fixture();
    let calls = Cell::new(0);

    let replan = || {
        calls.set(calls.get() + 1);

        if calls.get() == 2 {
            replace(&fs);
        }

        plan(&fs)
    };

    let (plan, passes) = run(&fs, replan, false, |_| {});
    assert_eq!(result(&passes[0]).totals().unique, STABLE + MINE);
    assert_eq!(paths(&passes[0].changed), DATA.map(Path::new));
    assert_eq!(passes[0].unaffected(&plan).unique, STABLE);
}

/// A root that changed or cannot be examined before the pass is not read.
#[test]
fn a_root_that_is_not_confirmed_is_withheld() {
    type Change = fn(&MemFs);
    let changes: [(&str, Change); 4] = [
        ("replaced", replace),
        ("gone", |fs| fs.remove("/data")),
        ("unreadable", |fs| {
            fs.fail_lstat("/data", libc::EIO);
        }),
        // Another filesystem on the same device number and inode, as after
        // an image is swapped behind a loop device.
        ("reused", |fs| {
            fs.set_btime("/data", 1);
        }),
    ];

    for (name, change) in changes {
        let fs = fixture();
        let changed = Cell::new(false);

        let replan = || {
            if !changed.replace(true) {
                change(&fs);
            }

            plan(&fs)
        };

        let (plan, passes) = run(&fs, replan, false, |_| {});
        let pass = &passes[0];

        assert_eq!(paths(&pass.withheld), DATA.map(Path::new), "{name}");
        assert!(pass.changed.is_empty(), "{name}");
        assert!(
            fs.opened().iter().all(|p| !p.starts_with(b"/data")),
            "{name}"
        );
        assert_eq!(result(pass).totals().unique, STABLE, "{name}");
        assert_eq!(pass.unaffected(&plan).unique, STABLE, "{name}");
        assert_eq!(Outcome::of(&passes), Outcome::Changed, "{name}");
    }
}

/// Mounts that cannot be read again confirm nothing, so nothing is read.
#[test]
fn unreadable_mounts_confirm_no_root() {
    let fs = fixture();
    let (_, passes) = run(&fs, Plan::default, false, |_| {});
    assert_eq!(passes[0].withheld.len(), 2);
    assert!(fs.opened().is_empty() && passes[0].result.is_none());
    assert_eq!(Outcome::of(&passes), Outcome::Changed);
}

#[test]
fn a_root_that_disappears_before_the_lookup_is_noticed() {
    let fs = fixture();
    let mut gate = fs.gate_resolve("/data");
    let (plan, passes) = std::thread::scope(|s| {
        let fs = &fs;
        s.spawn(move || {
            gate.entered.recv().unwrap();
            fs.remove("/data");
            gate.release();
        });
        run(fs, || plan(fs), false, |_| {})
    });
    assert_eq!(result(&passes[0]).roots()[1].status, RootStatus::Missing);
    assert_eq!(paths(&passes[0].changed), DATA.map(Path::new));
    assert_eq!(passes[0].unaffected(&plan).unique, STABLE);
}

/// The first pass keeps its figures. The second leaves the root out, and
/// the pair is no valid refresh.
#[test]
fn a_change_between_two_passes_spares_the_first() {
    let fs = fixture();
    let mut seen = 0;
    let (_, passes) = run(
        &fs,
        || plan(&fs),
        true,
        |_| {
            seen += 1;

            if seen == 1 {
                replace(&fs);
            }
        },
    );
    assert!(passes[0].as_planned());
    assert_eq!(result(&passes[0]).totals().unique, STABLE + MINE);
    assert_eq!(paths(&passes[1].withheld), DATA.map(Path::new));
    // The parked directory is a boundary below `/` now, not content.
    assert_eq!(result(&passes[1]).totals().unique, STABLE);
    assert_eq!(Outcome::of(&passes), Outcome::Changed);
}

/// Cancelled while the second pass has a directory open. The first result
/// is complete and does not hide it.
#[test]
fn an_interrupted_second_pass_is_visible() {
    let fs = fixture();
    let cancel = CancelToken::new();
    let (send, gates) = crossbeam_channel::bounded(1);
    let plan = plan(&fs);
    let passes = std::thread::scope(|s| {
        let cancel = &cancel;
        s.spawn(move || {
            let mut gate: sweep::testkit::GateHandle = gates.recv().unwrap();
            gate.entered.recv().unwrap();
            cancel.cancel();
            gate.release();
        });
        pass::run(
            &Engine::new(fs.clone(), 2),
            &plan,
            || self::plan(&fs),
            cancel,
            true,
            |pass| {
                if !pass.interrupted() {
                    send.send(fs.gate("/etc")).unwrap();
                }

                Ok::<(), ScanError>(())
            },
        )
        .unwrap()
    });
    assert_eq!(passes.len(), 2);
    assert!(passes[0].as_planned() && result(&passes[0]).complete());
    assert!(passes[1].interrupted() && !passes[1].as_planned());
    assert_eq!(Outcome::of(&passes), Outcome::Interrupted);
    assert_eq!(Outcome::Interrupted.exit_code(), 130);
}

#[test]
fn an_interrupted_first_pass_has_no_second() {
    let fs = fixture();
    let cancel = CancelToken::new();
    cancel.cancel();
    let passes = pass::run(
        &Engine::new(fs.clone(), 2),
        &plan(&fs),
        || plan(&fs),
        &cancel,
        true,
        |_| Ok::<(), ScanError>(()),
    )
    .unwrap();
    assert_eq!(passes.len(), 1);
    assert_eq!(Outcome::of(&passes), Outcome::Interrupted);
}

/// The figures the measurements are checked against.
#[test]
fn evidence_names_every_root_and_pass() {
    let fs = fixture();
    let mut seen = 0;
    let (plan, passes) = run(
        &fs,
        || plan(&fs),
        true,
        |_| {
            seen += 1;

            if seen == 1 {
                replace(&fs);
            }
        },
    );
    let id = fs.id("/etc");
    let planned = Planned {
        plan,
        home: Ok(PathBuf::from("/root")),
    };
    let e = evidence::document(&planned, &passes);

    assert_eq!(e["exit_code"], 1);
    assert_eq!(e["plan"]["roots"][1]["path"], "/data");
    assert_eq!(e["plan"]["roots"][1]["device"], 2);

    let first = &e["passes"][0];
    assert_eq!(first["as_planned"], true);
    assert_eq!(first["figures"]["unique_bytes"], STABLE + MINE);
    // `etc`, `hosts`, `data` as a boundary is no entry, and `mine`.
    assert_eq!(first["figures"]["entries"], 3);
    assert_eq!(first["roots"][0]["device"], id.dev);
    assert_eq!(first["roots"][1]["status"], "scanned");
    assert_eq!(first["roots"][1]["figures"]["unique_bytes"], MINE);

    let second = &e["passes"][1];
    assert_eq!(second["as_planned"], false);
    assert_eq!(second["withheld"][0], "/data");
    assert_eq!(second["roots"].as_array().unwrap().len(), 1);
}

// -------------------------------------------------- Unexplained boundaries

/// Btrfs `@home` mounted at `/home`, reached again through the top level at
/// `/mnt/pool`, next to a subvolume that nothing mounts. The alias holds
/// nothing new. The sibling does, and must stay on the list. Once `/home`
/// cannot be read, its alias is no longer explained either.
#[test]
fn a_measured_alias_is_no_gap_and_an_unmeasured_sibling_is() {
    const HOME: &str = "/mnt/pool/@home";
    const SIBLING: &str = "/mnt/pool/@snapshot";

    let mounts = table(
        "\
22 1 0:30 /@ / rw - btrfs /dev/sda1 rw
23 22 0:30 /@home /home rw - btrfs /dev/sda1 rw
24 22 0:30 / /mnt/pool rw - btrfs /dev/sda1 rw
",
    );

    let build = || {
        let fs = MemFs::new();
        fs.mount("/home", 2);
        fs.file("/home/notes", 1, 4096);
        fs.mount("/mnt/pool", 3);
        fs.link("/home", HOME);
        fs.mount(SIBLING, 4);
        fs.file("/mnt/pool/@snapshot/old", 1, 1 << 20);
        fs
    };

    for workers in [1, 2, 8] {
        let fs = build();
        assert_eq!(fs.id("/home"), fs.id(HOME));
        let plan = scope::linux(&mounts, &Points(&fs), Some(Path::new("/home")));
        assert_eq!(super::roots(&plan), ["/", "/home", "/mnt/pool"]);

        let r = super::scan(fs, &plan, workers);
        assert_eq!(r.totals().unique, 4096, "{workers} workers");
        assert_eq!(super::at(&r, HOME).0, State::OtherFs);
        assert!(r.complete());
        assert_eq!(plan.unexplained(&r), [Path::new(SIBLING)]);

        let unread: [fn(&MemFs); 2] = [
            |fs| {
                fs.fail_open("/home", libc::EACCES);
            },
            |fs| {
                fs.fail_listing_after("/home", 0, libc::EIO);
            },
        ];

        for fail in unread {
            let fs = build();
            fail(&fs);
            let r = super::scan(fs, &plan, workers);
            assert_eq!(super::at(&r, "/home").0, State::Unreadable);
            assert!(!r.complete());
            assert_eq!(
                plan.unexplained(&r),
                [Path::new(HOME), Path::new(SIBLING)],
                "{workers} workers"
            );
        }
    }
}

/// Neither a shared device, nor a placeholder without metadata, nor two
/// placeholders for one unread directory stand for a measurement.
#[test]
fn only_a_directory_that_was_read_explains_a_boundary() {
    let fs = MemFs::new();
    let plan = scope::linux(
        &table("22 1 0:30 /@ / rw - btrfs /dev/sda1 rw\n"),
        &Points(&fs),
        None,
    );
    fs.mount("/a", 4);
    fs.file("/a/inside", 1, 1 << 20);
    fs.link("/a", "/b");
    fs.mount("/same-device", 4);
    fs.mount_same_device("/bound");
    let r = super::scan(fs, &plan, 2);

    assert_eq!(
        plan.unexplained(&r),
        ["/a", "/b", "/bound", "/same-device"].map(Path::new)
    );
    assert!(!plan.skipped.iter().any(|s| s.reason == Reason::File));
}
