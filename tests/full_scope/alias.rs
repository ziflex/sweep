//! One directory that two planned mounts show. Linux names both as separate
//! mounts, the scanner reads the directory once, and its bytes count once.
//! The second name is accepted only on evidence from the same result.

use super::passes::{Points, paths, result, run_plan};
use super::{Plan, RootStatus, State, output, roots, scope, statuses, table};
use crate::evidence;
use crate::pass::{Outcome, Pass};
use crate::plan::Planned;
use serde_json::{Value, json};
use std::cell::Cell;
use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;
use sweep::platform::{DirReader, FileId, FsError, Listing, Meta, Provider, Resolved};
use sweep::scanner::{CancelToken, Engine};
use sweep::storage::{AllocId, ScanResult, Stats};
use sweep::testkit::{MemDir, MemFs};

/// `/srv/users` is mounted again at `/home`, and home keeps its own path in
/// the plan. `/data` is a filesystem that shares nothing with them.
const BOUND: &str = "\
22 1 8:1 / / rw - ext4 /dev/sda1 rw
23 22 8:1 /srv/users /home rw - ext4 /dev/sda1 rw
24 22 8:2 / /data rw - ext4 /dev/sda2 rw
";
const NOTES: u64 = 4096;
const DATA: u64 = 1 << 14;
const OTHER: u64 = 1 << 20;
const HOME: [&str; 1] = ["/home"];
const WORKERS: [usize; 3] = [1, 2, 8];

struct BoundDir {
    dir: MemDir,
    /// The entry that is a mount point.
    mounted: Option<&'static str>,
}

impl DirReader for BoundDir {
    fn read_batch(&mut self, out: &mut Listing, max: usize) -> Result<bool, FsError> {
        let mut seen = Listing::default();
        let more = self.dir.read_batch(&mut seen, max);

        for e in seen.entries() {
            let mut meta = e.meta;
            meta.mount_point |= self.mounted.is_some_and(|n| n.as_bytes() == seen.name(e));
            out.push(seen.name(e), meta, e.error);
        }

        more
    }
}

