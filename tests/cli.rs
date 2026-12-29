//! CLI tests. The first part runs the whole CLI in-process against the
//! in-memory filesystem (ported from the Go prototype's `cli_test.go`); the
//! second part runs the real binary on temporary fixtures for exit codes,
//! signals and the "no tool is executed without --probe" guarantee.
#![allow(clippy::disallowed_methods)]

use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use sweep::cli::{self, Deps, Version};
use sweep::platform::{FsError, Platform, SysOp, Volume};
use sweep::scanner::CancelToken;
use sweep::testkit::MemFs;

struct Env {
    home: sweep::Home,
    calls: Arc<Calls>,
    platform: Platform,
    fs: Arc<MemFs>,
    /// Providers created (the route gate refuses before creating one).
    providers: Arc<std::sync::atomic::AtomicUsize>,
    vars: HashMap<String, String>,
    /// Configuration reader for target discovery (default: no files).
    read_file: Option<cli::ReadFile>,
    important_capacity: Option<sweep::platform::ImportantCapacity>,
    /// Mounted filesystems (default: none). A path in one of them resolves
    /// to the most specific; others fall back to the APFS home volume.
    volumes: Vec<Volume>,
    /// Each path lookup can fail independently of mount enumeration.
    volume_error: Option<FsError>,
    listing_error: Option<FsError>,
    listings: std::cell::Cell<usize>,
    cancel_after_scan: bool,
    /// Stands in for the binary's probe drain (default: no shutdown step).
    on_shutdown: Option<Box<dyn FnOnce()>>,
    out: String,
    err: String,
}

#[derive(Default)]
struct Calls {
    reads: std::sync::atomic::AtomicUsize,
    probes: std::sync::atomic::AtomicUsize,
    volumes: std::sync::atomic::AtomicUsize,
    terminal: std::sync::atomic::AtomicUsize,
    /// Directories opened so far, at each read of the clock.
    clock: std::sync::Mutex<Vec<usize>>,
}

fn fixture() -> MemFs {
    let fs = MemFs::new();
    fs.file("/home/u/proj/big.bin", 3_000_000, 3_001_000)
        .file("/home/u/proj/src/a.go", 100, 4096)
        .file("/home/u/proj/ünï cödé/space name.txt", 7, 4096)
        .file("/home/u/.cache/x", 10, 4096)
        .file("/home/u/Library/Caches/c", 10, 4096)
        .file("/home/u/Library/Caches/Homebrew/h", 10, 4096)
        .file("/home/u/Library/Messages/m", 10, 4096)
        .fail_open("/home/u/Library/Messages", libc::EPERM);
    fs
}

impl Env {
    fn new() -> Env {
        Env::with(fixture())
    }

    fn with(fs: MemFs) -> Env {
        Env {
            home: "/home/u".into(),
            calls: Arc::default(),
            platform: Platform::Darwin,
            fs: Arc::new(fs),
            providers: Arc::default(),
            vars: HashMap::new(),
            read_file: None,
            important_capacity: None,
            volumes: Vec::new(),
            volume_error: None,
            listing_error: None,
            listings: Default::default(),
            cancel_after_scan: false,
            on_shutdown: None,
            out: String::new(),
            err: String::new(),
        }
    }

    fn run_with(&mut self, cancel: CancelToken, args: &[&str]) -> i32 {
        let mut out = Vec::new();
        let code = self.run_to(cancel, args, &mut out);
        self.out = String::from_utf8(out).unwrap();
        code
    }

    fn run_to(&mut self, cancel: CancelToken, args: &[&str], out: &mut dyn Write) -> i32 {
        let fs = self.fs.clone();
        let providers = self.providers.clone();
        let factory = move |b: Option<&str>| match b {
            None => {
                providers.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(fs.clone())
            }
            Some(x) => Err(cli::ProviderError::Usage(format!(
                "unknown metadata backend {x:?}"
            ))),
        };
        let vars = self.vars.clone();
        let getenv: cli::GetEnv = Arc::new(move |k: &str| vars.get(k).cloned().map(Into::into));
        let read_file: cli::ReadFile = self
            .read_file
            .clone()
            .unwrap_or_else(|| Arc::new(|_, _| Ok(sweep::targets::ConfigRead::absent())));
        let calls = self.calls.clone();
        let read_file: cli::ReadFile = Arc::new(move |p, stop| {
            calls
                .reads
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            read_file(p, stop)
        });
        let calls = self.calls.clone();
        let probe: cli::Probe = Arc::new(move |_, _, _| {
            calls
                .probes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            panic!("probe must not run in these tests")
        });
        let mounted = self.volumes.clone();
        let volume_error = self.volume_error;
        let calls = self.calls.clone();
        let volume_of: cli::VolumeOf = Arc::new(move |p: &Path| -> Result<Volume, FsError> {
            calls
                .volumes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if let Some(e) = volume_error {
                Err(e)
            } else if let Some(v) = mounted
                .iter()
                .filter(|v| p.starts_with(&v.mount_point))
                .max_by_key(|v| v.mount_point.as_os_str().len())
            {
                Ok(v.clone())
            } else if p.starts_with("/home/u") {
                Ok(Volume {
                    mount_point: "/".into(),
                    device: "/dev/disk1".into(),
                    fs_type: "apfs".into(),
                    total: 1000,
                    used: 400,
                    available: 600,
                    important: None,
                    read_only: false,
                    local: true,
                })
            } else {
                Err(FsError::os(SysOp::Lstat, libc::ENOENT))
            }
        });
        let volumes = || {
            self.listings.set(self.listings.get() + 1);
            match self.listing_error {
                Some(e) => Err(e),
                None => Ok(self.volumes.clone()),
            }
        };
        let mut err = Diagnostics {
            bytes: Vec::new(),
            cancel_on_clear: self.cancel_after_scan.then(|| cancel.clone()),
        };
        // Each read of the clock records how many directories the run had
        // opened by then.
        let (clock_fs, stamps) = (self.fs.clone(), self.calls.clone());

        let now = move || {
            stamps.clock.lock().unwrap().push(clock_fs.opened().len());
            UNIX_EPOCH + Duration::from_secs(1_767_323_045)
        };

        let code = {
            let mut d = Deps {
                platform: self.platform,
                provider: &factory,
                stdout: out,
                stderr: &mut err,
                getenv,
                read_file,
                home: self.home.clone(),
                version: Version {
                    version: "1.2.3".into(),
                    commit: "abcdef1234567890".into(),
                    ..Version::default()
                },
                now: &now,
                probe,
                progress: self.cancel_after_scan,
                cancel,
                volume_of,
                important_capacity: self.important_capacity.clone(),
                volumes: &volumes,
                interactive: false,
                tui: sweep::tui::TuiSlot::new(),
                terminal_fd: &|| {
                    self.calls
                        .terminal
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Err(std::io::Error::other("no terminal in tests"))
                },
            };
            let args: Vec<OsString> = args.iter().map(OsString::from).collect();

            match self.on_shutdown.take() {
                Some(shutdown) => cli::run_with_shutdown(&mut d, &args, shutdown),
                None => cli::run(&mut d, &args),
            }
        };
        self.err = String::from_utf8(err.bytes).unwrap();
        code
    }

    fn run(&mut self, args: &[&str]) -> i32 {
        self.run_with(CancelToken::new(), args)
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.out)
            .unwrap_or_else(|e| panic!("stdout is not clean JSON: {e}\n{}", self.out))
    }
}

// The CLI clears the progress line after the immutable result exists, just
// before starting classification or planning. No timing or product hook.
struct Diagnostics {
    bytes: Vec<u8>,
    cancel_on_clear: Option<CancelToken>,
}

impl std::io::Write for Diagnostics {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.bytes.ends_with(b"\r\x1b[K")
            && let Some(cancel) = self.cancel_on_clear.take()
        {
            cancel.cancel();
        }
        Ok(())
    }
}

const REPORTS: [&str; 4] = ["scan", "files", "artifacts", "plan"];
const INCOMPLETE: &str = "sweep: scan incomplete (see issues in the JSON output)\n";
const SKIPPED: &str = "sweep: scan incomplete (see scan_totals.skipped in the JSON output)\n";

#[test]
fn plan_exclusion_changes_coverage_without_a_read_error() {
    let fs = MemFs::new();
    fs.file("/r/read", 10, 10).file("/r/omit", 20, 20);
    let mut e = Env::with(fs);
    assert_eq!(e.run(&["plan", "--json", "/r"]), 0);
    assert_eq!(e.json()["scan"]["complete"], true);
    assert!(e.err.is_empty());

    assert_eq!(e.run(&["scan", "--json", "/r", "--exclude", "omit"]), 0);
    let scan = e.json();
    assert_eq!(scan["scan"]["complete"], true);
    assert_eq!(scan["totals"]["skipped"], 1);
    assert_eq!(scan["totals"]["lower_bound"], false);
    assert!(e.err.is_empty());

    assert_eq!(e.run(&["plan", "/r", "--exclude", "omit"]), 0);
    assert!(e.out.contains("Scan scope (incomplete)"));
    assert!(e.out.contains("0 scan issues, 1 skipped entries"));
    assert!(e.err.is_empty());

    assert_eq!(e.run(&["plan", "--json", "/r", "--exclude", "omit"]), 0);
    let plan = e.json();
    assert_eq!(plan["scan"]["complete"], false);
    assert_eq!(plan["scan_totals"]["skipped"], 1);
    assert_eq!(plan["scan_totals"]["lower_bound"], true);
    assert_eq!(plan["scan_totals"]["logical_bytes"], 10);
    assert_eq!(plan["scan_totals"]["unreadable"], 0);
    assert_eq!(plan["issues"]["total"], 0);
    assert_eq!(e.err, SKIPPED);
}

#[test]
fn plan_skipped_mount_warns_without_issues() {
    let fs = MemFs::new();
    fs.mount("/r/mnt", 9)
        .file("/r/mnt/data", 10, 10)
        .symlink("/link", "/r");
    let mut e = Env::with(fs);
    assert_eq!(e.run(&["plan", "--json", "/r"]), 0);
    let j = e.json();
    assert_eq!(j["scan"]["complete"], false);
    assert_eq!(j["scan_totals"]["skipped"], 1);
    assert_eq!(j["scan_totals"]["lower_bound"], true);
    assert_eq!(j["issues"]["total"], 0);
    assert_eq!(e.err, SKIPPED);

    // The symlink warning does not cause lost coverage.
    assert_eq!(e.run(&["plan", "--json", "/r", "/link"]), 0);
    assert_eq!(e.json()["issues"]["by_class"]["warning"], 1);
    assert_eq!(e.err, SKIPPED);
}

#[test]
fn plan_skips_and_denial_share_one_warning() {
    let fs = MemFs::new();
    fs.file("/r/omit", 20, 20)
        .mkdir_all("/r/locked")
        .fail_open("/r/locked", libc::EACCES);
    let mut e = Env::with(fs);
    assert_eq!(e.run(&["plan", "--json", "/r", "--exclude", "omit"]), 0);
    let j = e.json();
    assert_eq!(j["scan"]["complete"], false);
    assert_eq!(j["scan_totals"]["skipped"], 1);
    assert_eq!(j["scan_totals"]["unreadable"], 1);
    assert_eq!(j["scan_totals"]["errors"], 1);
    assert_eq!(j["issues"]["total"], 1);
    assert_eq!(
        j["issues"]["by_class"],
        serde_json::json!({"permission_denied": 1})
    );
    assert_eq!(
        e.err,
        "sweep: scan incomplete (see scan_totals.skipped and issues in the JSON output)\n"
    );
}

#[test]
fn report_scope_and_access_diagnostics() {
    for command in REPORTS {
        for (paths, missing, denied, unreadable) in [
            (vec!["/ok"], false, false, 0),
            (vec!["/link"], false, false, 0),
            (vec!["/missing\npath"], true, false, 0),
            (vec!["/missing\npath", "/ok"], true, false, 0),
            (vec!["/denied"], false, true, 0),
            (vec!["/tree"], false, false, 1),
            (vec!["/ok", "/tree", "/denied"], false, true, 1),
        ] {
            let fs = MemFs::new();
            fs.file("/ok/f", 120_000_000, 120_000_000)
                .symlink("/link", "/ok")
                .mkdir_all("/denied")
                .fail_lstat("/denied", libc::EPERM)
                .mkdir_all("/tree/locked")
                .fail_open("/tree/locked", libc::EACCES);
            let mut e = Env::with(fs);
            let mut args = vec![command];
            args.extend_from_slice(&paths);
            let incomplete = missing || denied || unreadable > 0;
            let expected = if missing {
                "sweep: no such file or directory: \"/missing\\npath\"\n"
            } else {
                ""
            };
            assert_eq!(e.run(&args), i32::from(missing), "{args:?}");
            assert_eq!(e.err, expected, "{args:?}");
            assert_eq!(
                e.out.to_lowercase().contains("incomplete"),
                incomplete,
                "{args:?}\n{}",
                e.out
            );
            assert!(!e.out.contains("locations could not be read."));
            assert_eq!(e.out.contains("EPERM"), denied, "{args:?}");
            assert_eq!(e.out.contains("EACCES"), unreadable > 0, "{args:?}");
            assert_eq!(e.out.contains("narrower"), denied || unreadable > 0);
            assert!(!e.out.contains("Full Disk Access"));
            args.push("--json");
            assert_eq!(e.run(&args), i32::from(missing), "{args:?}");
            assert_eq!(
                e.err,
                format!("{}{expected}", if incomplete { INCOMPLETE } else { "" }),
                "{args:?}"
            );
            let j = e.json();
            assert_eq!(j["schema_version"], 1);
            assert_eq!(j["kind"], command);
            assert_eq!(j["scan"]["complete"], !incomplete);
            let classes = &j["issues"]["by_class"];
            assert_eq!(
                classes["operation_not_permitted"].as_u64().unwrap_or(0),
                u64::from(denied)
            );
            assert_eq!(
                classes["permission_denied"].as_u64().unwrap_or(0),
                unreadable
            );
            if paths == ["/link"] {
                assert_eq!(classes["warning"], 1);
            }
            if command != "files" {
                let totals = &j[if command == "plan" {
                    "scan_totals"
                } else {
                    "totals"
                }];
                assert_eq!(totals["unreadable"], unreadable);
                assert_eq!(totals["lower_bound"], incomplete);
                if paths.contains(&"/ok") {
                    assert_eq!(totals["logical_bytes"], 120_000_000);
                }
            } else if paths.contains(&"/ok") {
                assert_eq!(j["files"][0]["path"], "/ok/f");
            }
        }
    }
}

#[test]
fn inaccessible_default_is_incomplete_without_unreadable_nodes() {
    let fs = MemFs::new();
    fs.mkdir_all("/home/u/.cache")
        .mkdir_all("/home/u/Library/Messages")
        .fail_lstat("/home/u/Library/Messages", libc::EACCES);
    let mut e = Env::with(fs);
    assert_eq!(e.run(&["scan", "--json"]), 0);
    assert_eq!(e.err, INCOMPLETE);
    let j = e.json();
    assert_eq!(j["scan"]["complete"], false);
    assert_eq!(j["totals"]["unreadable"], 0);
    assert_eq!(j["issues"]["total"], 1);
    assert_eq!(j["issues"]["by_class"]["permission_denied"], 1);
    assert!(!j["targets_not_present"].as_array().unwrap().is_empty());

    let mut empty = Env::with(MemFs::new());
    assert_eq!(empty.run(&["scan", "--json"]), 1);
    assert!(empty.out.is_empty());
    assert!(empty.err.contains("nothing to scan"));
}

#[test]
fn capped_issues_preserve_error_priority_and_exact_totals() {
    for command in REPORTS {
        let fs = MemFs::new();
        for i in 0..205 {
            let p = format!("/tree/d{i:03}");
            fs.mkdir_all(&p).fail_open(&p, libc::EACCES);
        }
        fs.symlink("/a", "/tree")
            .mkdir_all("/z")
            .fail_lstat("/z", libc::EPERM);
        let mut e = Env::with(fs);
        assert_eq!(e.run(&[command, "/a", "/tree", "/z", "--json"]), 0);
        assert_eq!(e.err, INCOMPLETE);
        let j = e.json();
        assert_eq!(j["scan"]["complete"], false);
        let issues = &j["issues"];
        assert_eq!(issues["total"], 207);
        assert_eq!(
            issues["by_class"],
            serde_json::json!({
                "permission_denied":205, "operation_not_permitted":1, "warning":1
            })
        );
        assert_eq!(issues["truncated"], true);
        let items = issues["items"].as_array().unwrap();
        assert_eq!(items.len(), 200);
        assert_eq!(items[0]["path"], "/tree/d000");
        assert_eq!(items[199]["path"], "/tree/d199");
    }
}

#[test]
fn report_interruption_by_phase() {
    for command in REPORTS {
        let mut e = Env::new();
        if command != "files" {
            let cancel = CancelToken::new();
            cancel.cancel();
            assert_eq!(e.run_with(cancel, &[command, "--json"]), 130);
            assert!(e.out.is_empty());
            assert!(
                e.err.contains("interrupted during target discovery"),
                "{}",
                e.err
            );
        }
        let mut gate = e.fs.gate("/home/u/proj");
        let cancel = CancelToken::new();
        let token = cancel.clone();
        let entered = gate.entered.clone();
        let canceller = std::thread::spawn(move || {
            entered.recv_timeout(Duration::from_secs(5)).unwrap();
            token.cancel();
        });
        assert_eq!(e.run_with(cancel, &[command, "~/proj", "--json"]), 130);
        canceller.join().unwrap();
        gate.release();
        assert!(e.err.contains("interrupted"));
        if matches!(command, "scan" | "files") {
            let j = e.json();
            assert_eq!(j["scan"]["interrupted"], true);
            assert_eq!(j["scan"]["complete"], false);
            assert!(e.err.contains("partial"));
        } else {
            assert!(e.out.is_empty());
            assert!(!e.err.contains("scan incomplete"));
            e.cancel_after_scan = true;
            assert_eq!(e.run(&[command, "~/proj", "--json"]), 130);
            assert!(e.out.is_empty());
            assert!(!e.err.contains("scan incomplete"));
            assert!(
                e.err.contains(if command == "plan" {
                    "interrupted during planning"
                } else {
                    "interrupted during classification"
                }),
                "{}",
                e.err
            );
        }
    }
}