/// `MemFs` marks a directory as a mount point under all of its names. Here
/// only the one path is one, as in a real listing of its parent.
struct Bound(Arc<MemFs>, &'static str);

impl Provider for Bound {
    type Dir = BoundDir;

    fn resolve_root(&self, path: &Path) -> Result<Resolved, FsError> {
        self.0.resolve_root(path)
    }

    fn lstat(&self, path: &Path) -> Result<Meta, FsError> {
        self.0.lstat(path)
    }

    fn open_dir(&self, path: &Path, expected: FileId) -> Result<BoundDir, FsError> {
        let dir = self.0.open_dir(path, expected)?;
        let point = Path::new(self.1);
        let mounted = point.file_name().and_then(OsStr::to_str);
        Ok(BoundDir {
            dir,
            mounted: mounted.filter(|_| point.parent() == Some(path)),
        })
    }
}

fn storage() -> Arc<MemFs> {
    let fs = Arc::new(MemFs::new());
    fs.file("/srv/users/notes", 1, NOTES);
    fs.link("/srv/users", "/home");
    fs.mount("/data", 2);
    fs.file("/data/film", 1, DATA);
    fs
}

fn plan(fs: &MemFs) -> Plan {
    scope::linux(&table(BOUND), &Points(fs), Some(Path::new("/home/u")))
}

fn engine(fs: &Arc<MemFs>, workers: usize) -> Engine<Bound> {
    Engine::new(Bound(fs.clone(), "/home"), workers)
}

/// Gives `/home` other storage, and leaves `/srv/users` as it was.
fn replace(fs: &MemFs) {
    fs.remove("/home");
    fs.file("/home/other", 1, OTHER);
}

/// The trees of the given roots, added up.
fn sum(result: &ScanResult, wanted: &[&str]) -> Stats {
    let mut sum = Stats::default();

    for record in result.roots() {
        if wanted.contains(&record.requested.to_str().unwrap()) {
            sum.add(&result.node(record.node.unwrap()).stats());
        }
    }

    sum
}

/// The exact figures of a stable alias, in one scan and in both passes of a
/// refresh, as the program reports them and as the measurements read them.
#[test]
fn a_verified_alias_counts_once_and_fails_nothing() {
    let mounts: String = BOUND.lines().take(2).flat_map(|l| [l, "\n"]).collect();

    for workers in WORKERS {
        for again in [false, true] {
            let fs = Arc::new(MemFs::new());
            fs.file("/srv/users/notes", 1, NOTES);
            fs.link("/srv/users", "/home");

            let plan = || {
                let home = Some(Path::new("/home/u"));
                scope::linux(&table(&mounts), &Points(&fs), home)
            };

            let planned = plan();
            assert_eq!(roots(&planned), ["/", "/home"]);

            let passes = run_plan(&engine(&fs, workers), &planned, plan, again, |_| {});
            assert_eq!(passes.len(), 1 + usize::from(again));
            assert_eq!(
                Outcome::of(&passes),
                Outcome::AsPlanned,
                "{workers} workers"
            );
            assert_eq!(Outcome::of(&passes).exit_code(), 0);

            for (i, pass) in passes.iter().enumerate() {
                let r = result(pass);
                assert_eq!(statuses(r), [RootStatus::Scanned, RootStatus::Covered]);
                assert!(r.complete() && pass.as_planned());
                assert_eq!(r.totals().unique, 4096);
                assert_eq!(pass.unaffected(&planned), *r.totals());

                let title = ["Found", "Found again, with the first result still held"][i];
                assert_eq!(
                    output::report(&planned, pass, i + 1),
                    format!(
                        "
{title}
  /  4.1 KB, 3 entries, 0 unreadable, 1 skipped
  /home  the same directory as /srv/users, counted there
  Total unique 4.1 KB, 3 entries, complete for these roots"
                    )
                );
            }

            let e = document(planned, &passes);
            assert_eq!(e["exit_code"], 0);

            for pass in e["passes"].as_array().unwrap() {
                assert_eq!(pass["as_planned"], true);
                assert_eq!(pass["figures"]["unique_bytes"], 4096);

                let [top, home] = pass["roots"].as_array().unwrap().as_slice() else {
                    panic!("{pass}");
                };
                assert_eq!(top["figures"]["unique_bytes"], 4096);
                assert_eq!(top["measured_at"], Value::Null);
                assert_eq!(home["status"], "covered");
                assert_eq!(home["state"], "scanned");
                assert_eq!(home["measured_at"], "/srv/users");
                assert_eq!(home["figures"], Value::Null);
                assert_eq!(home["inode"], fs.id("/srv/users").ino);
            }
        }
    }
}

fn document(plan: Plan, passes: &[Pass]) -> Value {
    let planned = Planned {
        plan,
        home: Ok("/home/u".into()),
    };
    evidence::document(&planned, passes)
}

/// Only `/home` fails, for the given reason, and the others keep figures.
fn spoiled(plan: &Plan, pass: &Pass, case: &str) {
    assert!(!pass.as_planned(), "{case}");
    assert_eq!(Outcome::of(std::slice::from_ref(pass)).exit_code(), 1);

    let r = result(pass);
    assert_eq!(pass.unaffected(plan), sum(r, &["/", "/data"]), "{case}");

    let report = output::report(plan, pass, 1);
    assert!(!report.contains("Total unique"), "{case}: {report}");
    assert!(report.contains("No total. The other roots hold at least"));
    assert!(!report.contains("counted there"), "{case}: {report}");
}

/// `/home` stops showing the planned directory between the first check and
/// the scanner's own lookup, and then after the scan has read it.
#[test]
fn an_alias_that_changes_during_a_pass_is_rejected() {
    type Change = fn(&MemFs);
    let changes: [(&str, Change); 2] = [("replaced", replace), ("gone", |fs| fs.remove("/home"))];

    for workers in WORKERS {
        for (name, change) in changes {
            let case = format!("{name}, {workers} workers");
            let fs = storage();
            let plan = plan(&fs);
            let mut gate = fs.gate_resolve("/home");
            let passes = std::thread::scope(|s| {
                let fs = &fs;
                s.spawn(move || {
                    gate.entered.recv().unwrap();
                    change(fs);
                    gate.release();
                });
                run_plan(
                    &engine(fs, workers),
                    &plan,
                    || self::plan(fs),
                    false,
                    |_| {},
                )
            });
            assert_eq!(paths(&passes[0].changed), HOME.map(Path::new), "{case}");
            assert!(passes[0].uncertain.is_empty() && passes[0].withheld.is_empty());
            assert_eq!(passes[0].unaffected(&plan).unique, NOTES + DATA, "{case}");
            spoiled(&plan, &passes[0], &case);

            // Read as planned, and gone when the mounts are compared again.
            let fs = storage();
            let calls = Cell::new(0);
            let passes = run_plan(
                &engine(&fs, workers),
                &plan,
                || {
                    calls.set(calls.get() + 1);

                    if calls.get() == 2 {
                        change(&fs);
                    }

                    self::plan(&fs)
                },
                false,
                |_| {},
            );
            assert_eq!(result(&passes[0]).totals().unique, NOTES + DATA, "{case}");
            assert_eq!(result(&passes[0]).roots()[2].status, RootStatus::Covered);
            assert_eq!(paths(&passes[0].changed), HOME.map(Path::new), "{case}");
            spoiled(&plan, &passes[0], &case);
        }
    }
}

/// The planned directory is back at `/home` when the mounts are compared
/// again. The scanner met another one, and only its identity shows that.
#[test]
fn a_swapped_alias_that_is_put_back_is_rejected() {
    for workers in WORKERS {
        let fs = storage();
        let plan = plan(&fs);
        let mut gate = fs.gate_resolve("/home");
        let calls = Cell::new(0);
        let passes = std::thread::scope(|s| {
            let fs = &fs;
            s.spawn(move || {
                gate.entered.recv().unwrap();
                replace(fs);
                gate.release();
            });

            let replan = || {
                calls.set(calls.get() + 1);

                if calls.get() == 2 {
                    fs.remove("/home");
                    fs.link("/srv/users", "/home");
                }

                self::plan(fs)
            };

            run_plan(&engine(fs, workers), &plan, replan, false, |_| {})
        });
        assert!(plan.lost_in(&self::plan(&fs)).is_empty(), "undone");
        assert_eq!(result(&passes[0]).totals().unique, NOTES + DATA + OTHER);
        assert_eq!(paths(&passes[0].changed), HOME.map(Path::new));
        spoiled(&plan, &passes[0], "put back");
    }
}

/// The first pass keeps its figures. The second does not read `/home`, and
/// the pair is no valid refresh.
#[test]
fn an_alias_that_changes_between_two_passes_spares_the_first() {
    for workers in WORKERS {
        for change in [replace, |fs: &MemFs| fs.remove("/home")] {
            let fs = storage();
            let plan = plan(&fs);
            let mut seen = 0;
            let passes = run_plan(
                &engine(&fs, workers),
                &plan,
                || self::plan(&fs),
                true,
                |_| {
                    seen += 1;

                    if seen == 1 {
                        change(&fs);
                    }
                },
            );
            assert!(passes[0].as_planned());
            assert_eq!(passes[0].unaffected(&plan).unique, NOTES + DATA);
            assert_eq!(paths(&passes[1].withheld), HOME.map(Path::new));
            assert_eq!(passes[1].unaffected(&plan).unique, NOTES + DATA);
            assert_eq!(Outcome::of(&passes), Outcome::Changed);
            spoiled(&plan, &passes[1], "between passes");
        }
    }
}

/// The scanner calls `/home` covered, with the planned identity, and the
/// directory it stands for was not read. That is no change, and no
/// measurement either.
#[test]
fn an_alias_of_a_directory_that_was_not_read_is_uncertain() {
    type Fail = fn(&MemFs);
    let failures: [(&str, Fail); 2] = [
        ("cannot be opened", |fs| {
            fs.fail_open("/srv/users", libc::EACCES);
        }),
        ("cannot be listed", |fs| {
            fs.fail_listing_after("/srv/users", 0, libc::EIO);
        }),
    ];

    for workers in WORKERS {
        for (case, fail) in failures {
            let fs = storage();
            fail(&fs);
            let plan = plan(&fs);
            let passes = run_plan(
                &engine(&fs, workers),
                &plan,
                || self::plan(&fs),
                true,
                |_| {},
            );

            for pass in &passes {
                let r = result(pass);
                assert_eq!(r.roots()[2].status, RootStatus::Covered, "{case}");
                let node = r.node(r.roots()[2].node.unwrap());
                assert_eq!(node.state(), State::Unreadable, "{case}");
                assert_eq!(node.object_id(), Some(plan.roots[2].id), "{case}");

                assert_eq!(paths(&pass.uncertain), HOME.map(Path::new), "{case}");
                assert!(pass.changed.is_empty() && pass.withheld.is_empty());
                spoiled(&plan, pass, case);
                assert!(
                    output::report(&plan, pass, 1).contains(
                        "  /home  no figures, nothing shows that its directory was read\n"
                    )
                );
            }

            let e = document(plan, &passes);
            assert_eq!(e["exit_code"], 1);
            assert_eq!(e["passes"][0]["uncertain"], json!(["/home"]));
            let home = &e["passes"][0]["roots"][2];
            assert_eq!(home["state"], "unreadable");
            assert_eq!(home["measured_at"], Value::Null);
            assert_eq!(home["figures"], Value::Null);
        }
    }
}

/// `/` mounted again at `/home`: the same directory, so the scanner calls the
/// second root a duplicate of the first. It is as good as the first is.
#[test]
fn a_duplicate_root_is_accepted_only_once_it_was_read() {
    let mounts = "\
22 1 8:1 / / rw - ext4 /dev/sda1 rw
23 22 8:1 / /home rw - ext4 /dev/sda1 rw
";

    let plan = |fs: &MemFs| {
        // `MemFs` cannot link `/` below itself. The mount shows it.
        let top = fs.lstat(Path::new("/")).unwrap();
        let id = AllocId {
            dev: top.dev,
            ino: top.ino,
            btime: top.btime,
        };
        let mut plan = scope::linux(&table(mounts), &super::INTERNAL, Some(Path::new("/home/u")));

        for root in &mut plan.roots {
            root.id = id;
        }

        plan
    };

    /// Shows `/` at `/home`.
    struct Top(Bound);

    impl Top {
        fn real<'a>(&self, path: &'a Path) -> &'a Path {
            if path == Path::new("/home") {
                Path::new("/")
            } else {
                path
            }
        }
    }

    impl Provider for Top {
        type Dir = BoundDir;

        fn resolve_root(&self, path: &Path) -> Result<Resolved, FsError> {
            self.0.resolve_root(self.real(path))
        }

        fn lstat(&self, path: &Path) -> Result<Meta, FsError> {
            self.0.lstat(self.real(path))
        }

        fn open_dir(&self, path: &Path, expected: FileId) -> Result<BoundDir, FsError> {
            self.0.open_dir(self.real(path), expected)
        }
    }

    for workers in WORKERS {
        for readable in [true, false] {
            let fs = Arc::new(MemFs::new());
            fs.file("/srv/notes", 1, NOTES);
            fs.mkdir_all("/home");

            if !readable {
                fs.fail_open("/", libc::EACCES);
            }

            let planned = plan(&fs);
            assert_eq!(roots(&planned), ["/", "/home"]);
            let engine = Engine::new(Top(Bound(fs.clone(), "/home")), workers);
            let passes = run_plan(&engine, &planned, || plan(&fs), true, |_| {});

            for pass in &passes {
                let r = result(pass);
                assert_eq!(statuses(r), [RootStatus::Scanned, RootStatus::Duplicate]);
                assert_eq!(pass.as_planned(), readable);
                assert!(pass.changed.is_empty());

                if readable {
                    assert_eq!(pass.unaffected(&planned), *r.totals());
                    assert_eq!(r.totals().unique, NOTES);
                    assert!(
                        output::report(&planned, pass, 1)
                            .contains("  /home  the same directory as /, counted there\n")
                    );
                } else {
                    assert_eq!(paths(&pass.uncertain), HOME.map(Path::new));
                }
            }
        }
    }
}

/// A shared directory inside a planned filesystem that sorts after its
/// alias. The sum counts it once, whichever root comes first.
#[test]
fn unaffected_figures_do_not_depend_on_the_order_of_roots() {
    let mounts = "\
22 1 8:1 / / rw - ext4 /dev/sda1 rw
23 22 8:2 / /a rw - ext4 /dev/sda2 rw
24 23 8:3 /users /a/home rw - ext4 /dev/sda3 rw
25 22 8:3 / /srv rw - ext4 /dev/sda3 rw
";

    for workers in WORKERS {
        let fs = Arc::new(MemFs::new());
        fs.mount("/a", 2);
        fs.mount("/srv", 3);
        fs.file("/srv/users/notes", 1, NOTES);
        fs.file("/srv/www", 1, OTHER);
        fs.link("/srv/users", "/a/home");

        let plan = || {
            let home = Some(Path::new("/a/home/u"));
            scope::linux(&table(mounts), &Points(&fs), home)
        };

        let planned = plan();
        assert_eq!(roots(&planned), ["/", "/a", "/a/home", "/srv"]);

        let engine = Engine::new(Bound(fs.clone(), "/a/home"), workers);
        let mut pass = run_plan(&engine, &planned, plan, false, |_| {}).remove(0);
        assert!(pass.as_planned(), "{workers} workers");
        assert_eq!(result(&pass).roots()[2].status, RootStatus::Covered);
        assert_eq!(result(&pass).totals().unique, NOTES + OTHER);
        assert_eq!(pass.unaffected(&planned), *result(&pass).totals());

        // If `/srv` had changed, what `/a/home` shows was read all the same.
        pass.changed.push(planned.roots[3].clone());
        assert_eq!(pass.unaffected(&planned).unique, NOTES);
    }
}