#[test]
fn scan_paths_json_is_pure() {
    let mut e = Env::new();
    let code = e.run(&[
        "scan",
        "/home/u/proj",
        "/home/u/Library/Messages",
        "--json",
        "--depth",
        "2",
    ]);
    assert_eq!(code, 0, "{}", e.err);
    let doc = e.json();
    assert_eq!(
        (doc["schema_version"].as_u64(), doc["kind"].as_str()),
        (Some(1), Some("scan"))
    );
    assert_eq!(doc["scan"]["complete"], false);
    assert!(
        e.err.contains("scan incomplete"),
        "incomplete scans must be announced on stderr: {:?}",
        e.err
    );
    assert!(
        !e.out.contains("scan incomplete"),
        "diagnostics leaked into stdout"
    );
}

#[test]
fn scan_text_sizes_and_unicode() {
    let mut e = Env::new();
    assert_eq!(e.run(&["scan", "~/proj", "--depth", "2"]), 0, "{}", e.err);
    for want in [
        "~/proj",
        "big.bin",
        "3.0 MB",
        "ünï cödé",
        "space name.txt",
        "ALLOCATED",
        "complete",
    ] {
        assert!(e.out.contains(want), "output lacks {want:?}:\n{}", e.out);
    }
}

/// `sweep explore` needs a terminal; without one it fails before scanning,
/// explains what to use instead and writes nothing to stdout.
#[test]
fn explore_without_a_terminal_fails_cleanly() {
    let mut e = Env::new();
    for args in [
        &["explore"][..],
        &["explore", "~/proj"],
        &["explore", "--no-theme", "~/proj"],
        &["explore", "~/proj", "--no-theme"],
        &["explore", "--workers", "2"],
    ] {
        assert_eq!(e.run(args), 1, "{args:?}");
        assert!(e.out.is_empty(), "{args:?}: stdout {:?}", e.out);
        assert!(e.err.contains(cli::EXPLORE_NEEDS_TERMINAL), "{}", e.err);
        assert!(!e.err.contains('\x1b'));
    }
    assert!(e.fs.opened().is_empty(), "nothing was scanned");
}

#[test]
fn explore_validates_options_first() {
    let mut e = Env::new();
    assert_eq!(e.run(&["explore", "--follow-symlinks"]), 2);
    assert!(e.err.contains("never followed"), "{}", e.err);
    assert_eq!(e.run(&["explore", "--workers", "-1"]), 2);
    assert_eq!(e.run(&["explore", "--no-theme", "--workers", "-1"]), 2);
    assert_eq!(e.run(&["explore", "--workers", "257"]), 2);
    assert!(e.err.contains("--workers must not exceed 256"), "{}", e.err);
    assert_eq!(e.run(&["explore", "--sort", "bogus"]), 2);
    assert_eq!(e.run(&["explore", "--min-size", "lots"]), 2);
    assert_eq!(e.run(&["explore", "--exclude", "["]), 2);
    assert!(e.out.is_empty());
}

/// Without a terminal, bare `sweep` prints the report (and any report
/// option is honoured), never escape sequences.
#[test]
fn bare_sweep_without_a_terminal_prints_the_report() {
    let mut e = Env::new();
    // Only the start time and elapsed time vary between scans of this fixture.
    let mut report = |flags: &[&str]| {
        assert_eq!(e.run(flags), 0, "{}", e.err);
        assert!(e.out.contains("macOS caches"), "{}", e.out);
        assert!(!e.out.contains('\x1b') && !e.err.contains('\x1b'));
        let (count, rest) = e.out.split_once(" entries in ").unwrap();
        let (_, status_and_body) = rest.split_once(" (").unwrap();
        let text = (count.to_owned(), status_and_body.to_owned(), e.err.clone());

        assert_eq!(e.run(&[flags, &["--json"]].concat()), 0, "{}", e.err);
        assert!(!e.out.contains('\x1b') && !e.err.contains('\x1b'));
        let mut json = e.json();
        assert_eq!(json["kind"], "scan");
        let scan = json["scan"].as_object_mut().unwrap();
        scan.remove("started_at");
        scan.remove("duration_ms");
        (text, json, e.err.clone())
    };
    assert_eq!(report(&[]), report(&["--no-theme"]));
}

#[test]
fn no_theme_is_only_available_at_the_root_and_in_explore() {
    let mut e = Env::new();
    for (args, example) in [
        (&["--help"][..], "sweep --no-theme"),
        (
            &["explore", "--help"],
            "sweep explore --no-theme ~/Developer",
        ),
    ] {
        assert_eq!(e.run(args), 0);
        assert!(e.err.is_empty());
        assert!(
            e.out
                .contains("Use your terminal’s colors instead of Sweep’s theme.")
        );
        assert!(e.out.contains(example));
    }
    for cmd in [
        "scan",
        "files",
        "artifacts",
        "plan",
        "targets",
        "disk",
        "version",
    ] {
        assert_eq!(e.run(&[cmd, "--help"]), 0);
        assert!(!e.out.contains("--no-theme"), "{cmd}");
        assert_eq!(e.run(&[cmd, "--no-theme"]), 2, "{cmd}");
    }
}

#[test]
fn default_targets() {
    let mut e = Env::new();
    for args in [&[][..], &["scan"][..]] {
        assert_eq!(e.run(args), 0, "{}", e.err);
        for want in [
            "macOS caches",
            "User caches",
            "XDG/Unix cache",
            "Messages",
            "[unreadable]",
            "not present",
            "overlapping locations counted once",
            "inside another requested location",
        ] {
            assert!(
                e.out.contains(want),
                "args {args:?}: output lacks {want:?}:\n{}",
                e.out
            );
        }
    }
    // Homebrew cache lives inside the user cache: not double counted.
    assert_eq!(e.run(&["--json"]), 0);
    let doc = e.json();
    assert_eq!(
        doc["totals"]["allocated_bytes"],
        4096 * 3,
        "Caches/c, Homebrew/h, .cache/x (Messages unreadable)"
    );
    assert!(doc["targets_not_present"].as_array().unwrap().len() >= 20);
    assert_eq!(doc["presentation"]["depth"], 0);
}

/// Missing default targets are reported as not present, never as roots,
/// issues or incompleteness (existence is decided by root resolution).
#[test]
fn missing_default_targets_are_not_present_not_incomplete() {
    let fs = MemFs::new();
    fs.file("/home/u/.cache/x", 10, 4096);
    let mut e = Env::with(fs);
    assert_eq!(e.run(&["--json"]), 0, "{}", e.err);
    let doc = e.json();
    let roots = doc["roots"].as_array().unwrap();
    assert!(roots.iter().all(|r| r["status"] != "missing"), "{roots:?}");
    assert_eq!(doc["scan"]["complete"], true);
    assert_eq!(doc["issues"]["total"], 0);
    let np = doc["targets_not_present"].as_array().unwrap();
    assert!(!np.is_empty());
    assert!(!e.err.contains("incomplete"), "{}", e.err);
}

/// Regression (review 1R.a): target discovery ran on the main thread, so a
/// configuration read that blocks (a FIFO, a hung network home) ignored the
/// first Ctrl+C. Discovery is now a cancellable pool task.
#[test]
fn cancellation_during_target_discovery_is_prompt() {
    for platform in [Platform::Darwin, Platform::Linux] {
        discovery_cancellation(platform);
    }
}

fn discovery_cancellation(platform: Platform) {
    let (entered_tx, entered_rx) = crossbeam_channel::bounded::<()>(16);
    let (release_tx, release_rx) = crossbeam_channel::bounded::<()>(0);
    let mut e = Env::new();
    e.platform = platform;
    e.read_file = Some(Arc::new(move |_: &Path, _| {
        let _ = entered_tx.try_send(());
        let _ = release_rx.recv_timeout(Duration::from_secs(10)); // held past CLI return
        Err(sweep::targets::ConfigError::Cancelled)
    }));
    let cancel = CancelToken::new();
    let c2 = cancel.clone();
    let canceller = std::thread::spawn(move || {
        entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        c2.cancel();
    });
    let t = std::time::Instant::now();
    assert_eq!(e.run_with(cancel, &["--json", "--probe"]), 130);
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    assert!(e.out.is_empty(), "no report without a scan: {}", e.out);
    assert!(
        e.err.contains("interrupted during target discovery"),
        "{}",
        e.err
    );
    canceller.join().unwrap();
    drop(release_tx);
}

/// `sweep targets` checks presence by root resolution on the pool: a
/// blocked check does not prevent cancellation.
#[test]
fn cancellation_during_target_presence_checks() {
    for platform in [Platform::Darwin, Platform::Linux] {
        presence_cancellation(platform);
    }
}

fn presence_cancellation(platform: Platform) {
    let fs = fixture();
    let mut gate = fs.gate_resolve("/home/u/.cache");
    let mut e = Env::with(fs);
    e.platform = platform;
    let cancel = CancelToken::new();
    let c2 = cancel.clone();
    let entered = gate.entered.clone();
    let canceller = std::thread::spawn(move || {
        entered.recv().unwrap();
        c2.cancel();
    });
    assert_eq!(e.run_with(cancel, &["targets", "--json"]), 130);
    assert!(e.out.is_empty());
    canceller.join().unwrap();
    gate.release();
}

#[test]
fn no_default_targets_exist() {
    let mut e = Env::with(MemFs::new());
    assert_eq!(e.run(&[]), 1);
    assert!(e.err.contains("nothing to scan"), "{}", e.err);
}

#[test]
fn worker_help_and_effective_settings() {
    let mut e = Env::new();
    for command in ["", "scan", "files", "artifacts", "plan", "explore"] {
        let mut args = vec!["--help"];
        if !command.is_empty() {
            args.insert(0, command);
        }
        assert_eq!(e.run(&args), 0);
        assert!(e.err.is_empty());
        assert!(
            e.out.contains("0 = automatic") && e.out.contains("1–8"),
            "{args:?}"
        );
        if command == "files" {
            assert!(e.out.contains("has no effect"));
            assert!(!e.out.contains("runs those tools"));
        }
    }
    let auto = sweep::scanner::default_workers();
    assert!((1..=8).contains(&auto));
    for cmd in REPORTS {
        for (value, expected) in [
            (None, auto),
            (Some("0"), auto),
            (Some("11"), 11),
            (Some("256"), 256),
        ] {
            let mut args = vec![cmd, "~/proj", "--json"];
            if let Some(n) = value {
                args.extend(["--workers", n]);
            }
            assert_eq!(e.run(&args), 0);
            assert!(e.err.is_empty());
            assert_eq!(e.json()["scan"]["workers"], expected);
        }
    }
}

#[test]
fn usage_errors() {
    let mut e = Env::new();
    for args in [
        &["scan", "--sort", "weird"][..],
        &["scan", "--min-size", "lots"],
        &["scan", "--nope"],
        &["files", "--min-size", "x"],
        &["bogus"],
        &["scan", "--top", "-1"],
        &["scan", "--workers", "-1"],
        &["scan", "--workers", "257"],
        &["files", "--workers", "100000"],
        &["plan", "--workers", "9223372036854775807"],
        &["scan", "--exclude", "["],
        &["version", "extra"],
        &["targets", "--bogus"],
        &["scan", "--follow-symlinks", "/home/u/proj"],
        &["scan", "--metadata-backend", "x", "/home/u/proj"],
        &["/home/u/proj"],
    ] {
        assert_eq!(e.run(args), 2, "{args:?}: stderr {:?}", e.err);
        assert!(e.out.is_empty(), "{args:?} wrote to stdout: {:?}", e.out);
    }
    // Help goes to stdout with status 0.
    assert_eq!(e.run(&["--help"]), 0);
    assert!(e.out.contains("Reports are read-only"));
    assert!(e.out.contains("explicitly confirmed"));
}

#[test]
fn missing_explicit_path() {
    let mut e = Env::new();
    assert_eq!(e.run(&["scan", "/home/u/proj", "/nope"]), 1);
    assert!(e.err.contains("/nope"), "{}", e.err);
    assert!(
        e.out.contains("[missing]"),
        "report should still be printed"
    );
}

#[test]
fn interrupted_scan_prints_partial_report() {
    let mut e = Env::new();
    let c = CancelToken::new();
    c.cancel();
    assert_eq!(
        e.run_with(c, &["scan", "/home/u/proj"]),
        cli::EXIT_INTERRUPTED
    );
    assert!(
        e.out.contains("INTERRUPTED") && e.out.contains("[not scanned]"),
        "partial report missing:\n{}",
        e.out
    );
    assert!(e.err.contains("interrupted"), "{}", e.err);
}

#[test]
fn files_command() {
    let mut e = Env::new();
    assert_eq!(
        e.run(&["files", "/home/u", "--min-size", "1MB"]),
        0,
        "{}",
        e.err
    );
    assert!(
        e.out.contains("~/proj/big.bin") && !e.out.contains("a.go"),
        "{}",
        e.out
    );
    assert_eq!(e.run(&["files", "--json"]), 0); // defaults to $HOME, 100MB
    let doc = e.json();
    assert_eq!(doc["kind"], "files");
    assert_eq!(doc["matched"]["count"], 0);
    assert!(doc["files"].is_array(), "files must be [] not null");
}

#[test]
fn files_ranks_only_measured_zeroes_before_top() {
    let fs = MemFs::new();
    fs.file("/r/a-denied", 4, 4096)
        .file("/r/z-empty", 0, 0)
        .fail_lstat("/r/a-denied", libc::EACCES);
    let mut e = Env::with(fs);
    for top in ["1", "0"] {
        let mut args = vec!["files", "/r", "--min-size", "0", "--top", top];
        assert_eq!(e.run(&args), 0);
        let text = e.out.clone();
        args.push("--json");
        assert_eq!(e.run(&args), 0);
        assert_eq!(e.err, INCOMPLETE);
        let doc = e.json();
        assert_eq!(doc["scan"]["complete"], false);
        assert_eq!(
            doc["issues"]["by_class"],
            serde_json::json!({"permission_denied": 1})
        );
        assert_eq!(
            doc["matched"],
            serde_json::json!({"count": 1, "allocated_bytes": 0}),
            "{text}"
        );
        let files = doc["files"].as_array().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0]["path"], "/r/z-empty");
        assert_eq!(files[0]["logical_bytes"], 0);
        assert_eq!(files[0]["allocated_bytes"], 0);
        assert!(files[0].get("duplicate_link").is_none());

        // Diagnostics may still mention the denied path.
        let table = text.split("\n\nIncomplete scan").next().unwrap();
        assert!(table.starts_with("1 measured file of at least 0 B allocated (0 B total)"));
        assert!(
            table.contains("INCOMPLETE") && !table.contains("raise --top"),
            "{text}"
        );
        assert!(!table.contains("/r/a-denied"), "{text}");
        let row = table.lines().find(|l| l.ends_with("/r/z-empty")).unwrap();
        assert_eq!(
            row.split_whitespace().take(4).collect::<Vec<_>>(),
            ["0", "B", "0", "B"]
        );
    }
}

#[test]
fn files_logical_sort_still_filters_on_allocated_bytes() {
    let fs = MemFs::new();
    fs.file("/r/sparse", 4096, 0);
    let mut e = Env::with(fs);
    for min in ["0", "1"] {
        assert_eq!(
            e.run(&[
                "files",
                "/r",
                "--sort",
                "logical",
                "--min-size",
                min,
                "--json"
            ]),
            0
        );
        assert!(e.err.is_empty());
        let doc = e.json();
        assert_eq!(doc["scan"]["complete"], true);
        assert_eq!(doc["matched"]["allocated_bytes"], 0);
        if min == "0" {
            assert_eq!(doc["files"][0]["logical_bytes"], 4096);
            assert_eq!(doc["files"][0]["allocated_bytes"], 0);
        } else {
            assert_eq!(doc["files"], serde_json::json!([]));
        }
    }
}

#[test]
fn files_with_no_measured_matches_preserves_scan_evidence() {
    let fs = MemFs::new();
    fs.file("/r/a-denied", 4, 4096)
        .fail_lstat("/r/a-denied", libc::EACCES);
    let mut e = Env::with(fs);
    assert_eq!(e.run(&["files", "/r", "--min-size", "0", "--json"]), 0);
    assert_eq!(e.err, INCOMPLETE);
    let doc = e.json();
    assert_eq!(doc["files"], serde_json::json!([]));
    assert_eq!(
        doc["matched"],
        serde_json::json!({"count": 0, "allocated_bytes": 0})
    );
    assert_eq!(doc["scan"]["complete"], false);
    assert_eq!(doc["issues"]["total"], 1);
    assert_eq!(doc["issues"]["by_class"]["permission_denied"], 1);
    assert_eq!(e.run(&["files", "/r", "--min-size", "0"]), 0);
    assert!(
        e.out.contains("0 measured files") && e.out.contains("INCOMPLETE"),
        "{}",
        e.out
    );
    assert!(!e.out.contains("PATH"));

    assert_eq!(e.run(&["scan", "/r", "--json"]), 0);
    assert_eq!(e.err, INCOMPLETE);
    let scan = e.json();
    let child = &scan["roots"][0]["entry"]["children"][0];
    assert_eq!(child["path"], "/r/a-denied");
    assert_eq!(child["state"], "unreadable");
    assert_eq!(child["complete"], false);
    assert_eq!(scan["totals"]["unreadable"], 1);
    assert_eq!(scan["totals"]["lower_bound"], true);
}