/// `/srv` and `/home` are mounts of one filesystem below `/`. The scanner
/// gives each its own tree and enters the shared directory from `/home`
/// alone, so both have figures and neither repeats the other's.
#[test]
fn an_alias_with_a_tree_of_its_own_keeps_its_figures() {
    let mounts = "\
22 1 8:1 / / rw - ext4 /dev/sda1 rw
23 22 8:3 / /srv rw - ext4 /dev/sda3 rw
24 22 8:3 /users /home rw - ext4 /dev/sda3 rw
";

    for workers in WORKERS {
        let fs = Arc::new(MemFs::new());
        fs.mount("/srv", 3);
        fs.file("/srv/users/notes", 1, NOTES);
        fs.file("/srv/www", 1, OTHER);
        fs.link("/srv/users", "/home");

        let plan = || {
            let home = Some(Path::new("/home/u"));
            scope::linux(&table(mounts), &Points(&fs), home)
        };

        let planned = plan();
        let passes = run_plan(&engine(&fs, workers), &planned, plan, true, |_| {});
        assert_eq!(Outcome::of(&passes), Outcome::AsPlanned);

        for pass in &passes {
            let r = result(pass);
            assert_eq!(statuses(r), [RootStatus::Scanned; 3]);
            assert_eq!(sum(r, &["/home"]).unique, NOTES);
            assert_eq!(sum(r, &["/srv"]).unique, OTHER);
            assert_eq!(r.totals().unique, NOTES + OTHER);
            assert_eq!(pass.unaffected(&planned), *r.totals());
        }
    }
}