#[test]
fn targets_command() {
    let mut e = Env::new();
    assert_eq!(e.run(&["targets"]), 0);
    for want in [
        "macos.caches.user",
        "present",
        "missing",
        "Application data",
        "~/Library/Caches",
    ] {
        assert!(e.out.contains(want), "lacks {want:?}");
    }
    assert_eq!(e.run(&["targets", "--json"]), 0);
    let doc = e.json();
    assert_eq!(doc["kind"], "targets");
    let ts = doc["targets"].as_array().unwrap();
    assert!(ts.len() >= 30);
    let status: HashMap<&str, &str> = ts
        .iter()
        .map(|t| (t["id"].as_str().unwrap(), t["status"].as_str().unwrap()))
        .collect();
    assert_eq!(status["macos.caches.user"], "present");
    assert_eq!(status["jvm.maven"], "missing");
    assert_eq!(status["personal.messages"], "present");
    assert!(
        ts.iter().all(|t| t["source"] != "tool"),
        "no probing without --probe"
    );
}

#[test]
fn disk_command() {
    let mut e = Env::new();
    assert_eq!(e.run(&["disk"]), 0);
    assert!(
        e.out.contains("MOUNTED ON") && e.out.contains("purgeable") && e.out.contains("FREE NOW"),
        "{}",
        e.out
    );
    assert_eq!(e.run(&["disk", "--json"]), 0);
    let doc = e.json();
    assert_eq!(doc["kind"], "disk");
    assert_eq!(doc["volumes"].as_array().unwrap().len(), 1);
    assert_eq!(doc["volumes"][0]["used_percent"], 40);
    assert_eq!(e.run(&["disk", "/elsewhere"]), 1);
}

fn mounted(at: &str, device: &str, fs_type: &str, local: bool) -> Volume {
    Volume {
        mount_point: at.into(),
        device: device.into(),
        fs_type: fs_type.into(),
        total: 1000,
        used: 300,
        available: 500,
        important: None,
        read_only: false,
        local,
    }
}

fn linux_mounts() -> Vec<Volume> {
    vec![
        mounted("/", "/dev/sda1", "ext4", true),
        mounted("/media/u/usb", "/dev/sdc1", "vfat", true),
        mounted("/mnt", "/dev/sdg1", "xfs", true),
        mounted("/mnt/bind", "/dev/sdb1", "ext4", true),
        mounted("/mnt/data", "/dev/sdb1", "ext4", true),
        mounted("/mnt/home", "/dev/sda1", "ext4", true),
        mounted("/mnt/net", "server:/export", "nfs4", false),
        mounted("/mntx", "/dev/sdf1", "ext4", true),
        mounted("/run/media/other/disk", "/dev/sde1", "ext4", true),
        mounted("/run/media/u/disk", "/dev/sdd1", "exfat", true),
        mounted("/srv", "/dev/sdh1", "ext4", true),
    ]
}

/// Without paths, Linux lists the home filesystem plus local mounts at or
/// below /media, /mnt and /run/media/$USER, each device once.
#[test]
fn linux_disk_lists_home_and_removable_mounts_once_per_device() {
    let points = |e: &Env| -> Vec<String> {
        e.json()["volumes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["mount_point"].as_str().unwrap().to_owned())
            .collect()
    };
    let mut e = Env::new();
    e.platform = Platform::Linux;
    e.volumes = linux_mounts();
    e.vars.insert("USER".into(), "u".into());
    assert_eq!(e.run(&["disk", "--json"]), 0, "{}", e.err);
    assert_eq!(
        points(&e),
        [
            "/",
            "/media/u/usb",
            "/mnt",
            "/mnt/bind",
            "/run/media/u/disk"
        ]
    );
    let notes = e.json()["notes"].clone();
    assert_eq!(notes.as_array().unwrap().len(), 3, "{notes}");
    assert!(notes[1].as_str().unwrap().contains("quotas"), "{notes}");

    for user in [None, Some(""), Some("../u"), Some("u/disk"), Some("..")] {
        match user {
            Some(u) => e.vars.insert("USER".into(), u.into()),
            None => e.vars.remove("USER"),
        };
        assert_eq!(e.run(&["disk", "--json"]), 0, "{}", e.err);
        assert_eq!(
            points(&e),
            ["/", "/media/u/usb", "/mnt", "/mnt/bind"],
            "{user:?}"
        );
    }

    assert_eq!(e.run(&["disk"]), 0, "{}", e.err);
    assert!(
        e.out.contains("Space reserved for the superuser"),
        "{}",
        e.out
    );
    assert!(!e.out.contains("macOS") && !e.out.contains("purgeable"));
    assert!(!e.out.contains("share space"), "{}", e.out);

    // Named paths are listed per mount point; mounts of one device are
    // flagged rather than merged.
    assert_eq!(e.run(&["disk", "/mnt/data/x", "/mnt/bind", "/home/u"]), 0);
    let lines: Vec<&str> = e.out.lines().collect();
    assert!(lines[1].ends_with(" /mnt/data"), "{}", e.out);
    assert!(lines[2].ends_with(" /mnt/bind"), "{}", e.out);
    assert!(lines[3].ends_with(" /"), "{}", e.out);
    assert!(
        e.out
            .contains("Mounts of the same device share space. Do not add their figures."),
        "{}",
        e.out
    );

    // macOS lists only /Volumes beside the home volume.
    let mut mac = Env::new();
    mac.volumes = linux_mounts();
    mac.volumes
        .push(mounted("/Volumes/Ext", "/dev/disk4s1", "apfs", true));
    mac.vars.insert("USER".into(), "u".into());
    assert_eq!(mac.run(&["disk", "--json"]), 0, "{}", mac.err);
    assert_eq!(points(&mac), ["/", "/Volumes/Ext"]);
}

/// A mount table that cannot be read reliably fails `disk` with that
/// reason, not with an errno a filesystem could return for something else.
#[test]
fn linux_disk_names_an_unreadable_mount_table() {
    let mut e = Env::new();
    e.platform = Platform::Linux;
    e.volume_error = Some(FsError::mount_table());
    for args in [&["disk"][..], &["disk", "--json"], &["disk", "/home/u"]] {
        assert_eq!(e.run(args), 1, "{args:?}");
        assert!(e.out.is_empty(), "{args:?}: {}", e.out);
        assert_eq!(
            e.err, "sweep: /home/u: the mount table could not be read reliably\n",
            "{args:?}"
        );
    }
}

/// Without paths, a listing failure must not pass for a complete report on
/// either system, even when the home volume is readable. The error names
/// what was being listed.
#[test]
fn disk_distinguishes_failed_and_empty_mount_listings() {
    for (platform, source, failures) in [
        (
            Platform::Linux,
            "/proc/self/mountinfo",
            // Past the 8 MiB bound the table is rejected with an errno.
            vec![
                FsError::mount_table(),
                FsError::os(SysOp::Readdir, libc::EFBIG),
            ],
        ),
        (
            Platform::Darwin,
            "mounted volumes",
            // getfsstat's table changed between its two calls.
            vec![FsError::os(SysOp::Lstat, libc::EAGAIN)],
        ),
    ] {
        let mut e = Env::new();
        e.platform = platform;
        e.listing_error = Some(failures[0]);
        // An explicit path doesn't need an enumeration.
        assert_eq!(e.run(&["disk", "--json", "/home/u"]), 0, "{}", e.err);
        assert_eq!(e.listings.get(), 0);
        let home = e.json()["volumes"].clone();
        assert_eq!(home.as_array().unwrap().len(), 1);
        for failure in &failures {
            e.listing_error = Some(*failure);
            for args in [&["disk"][..], &["disk", "--json"]] {
                e.listings.set(0);
                assert_eq!(e.run(args), 1, "{platform:?} {args:?}");
                assert_eq!(e.listings.get(), 1);
                assert!(e.out.is_empty(), "{platform:?} {args:?}: {}", e.out);
                assert_eq!(
                    e.err,
                    format!("sweep: {source}: {}\n", failure.reason()),
                    "{platform:?} {args:?}"
                );
            }
        }

        // A successful listing with nothing to add still reports home.
        e.listing_error = None;
        assert_eq!(e.run(&["disk"]), 0, "{}", e.err);
        assert!(e.out.contains("FREE NOW"));
        assert_eq!(e.run(&["disk", "--json"]), 0, "{}", e.err);
        assert_eq!(e.json()["volumes"], home);
    }
    assert_eq!(
        FsError::mount_table().reason(),
        "the mount table could not be read reliably"
    );
}

#[test]
fn disk_estimates_only_add_information_to_text_once_per_mount() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    for (value, shown) in [
        (None, false),
        (Some(0), false),
        (Some(599), false),
        (Some(600), false),
        (Some(1001), false),
        (Some(850), true),
    ] {
        let mut e = Env::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        e.important_capacity = Some(Arc::new(move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
            value
        }));
        assert_eq!(e.run(&["disk", "/home/u", "/home/u/proj"]), 0);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(e.out.matches("600 B").count(), 1);
        assert_eq!(
            e.out.contains("Estimated for important writes 850 B"),
            shown
        );
        assert_eq!(e.out.contains("Do not add the two"), shown);
        assert_eq!(e.out.contains("Estimated"), shown);
        assert!(e.out.contains("macOS") && e.out.contains("caches"));
        assert_eq!(e.run(&["disk", "--json"]), 0);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let mut baseline = Env::new();
        assert_eq!(baseline.run(&["disk", "--json"]), 0);
        assert_eq!(baseline.out, e.out);
    }
}

#[test]
fn disk_returns_the_basic_reading_while_the_estimate_is_blocked() {
    let (release, gate) = crossbeam_channel::bounded::<()>(0);
    let (send, entered) = crossbeam_channel::bounded(1);
    let mut e = Env::new();
    e.important_capacity = Some(Arc::new(move |_| {
        send.send(()).unwrap();
        let _ = gate.recv_timeout(Duration::from_secs(10));
        Some(900)
    }));
    assert_eq!(e.run(&["disk"]), 0);
    entered.try_recv().unwrap();
    assert!(e.out.contains("600 B") && !e.out.contains("900 B"));
    drop(release);
}

#[test]
fn version() {
    let mut e = Env::new();
    assert_eq!(e.run(&["version"]), 0);
    assert!(
        e.out.starts_with("sweep 1.2.3 (commit abcdef123456)"),
        "{}",
        e.out
    );
}

#[test]
fn exclude_and_cross_flags() {
    let fs = fixture();
    fs.mkdir_all("/home/u/proj/mnt")
        .mount("/home/u/proj/mnt", 9)
        .file("/home/u/proj/mnt/x", 1, 4096);
    let mut e = Env::with(fs);
    assert_eq!(
        e.run(&[
            "scan",
            "/home/u/proj",
            "--json",
            "--exclude",
            "src",
            "--depth",
            "3"
        ]),
        0,
        "{}",
        e.err
    );
    let doc = e.json();
    assert_eq!(doc["totals"]["files"], 2, "big.bin + space name.txt");
    assert_eq!(doc["scan"]["exclude"].as_array().unwrap().len(), 1);
    assert_eq!(
        e.run(&[
            "scan",
            "/home/u/proj",
            "--json",
            "--cross-devices",
            "--exclude",
            "src"
        ]),
        0
    );
    assert_eq!(e.json()["totals"]["files"], 3);
}

#[test]
fn json_never_follows_symlinks() {
    let mut e = Env::new();
    assert_eq!(e.run(&["scan", "/home/u/proj", "--json"]), 0);
    assert_eq!(e.json()["scan"]["follow_symlinks"], false);
}

/// Linux refuses the flags it does not offer as a usage error decided
/// before any dependency is used.
#[test]
fn linux_refuses_routes_before_any_dependency() {
    let refused: &[&[&str]] = &[
        &["explore", "/home/u/proj", "--cross-devices"],
        &["explore", "--metadata-backend", "bulk"],
        &["artifacts", "/home/u/proj", "--cross-devices"],
        &["plan", "/home/u/proj", "--metadata-backend", "bulk"],
        &["--metadata-backend", "bulk"],
        &["scan", "/home/u/proj", "--metadata-backend", "bulk"],
        &["scan", "/home/u/proj", "--cross-devices"],
        &["--cross-devices", "--probe"],
    ];
    for args in refused {
        let mut e = Env::new();
        e.platform = Platform::Linux;
        e.read_file = Some(Arc::new(|p, _| panic!("configuration read: {p:?}")));
        assert_eq!(e.run(args), 2, "{args:?}");
        assert!(e.out.is_empty(), "{args:?}: {}", e.out);
        assert!(e.err.starts_with("sweep: "), "{args:?}: {}", e.err);
        assert!(
            e.err.ends_with("Run 'sweep --help' for usage.\n"),
            "{}",
            e.err
        );
        assert!(!e.err.contains("macOS"), "{}", e.err);
        assert_eq!(e.providers.load(std::sync::atomic::Ordering::SeqCst), 0);
    }
    // The explorer is offered; without a terminal it fails before a
    // provider or discovery, as on macOS.
    for platform in [Platform::Linux, Platform::Darwin] {
        let mut e = Env::new();
        e.platform = platform;
        e.read_file = Some(Arc::new(|p, _| panic!("configuration read: {p:?}")));
        assert_eq!(e.run(&["explore", "/home/u/proj"]), 1, "{platform:?}");
        assert!(e.out.is_empty());
        assert!(e.err.contains("terminal"), "{}", e.err);
        assert_eq!(e.providers.load(std::sync::atomic::Ordering::SeqCst), 0);
    }
}

/// Default targets on Linux: the Linux table, XDG overrides and the
/// configuration files of the Linux layout, read through the injected reader.
#[test]
fn linux_discovers_and_scans_default_targets() {
    let fs = MemFs::new();
    fs.file("/home/u/.cache/app/blob", 10, 4096)
        .file("/home/u/xdg/cache/pip/http/p", 20, 4096)
        .file("/home/u/.config/app.conf", 30, 4096)
        .file("/home/u/cfg/go/pkg/mod/m", 40, 4096)
        .file("/tmp/t", 50, 4096)
        .file("/home/u/Library/Caches/c", 60, 4096);
    let reads = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut e = Env::with(fs);
    e.platform = Platform::Linux;
    e.vars = HashMap::from([("XDG_CACHE_HOME".into(), "/home/u/xdg/cache".into())]);
    let log = reads.clone();
    e.read_file = Some(Arc::new(move |p: &Path, _: &dyn Fn() -> bool| {
        log.lock().unwrap().push(p.to_owned());
        Ok(if p == Path::new("/home/u/.config/go/env") {
            sweep::targets::ConfigRead::present("GOPATH=/home/u/cfg/go\n".into())
        } else {
            sweep::targets::ConfigRead::absent()
        })
    }));
    assert_eq!(e.run(&["targets", "--json"]), 0, "{}", e.err);
    let v = e.json();
    let targets = v["targets"].as_array().unwrap();
    assert_eq!(targets.len(), 26);
    let by_id = |id: &str| targets.iter().find(|t| t["id"] == id).unwrap().clone();
    assert_eq!(by_id("go.gopath")["source"], "config");
    assert_eq!(by_id("go.gopath")["path"], "/home/u/cfg/go");
    assert_eq!(by_id("pkg.pip")["path"], "/home/u/xdg/cache/pip");
    assert_eq!(by_id("pkg.pip")["source"], "env");
    assert_eq!(by_id("pkg.pip")["status"], "present");
    assert_eq!(by_id("tmp.tmp")["status"], "present");
    assert!(
        targets
            .iter()
            .all(|t| !t["id"].as_str().unwrap().starts_with("macos."))
    );
    let read: Vec<PathBuf> = reads.lock().unwrap().drain(..).collect();
    for p in [
        "/home/u/.config/go/env",
        "/home/u/.npmrc",
        "/home/u/.homebrew/brew.env",
        "/etc/homebrew/brew.env",
        "/home/u/.config/user-dirs.dirs",
    ] {
        assert!(read.contains(&PathBuf::from(p)), "{p} not read: {read:?}");
    }
    assert!(
        !read.iter().any(|p| p.starts_with("/home/u/Library")),
        "{read:?}"
    );

    assert_eq!(e.run(&["--json"]), 0, "{}", e.err);
    let v = e.json();
    assert_eq!(v["kind"], "scan");
    let roots: Vec<&str> = v["roots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["path"].as_str().unwrap())
        .collect();
    for want in [
        "/home/u/.config",
        "/home/u/xdg/cache",
        "/home/u/cfg/go",
        "/home/u/xdg/cache/pip",
        "/tmp",
    ] {
        assert!(roots.contains(&want), "{want} not scanned: {roots:?}");
    }
    assert!(!roots.iter().any(|r| r.contains("Library")), "{roots:?}");
    assert_eq!(e.run(&["scan"]), 0, "{}", e.err);
    assert!(e.out.contains("XDG/Unix configuration"), "{}", e.out);
    assert!(e.out.contains("System temp (/tmp)"), "{}", e.out);
}

#[test]
fn linux_scans_named_paths_like_darwin() {
    let run = |platform, args: &[&str]| {
        let mut e = Env::new();
        e.platform = platform;
        e.read_file = Some(Arc::new(|p, _| panic!("configuration read: {p:?}")));
        let code = e.run(args);
        // Wall-clock fields differ between runs.
        let stable = |s: &str| {
            s.lines()
                .filter(|l| {
                    !l.contains("\"started_at\"")
                        && !l.contains("\"duration_ms\"")
                        && !l.starts_with("Scanned ")
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        (code, stable(&e.out), stable(&e.err))
    };
    for args in [
        &["scan", "/home/u/proj", "--json"][..],
        &["scan", "/home/u/proj", "/home/u/.cache", "--depth", "2"],
        &["scan", "/home/u/Library", "--json"],
        &["scan", "/home/u/missing"],
        &["files", "--json"],
        &["files", "/home/u", "--min-size", "0", "--top", "2"],
        &[
            "files",
            "/home/u/proj",
            "--sort",
            "logical",
            "--json",
            "--probe",
        ],
        &["version"],
    ] {
        let darwin = run(Platform::Darwin, args);
        assert_eq!(run(Platform::Linux, args), darwin, "{args:?}");
    }
    let mut e = Env::new();
    e.platform = Platform::Linux;
    assert_eq!(e.run(&["scan", "/home/u/proj", "--top", "-1"]), 2);
    assert!(e.err.contains("--top must not be negative"), "{}", e.err);
    assert_eq!(
        e.run(&["scan", "/home/u/proj", "--follow-symlinks"]),
        2,
        "{}",
        e.err
    );
}

/// `dev_fixture` with Linux layouts: the XDG directories, editor data,
/// a folder `user-dirs.dirs` names, a folder with a macOS personal name,
/// and a crate with its own `target` in the Cargo registry.
fn linux_dev_fixture() -> MemFs {
    let fs = dev_fixture();
    fs.file("/home/u/.cache/JetBrains/Idea/log/idea.log", 3_000, 4096)
        .file("/home/u/.cache/fontconfig/f", 2_000, 4096)
        .file("/home/u/.config/Code/CachedData/c/x", 6_000, 8192)
        .file("/home/u/.local/share/app/db", 1_000, 4096)
        .file("/home/u/Docs/report.txt", 5_000, 8192)
        .file("/home/u/Documents/notes.txt", 5_000, 8192)
        .file(
            "/home/u/.cargo/registry/src/idx/dep-1.0/Cargo.toml",
            100,
            4096,
        )
        .file(
            "/home/u/.cargo/registry/src/idx/dep-1.0/target/CACHEDIR.TAG",
            10,
            4096,
        )
        .file(
            "/home/u/.cargo/registry/src/idx/dep-1.0/target/debug/d",
            90_000,
            90_112,
        );
    fs
}

fn linux_env(fs: MemFs) -> Env {
    let mut e = Env::with(fs);
    e.platform = Platform::Linux;
    e.read_file = Some(Arc::new(|p: &Path, _: &dyn Fn() -> bool| {
        Ok(if p == Path::new("/home/u/.config/user-dirs.dirs") {
            sweep::targets::ConfigRead::present("XDG_DOCUMENTS_DIR=\"$HOME/Docs\"\n".into())
        } else {
            sweep::targets::ConfigRead::absent()
        })
    }));
    e
}

/// Count exclusions independently from the CLI's reported count. Location
/// eligibility depends on what the OS registers, even for a narrow scan.
fn check_rule_count(j: &Value, platform: Platform) {
    use sweep::classify::{Place, rules};
    use sweep::targets::{context_ids, registry_ids};

    let mut available = registry_ids(platform);
    available.extend(context_ids(platform));
    available.push(rules::HOME);
    let mut expected = rules::all().len();
    for rule in rules::all() {
        let missing = match rule.place {
            Place::Target(id) | Place::Under { anchor: id, .. } => !available.contains(&id),
            _ => false,
        };
        if missing || rule.only.is_some_and(|os| os != platform) {
            expected -= 1;
        }
    }
    assert_eq!(j["schema_version"], 1);
    assert_eq!(
        j["classification"]["ruleset_version"],
        rules::RULESET_VERSION
    );
    assert_eq!(j["classification"]["rules"], expected, "{platform:?}");
}

#[test]
fn linux_artifacts_label_linux_layouts_and_reconcile() {
    let mut e = linux_env(linux_dev_fixture());
    let code = e.run(&["artifacts", "/home/u", "--json", "--top", "0"]);
    assert_eq!(code, 0, "{}", e.err);
    let j = e.json();
    assert_eq!(j["accounting"]["reconciles"], true);
    check_rule_count(&j, Platform::Linux);
    let mut sum = j["accounting"]["unclassified"]["allocated_bytes"]
        .as_u64()
        .unwrap();
    for g in j["accounting"]["groups"].as_array().unwrap() {
        sum += g["allocated_bytes"].as_u64().unwrap();
    }
    assert_eq!(sum, j["totals"]["allocated_bytes"].as_u64().unwrap());
    let rows = j["artifacts"].as_array().unwrap();
    let rule = |p: &str| {
        rows.iter()
            .find(|r| r["path"] == p)
            .map(|r| r["rule"].as_str().unwrap().to_owned())
    };
    assert_eq!(rule("/home/u/.cache").as_deref(), Some("linux.xdg-cache"));
    assert_eq!(
        rule("/home/u/.cache/JetBrains").as_deref(),
        Some("ide.jetbrains-cache-xdg")
    );
    assert_eq!(
        rule("/home/u/.config/Code/CachedData").as_deref(),
        Some("ide.vscode-cached-data-xdg")
    );
    assert_eq!(
        rule("/home/u/Docs").as_deref(),
        Some("personal.xdg-documents")
    );
    assert_eq!(rule("/home/u/Documents"), None);
    assert_eq!(
        rule("/home/u/work/app/target").as_deref(),
        Some("rust.target")
    );
    assert_eq!(
        rule("/home/u/.cargo/registry").as_deref(),
        Some("rust.registry")
    );
    // A crate's own build directory inside the registry is the registry's
    // contents, not a project artifact.
    assert_eq!(rule("/home/u/.cargo/registry/src/idx/dep-1.0/target"), None);
    assert!(
        rows.iter()
            .all(|r| !r["rule"].as_str().unwrap().starts_with("macos.")),
        "{rows:?}"
    );
    let linux = j["accounting"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["key"] == "linux")
        .unwrap_or_else(|| panic!("no linux group: {j}"));
    assert_eq!(linux["label"], "Linux system and application data");

    assert_eq!(
        e.run(&["artifacts", "/home/u", "--json", "--ecosystem", "linux"]),
        0
    );
    let only = e.json();
    for r in only["artifacts"].as_array().unwrap() {
        assert_eq!(r["ecosystem"], "linux", "{r}");
    }
    assert_eq!(e.run(&["artifacts", "/home/u", "--top", "0"]), 0);
    assert!(e.out.contains("XDG cache"), "{}", e.out);
    assert!(!e.out.contains("macOS"), "{}", e.out);
}

/// Planning does not depend on the platform: the same Cargo units, with
/// the same evidence, on macOS and Linux; a crate's `target` inside the
/// Cargo registry is no unit.
#[test]
fn linux_plan_matches_darwin_for_cargo_units() {
    let plan = |platform| {
        let mut e = linux_env(linux_dev_fixture());
        e.platform = platform;
        assert_eq!(
            e.run(&["plan", "/home/u/work", "--json", "--top", "0"]),
            0,
            "{}",
            e.err
        );
        let mut j = e.json();
        j["scan"]["started_at"] = Value::Null;
        j["scan"]["duration_ms"] = Value::Null;
        j
    };
    let linux = plan(Platform::Linux);
    assert_eq!(linux, plan(Platform::Darwin));
    assert_eq!(linux["read_only"], true);
    assert_eq!(linux["counts"]["potential"], 1);
    assert_eq!(linux["candidates"][0]["path"], "/home/u/work/app/target");

    let mut e = linux_env(linux_dev_fixture());
    assert_eq!(e.run(&["plan", "--json", "--top", "0"]), 0, "{}", e.err);
    let home = e.json();
    assert_eq!(home["counts"]["potential"], 1, "{home}");
    assert!(
        home["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| !c["path"].as_str().unwrap().contains("/registry/")),
        "{home}"
    );
}

#[test]
fn linux_help_names_no_macos_location() {
    let mut e = Env::new();
    e.platform = Platform::Linux;
    for args in [
        &["--help"][..],
        &["scan", "--help"],
        &["help", "scan"],
        &["artifacts", "--help"],
        &["plan", "--help"],
        &["explore", "--help"],
        &["disk", "--help"],
        &["targets", "--help"],
        &["files", "--help"],
    ] {
        assert_eq!(e.run(args), 0, "{args:?}");
        assert!(e.err.is_empty(), "{}", e.err);
        for word in [
            "macOS",
            "Library",
            "APFS",
            "Full Disk Access",
            "--cross-devices",
            "Developer",
        ] {
            assert!(!e.out.contains(word), "{args:?} mentions {word}: {}", e.out);
        }
    }
    assert_eq!(e.run(&["--bogus"]), 2);
    assert!(e.out.is_empty());
}

// ---------------------------------------------------------- stdout errors

const WRITE_ERROR: &str = "sweep: failed to write stdout: write rejected\n";
const FLUSH_ERROR: &str = "sweep: failed to flush stdout: flush rejected\n";

#[derive(Default)]
struct FaultyOutput {
    after_first_byte: Option<io::ErrorKind>,
    on_flush: Option<io::ErrorKind>,
    bytes: Vec<u8>,
    flushes: usize,
}

impl Write for FaultyOutput {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(kind) = self.after_first_byte {
            if !self.bytes.is_empty() {
                return Err(io::Error::new(kind, "write rejected"));
            }

            return self.bytes.write(&buf[..buf.len().min(1)]);
        }

        self.bytes.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flushes += 1;

        if let Some(kind) = self.on_flush {
            return Err(io::Error::new(kind, "flush rejected"));
        }

        Ok(())
    }
}

#[test]
fn stdout_errors_in_reports_help_and_version() {
    use io::ErrorKind::{BrokenPipe, Other};

    let mut env = Env::new();
    for args in [
        &["scan", "/home/u/proj"][..],
        &["scan", "--json", "/home/u/proj"],
        &["files", "--json", "--min-size", "0", "/home/u/proj"],
        &["artifacts", "--json", "/home/u/proj"],
        &["plan", "--json", "/home/u/proj"],
        &["targets", "--json"],
        &["disk", "--json", "/home/u"],
        &["--help"],
        &["version"],
    ] {
        for (write, flush, code, diagnostic) in [
            (None, Some(Other), 1, FLUSH_ERROR),
            (Some(Other), None, 1, WRITE_ERROR),
            (Some(Other), Some(Other), 1, WRITE_ERROR),
            (Some(Other), Some(BrokenPipe), 1, WRITE_ERROR),
            (Some(BrokenPipe), None, 0, ""),
            (None, Some(BrokenPipe), 0, ""),
        ] {
            let mut out = FaultyOutput {
                after_first_byte: write,
                on_flush: flush,
                ..Default::default()
            };
            let actual = env.run_to(CancelToken::new(), args, &mut out);
            assert_eq!(actual, code, "{args:?} {write:?} {flush:?}");
            assert_eq!(env.err, diagnostic, "{args:?}");
            assert_eq!(out.flushes, 1);

            if write.is_some() {
                assert_eq!(out.bytes.len(), 1);
            } else {
                assert!(out.bytes.len() > 1);
            }
        }
    }
}

#[test]
fn stdout_errors_follow_the_primary_diagnostic_and_preserve_status() {
    use io::ErrorKind::{BrokenPipe, Other};

    let mut env = Env::new();
    for (args, code) in [
        (&["scan", "/nope"][..], 1),
        (&["--bogus"], 2),
        (&["scan", "/home/u/proj"], 130),
        (&["files", "--json", "/home/u/proj"], 130),
    ] {
        let cancel = CancelToken::new();

        if code == 130 {
            cancel.cancel();
        }

        assert_eq!(env.run_with(cancel.clone(), args), code);
        let primary = env.err.clone();
        assert!(!primary.is_empty());

        if code == 130 {
            assert_eq!(primary, "sweep: interrupted: results are partial\n");
        }

        for (write, flush, extra) in [
            (None, Some(Other), FLUSH_ERROR),
            (None, Some(BrokenPipe), ""),
            (Some(Other), Some(Other), WRITE_ERROR),
            (Some(BrokenPipe), None, ""),
        ] {
            if code == 2 && write.is_some() {
                continue; // Usage has no stdout to write.
            }

            let mut out = FaultyOutput {
                after_first_byte: write,
                on_flush: flush,
                ..Default::default()
            };
            assert_eq!(env.run_to(cancel.clone(), args, &mut out), code);
            assert_eq!(env.err, format!("{primary}{extra}"), "{args:?}");
            assert_eq!(out.flushes, 1);
        }
    }
}

struct FlushEvents(Rc<RefCell<Vec<&'static str>>>);

impl Write for FlushEvents {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.borrow_mut().push("flush");
        Ok(())
    }
}

#[test]
fn shutdown_follows_the_status_and_precedes_the_flush() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let cancel = CancelToken::new();
    let mut env = Env::new();

    // Like the probe drain, shutdown cancels the token the scan used. A
    // finished scan must not turn into an interrupted one.
    let (seen, token) = (events.clone(), cancel.clone());
    env.on_shutdown = Some(Box::new(move || {
        seen.borrow_mut().push("shutdown");
        token.cancel();
    }));

    let mut out = FlushEvents(events.clone());
    assert_eq!(env.run_to(cancel, &["scan", "/home/u/proj"], &mut out), 0);
    assert!(env.err.is_empty(), "{}", env.err);
    assert_eq!(*events.borrow(), ["shutdown", "flush"]);
}

// ------------------------------------------------------------ real binary

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn bin() -> std::process::Command {
    std::process::Command::new(env!("CARGO_BIN_EXE_sweep"))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn tmp() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = std::fs::canonicalize(d.path()).unwrap();
    (d, p)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod redirected_stdout {
    use super::{Value, bin, io, tmp};
    use rustix::process::{Resource, Rlimit, setrlimit};
    use std::fs;
    use std::os::unix::process::CommandExt;
    use std::process::Command;

    const LIMIT: usize = 512;
    const CHILD: &str = "SWEEP_FILE_LIMIT_CASE";
    const CASES: &[&[&str]] = &[
        &["scan", "--json", "small"],
        &["files", "--json", "--min-size", "0", "small"],
        &["files", "--json", "--min-size", "0", "--top", "0", "large"],
        // Outgrows the JSON buffer too, so it fails while serializing.
        &["scan", "--json", "--top", "0", "large"],
    ];

    // Re-exec the test binary so the parent keeps its limits and signal
    // handlers. Replace this child with Sweep so its exit status is observed
    // directly. Only Sweep's stdout goes to the file, never libtest's.
    fn limited_child(args: &[&str]) -> ! {
        let file = fs::File::create_new("limited.json").unwrap();
        setrlimit(
            Resource::Fsize,
            Rlimit {
                current: Some(LIMIT as u64),
                maximum: Some(LIMIT as u64),
            },
        )
        .unwrap();
        // SAFETY: only this disposable child changes the disposition of
        // SIGXFSZ. SIG_IGN installs no callback and survives exec.
        let previous = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
        assert_ne!(previous, libc::SIG_ERR);

        let error = bin().args(args).stdout(file).env_remove(CHILD).exec();
        panic!("could not exec sweep: {error}");
    }

    #[test]
    fn file_limit() {
        if let Ok(index) = std::env::var(CHILD) {
            limited_child(CASES[index.parse::<usize>().unwrap()]);
        }

        let capacity = io::BufWriter::new(io::sink()).capacity();
        for (index, args) in CASES.iter().enumerate() {
            let (_dir, root) = tmp();
            let name = *args.last().unwrap();
            let large = name == "large";
            let fixture = root.join(name);
            fs::create_dir(&fixture).unwrap();

            for i in 0..if large { 256 } else { 1 } {
                fs::write(fixture.join(format!("entry-{i:03}.bin")), b"fixture").unwrap();
            }

            let control = bin()
                .current_dir(&root)
                .env("HOME", &root)
                .args(*args)
                .stdout(fs::File::create(root.join("control.json")).unwrap())
                .output()
                .unwrap();
            assert_eq!(control.status.code(), Some(0), "{control:?}");
            assert!(control.stderr.is_empty());
            let bytes = fs::read(root.join("control.json")).unwrap();
            let report: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(report["schema_version"], 1);
            assert_eq!(report["kind"], args[0]);
            assert!(bytes.len() > LIMIT);

            if large {
                assert!(bytes.len() > capacity);
            } else {
                assert!(bytes.len() < capacity);
            }

            let limited = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "redirected_stdout::file_limit"])
                .current_dir(&root)
                .env("HOME", &root)
                .env(CHILD, index.to_string())
                .output()
                .unwrap();
            let stderr = String::from_utf8(limited.stderr).unwrap();
            let partial = fs::read(root.join("limited.json")).unwrap();
            assert!(!partial.is_empty() && partial.len() <= LIMIT && partial.len() < bytes.len());
            assert!(serde_json::from_slice::<Value>(&partial).is_err());
            assert_eq!(limited.status.code(), Some(1), "{args:?}: {stderr}");
            assert_eq!(stderr.lines().count(), 1, "{stderr}");
            let action = if large { "write" } else { "flush" };
            let prefix = format!("sweep: failed to {action} stdout: ");
            assert!(
                stderr
                    .strip_prefix(&prefix)
                    .is_some_and(|s| !s.trim().is_empty()),
                "{stderr}"
            );
        }
    }

    #[test]
    fn closed_reader() {
        let (_dir, root) = tmp();
        let (reader, writer) = io::pipe().unwrap();
        // No reader can race with the child's first write.
        drop(reader);
        let output = bin()
            .args(["scan", "--json"])
            .arg(&root)
            .env("HOME", &root)
            .stdout(writer)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn binary_exit_codes_and_clean_json() {
    let (_d, root) = tmp();
    std::fs::create_dir_all(root.join("a")).unwrap();
    std::fs::write(root.join("a/f"), b"x").unwrap();
    let out = bin()
        .args(["scan", "--json", "--no-progress"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["schema_version"], 1);
    assert_eq!(v["totals"]["files"], 1);
    let out = bin()
        .args(["scan", "--min-size", "x"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let out = bin()
        .arg("scan")
        .arg(root.join("missing"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));

    let out = bin().arg("version").output().unwrap();
    assert!(out.status.success());
    let version = std::str::from_utf8(&out.stdout).unwrap();
    let mut tokens = version.split_whitespace();
    assert_eq!(tokens.next(), Some("sweep"));
    assert_eq!(tokens.next(), Some(env!("CARGO_PKG_VERSION")));
}

#[cfg(target_os = "linux")]
#[test]
fn binary_linux_routes_and_streams() {
    use std::os::unix::ffi::OsStrExt;

    let (_d, root) = tmp();
    let odd = root.join(std::ffi::OsStr::from_bytes(b"d\xffx"));
    std::fs::create_dir(&odd).unwrap();
    std::fs::write(odd.join("f"), b"xy").unwrap();
    let run = |args: &[&std::ffi::OsStr]| {
        bin()
            .env_clear()
            .env("HOME", &root)
            .env("TERM", "dumb")
            .args(args)
            .output()
            .unwrap()
    };
    let os = |s: &'static str| std::ffi::OsStr::new(s);

    let out = run(&[os("--help")]);
    assert_eq!(out.status.code(), Some(0));
    let help = String::from_utf8(out.stdout).unwrap();
    assert!(help.contains("on Linux"), "{help}");
    assert!(!help.contains("macOS"), "{help}");
    let out = run(&[os("version")]);
    let version = String::from_utf8(out.stdout).unwrap();
    // The build's own architecture (x86_64 or aarch64), not merely Linux.
    assert!(
        version.ends_with(&format!(" linux/{}\n", std::env::consts::ARCH)),
        "{version}"
    );

    for args in [
        &[os("--bogus")][..],
        &[os("explore"), root.as_os_str(), os("--cross-devices")],
        &[os("plan"), root.as_os_str(), os("--cross-devices")],
        &[os("--cross-devices")],
        &[
            os("scan"),
            root.as_os_str(),
            os("--metadata-backend"),
            os("bulk"),
        ],
        &[os("scan"), root.as_os_str(), os("--cross-devices")],
        &[os("scan"), root.as_os_str(), os("--follow-symlinks")],
    ] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(!err.is_empty() && !err.contains('\x1b'), "{args:?}: {err}");
    }

    // Without a terminal the explorer exits 1 before touching it.
    for args in [&[os("explore"), root.as_os_str()][..], &[os("explore")]] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(err.contains("interactive terminal"), "{err}");
        assert!(!err.contains('\x1b'), "{err}");
    }

    // A non-UTF-8 argument is passed through byte for byte.
    let out = run(&[os("scan"), os("--json"), odd.as_os_str()]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let r = &v["roots"][0];
    use base64_free::encode;
    assert_eq!(r["path_b64"], encode(odd.as_os_str().as_bytes()));
    assert_eq!(r["entry"]["files"], 1);

    // Diagnostics go to stderr only, so stdout stays clean JSON.
    let missing = root.join("missing");
    let out = run(&[
        os("scan"),
        os("--json"),
        odd.as_os_str(),
        missing.as_os_str(),
    ]);
    assert_eq!(out.status.code(), Some(1));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["roots"][1]["status"], "missing");
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("no such file or directory"), "{err}");
}

/// Discovery with the native configuration reader: XDG and home-relative
/// configuration files (through a link), and a FIFO that must neither block
/// nor answer.
#[cfg(target_os = "linux")]
#[test]
fn binary_linux_targets_read_configuration() {
    let (_d, root) = tmp();
    let home = root.join("home");
    let cfg = home.join("cfg");
    std::fs::create_dir_all(cfg.join("go")).unwrap();
    std::fs::create_dir_all(cfg.join("homebrew")).unwrap();
    std::fs::create_dir_all(home.join("dots")).unwrap();
    std::fs::write(
        cfg.join("go/env"),
        format!("GOPATH={}\n", root.join("gp").display()),
    )
    .unwrap();
    std::fs::write(
        cfg.join("homebrew/brew.env"),
        format!("HOMEBREW_CACHE={}\n", root.join("bc").display()),
    )
    .unwrap();
    std::fs::write(home.join("dots/npmrc"), "cache=~/npmc\n").unwrap();
    std::os::unix::fs::symlink("dots/npmrc", home.join(".npmrc")).unwrap();
    let birth = std::fs::metadata(home.join("dots/npmrc"))
        .and_then(|m| m.created())
        .is_ok();
    let run = || {
        let out = bin()
            .env_clear()
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &cfg)
            .env("PATH", &root)
            .env("TERM", "dumb")
            .current_dir(&root)
            .args(["targets", "--json"])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        let targets = v["targets"].as_array().unwrap().clone();
        assert_eq!(targets.len(), 26);
        let by_id: HashMap<String, Value> = targets
            .into_iter()
            .map(|t| (t["id"].as_str().unwrap().to_owned(), t))
            .collect();
        (by_id, String::from_utf8(out.stderr).unwrap())
    };

    let (t, diagnostics) = run();

    if !birth {
        eprintln!("skipped: the temporary directory reports no birth time");
        return;
    }
    let path = |p: &Path| Value::from(p.to_str().unwrap());
    assert_eq!(t["go.gopath"]["source"], "config");
    assert_eq!(t["go.gopath"]["path"], path(&root.join("gp")));
    assert_eq!(t["pkg.homebrew.cache"]["source"], "config");
    assert_eq!(t["pkg.homebrew.cache"]["path"], path(&root.join("bc")));
    assert_eq!(t["pkg.npm"]["source"], "config");
    assert_eq!(t["pkg.npm"]["path"], path(&home.join("npmc")));
    assert_eq!(t["unix.config"]["source"], "env");
    // Every file was read: no gap is reported, on either stream.
    assert_eq!(diagnostics, "");
    assert!(t.values().all(|row| row.get("discovery_gap").is_none()));

    // A FIFO in place of the linked file: rejected before it is opened.
    std::fs::remove_file(home.join("dots/npmrc")).unwrap();
    rustix::fs::mknodat(
        rustix::fs::CWD,
        home.join("dots/npmrc"),
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o644),
        0,
    )
    .unwrap();
    let (t, diagnostics) = run();
    assert_eq!(t["pkg.npm"]["source"], "default");
    assert_eq!(t["pkg.npm"]["path"], path(&home.join(".npm")));
    assert_eq!(t["go.gopath"]["source"], "config");
    // The fallback is disclosed: the abandoned read is named for each
    // target that depends on it, and for no other.
    assert_eq!(
        diagnostics,
        "sweep: could not read the settings of 2 targets \
         (pkg.npm: not_regular, pkg.pnpm: not_regular): their paths are fallbacks.\n"
    );

    for (id, row) in &t {
        let gap = matches!(id.as_str(), "pkg.npm" | "pkg.pnpm").then_some("not_regular");
        assert_eq!(
            row.get("discovery_gap").and_then(Value::as_str),
            gap,
            "{id}"
        );
    }

    let text = bin()
        .env_clear()
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &cfg)
        .env("PATH", &root)
        .env("TERM", "dumb")
        .current_dir(&root)
        .arg("targets")
        .output()
        .unwrap();
    let text = String::from_utf8(text.stdout).unwrap();
    let marked: Vec<&str> = text
        .lines()
        .filter(|l| l.ends_with("[not read: not_regular]"))
        .map(|l| l.split_whitespace().next().unwrap())
        .collect();
    assert_eq!(marked, ["pkg.npm", "pkg.pnpm"], "{text}");
    assert!(text.ends_with("the path shown is a fallback.\n"), "{text}");
}

/// `files` on ext4 fixtures: only measured regular files are ranked, the
/// allocated threshold applies under either sort, hard-link paths are
/// marked, and `--top` never changes the match figures.
#[cfg(target_os = "linux")]
#[test]
fn binary_linux_files_ranks_measured_files() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let (_d, root) = tmp();
    let write = |name: &str, len: usize| {
        let p = root.join(name);
        std::fs::write(&p, vec![7u8; len]).unwrap();
        p
    };
    let a = write("a-data", 3 * 65536);
    write("b-data", 2 * 65536);
    write("c-data", 65536);
    std::fs::hard_link(&a, root.join("d-link")).unwrap();
    write("e-empty", 0);
    let sparse = std::fs::File::create(root.join("f-sparse")).unwrap();
    sparse.set_len(1 << 20).unwrap();
    drop(sparse);
    // Read the expected figures back; never assume a block size.
    let alloc = |name: &str| std::fs::symlink_metadata(root.join(name)).unwrap().blocks() * 512;
    assert_eq!(
        alloc("f-sparse"),
        0,
        "the fixture filesystem must support holes"
    );
    assert_eq!(alloc("e-empty"), 0);

    let files = |args: &[&str]| {
        let out = bin()
            .env_clear()
            .env("HOME", &root)
            .arg("files")
            .arg(&root)
            .args(args)
            .args(["--json", "--no-progress"])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let paths = |doc: &Value| -> Vec<String> {
        doc["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                f["path"]
                    .as_str()
                    .unwrap()
                    .rsplit('/')
                    .next()
                    .unwrap()
                    .to_owned()
            })
            .collect()
    };

    let all = files(&["--min-size", "0", "--top", "0"]);
    assert_eq!(all["kind"], "files");
    assert_eq!(all["scan"]["complete"], true);
    assert_eq!(all["issues"]["total"], 0);
    assert_eq!(
        paths(&all),
        [
            "a-data", "d-link", "b-data", "c-data", "f-sparse", "e-empty"
        ]
    );
    let total: u64 = ["a-data", "a-data", "b-data", "c-data"]
        .iter()
        .map(|n| alloc(n))
        .sum();
    assert_eq!(all["matched"]["count"], 6);
    assert_eq!(all["matched"]["allocated_bytes"], total);
    let rows = all["files"].as_array().unwrap();
    assert_eq!(rows[0]["nlink"], 2);
    assert!(rows[0].get("duplicate_link").is_none());
    assert_eq!(rows[1]["nlink"], 2);
    assert_eq!(rows[1]["duplicate_link"], true);
    // Equal allocated sizes rank by logical size.
    assert_eq!(rows[4]["logical_bytes"], 1 << 20);
    assert_eq!(rows[4]["allocated_bytes"], 0);
    assert_eq!(rows[5]["logical_bytes"], 0);

    // --top truncates the rows only.
    let top = files(&["--min-size", "0", "--top", "2"]);
    assert_eq!(paths(&top), ["a-data", "d-link"]);
    assert_eq!(top["matched"], all["matched"]);

    // The threshold is allocated bytes, also when sorting by logical size.
    let logical = files(&["--min-size", "1", "--sort", "logical"]);
    assert!(!paths(&logical).contains(&"f-sparse".to_owned()));
    assert!(!paths(&logical).contains(&"e-empty".to_owned()));
    assert_eq!(logical["matched"]["count"], 4);

    // A denied entry is never ranked as an empty file. Permission checks do
    // not apply to root, so that part needs an unprivileged user.
    if rustix::process::geteuid().is_root() {
        eprintln!("skipped the denied-entry case: running as root");
        return;
    }
    let locked = root.join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::write(locked.join("g"), b"").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
    let out = bin()
        .env_clear()
        .env("HOME", &root)
        .arg("files")
        .arg(&root)
        .args(["--min-size", "0", "--json", "--no-progress"])
        .output()
        .unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stderr), INCOMPLETE);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["scan"]["complete"], false);
    assert_eq!(doc["issues"]["by_class"]["permission_denied"], 1);
    assert_eq!(doc["matched"], all["matched"]);
    assert_eq!(paths(&doc), paths(&all));
}