/// Cancelled while the shared directory is open, in either pass. The scan
/// was interrupted, whatever that leaves open about the alias.
#[test]
fn an_interruption_outweighs_an_unread_alias() {
    for workers in WORKERS {
        for stop_in in [1, 2] {
            let fs = storage();
            let plan = plan(&fs);
            let cancel = CancelToken::new();
            let (send, gates) = crossbeam_channel::bounded(1);

            if stop_in == 1 {
                send.send(fs.gate("/srv/users")).unwrap();
            }

            let passes = std::thread::scope(|s| {
                let cancel = &cancel;
                s.spawn(move || {
                    let mut gate: sweep::testkit::GateHandle = gates.recv().unwrap();
                    gate.entered.recv().unwrap();
                    cancel.cancel();
                    gate.release();
                });
                crate::pass::run(
                    &engine(&fs, workers),
                    &plan,
                    || self::plan(&fs),
                    cancel,
                    true,
                    |pass| {
                        if !pass.interrupted() {
                            send.send(fs.gate("/srv/users")).unwrap();
                        }

                        Ok::<(), sweep::scanner::ScanError>(())
                    },
                )
                .unwrap()
            });
            assert_eq!(passes.len(), stop_in);
            assert!(passes[stop_in - 1].interrupted());
            assert_eq!(Outcome::of(&passes).exit_code(), 130, "{workers} workers");
        }
    }
}