/// Standard base64, to check `path_b64` without a dependency.
#[cfg(target_os = "linux")]
mod base64_free {
    pub fn encode(bytes: &[u8]) -> String {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let n = u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn binary_sigint_returns_partial_report() {
    interrupted_scan_returns_partial_report(rustix::process::Signal::INT);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn binary_sigterm_returns_partial_report() {
    interrupted_scan_returns_partial_report(rustix::process::Signal::TERM);
}

/// Wait for real scan progress on a PTY. A completed scan is never evidence
/// of interruption. Keep enough work queued after the first progress tick
/// using synthetic entries and nonmatching filters.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn interrupted_scan_returns_partial_report(signal: rustix::process::Signal) {
    use rustix::event::{PollFd, PollFlags, poll};
    use rustix::process::{Pid, kill_process};
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    use std::io::{Read, Write};
    use std::process::Stdio;
    use std::time::Instant;

    let (_temp, root) = tmp();
    let mut cmd = bin();
    cmd.env_clear()
        .env("HOME", &root)
        .env("TERM", "xterm")
        .args(["scan", "--json", "--workers", "1", "--depth", "0"]);
    for i in 0..512 {
        cmd.arg("--exclude").arg(format!("*absent-{i}"));
        let dir = root.join(format!("group-{i}"));
        std::fs::create_dir(&dir).unwrap();
        for j in 0..8 {
            std::fs::write(dir.join(format!("{}-{j}", "entry".repeat(24))), []).unwrap();
        }
    }
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&master).unwrap();
    unlockpt(&master).unwrap();
    let name = ptsname(&master, Vec::new()).unwrap();
    let mut slave = std::fs::OpenOptions::new()
        .write(true)
        .open(name.to_str().unwrap())
        .unwrap();
    // A runtime such as ASan can write diagnostics before the first tick.
    // Include a prefix even in ordinary runs to exercise synchronization.
    writeln!(slave, "fixture startup diagnostic").unwrap();
    let child = cmd
        .arg(&root)
        .stdout(Stdio::piped())
        .stderr(slave)
        .spawn()
        .unwrap();
    drop(cmd);
    let mut reader = std::fs::File::from(master);
    const PROGRESS: &[u8] = b"\r\x1b[KScanning...";
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut seen = Vec::new();
    while !seen.windows(PROGRESS.len()).any(|w| w == PROGRESS) {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .expect("scan progress");
        let timeout = remaining.try_into().unwrap();
        assert_eq!(
            poll(&mut [PollFd::new(&reader, PollFlags::IN)], Some(&timeout)).unwrap(),
            1,
            "no scan progress"
        );
        let mut chunk = [0; 1024];
        let n = reader.read(&mut chunk).unwrap();
        assert!(n > 0, "terminal closed before scan progress");
        seen.extend_from_slice(&chunk[..n]);
        assert!(seen.len() <= 65536, "excessive output before scan progress");
    }
    let t = Instant::now();
    kill_process(Pid::from_child(&child), signal).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(130));
    assert!(
        t.elapsed() < Duration::from_secs(2),
        "cancellation took {:?}",
        t.elapsed()
    );
    let v: Value = serde_json::from_slice(&out.stdout).expect("partial JSON report on stdout");
    assert_eq!(v["kind"], "scan");
    assert_eq!(v["scan"]["interrupted"], true);
    assert_eq!(v["scan"]["complete"], false);
}

/// `pid` no longer runs: it was reaped, or it is a zombie that an init which
/// does not reap (in some containers) keeps (Linux `/proc/<pid>/stat`).
fn gone(pid: rustix::process::Pid) -> bool {
    rustix::process::test_kill_process(pid) == Err(rustix::io::Errno::SRCH)
        || std::fs::read_to_string(format!("/proc/{}/stat", pid.as_raw_nonzero()))
            .ok()
            .and_then(|s| {
                s.rsplit_once(')')
                    .map(|(_, state)| state.trim_start().starts_with(['Z', 'X']))
            })
            .unwrap_or(false)
}

/// The opt-in probe must not outlive an interrupted CLI process.
#[test]
fn binary_hup_stops_a_running_probe() {
    use rustix::process::{Pid, Signal, kill_process};
    use std::os::unix::fs::PermissionsExt;
    use std::time::Instant;

    let (_temp, root) = tmp();
    let tool = root.join("go");
    std::fs::write(
        &tool,
        "#!/bin/sh\necho $$ > \"$HOME/ready\"\nexec /bin/sleep 15\n",
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let child = bin()
        .env_clear()
        .env("HOME", &root)
        .env("PATH", &root)
        .env("GOENV", "off")
        .env("HOMEBREW_CACHE", root.join("cache"))
        .env("TERM", "xterm-256color")
        .current_dir(&root)
        .args(["targets", "--probe", "--json"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let pid = loop {
        if let Ok(text) = std::fs::read_to_string(root.join("ready"))
            && let Some(line) = text.strip_suffix('\n')
        {
            break Pid::from_raw(line.parse().unwrap()).unwrap();
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "probe did not start"
        );
        std::thread::yield_now();
    };
    kill_process(Pid::from_child(&child), Signal::HUP).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(130));
    assert!(out.stdout.is_empty());
    assert!(gone(pid), "probe survived cancellation");
}

/// `sweep targets` and default scans never execute go/npm/brew unless
/// `--probe` is given. Fake tools on PATH record every invocation.
#[test]
fn binary_runs_no_tools_without_probe() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let bin_dir = d.path().join("bin");
    let log = d.path().join("calls.log");
    std::fs::create_dir(&bin_dir).unwrap();
    for tool in [
        "go", "npm", "brew", "pnpm", "yarn", "cargo", "git", "codex", "claude",
    ] {
        let p = bin_dir.join(tool);
        std::fs::write(
            &p,
            format!(
                "#!/bin/sh\necho {tool} \"$@\" >> '{}'\necho /probed/{tool}\n",
                log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let home = d.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let run = |args: &[&str]| {
        bin()
            .args(args)
            .env_clear()
            .env("PATH", &bin_dir)
            .env("HOME", &home)
            .env("GOENV", "off")
            .env("TERM", "xterm-256color")
            .current_dir(&home)
            .env("HOMEBREW_CACHE", home.join("brew"))
            .output()
            .unwrap()
    };
    let out = run(&["targets", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(
        !log.exists(),
        "a tool was executed without --probe: {:?}",
        std::fs::read_to_string(&log)
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        v["targets"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["source"] != "tool")
    );
    for args in [
        ["files", "--probe", "--json"],
        ["scan", "--probe", "--json"],
    ] {
        let child = bin()
            .args(args)
            .arg(&home)
            .env_clear()
            .env("HOME", &home)
            .env("PATH", &bin_dir)
            .env("GOENV", "off")
            .env("TERM", "xterm-256color")
            .current_dir(&home)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(0));
        // With only fixtures on PATH, macOS ASan cannot find atos. Accept
        // precisely its startup diagnostic for this process, no other output.
        let asan = format!(
            "=={pid}==WARN: No external symbolizers found. Symbols may be missing or unreliable.\n\
             =={pid}==HINT: Is PATH set? Does sandbox allow file-read of /usr/bin/atos?\n"
        );
        assert!(
            out.stderr.is_empty() || out.stderr == asan.as_bytes(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stdout).unwrap()["kind"],
            args[0]
        );
        assert!(!log.exists(), "{args:?} launched a tool");
    }
    let plan = run(&["plan", "--json"]);
    assert_eq!(plan.status.code(), Some(0));
    assert!(!log.exists(), "planning executed an external tool");

    assert!(
        run(&["targets", "--json", "--probe", "--no-probe"])
            .status
            .success()
    );
    assert!(!log.exists(), "--no-probe must override --probe");
    let out = run(&["targets", "--json", "--probe"]);
    assert_eq!(out.status.code(), Some(0));
    let calls = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(
        calls.contains("go env GOPATH GOMODCACHE GOCACHE"),
        "{calls}"
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let src: HashMap<&str, &str> = v["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["id"].as_str().unwrap(), t["source"].as_str().unwrap()))
        .collect();
    assert_eq!(src["pkg.npm"], "tool");
}

#[test]
fn time_is_injectable() {
    // The in-process harness pins `now`; generated_at reflects it exactly.
    let mut e = Env::new();
    assert_eq!(e.run(&["targets", "--json"]), 0);
    assert_eq!(e.json()["generated_at"], "2026-01-02T03:04:05Z");
    let _ = SystemTime::now();
}

/// `generated_at` is when the report was built. The clock is read once,
/// after the scan it describes, so the stamp cannot precede
/// `scan.started_at`.
#[test]
fn the_report_is_stamped_after_its_scan() {
    for cmd in REPORTS {
        let mut e = Env::new();
        assert_eq!(e.run(&[cmd, "~/proj", "--json"]), 0, "{cmd}: {}", e.err);
        let opened = e.fs.opened().len();
        assert!(opened > 0, "{cmd} scanned nothing");
        assert_eq!(*e.calls.clock.lock().unwrap(), [opened], "{cmd}");
    }

    // Without a scan the stamp is simply the time of the report.
    let mut e = Env::new();
    assert_eq!(e.run(&["targets", "--json"]), 0);
    assert_eq!(*e.calls.clock.lock().unwrap(), [0]);
}

// ---------------------------------------------------------------- artifacts

fn dev_fixture() -> MemFs {
    let fs = MemFs::new();
    fs.file("/home/u/work/app/Cargo.toml", 100, 4096)
        .file("/home/u/work/app/src/main.rs", 100, 4096)
        .file("/home/u/work/app/target/CACHEDIR.TAG", 10, 4096)
        .file("/home/u/work/app/target/debug/app", 2_000_000, 2_000_000)
        .file("/home/u/work/web/package.json", 100, 4096)
        .file(
            "/home/u/work/web/node_modules/dep/index.js",
            500_000,
            500_000,
        )
        .file("/home/u/work/lone/target/x", 300_000, 300_000)
        .file("/home/u/work/notes/readme.txt", 700_000, 700_000)
        .file("/home/u/.claude/projects/a/s.jsonl", 50_000, 50_000)
        .file("/home/u/.claude/settings.json", 100, 4096)
        .file("/home/u/.claude/odd/blob", 9_000, 9_000)
        .file("/home/u/.cargo/registry/cache/c.crate", 400_000, 400_000);
    fs
}

#[test]
fn artifacts_json_reports_evidence_and_reconciles() {
    let mut e = Env::with(dev_fixture());
    let code = e.run(&["artifacts", "/home/u", "--json", "--top", "0"]);
    assert_eq!(code, 0, "{}", e.err);
    let j = e.json();
    check_rule_count(&j, Platform::Darwin);
    assert_eq!(j["kind"], "artifacts");
    assert_eq!(j["accounting"]["attribution"], "exclusive");
    assert_eq!(j["accounting"]["reconciles"], true);
    let groups = j["accounting"]["groups"].as_array().unwrap();
    let mut sum = j["accounting"]["unclassified"]["allocated_bytes"]
        .as_u64()
        .unwrap();
    for g in groups {
        sum += g["allocated_bytes"].as_u64().unwrap();
    }
    assert_eq!(sum, j["totals"]["allocated_bytes"].as_u64().unwrap());
    let rows = j["artifacts"].as_array().unwrap();
    let find = |p: &str| {
        rows.iter()
            .find(|r| r["path"] == p)
            .unwrap_or_else(|| panic!("{p}"))
    };
    let t = find("/home/u/work/app/target");
    assert_eq!(t["rule"], "rust.target");
    assert_eq!(t["confidence"], "recognized");
    assert_eq!(t["basis"], "project-marker");
    assert_eq!(t["ecosystem"], "rust");
    assert_eq!(t["kind"], "build");
    assert_eq!(t["source"], "cargo-book");
    assert_eq!(
        find("/home/u/work/web/node_modules")["rule"],
        "node.node-modules"
    );
    assert_eq!(find("/home/u/.claude/projects")["rule"], "claude.sessions");
    assert_eq!(find("/home/u/.cargo/registry")["rule"], "rust.registry");
    // A `target` directory without a project marker is not an artifact.
    assert!(rows.iter().all(|r| r["path"] != "/home/u/work/lone/target"));
    // Unknown layout under a recognized home stays generic, not guessed.
    assert!(rows.iter().all(|r| r["path"] != "/home/u/.claude/odd"));
}

#[test]
fn artifacts_json_has_no_policy_vocabulary() {
    let mut e = Env::with(dev_fixture());
    assert_eq!(e.run(&["artifacts", "/home/u", "--json", "--top", "0"]), 0);
    let text = e.out.to_ascii_lowercase();
    for w in [
        "safe",
        "disposable",
        "delete",
        "remov",
        "reclaim",
        "stale",
        "junk",
        "unused",
    ] {
        // "Labels describe..." sentences only exist in text output.
        assert!(!text.contains(w), "{w} in JSON output");
    }
}

#[test]
fn artifacts_filters_and_groupings() {
    let mut e = Env::with(dev_fixture());
    assert_eq!(
        e.run(&[
            "artifacts",
            "/home/u",
            "--json",
            "--ecosystem",
            "rust",
            "--top",
            "0"
        ]),
        0,
        "{}",
        e.err
    );
    let j = e.json();
    for r in j["artifacts"].as_array().unwrap() {
        assert_eq!(r["ecosystem"], "rust");
    }
    assert_eq!(j["accounting"]["reconciles"], false);
    assert_eq!(j["accounting"]["partition_complete"], false);
    assert!(j["accounting"].get("unclassified").is_none());

    assert_eq!(
        e.run(&[
            "artifacts",
            "/home/u",
            "--json",
            "--kind",
            "build,dependency",
            "--group-by",
            "kind"
        ]),
        0
    );
    let j = e.json();
    let keys: Vec<_> = j["accounting"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["key"].as_str().unwrap().to_owned())
        .collect();
    assert!(
        keys.iter().all(|k| k == "build" || k == "dependency"),
        "{keys:?}"
    );

    for by in ["location", "confidence"] {
        assert_eq!(
            e.run(&["artifacts", "/home/u", "--json", "--group-by", by]),
            0
        );
        assert_eq!(e.json()["classification"]["group_by"], by);
    }
}

#[test]
fn artifacts_min_size_and_top() {
    let mut e = Env::with(dev_fixture());
    assert_eq!(
        e.run(&[
            "artifacts",
            "/home/u",
            "--json",
            "--min-size",
            "1MB",
            "--top",
            "0"
        ]),
        0
    );
    let j = e.json();
    let rows = j["artifacts"].as_array().unwrap();
    assert!(!rows.is_empty());
    assert!(
        rows.iter()
            .all(|r| r["allocated_bytes"].as_u64().unwrap() >= 1_000_000)
    );
    assert_eq!(e.run(&["artifacts", "/home/u", "--json", "--top", "1"]), 0);
    let j = e.json();
    assert_eq!(j["artifacts"].as_array().unwrap().len(), 1);
    assert!(j["matched"]["omitted"].as_u64().unwrap() > 0);
    // Presentation options never change the scan or the groups.
    let full = {
        assert_eq!(e.run(&["artifacts", "/home/u", "--json", "--top", "0"]), 0);
        e.json()
    };
    assert_eq!(j["accounting"], full["accounting"]);
    assert_eq!(j["totals"], full["totals"]);
}

#[test]
fn artifacts_unclassified_discovery() {
    let mut e = Env::with(dev_fixture());
    assert_eq!(
        e.run(&[
            "artifacts",
            "/home/u",
            "--json",
            "--unclassified",
            "--min-size",
            "100KB"
        ]),
        0
    );
    let j = e.json();
    assert!(j["artifacts"].as_array().unwrap().is_empty());
    let rows = j["unclassified_locations"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|r| r["path"] == "/home/u/work/notes/readme.txt"
                || r["path"] == "/home/u/work/notes")
    );
}

#[test]
fn artifacts_text_output() {
    let mut e = Env::with(dev_fixture());
    assert_eq!(
        e.run(&["artifacts", "/home/u", "--top", "0"]),
        0,
        "{}",
        e.err
    );
    let out = &e.out;
    assert!(out.contains("Storage by ecosystem"), "{out}");
    assert!(out.contains("(equals the scan total)"), "{out}");
    assert!(out.contains("rust/build"), "{out}");
    assert!(out.contains("~/work/app/target"), "{out}");
    assert!(
        out.contains("project-marker evidence, rule rust.target, source cargo-book"),
        "{out}"
    );
    assert!(
        out.contains("they say nothing about whether it may be deleted")
            || out.contains("nothing about whether it may be deleted")
    );
}

#[test]
fn artifacts_usage_errors() {
    let mut e = Env::with(dev_fixture());
    assert_eq!(e.run(&["artifacts", "/home/u", "--ecosystem", "ruts"]), 2);
    assert!(
        e.err.contains("unknown ecosystem") && e.err.contains("rust"),
        "{}",
        e.err
    );
    assert_eq!(
        e.run(&["artifacts", "/home/u", "--kind", "safe-to-delete"]),
        2
    );
    assert!(e.err.contains("unknown kind"), "{}", e.err);
    assert_eq!(e.run(&["artifacts", "/home/u", "--group-by", "size"]), 2);
    assert_eq!(e.run(&["artifacts", "/home/u", "--top", "-1"]), 2);
    assert_eq!(e.run(&["artifacts", "/home/u", "--min-size", "lots"]), 2);
    assert_eq!(e.run(&["artifacts", "/nonexistent"]), 1);
}

#[test]
fn artifacts_keep_uncertainty_for_unreadable_directories() {
    let fs = dev_fixture();
    fs.fail_open("/home/u/work/app/target", libc::EPERM);
    let mut e = Env::with(fs);
    assert_eq!(
        e.run(&["artifacts", "/home/u", "--json", "--top", "0"]),
        0,
        "{}",
        e.err
    );
    let j = e.json();
    assert_eq!(j["scan"]["complete"], false);
    assert_eq!(j["totals"]["lower_bound"], true);
    let rows = j["artifacts"].as_array().unwrap();
    let t = rows
        .iter()
        .find(|r| r["path"] == "/home/u/work/app/target")
        .unwrap();
    assert_eq!(t["complete"], false);
    assert_eq!(j["accounting"]["reconciles"], true);
    let rust = j["accounting"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["key"] == "rust")
        .unwrap();
    assert_eq!(rust["lower_bound"], true);
}

#[test]
fn artifacts_cancellation_during_target_discovery_exits_130() {
    let cancel = CancelToken::new();
    cancel.cancel();
    let mut e = Env::with(dev_fixture());
    let code = e.run_with(cancel, &["artifacts", "/home/u"]);
    assert_eq!(code, 130, "{}", e.err);
}

#[test]
fn artifacts_hostile_names_are_escaped_in_text() {
    let fs = MemFs::new();
    fs.file("/home/u/w/Cargo.toml", 1, 4096).file(
        "/home/u/w/target/\u{1b}[31mred\nline/x",
        600_000,
        600_000,
    );
    let mut e = Env::with(fs);
    assert_eq!(
        e.run(&["artifacts", "/home/u", "--top", "0"]),
        0,
        "{}",
        e.err
    );
    assert!(!e.out.contains('\u{1b}'), "{:?}", e.out);
    assert_eq!(e.run(&["artifacts", "/home/u", "--json", "--top", "0"]), 0);
    let _ = e.json();
}

fn plan_fixture() -> MemFs {
    let fs = MemFs::new().case_insensitive();
    for (p, size) in [("p", 4096), ("q", 8192), ("mounted", 16_384)] {
        let proj = format!("/home/u/{p}");
        fs.file(&format!("{proj}/Cargo.toml"), 7, 1024)
            .file(&format!("{proj}/target/CACHEDIR.TAG"), 3, 0)
            .file(&format!("{proj}/target/debug/app"), size, size);
    }
    fs.mount("/home/u/mounted/target/debug", 2)
        .file("/home/u/.codex/auth.json", 9, 32);
    fs
}

#[test]
fn pl25_plan_is_deterministic_across_worker_counts_and_root_permutations() {
    let mut env = Env::with(plan_fixture());
    let mut run = |workers, roots: &[&str]| {
        let mut args = vec![
            "plan",
            "--json",
            "--top",
            "0",
            "--cross-devices",
            "--workers",
            workers,
        ];
        args.extend_from_slice(roots);
        assert_eq!(env.run(&args), 0, "{}", env.err);
        let mut j = env.json();
        for field in ["started_at", "duration_ms", "workers"] {
            j["scan"].as_object_mut().unwrap().remove(field);
        }
        j
    };
    let a = run(
        "1",
        &[
            "/home/u/q",
            "/home/u/Q",
            "/home/u/p/target",
            "/home/u",
            "/home/u/mounted",
        ],
    );
    let b = run(
        "8",
        &[
            "/home/u",
            "/home/u/Q",
            "/home/u/mounted",
            "/home/u/p/target",
            "/home/u/q",
        ],
    );
    assert_eq!(a, b);
    assert_eq!(a["counts"]["potential"], 2);
    assert_eq!(a["counts"]["blocked"], 2);
    assert!(a["candidates"].as_array().unwrap().iter().any(|c| {
        c["path"] == "/home/u/mounted/target"
            && c["status"] == "blocked"
            && c["assessment_reasons"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["code"] == "filesystem-boundary")
    }));
}

#[test]
fn pa11_default_plan_keeps_blocked_profile_rows_visible() {
    let fs = plan_fixture();
    for i in 0..24 {
        fs.file(
            &format!("/home/u/.claude/projects/p{i:02}/memory/MEMORY.md"),
            65_536,
            65_536,
        );
    }
    let mut env = Env::with(fs);
    assert_eq!(env.run(&["plan", "--json"]), 0);
    let limited = env.json();
    let rows = limited["candidates"].as_array().unwrap();
    assert_eq!(rows.len(), 20);
    assert_eq!(rows[0]["status"], "potential");
    assert_eq!(rows[1]["status"], "potential");
    assert_eq!(rows[2]["path"], "/home/u/mounted/target");
    assert_eq!(rows[2]["profile"], "cargo-build-output");
    let summaries = limited["diagnostic_summaries"].as_array().unwrap();
    assert!(summaries.iter().any(|s| {
        s["profile"] == "cargo-build-output"
            && s["status"] == "blocked"
            && s["reason"] == "filesystem-boundary"
            && s["candidate_count"] == 1
            && s["observation_count"] == 1
    }));
    assert!(summaries.iter().any(|s| {
        s["profile"].is_null()
            && s["reason"] == "protected"
            && s["candidate_count"]
                .as_u64()
                .is_some_and(|count| count >= 25)
    }));
    assert_eq!(env.run(&["plan", "--json", "--top", "0"]), 0);
    let full = env.json();
    assert!(full["candidates"].as_array().unwrap().len() > 20);
    assert_eq!(
        limited["diagnostic_summaries"],
        full["diagnostic_summaries"]
    );
    assert_eq!(
        limited["outstanding_requirements"],
        full["outstanding_requirements"]
    );
    assert_eq!(&full["candidates"].as_array().unwrap()[..20], rows);
}

#[test]
fn plan_default_filters_and_errors_keep_measurement_independent() {
    let mut e = Env::with(plan_fixture());
    assert_eq!(e.run(&["plan", "--json", "--top", "0"]), 0);
    let full = e.json();
    assert_eq!(full["kind"], "plan");
    assert_eq!(full["schema_version"], 1);
    assert_eq!(full["roots"][0]["requested"]["path"], "/home/u");
    assert_eq!(full["selection"]["units"], 0);
    assert_eq!(full["counts"]["potential"], 2);
    assert_eq!(
        e.run(&["plan", "--json", "--top", "1", "--min-size", "5KiB"]),
        0
    );
    let limited = e.json();
    assert_eq!(limited["candidates"].as_array().unwrap().len(), 1);
    assert_eq!(limited["candidates"][0]["path"], "/home/u/q/target");
    assert_eq!(limited["counts"], full["counts"]);
    assert_eq!(limited["all_potential"], full["all_potential"]);
    assert_eq!(
        limited["diagnostic_summaries"],
        full["diagnostic_summaries"]
    );
    assert_eq!(
        limited["outstanding_requirements"],
        full["outstanding_requirements"]
    );
    assert_eq!(limited["selection"], full["selection"]);
    assert_eq!(limited["candidates"][0], full["candidates"][0]);
    assert!(
        limited["presentation"]["omitted_by_min_size"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(limited["presentation"]["omitted_by_top"].as_u64().unwrap() > 0);
    assert_eq!(e.run(&["plan", "--json", "--exclude", "app"]), 0);
    let excluded = e.json();
    assert_eq!(excluded["counts"]["potential"], 0);
    assert_eq!(excluded["scan"]["complete"], false);
    assert_eq!(excluded["scan_totals"]["skipped"], 3);
    assert_eq!(excluded["issues"]["total"], 0);
    assert_eq!(e.err, SKIPPED);
    assert_eq!(e.run(&["plan", "--json", "/missing"]), 1);
    assert_eq!(e.json()["roots"][0]["status"], "missing");
    for flags in [
        &["--probe"][..],
        &["--workers", "-1"],
        &["--top", "-1"],
        &["--min-size", "lots"],
        &["--follow-symlinks"],
        &["--execute"],
    ] {
        let mut args = vec!["plan", "--json"];
        args.extend_from_slice(flags);
        assert_eq!(e.run(&args), 2, "{flags:?}");
        assert!(e.out.is_empty());
    }
    let cancel = CancelToken::new();
    cancel.cancel();
    assert_eq!(e.run_with(cancel, &["plan", "--json"]), 130);
    assert!(e.out.is_empty());
}

#[test]
fn plan_blocks_a_cargo_unit_when_a_name_disappears_during_the_scan() {
    let fs = MemFs::new();
    fs.file("/home/u/p/Cargo.toml", 1, 1)
        .file("/home/u/p/target/CACHEDIR.TAG", 1, 1)
        .file("/home/u/p/target/vanished", 400, 400)
        .vanish_on_lstat("/home/u/p/target/vanished");
    let mut e = Env::with(fs);
    assert_eq!(e.run(&["plan", "--json"]), 0);
    let doc = e.json();
    assert_eq!(doc["counts"]["potential"], 0);
    assert_eq!(doc["candidates"][0]["status"], "blocked");
    assert_eq!(
        doc["candidates"][0]["diagnostics"][0]["code"],
        "changed-during-scan"
    );
    assert_eq!(doc["candidates"][0]["savings"], Value::Null);
}

/// `disk` on Linux with the native mount reader, for a path the test
/// names: the containing filesystem, its notes, and a clean refusal for a
/// missing path. The default listing is covered in-process.
#[cfg(target_os = "linux")]
#[test]
fn binary_linux_disk_reports_the_containing_filesystem() {
    let d = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let root = std::fs::canonicalize(d.path()).unwrap();
    let home = root.join("home");
    std::fs::create_dir_all(home.join("a/b")).unwrap();
    let run = |args: &[&std::ffi::OsStr]| {
        bin()
            .args(args)
            .env_clear()
            .env("HOME", &home)
            .env("TERM", "dumb")
            .output()
            .unwrap()
    };
    let os = |s: &'static str| std::ffi::OsStr::new(s);
    let deep = home.join("a/b");
    let out = run(&[os("disk"), os("--json"), deep.as_os_str(), home.as_os_str()]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stderr.is_empty());
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["schema_version"], 1);
    assert_eq!(doc["kind"], "disk");
    let vols = doc["volumes"].as_array().unwrap();
    assert_eq!(vols.len(), 1, "one filesystem, listed once: {doc}");
    let v = &vols[0];
    let at = Path::new(v["mount_point"].as_str().unwrap());
    assert!(home.starts_with(at), "{doc}");
    assert!(!v["fs_type"].as_str().unwrap().is_empty(), "{doc}");
    let total = v["total_bytes"].as_u64().unwrap();
    assert!(total > 0, "{doc}");
    assert!(v["used_bytes"].as_u64().unwrap() <= total, "{doc}");
    assert!(v["available_bytes"].as_u64().unwrap() <= total, "{doc}");
    assert_eq!(doc["notes"].as_array().unwrap().len(), 3, "{doc}");

    let out = run(&[os("disk"), home.as_os_str()]);
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.starts_with("   FREE NOW"), "{text}");
    assert!(text.contains("Space reserved for the superuser"), "{text}");
    assert!(!text.contains("macOS") && !text.contains('\x1b'), "{text}");

    let missing = root.join("missing");
    let out = run(&[os("disk"), missing.as_os_str()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("missing"), "{err}");
}

/// `plan` and `artifacts` on Linux with the native provider and reader: a
/// synthetic home, a Cargo build tree that stays unchanged, and personal
/// folders named only by `user-dirs.dirs`. The fixture lives in the build
/// directory. Below `/tmp` or `/var/tmp` (a checkout there) the registered
/// temporary directory's label, which has no policy, restricts the unit, as
/// `linux_plan_below_tmp_is_restricted_by_its_context` shows in memory;
/// elsewhere the unit is potential.
#[cfg(target_os = "linux")]
#[test]
fn binary_linux_plan_and_artifacts() {
    let d = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let root = std::fs::canonicalize(d.path()).unwrap();
    let context = [("/tmp", "linux.tmp"), ("/var/tmp", "linux.var-tmp")]
        .into_iter()
        .find(|(dir, _)| root.starts_with(dir))
        .map(|(_, rule)| rule);
    let home = root.join("home");
    let proj = home.join("src/app");
    let target = proj.join("target");
    std::fs::create_dir_all(target.join("debug")).unwrap();
    std::fs::create_dir_all(home.join(".config")).unwrap();
    std::fs::create_dir_all(home.join("Docs")).unwrap();
    std::fs::create_dir_all(home.join("Documents")).unwrap();
    std::fs::write(proj.join("Cargo.toml"), b"fixture").unwrap();
    std::fs::write(target.join("CACHEDIR.TAG"), b"fixture").unwrap();
    std::fs::write(target.join("debug/app"), vec![7u8; 20_000]).unwrap();
    std::fs::write(home.join("Docs/a.txt"), b"fixture").unwrap();
    std::fs::write(home.join("Documents/b.txt"), b"fixture").unwrap();
    std::fs::write(
        home.join(".config/user-dirs.dirs"),
        b"XDG_DOCUMENTS_DIR=\"$HOME/Docs\"\n",
    )
    .unwrap();
    let snapshot = |path: &Path| {
        let mut records = Vec::new();
        for dir in [path.to_path_buf(), path.join("debug")] {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let entry = entry.unwrap();
                let m = entry.metadata().unwrap();
                records.push((entry.path(), m.len(), m.modified().unwrap()));
            }
        }
        records.sort();
        records
    };
    let before = snapshot(&target);
    let run = |args: &[&str]| {
        bin()
            .args(args)
            .arg("--no-progress")
            .env_clear()
            .env("HOME", &home)
            .env("PATH", root.join("no-tools"))
            .env("TERM", "dumb")
            .current_dir(&home)
            .output()
            .unwrap()
    };
    let out = run(&["plan", "--json"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["read_only"], true);
    let unit = doc["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["path"] == target.to_str().unwrap())
        .unwrap_or_else(|| panic!("no candidate for the build tree: {doc}"));
    match context {
        None => {
            assert_eq!(doc["counts"]["potential"], 1, "{doc}");
            assert_eq!(unit["status"], "potential", "{unit}");
        }
        Some(rule) => {
            assert_eq!(doc["counts"]["potential"], 0, "{doc}");
            assert_eq!(unit["status"], "blocked", "{unit}");
            assert_eq!(unit["disposition"], "unknown", "{unit}");
            assert!(
                unit["assessment_reasons"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["code"] == "no-policy" && r["detail"] == rule),
                "{unit}"
            );
        }
    }
    assert_eq!(snapshot(&target), before);

    let out = run(&["artifacts", "--json", "--top", "0"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["accounting"]["reconciles"], true);
    let rule = |p: &Path| {
        doc["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["path"] == p.to_str().unwrap())
            .map(|r| r["rule"].as_str().unwrap().to_owned())
    };
    assert_eq!(rule(&target).as_deref(), Some("rust.target"));
    assert_eq!(
        rule(&home.join("Docs")).as_deref(),
        Some("personal.xdg-documents")
    );
    assert_eq!(rule(&home.join("Documents")), None);
    assert_eq!(
        rule(&home.join(".config")).as_deref(),
        Some("linux.xdg-config")
    );
    assert_eq!(snapshot(&target), before);
}

/// A Cargo build directory below `/tmp` carries the contextual label of
/// the registered temporary directory, which has no policy: the unit is
/// blocked, as below macOS's temporary folders.
#[test]
fn linux_plan_below_tmp_is_restricted_by_its_context() {
    let fs = MemFs::new();
    fs.file("/tmp/w/app/Cargo.toml", 100, 4096)
        .file("/tmp/w/app/target/CACHEDIR.TAG", 10, 4096)
        .file("/tmp/w/app/target/debug/app", 20_000, 20_480);
    let mut e = linux_env(fs);
    assert_eq!(e.run(&["plan", "/tmp/w", "--json"]), 0, "{}", e.err);
    let j = e.json();
    assert_eq!(j["counts"]["potential"], 0, "{j}");
    let c = &j["candidates"][0];
    assert_eq!(c["path"], "/tmp/w/app/target");
    assert_eq!(c["status"], "blocked");
    assert_eq!(c["disposition"], "unknown");
    assert!(
        c["assessment_reasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["code"] == "no-policy" && r["detail"] == "linux.tmp"),
        "{c}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn pl28_binary_plan_does_not_modify_a_cargo_build_tree() {
    // Darwin's per-user temporary root has opaque classification rules.
    let d = tempfile::tempdir_in("/tmp").unwrap();
    let root = std::fs::canonicalize(d.path()).unwrap();
    let target = root.join("target");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(root.join("Cargo.toml"), b"fixture").unwrap();
    std::fs::write(target.join("CACHEDIR.TAG"), b"fixture").unwrap();
    std::fs::write(target.join("data"), b"build bytes").unwrap();
    let snapshot = |path: &Path| {
        let mut records: Vec<_> = std::fs::read_dir(path)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                (
                    entry.file_name(),
                    std::fs::read(entry.path()).unwrap(),
                    entry.metadata().unwrap().modified().unwrap(),
                )
            })
            .collect();
        records.sort();
        records
    };
    let before = snapshot(&target);
    let output = bin()
        .args(["plan", "--json", "--no-progress"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let doc: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(doc["counts"]["potential"], 1);
    assert_eq!(doc["read_only"], true);
    assert_eq!(snapshot(&target), before);
}

#[test]
fn unavailable_home_rejects_the_entire_request_before_work() {
    use std::sync::atomic::Ordering::SeqCst;

    for platform in [Platform::Darwin, Platform::Linux] {
        for (value, reason) in [
            (None, "unset"),
            (Some(""), "empty"),
            (Some("secret/path"), "relative"),
        ] {
            let mut e = Env::new();
            e.platform = platform;
            e.home = sweep::Home::new(value.map(Into::into));
            let message = format!("sweep: HOME is {reason}. Set HOME to an absolute path.\n");

            for args in [
                &[][..],
                &["--json"],
                &["scan", "--probe"],
                &["explore", "--probe"],
                &["--home"],
                &["--home", "--json"],
                &["scan", "--home", "--probe"],
                &["explore", "--home", "--probe"],
                &["targets", "--probe"],
                &["files"],
                &["artifacts", "--probe"],
                &["plan", "--json"],
                &["disk"],
            ] {
                assert_eq!(e.run(args), 1, "{args:?}");
                assert_eq!(e.err, message);
                assert!(e.out.is_empty());
            }

            for command in ["scan", "explore", "files", "artifacts", "plan", "disk"] {
                for tilde in ["~", "~/", "~//", "~/cache", "~///cache"] {
                    for args in [
                        [command, "/home/u/proj", tilde],
                        [command, tilde, "/home/u/proj"],
                    ] {
                        assert_eq!(e.run(&args), 1, "{args:?}");
                        assert_eq!(e.err, message);
                        assert!(e.out.is_empty());
                    }

                    if command != "disk" {
                        assert_eq!(e.run(&[command, ".", "--exclude", tilde]), 1);
                        assert_eq!(e.err, message);
                        assert!(e.out.is_empty());
                    }
                }
            }

            for args in [
                &["files", "--min-size", "bogus"][..],
                &["scan", "--exclude", "~/x", "--exclude", "["],
                &["plan", "--exclude", "~//["],
                &["scan", "--metadata-backend", "invalid"],
                &["explore", "--follow-symlinks"],
                &["--home", "--workers", "-1"],
                &["scan", "--home", "--sort", "bogus"],
                &["scan", "--home", "."],
                &["explore", "--home", "--exclude", "["],
                &["targets", "--unknown"],
            ] {
                assert_eq!(e.run(args), 2, "{args:?}: {}", e.err);
                assert!(!e.err.contains("HOME is "));
            }

            assert_eq!(e.run(&["--help"]), 0);
            assert_eq!(e.run(&["version"]), 0);
            assert_eq!(e.run(&["explore", "."]), 1);
            assert!(e.err.contains("terminal"));
            assert_eq!(e.providers.load(SeqCst), 0);
            assert_eq!(e.listings.get(), 0);
            for count in [
                &e.calls.reads,
                &e.calls.probes,
                &e.calls.volumes,
                &e.calls.terminal,
            ] {
                assert_eq!(count.load(SeqCst), 0);
            }
        }
    }
}

/// The scan report without what varies between runs of one fixture.
/// Reading a real directory can update its access time.
fn untimed(mut doc: Value) -> Value {
    fn drop_access_times(v: &mut Value) {
        match v {
            Value::Object(fields) => {
                fields.remove("accessed_at");
                fields.values_mut().for_each(drop_access_times);
            }
            Value::Array(items) => items.iter_mut().for_each(drop_access_times),
            _ => {}
        }
    }

    drop_access_times(&mut doc);
    let scan = doc["scan"].as_object_mut().unwrap();
    scan.remove("started_at").unwrap();
    scan.remove("duration_ms").unwrap();
    doc
}

/// `--home` names the same single root as the home path: discovery neither
/// runs nor adds a registered location outside home.
#[test]
fn home_flag_is_the_explicit_home_path() {
    for platform in [Platform::Darwin, Platform::Linux] {
        let fs = fixture();
        fs.file("/home/neighbor/private", 10, 8192)
            .file("/moved/cache/blob", 10, 16384);
        let mut e = Env::with(fs);
        e.platform = platform;
        e.vars
            .insert("XDG_CACHE_HOME".into(), "/moved/cache".into());

        // The default scan finds the moved cache and leaves the project out.
        for args in [&["--json"][..], &["scan", "--json"]] {
            assert_eq!(e.run(args), 0, "{}", e.err);
            assert!(e.out.contains("/moved/cache"), "{}", e.out);
            assert!(!e.out.contains("/home/u/proj"), "{}", e.out);
            assert!(!e.out.contains("neighbor"), "{}", e.out);
            assert_eq!(e.json()["presentation"]["depth"], 0);
        }

        e.read_file = Some(Arc::new(|p, _| panic!("configuration read: {p:?}")));

        for options in [
            &[][..],
            &["--depth", "4", "--top", "0"],
            &["--exclude", "~/proj/src", "--min-size", "4KB"],
        ] {
            let json = |e: &mut Env, scope: &[&str]| {
                let code = e.run(&[scope, options, &["--json"]].concat());
                (code, untimed(e.json()), e.err.clone())
            };

            let expected = json(&mut e, &["scan", "/home/u"]);
            let (code, doc, err) = &expected;
            assert_eq!(*code, 0);
            assert_eq!(doc["roots"].as_array().unwrap().len(), 1);
            assert_eq!(doc["roots"][0]["requested"], "/home/u");
            // The unreadable Messages directory stays visible.
            assert_eq!(doc["scan"]["complete"], false);
            assert!(err.contains("scan incomplete"), "{err}");
            let text = doc.to_string();
            assert!(!text.contains("neighbor") && !text.contains("/moved"));

            for scope in [&["--home"][..], &["scan", "--home"], &["scan", "~"]] {
                assert_eq!(json(&mut e, scope), expected, "{scope:?} {options:?}");
            }
        }

        // The printed report agrees too, apart from the elapsed time.
        let mut text = |scope: &[&str]| {
            assert_eq!(e.run(scope), 0, "{}", e.err);
            let (count, rest) = e.out.split_once(" entries in ").unwrap();
            let (_, body) = rest.split_once(" (").unwrap();
            (count.to_owned(), body.to_owned(), e.err.clone())
        };

        let expected = text(&["scan", "/home/u"]);
        assert!(expected.1.contains("proj"), "{}", expected.1);
        assert_eq!(text(&["--home"]), expected);
        assert_eq!(text(&["scan", "--home"]), expected);
    }
}

#[test]
fn home_flag_refuses_paths_and_other_commands() {
    for platform in [Platform::Darwin, Platform::Linux] {
        let mut e = Env::new();
        e.platform = platform;

        for args in [
            &["--home", "/home/u/proj"][..],
            &["--home", "scan"],
            &["--home", "files"],
            &["--home=/home/u"],
            &["scan", "--home", "/home/u/proj"],
            &["scan", "/home/u/proj", "--home"],
            &["scan", "--home", "~"],
            &["explore", "--home", "/home/u/proj"],
            &["explore", "~", "--home"],
            &["files", "--home"],
            &["artifacts", "--home"],
            &["plan", "--home"],
            &["targets", "--home"],
            &["disk", "--home"],
            &["version", "--home"],
        ] {
            assert_eq!(e.run(args), 2, "{args:?}: {}", e.err);
            assert!(e.out.is_empty(), "{args:?}: {}", e.out);
            assert!(!e.err.is_empty(), "{args:?}");
        }

        assert_eq!(e.run(&["explore", "--home"]), 1);
        assert!(e.err.contains(cli::EXPLORE_NEEDS_TERMINAL), "{}", e.err);
        assert_eq!(e.providers.load(std::sync::atomic::Ordering::SeqCst), 0);

        // Crossing mounts is as available as it is for an explicit path.
        let code = e.run(&["scan", "--home", "--cross-devices"]);
        assert_eq!(code, if platform == Platform::Linux { 2 } else { 0 });
    }
}

#[test]
fn explicit_scope_without_home_keeps_normal_results_and_errors() {
    for platform in [Platform::Darwin, Platform::Linux] {
        let mut e = Env::new();
        e.platform = platform;
        e.home = "relative".into();

        for command in ["files", "scan", "artifacts", "plan", "disk"] {
            assert_eq!(
                e.run(&[command, "--json", "/home/u/proj"]),
                0,
                "{command}: {}",
                e.err
            );
            assert_eq!(e.json()["schema_version"], 1);
            assert_eq!(e.run(&[command, "/missing"]), 1, "{command}");
            assert!(!e.err.contains("HOME is "));
        }

        assert_eq!(e.run(&["scan", "/home/u/Library/Messages"]), 0);
        assert!(e.out.contains("/home/u/Library/Messages"));
        assert!(!e.out.contains("~/"));
    }
}

fn bin_without_home(work: &Path) -> std::process::Command {
    let mut cmd = bin();
    // A fixed system PATH lets macOS ASan find atos without adding its own
    // startup warning to the exact stderr output under test.
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .current_dir(work);
    cmd
}

#[test]
fn explicit_artifacts_only_uses_working_directory_config_when_selected() {
    let (_dir, base) = tmp();
    let npm = base.join("scope/one");
    let go = base.join("scope/two");

    for dir in [&npm, &go] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("item"), "data").unwrap();
    }

    std::fs::create_dir_all(base.join(".config/go")).unwrap();
    std::fs::write(base.join(".npmrc"), format!("cache={}\n", npm.display())).unwrap();
    std::fs::write(
        base.join(".config/go/env"),
        format!("GOCACHE={}\n", go.display()),
    )
    .unwrap();

    for selected in [false, true] {
        let mut cmd = bin_without_home(&base);
        cmd.env("HOMEBREW_CACHE", base.join("brew"));

        if selected {
            cmd.env("NPM_CONFIG_USERCONFIG", ".npmrc")
                .env("GOENV", ".config/go/env");
        }

        let out = cmd.args(["artifacts", "--json", "scope"]).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(
            out.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["scan"]["complete"], true);
        let rows = doc["artifacts"].as_array().unwrap();
        for (path, rule) in [(&npm, "node.npm-cache"), (&go, "go.buildcache")] {
            assert_eq!(
                rows.iter()
                    .any(|row| row["path"] == path.to_str().unwrap() && row["rule"] == rule),
                selected,
                "{doc}"
            );
        }
    }
}

#[test]
fn binary_home_scope_depends_only_on_the_requested_paths() {
    let (_dir, base) = tmp();
    let work = base.join("work");
    let home = base.join("home");

    for (p, name) in [
        (&work, "cwd"),
        (&work.join("cache"), "child"),
        (&home, "at-home"),
        (&work.join("~project"), "ordinary"),
    ] {
        std::fs::create_dir_all(p).unwrap();
        std::fs::write(p.join(name), name).unwrap();
    }

    let files = |h: Option<&Path>, args: &[&str]| {
        let mut c = bin_without_home(&work);

        if let Some(h) = h {
            c.env("HOME", h);
        }

        c.args(["files", "--json", "--min-size", "0"])
            .args(args)
            .output()
            .unwrap()
    };

    let check = |out: std::process::Output, mut expected: Vec<PathBuf>| {
        assert!(out.status.success(), "{out:?}");
        assert!(out.stderr.is_empty());
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["scan"]["complete"], true);
        let mut paths: Vec<_> = doc["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| PathBuf::from(f["path"].as_str().unwrap()))
            .collect();
        paths.sort();
        expected.sort();
        assert_eq!(paths, expected);
    };

    for (h, reason) in [
        (None, "unset"),
        (Some(Path::new("")), "empty"),
        (Some(Path::new("cache")), "relative"),
    ] {
        for args in [
            &[][..],
            &[".", "~/cache"],
            &["~//cache", "."],
            &[".", "--exclude", "~"],
        ] {
            let out = files(h, args);
            assert_eq!(out.status.code(), Some(1));
            assert!(out.stdout.is_empty());
            assert_eq!(
                String::from_utf8(out.stderr).unwrap(),
                format!("sweep: HOME is {reason}. Set HOME to an absolute path.\n")
            );
        }

        check(
            files(h, &["."]),
            vec![
                work.join("cwd"),
                work.join("cache/child"),
                work.join("~project/ordinary"),
            ],
        );
        check(files(h, &["cache"]), vec![work.join("cache/child")]);
        check(
            files(h, &["~project"]),
            vec![work.join("~project/ordinary")],
        );
        check(
            files(h, &[home.to_str().unwrap()]),
            vec![home.join("at-home")],
        );
    }

    check(files(Some(&home), &[]), vec![home.join("at-home")]);
    let missing = base.join("missing");
    let out = files(Some(&missing), &[]);
    assert_eq!(out.status.code(), Some(1));
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["scan"]["complete"], false);
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains(missing.to_str().unwrap())
    );
}

#[test]
fn binary_home_flag_scans_only_the_home_directory() {
    let (_dir, base) = tmp();
    let work = base.join("work");
    let home = base.join("home");

    for p in [
        work.join("cwd"),
        home.join(".cache/app/registered"),
        home.join("Library/Caches/app/registered"),
        home.join("projects/unregistered"),
        base.join("neighbor/private"),
        base.join("moved/registered"),
    ] {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "data").unwrap();
    }

    let run = |h: Option<&Path>, args: &[&str]| {
        let mut c = bin_without_home(&work);
        c.env("XDG_CACHE_HOME", base.join("moved"));

        if let Some(h) = h {
            c.env("HOME", h);
        }

        c.args(args).output().unwrap()
    };

    let options = ["--json", "--depth", "4", "--top", "0"];
    let path = home.to_str().unwrap();
    let explicit = run(None, &[&["scan", path][..], &options].concat());
    assert!(explicit.status.success(), "{explicit:?}");
    let expected = untimed(serde_json::from_slice(&explicit.stdout).unwrap());
    assert_eq!(expected["scan"]["complete"], true);
    assert_eq!(expected["totals"]["files"], 3);

    for scope in [&["--home"][..], &["scan", "--home"]] {
        let args = [scope, &options].concat();
        let out = run(Some(&home), &args);
        assert!(out.status.success(), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        let mut doc = untimed(serde_json::from_slice(&out.stdout).unwrap());
        doc["generated_at"] = expected["generated_at"].clone();
        assert_eq!(doc, expected, "{scope:?}");

        for (h, reason) in [
            (None, "unset"),
            (Some(Path::new("")), "empty"),
            (Some(Path::new(".")), "relative"),
        ] {
            let out = run(h, &args);
            assert_eq!(out.status.code(), Some(1));
            assert!(out.stdout.is_empty(), "{out:?}");
            assert_eq!(
                String::from_utf8(out.stderr).unwrap(),
                format!("sweep: HOME is {reason}. Set HOME to an absolute path.\n")
            );
        }

        let missing = base.join("missing");
        let out = run(Some(&missing), &args);
        assert_eq!(out.status.code(), Some(1));
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["scan"]["complete"], false);
        assert_eq!(doc["roots"].as_array().unwrap().len(), 1);
        assert_eq!(doc["roots"][0]["status"], "missing");
        assert!(
            String::from_utf8(out.stderr)
                .unwrap()
                .contains(missing.to_str().unwrap())
        );
    }
}

#[test]
fn home_expansion_preserves_literal_bytes_and_suffix_globs() {
    use std::os::unix::ffi::OsStrExt;
    for (name, sibling) in [
        (&b"dev[1]"[..], "dev1"),
        (b"dev*", "developer"),
        (b"dev?", "dev1"),
        (b"dev\\x", "devx"),
        (b"dev[", "dev"),
        (b"dev]", "dev"),
        (b"dev\xff", "dev\u{fffd}"),
    ] {
        let fs = MemFs::new();
        let home = Path::new("/r").join(std::ffi::OsStr::from_bytes(name));
        let sibling = Path::new("/r").join(sibling);
        fs.mkdir_all_raw(home.join("cache").as_os_str().as_bytes())
            .file_raw(home.join("cache/a.log").as_os_str().as_bytes(), 30, 30)
            .file_raw(home.join("cache/b.txt").as_os_str().as_bytes(), 20, 20)
            .file(sibling.join("cache/a.log").to_str().unwrap(), 10, 10)
            .file("/cache/outside", 40, 40);
        let mut e = Env::with(fs);
        e.home = home.clone().into();

        for root in ["~", "~/", "~//", "~/cache", "~//cache", "~///cache"] {
            assert_eq!(
                e.run(&["files", "--min-size", "0", "--json", root]),
                0,
                "{root}: {}",
                e.err
            );
            assert_eq!(e.json()["files"].as_array().unwrap().len(), 2);
            if home.to_str().is_none() {
                assert!(e.json()["files"][0]["path_b64"].is_string());
            }
        }

        for workers in ["1", "4"] {
            for pattern in ["~/cache/*.log", "~//cache/?.log", "~///cache/[a-z].log"] {
                assert_eq!(
                    e.run(&[
                        "files",
                        "--min-size",
                        "0",
                        "--json",
                        "/r",
                        "--workers",
                        workers,
                        "--exclude",
                        pattern
                    ]),
                    0,
                    "{}",
                    e.err
                );
                let doc = e.json();
                let files = doc["files"].as_array().unwrap();
                assert_eq!(files.len(), 2, "{doc}");
                assert_eq!(
                    files[0]["path"],
                    home.join("cache/b.txt").to_string_lossy().as_ref()
                );
                assert_eq!(
                    files[1]["path"],
                    sibling.join("cache/a.log").to_str().unwrap()
                );
                assert_eq!(doc["scan"]["exclude"][0], pattern);
                assert!(files[1].get("path_b64").is_none());
            }
        }
    }
}

#[test]
fn age_options_validate_before_any_discovery_or_scan() {
    use std::sync::atomic::Ordering::SeqCst;

    for platform in [Platform::Darwin, Platform::Linux] {
        let mut e = Env::new();
        e.platform = platform;

        for route in [&[][..], &["scan"], &["files"], &["explore"]] {
            for args in [
                &["--older-than", "0h"][..],
                &["--newer-than", "1.5w"],
                &["--newer-than", "3d5h"],
                &["--older-than", "18446744073709551615w"],
                &["--older-than", "1w", "--newer-than", "7d"],
                &["--older-than", "30d", "--newer-than", "1d"],
            ] {
                let args = [route, &["--probe"], args].concat();
                assert_eq!(e.run(&args), 2, "{args:?}");
                assert!(e.out.is_empty());
                assert!(e.err.contains("--older-than") && e.err.contains("--newer-than"));
            }

            assert_eq!(e.run(&[route, &["--help"]].concat()), 0);
            assert!(e.out.contains("--older-than") && e.out.contains("--newer-than"));
        }

        for route in ["artifacts", "plan", "disk", "targets"] {
            assert_eq!(e.run(&[route, "--older-than", "1d"]), 2);
        }

        assert_eq!(e.providers.load(SeqCst), 0);
        assert_eq!(e.calls.reads.load(SeqCst), 0);
        assert_eq!(e.calls.probes.load(SeqCst), 0);
        assert_eq!(e.calls.terminal.load(SeqCst), 0);
        assert!(e.fs.opened().is_empty());
    }
}

#[test]
fn age_flags_apply_to_files_explicit_scan_and_redirected_home() {
    for platform in [Platform::Darwin, Platform::Linux] {
        let fs = MemFs::new();
        fs.file("/home/u/new/old", 50, 100)
            .set_mtime("/home/u/new/old", 1)
            .set_mtime("/home/u/new", i64::MAX)
            .file("/home/u/unknown", 5, 200)
            .set_mtime("/home/u/unknown", 0)
            .file("/home/u/future", 5, 300)
            .set_mtime("/home/u/future", i64::MAX);
        let mut e = Env::with(fs);
        e.platform = platform;
        let older = ["--older-than", "30d", "--min-size", "100", "--json"];
        assert_eq!(e.run(&[&["files"][..], &older].concat()), 0);
        let files = e.json();
        assert_eq!(files["matched"]["count"], 1);
        assert_eq!(files["files"][0]["path"], "/home/u/new/old");
        assert_eq!(files["presentation"]["unknown_mtime"], 1);

        for route in [&["--home"][..], &["scan", "/home/u"]] {
            let args = [route, &["--depth", "2"], &older].concat();
            assert_eq!(e.run(&args), 0, "{}", e.err);
            let doc = e.json();
            let children = &doc["roots"][0]["entry"]["children"];
            assert_eq!(children.as_array().unwrap().len(), 1);
            assert_eq!(children[0]["age_context"], true);
            assert_eq!(children[0]["children"][0]["name"], "old");
            assert_eq!(doc["totals"]["allocated_bytes"], 600);
        }

        assert_eq!(
            e.run(&["files", "--newer-than", "1w", "--min-size", "0", "--json"]),
            0
        );
        assert_eq!(e.json()["files"][0]["path"], "/home/u/future");
        assert_eq!(e.json()["matched"]["count"], 1);
    }
}

#[test]
fn tree_options_are_specific_to_scan_explore_and_bare_routing() {
    use std::sync::atomic::Ordering::SeqCst;

    for platform in [Platform::Darwin, Platform::Linux] {
        let mut e = Env::new();
        e.platform = platform;

        for route in [&[][..], &["scan"], &["explore"]] {
            for flags in [
                &["--age-source", "unknown"][..],
                &[
                    "--age-source",
                    "tree",
                    "--older-than",
                    "7d",
                    "--newer-than",
                    "1w",
                ],
                &["--age-source", "tree", "--age-source", "entry"],
                &["--sort", "tree"],
            ] {
                let args = [route, &["--probe"], flags].concat();
                assert_eq!(e.run(&args), 2, "{args:?}");
                assert!(e.out.is_empty());
            }

            assert_eq!(e.run(&[route, &["--help"]].concat()), 0);
            assert!(e.out.contains("--age-source") && e.out.contains("tree-modified"));
        }

        for route in ["files", "artifacts", "plan", "targets", "disk", "version"] {
            assert_eq!(e.run(&[route, "--age-source", "entry"]), 2);
            assert_eq!(e.run(&[route, "--age-source", "tree"]), 2);
            assert_eq!(e.run(&[route, "--sort", "tree-modified"]), 2);
            assert_eq!(e.run(&[route, "--help"]), 0);
            assert!(!e.out.contains("--age-source") && !e.out.contains("tree-modified"));
        }

        assert_eq!(
            e.run(&["explore", "--age-source", "tree", "--sort", "tree-modified"]),
            1
        );
        assert!(e.err.contains("interactive terminal"));
        assert_eq!(e.providers.load(SeqCst), 0);
        assert_eq!(e.calls.reads.load(SeqCst), 0);
        assert_eq!(e.calls.probes.load(SeqCst), 0);
        assert_eq!(e.calls.terminal.load(SeqCst), 0);
    }
}

#[test]
fn tree_sort_is_independent_of_age_source_and_measure() {
    for platform in [Platform::Darwin, Platform::Linux] {
        let fs = MemFs::new();
        fs.file("/home/u/archive/deep/today", 1, 1)
            .set_mtime("/home/u/archive/deep/today", i64::MAX)
            .set_mtime("/home/u/archive", 1)
            .file("/home/u/large", 50, 300)
            .set_mtime("/home/u/large", 1)
            .file("/home/u/sparse", 500, 20)
            .set_mtime("/home/u/sparse", 0);
        let mut e = Env::with(fs);
        e.platform = platform;

        for route in [&["--home", "--json"][..], &["scan", "/home/u", "--json"]] {
            let mut run = |args: &[&str]| {
                assert_eq!(e.run(&[route, args].concat()), 0, "{}", e.err);
                e.json()
            };

            let names = |doc: &serde_json::Value| {
                doc["roots"][0]["entry"]["children"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| row["name"].as_str().unwrap().to_owned())
                    .collect::<Vec<_>>()
            };

            let plain = run(&[]);
            assert_eq!(names(&plain), ["large", "sparse", "archive"]);
            assert!(plain["presentation"].get("age_source").is_none());
            assert!(plain["roots"][0]["entry"].get("tree_modified").is_none());
            let tree = run(&["--age-source", "tree"]);
            assert_eq!(names(&tree), names(&plain));
            assert_eq!(tree["presentation"]["age_source"], "tree");
            assert_eq!(tree["totals"], plain["totals"]);
            assert_eq!(
                names(&run(&["--age-source", "tree", "--sort", "logical"])),
                ["sparse", "large", "archive"]
            );
            let sorted = run(&["--sort", "tree-modified"]);
            assert_eq!(names(&sorted), ["archive", "large", "sparse"]);
            assert_eq!(sorted["presentation"]["age_source"], "entry");
            assert_eq!(sorted["presentation"]["sort"], "tree-modified");
            let recent = run(&["--sort", "tree-modified", "--newer-than", "7d"]);
            assert!(recent["roots"][0]["entry"].get("children").is_none());
            assert_eq!(recent["presentation"]["unknown_mtime"], 1);
            let recent = run(&["--age-source", "tree", "--newer-than", "7d"]);
            assert_eq!(names(&recent), ["archive"]);
            assert_eq!(recent["presentation"]["unknown_tree_mtime"], 1);
            assert!(recent["presentation"].get("unknown_mtime").is_none());
        }
    }
}
