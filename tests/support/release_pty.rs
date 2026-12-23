//! The supervisor owns the fixtures and terminal. Only the sandboxed child
//! can become the release executable, with the same PID and restrictions.
use super::*;
use crate::platform::darwin::processes::child_usage;
use std::fs;
use std::os::unix::fs::{MetadataExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::Path;

const PROFILE: &str = r#"
(version 1)
(deny default)
(import "dyld-support.sb")
(allow process-exec (literal (param "TEST") (param "SWEEP")))
(allow sysctl-read file-read-metadata file-map-executable)
(allow mach-lookup (global-name "com.apple.system.opendirectoryd.libinfo"))
(allow file-read* (subpath "/System/Library") (subpath "/usr/lib")
    (literal (param "TEST") (param "SWEEP") (param "ACCOUNT")
        "/" "/private" "/private/tmp" "/dev/null" "/dev/random" "/dev/urandom")
    (subpath "/dev/fd") (subpath (param "LAB")))
(allow file-read* file-write-data file-ioctl (literal (param "TTY")))
(allow file-write* (subpath (param "WRITABLE")))
"#;

include!("release_binary.rs");

#[path = "denial_pty.rs"]
mod denial_pty;

fn epoch_directory(path: &Path) {
    let dir = fs::File::open(path).unwrap();
    dir.set_modified(std::time::UNIX_EPOCH).unwrap();
    assert_eq!(
        dir.metadata().unwrap().created().unwrap(),
        std::time::UNIX_EPOCH
    );
}

#[test]
fn dependency_rule_honours_escapes() {
    let paths = dep_paths(r"/t/a\ b/sweep: /s/main.rs /s/with\ space.rs  /s/x\\y.rs");
    assert_eq!(
        paths,
        [
            "/t/a b/sweep:",
            "/s/main.rs",
            "/s/with space.rs",
            r"/s/x\y.rs"
        ]
        .map(PathBuf::from)
    );
    assert!(dep_paths("").is_empty());
}

#[test]
#[ignore = "sandboxed launcher, invoked by the release PTY supervisor"]
fn launch() {
    let Ok(mode) = std::env::var("SWEEP_PTY_CHILD") else {
        return;
    };
    let wd = std::env::current_dir().unwrap();
    let lab = wd.parent().unwrap();
    assert_eq!(lab.parent().unwrap(), Path::new("/private/tmp"));
    assert!(
        lab.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("sweep-pty-")
    );
    assert_eq!(wd.file_name().unwrap(), "writable");
    assert_eq!(fs::canonicalize(&wd).unwrap(), wd);
    let denied = tempfile::tempfile_in(lab).unwrap_err();
    assert_eq!(denied.kind(), std::io::ErrorKind::PermissionDenied);
    let denied = fs::OpenOptions::new()
        .write(true)
        .open(lab.join("outside"))
        .unwrap_err();
    assert_eq!(denied.kind(), std::io::ErrorKind::PermissionDenied);
    drop(tempfile::tempfile_in(&wd).unwrap());
    let mut cmd = Command::new(binary());
    cmd.env_clear()
        .env("HOME", wd.join("root"))
        .env("TMPDIR", &wd)
        .env("TERM", "xterm-256color")
        .args(["explore", "--workers", "2"]);
    match mode.as_str() {
        "one" => {
            cmd.arg("root");
        }
        "many" => {
            cmd.args(["--metadata-backend", "fstatat", "root", "other"]);
        }
        _ => panic!("unknown fixture"),
    }
    panic!("exec failed: {}", cmd.exec());
}

struct Lab {
    base: tempfile::TempDir,
    wd: PathBuf,
    sentinel: fs::Metadata,
}
impl Lab {
    fn new() -> Self {
        let base = tempfile::Builder::new()
            .prefix("sweep-pty-")
            .tempdir_in("/private/tmp")
            .unwrap();
        let wd = base.path().join("writable");
        fs::create_dir(&wd).unwrap();
        let v = rustix::fs::statfs(&wd).unwrap();
        assert!(v.f_fstypename.map(|c| c as u8).starts_with(b"apfs\0"));
        assert_eq!(
            v.f_flags & (libc::MNT_LOCAL | libc::MNT_RDONLY) as u32,
            libc::MNT_LOCAL as u32
        );
        let outside = base.path().join("outside");
        fs::write(&outside, b"untouched").unwrap();
        Self {
            base,
            wd,
            sentinel: fs::symlink_metadata(outside).unwrap(),
        }
    }
    fn check(&self) {
        let outside = self.base.path().join("outside");
        let m = fs::symlink_metadata(&outside).unwrap();
        assert_eq!(
            (m.dev(), m.ino(), m.nlink()),
            (self.sentinel.dev(), self.sentinel.ino(), 1)
        );
        assert_eq!(fs::read(outside).unwrap(), b"untouched");
    }
    fn run(&self, mode: &str, test: impl FnOnce(&mut Session)) {
        let p = Pty::open(120, 24);
        let before = tcgetattr(&p.slave).unwrap();
        let mut cmd = Command::new("/usr/bin/sandbox-exec");
        let exe = std::env::current_exe().unwrap();
        let sweep = fresh_binary();
        // Grant the account directory itself for the production identity
        // check. Never use it as a root or grant access to its descendants.
        let home = fs::canonicalize(std::env::home_dir().unwrap()).unwrap();
        assert_ne!(home, self.wd);
        for (key, path) in [
            ("LAB", self.base.path()),
            ("WRITABLE", &self.wd),
            ("TEST", &exe),
            ("SWEEP", &sweep),
            ("ACCOUNT", &home),
            ("TTY", &p.path),
        ] {
            cmd.arg("-D").arg(format!("{key}={}", path.display()));
        }
        let child = cmd
            .args(["-p", PROFILE])
            .arg(exe)
            .args([
                "--exact",
                "tui::sweep::tests::pty::release::launch",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
                "--quiet",
            ])
            .env_clear()
            .env("HOME", &self.wd)
            .env("TMPDIR", &self.wd)
            .env("SWEEP_PTY_CHILD", mode)
            .current_dir(&self.wd)
            .stdin(p.stdio())
            .stdout(p.stdio())
            .stderr(p.stdio())
            .spawn()
            .unwrap();
        let mut s = Session {
            p,
            child,
            parser: vt100::Parser::new(24, 120, 0),
            peak: None,
        };
        s.wait("? help");
        assert_ne!(modes(&before), modes(&tcgetattr(&s.p.slave).unwrap()));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(&mut s)));
        if let Err(payload) = result {
            drop(s);
            self.check();
            std::panic::resume_unwind(payload);
        }
        s.p.send(b"q");
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(status) = s.child.try_wait().unwrap() {
                assert!(status.success(), "{status}");
                break;
            }
            assert!(Instant::now() < deadline, "quit timed out");
            if let Ok(chunk) = s.p.rx.recv_timeout(Duration::from_millis(20)) {
                s.p.seen.extend(chunk);
            }
        }
        s.p.drain();
        assert_restored(&s.p, &before);
        self.check();
    }
}

struct Session {
    p: Pty,
    child: Child,
    parser: vt100::Parser,
    peak: Option<(u64, usize, i32)>,
}
impl Drop for Session {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
impl Session {
    fn until(&mut self, description: &str, cond: impl Fn(&str) -> bool) -> String {
        let end = Instant::now() + WAIT * 3;
        loop {
            let screen = self.parser.screen().contents();
            if self.p.seen.ends_with(b"\x1b[?25l") && cond(&screen) {
                return screen;
            }
            assert!(Instant::now() < end, "waiting for {description}");
            let interval = self.sample();
            if !self.receive(interval)
                && (Instant::now() >= end || self.child.try_wait().unwrap().is_some())
            {
                panic!("waiting for {description}:\n{screen}");
            }
        }
    }
    fn sample(&mut self) -> Duration {
        if let Some(peak) = self.peak.as_mut() {
            let now = child_usage(self.child.id()).unwrap();
            peak.0 = peak.0.max(now.0);
            peak.1 = peak.1.max(now.1);
            peak.2 = peak.2.max(now.2);
            Duration::from_millis(5)
        } else {
            Duration::from_millis(100)
        }
    }
    fn receive(&mut self, interval: Duration) -> bool {
        let chunk = match self.p.rx.recv_timeout(interval) {
            Ok(chunk) => chunk,
            Err(RecvTimeoutError::Timeout) => return false,
            Err(RecvTimeoutError::Disconnected) => panic!("PTY disconnected"),
        };
        self.parser.process(&chunk);
        // Keep only enough tail bytes to recognize a split frame boundary.
        self.p.seen.extend(chunk);
        self.p.seen.drain(..self.p.seen.len().saturating_sub(6));
        true
    }
    // Observe the fixture from the supervisor. ENOENT is an upper bound on
    // the first unlink, independent of the child's progress frames.
    fn first_absent(&mut self, first: &Path, start: Instant) -> Duration {
        let mut next_sample = Duration::from_millis(5);
        loop {
            match fs::symlink_metadata(first) {
                Ok(m) => assert!(m.is_file()),
                Err(e) if e.raw_os_error() == Some(libc::ENOENT) => return start.elapsed(),
                Err(e) => panic!("observing first file: {e}"),
            }
            let elapsed = start.elapsed();
            assert!(elapsed < WAIT * 3, "first file still present");
            if elapsed >= next_sample {
                next_sample = elapsed + self.sample();
            }
            self.receive(Duration::from_micros(200));
        }
    }
    fn wait(&mut self, pattern: &str) -> String {
        if matches!(pattern, "[ Cancel ]    Delete" | "Cancel    [ Delete ]") {
            // The buttons start the status row. Only the position follows.
            self.until(pattern, |s| {
                s.lines().rev().nth(1).is_some_and(|row| {
                    row.trim()
                        .strip_prefix(pattern)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
                })
            })
        } else {
            self.until(pattern, |s| s.contains(pattern))
        }
    }
    fn key(&mut self, bytes: &[u8], pattern: &str) -> String {
        self.p.send(bytes);
        self.wait(pattern)
    }
    // The first frame may have just reached the PTY. Ask for one more
    // draw before a time-sensitive key, even when the preview fits.
    fn sync(&mut self) {
        self.p.seen.clear();
        self.p.send(b"g");
        self.until("confirmation redraw", |screen| {
            let mut rows = screen.lines().rev();
            rows.next()
                .is_some_and(|k| k.contains("↑↓ scroll") && k.contains("Esc cancel"))
                && rows
                    .next()
                    .is_some_and(|buttons| buttons.contains("Cancel") && buttons.contains("Delete"))
        });
    }
    fn preview(&mut self, entries: usize) {
        self.key(b"W", "[ Cancel ]    Delete");
        self.wait(&format!(
            "{entries} {}",
            if entries == 1 { "entry" } else { "entries" }
        ));
        self.sync();
    }
    fn arm(&mut self) {
        self.key(b"\x1b[C", "Cancel    [ Delete ]");
        self.sync();
    }
    fn resize(&mut self, cols: u16, rows: u16) {
        tcsetwinsize(
            &self.p.slave,
            Winsize {
                ws_row: rows,
                ws_col: cols,
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        )
        .unwrap();
        self.parser.screen_mut().set_size(rows, cols);
        rustix::process::kill_process(
            rustix::process::Pid::from_raw(self.child.id() as i32).unwrap(),
            rustix::process::Signal::WINCH,
        )
        .unwrap();
    }
}

#[test]
#[ignore = "requires cargo build --locked --release and independently confined APFS"]
fn smoke() {
    let lab = Lab::new();
    let root = lab.wd.join("root");
    let tree = root.join("build");
    fs::create_dir_all(&tree).unwrap();
    let keep = root.join("keep");
    fs::write(&keep, b"survivor").unwrap();
    fs::hard_link(&keep, tree.join("link")).unwrap();
    fs::write(tree.join(".hidden"), [1; 16384]).unwrap();
    symlink(lab.base.path().join("outside"), tree.join("alias")).unwrap();
    epoch_directory(&tree);
    let original = fs::symlink_metadata(&keep).unwrap();
    lab.run("one", |s| {
        s.key(b" ", "1 selected");
        s.preview(4);
        s.key(b"\r", "? help");
        assert_eq!(fs::read_dir(&tree).unwrap().count(), 3);
        s.preview(4);
        s.arm();
        s.resize(40, 10);
        s.wait("[ Cancel ]    Delete");
        s.wait("Pause builds and file syncing first.");
        s.wait("A stop won't undo earlier deletions.");
        s.wait("If access is denied, Sweep may keep");
        s.wait("that branch and delete other entries.");
        s.resize(120, 24);
        s.wait("Pause builds and file syncing first. A stop won't undo earlier deletions.");
        s.sync();
        s.key(b"\r", "? help");
        assert!(tree.is_dir());
        s.preview(4);
        s.arm();
        s.key(b"\r", "4 confirmed removed");
        s.wait("Measurements refreshed");
        s.key(b"\r", "Requested locations");
        s.key(b"\r", "keep");
        s.key(b"V", "4 confirmed removed");
        s.wait("1 Overview · Enter/Esc back · q quit");
        s.key(b"1", "Requested locations");
    });
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    assert!(!tree.try_exists().unwrap());
    assert_eq!(fs::read(&keep).unwrap(), b"survivor");
    let m = fs::symlink_metadata(keep).unwrap();
    assert_eq!(
        (m.dev(), m.ino(), m.nlink()),
        (original.dev(), original.ino(), 1)
    );

    let denial = Lab::new();
    denial_pty::run(&denial.wd.join("root"), |test| denial.run("one", test));
}

/// Count directories separately so the expected operation count does not
/// come from Sweep. None of these layouts invokes a package manager.
fn workload(tree: &Path, shape: &str, files: usize) -> usize {
    let layouts = [
        "rust/target/debug/deps",
        "rust/target/debug/incremental/hash",
        "go/build/ab",
        "go/pkg/mod/example.org/mod@v1",
        "node/node_modules/pkg/lib",
        "node/dist",
        "Library/Caches/app/blobs",
        "Documents/photos",
        "Documents/.notes",
    ];
    let names = [
        "dep.rlib",
        "part.o",
        "hash-a",
        "main.go",
        "index.js",
        "bundle.map",
        "cache",
        "img.jpg",
        "note.txt",
    ];
    let mut dirs = std::collections::BTreeSet::new();
    for i in 0..files {
        let idx = i % layouts.len();
        let dir = match shape {
            "wide" => tree.to_owned(),
            "deep" => tree.join("d/".repeat(100)),
            _ => tree.join(layouts[idx]).join(format!("{:04}", i / 900)),
        };
        if !dirs.contains(&dir) {
            fs::create_dir_all(&dir).unwrap();
            for p in dir.ancestors().take_while(|p| p.starts_with(tree)) {
                dirs.insert(p.to_owned());
            }
        }
        fs::write(dir.join(format!("{i:06}-{}", names[idx])), b"x").unwrap();
    }
    files + dirs.len()
}

fn trial(s: &mut Session, tree: &Path, shape: &str, count: usize, trial: usize) {
    let pid = s.child.id();
    let base = child_usage(pid).unwrap();
    s.peak = Some(base);
    s.key(b"g ", "1 selected");
    let begin = Instant::now();
    s.key(b"W", "[ Cancel ]    Delete");
    let preview = begin.elapsed();
    s.wait(&format!("{count} entries"));
    s.sync();
    s.arm();
    // First leaf in snapshot byte order, known independently from workload().
    let first = match shape {
        "mixed" => tree.join("Documents/.notes/0000/000008-note.txt"),
        "deep" => tree.join("d/".repeat(100)).join("000000-dep.rlib"),
        "cancel" => tree.join("000000"),
        _ => tree.join("000000-dep.rlib"),
    };
    assert!(fs::symlink_metadata(&first).unwrap().is_file());
    let start = Instant::now();
    s.p.send(b"\r");
    let first_absent = s.first_absent(&first, start);
    let cancel = (shape == "cancel").then(|| {
        let at = Instant::now();
        s.p.send(b"x");
        at
    });
    s.wait("Sweep report");
    let report = Instant::now();
    let screen = s.wait("Measurements refreshed");
    let refresh = report.elapsed();
    if cancel.is_some() {
        assert!(
            screen.contains("cancelled") || screen.contains("Cancelled"),
            "{screen}"
        );
        let left = fs::read_dir(tree).unwrap().count();
        assert!(left > 0 && left < count);
        let removed = count - 1 - left;
        println!("cancellation trial {trial} removed={removed} left={left}");
        assert!(screen.contains(&format!("{removed} confirmed removed")));
        assert!(screen.contains(&format!("{} unattempted", left + 1)));
        for i in 0..count - 1 {
            let p = tree.join(format!("{i:06}"));
            assert_eq!(p.try_exists().unwrap(), i >= removed);
        }
    } else {
        assert!(
            screen.contains(&format!("{count} confirmed removed"))
                && screen.contains("Removal complete"),
            "{screen}"
        );
        assert!(!tree.try_exists().unwrap());
    }
    let jump = Instant::now();
    s.p.send(b"G");
    s.until("final operation", |view| {
        view.lines().skip(2).any(|l| {
            l.trim_end()
                .ends_with(tree.file_name().unwrap().to_str().unwrap())
        }) && !view.contains("confirmed removed")
    });
    let jump_us = jump.elapsed().as_micros();
    s.key(b"g", "confirmed removed");
    s.key(b"\r", "? help");
    let after = child_usage(pid).unwrap();
    let mut peak = s.peak.take().unwrap();
    peak.0 = peak.0.max(after.0);
    peak.1 = peak.1.max(after.1);
    peak.2 = peak.2.max(after.2);
    println!(
        "trial {shape} {trial} {count} preview_us={} first_absent_us={} execution_us={} stop_us={} refresh_us={} end_us={jump_us} base={base:?} peak={peak:?} after={after:?}",
        preview.as_micros(),
        first_absent.as_micros(),
        report.duration_since(start).as_micros(),
        cancel.map_or(0, |t| report.duration_since(t).as_micros()),
        refresh.as_micros()
    );
}

fn measure_trial(shape: &str, files: usize, i: usize) {
    let lab = Lab::new();
    let tree = lab.wd.join("root/batch");
    let count = if shape == "cancel" {
        fs::create_dir_all(&tree).unwrap();
        for n in 0..files {
            fs::write(tree.join(format!("{n:06}")), b"x").unwrap();
        }
        files + 1
    } else {
        workload(&tree, shape, files)
    };
    let keep = lab.wd.join("root/control");
    fs::write(&keep, b"keep").unwrap();
    lab.run("one", |s| trial(s, &tree, shape, count, i));
    assert_eq!(fs::read(&keep).unwrap(), b"keep");
}

#[test]
#[ignore = "one confined mixed 10,000-file trial for paired local release timings"]
fn measure_mixed_10000() {
    measure_trial("mixed", 10_000, 1);
}

#[test]
#[ignore = "full local release timings, disposable APFS, serial"]
fn measure() {
    for (shape, files) in [
        ("mixed", 100),
        ("mixed", 10000),
        ("mixed", 100000),
        ("wide", 10000),
        ("deep", 100),
        ("cancel", 10000),
    ] {
        for i in 1..=3 {
            measure_trial(shape, files, i);
        }
    }
    let lab = Lab::new();
    let root = lab.wd.join("root");
    let batches: Vec<_> = (0..20).map(|i| root.join(format!("batch{i:02}"))).collect();
    for dir in &batches {
        assert_eq!(workload(dir, "wide", 500), 501);
    }
    let keep = root.join("control");
    fs::write(&keep, b"survivor").unwrap();
    lab.run("one", |s| {
        for (i, tree) in batches.iter().enumerate() {
            trial(s, tree, "repeated", 501, i + 1);
            assert_eq!(fs::read_dir(&root).unwrap().count(), 20 - i);
            assert_eq!(fs::read(&keep).unwrap(), b"survivor");
        }
    });
}

#[test]
#[ignore = "confined release PTY input and live revalidation"]
fn buffered_input_and_stale_selection() {
    let lab = Lab::new();
    let file = lab.wd.join("root/item");
    fs::create_dir(file.parent().unwrap()).unwrap();
    fs::write(&file, b"original").unwrap();
    lab.run("one", |s| {
        s.key(b" ", "1 selected");
        s.key(b"W\x1b[C\r", "[ Cancel ]    Delete");
        s.sync();
        s.p.send(b"\x1b[200~\t\r\x1b[201~");
        s.sync();
        assert!(
            s.parser
                .screen()
                .contents()
                .contains("[ Cancel ]    Delete")
        );
        s.key(b"\r", "? help");
        s.preview(1);
        s.key(b"\x1b[C\r", "Cancel    [ Delete ]");
        s.sync();
        s.key(b"\x1b[D", "[ Cancel ]    Delete");
        s.sync();
        s.key(b"\r", "? help");
        assert_eq!(fs::read(&file).unwrap(), b"original");
        s.preview(1);
        s.key(b"\t", "Cancel    [ Delete ]");
        s.sync();
        fs::rename(&file, lab.wd.join("saved")).unwrap();
        fs::write(&file, b"replacement").unwrap();
        s.key(b"\r", "Rejected before mutation");
        s.wait("1 unattempted");
        s.wait("Measurements refreshed");
        assert_eq!(fs::read(&file).unwrap(), b"replacement");
        assert_eq!(fs::read(lab.wd.join("saved")).unwrap(), b"original");
    });
}

#[test]
#[ignore = "confined release PTY, explicit roots with fstatat"]
fn missing_roots_and_surviving_scope() {
    let lab = Lab::new();
    let root = lab.wd.join("root");
    let other = lab.wd.join("other");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("payload"), [7; 16384]).unwrap();
    epoch_directory(&root);
    fs::write(&other, b"independent").unwrap();
    let first = fs::symlink_metadata(&other).unwrap();
    lab.run("many", |s| {
        s.key(b" ", "1 selected");
        s.preview(2);
        s.arm();
        s.key(b"\r", "2 confirmed removed");
        s.wait("incomplete measurements");
        s.key(b"\r", "1 requested location is missing");
        assert!(!root.try_exists().unwrap());
        assert_eq!(first.ino(), fs::symlink_metadata(&other).unwrap().ino());
        assert_eq!(fs::read(&other).unwrap(), b"independent");
        s.key(b"g ", "1 selected");
        s.preview(1);
        s.arm();
        s.key(b"\r", "1 confirmed removed");
        s.wait("incomplete measurements");
        s.key(b"\r", "2 requested locations are missing");
        s.key(b"V", "1 confirmed removed");
    });
    assert!(!other.try_exists().unwrap());
}

#[test]
#[ignore = "confined release PTY, 256 independent marks plus overlap"]
fn independent_and_nested_marks() {
    let lab = Lab::new();
    let root = lab.wd.join("root");
    let dir = root.join("large");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(".nested"), [0; 32768]).unwrap();
    for i in 0..256 {
        fs::write(root.join(format!("file{i:03}")), b"payload").unwrap();
    }
    fs::write(root.join("survivor"), b"").unwrap();
    lab.run("one", |s| {
        s.key(&[b' '; 257], "257 selected");
        s.key(b"g\r ", "258 selected");
        s.preview(258);
        s.wait("257 roots");
        s.arm();
        s.key(b"\r", "258 confirmed removed");
        s.wait("Measurements refreshed");
        s.key(b"\r", "Requested locations");
        s.key(b"\r", "survivor");
    });
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    assert_eq!(fs::read(root.join("survivor")).unwrap(), b"");
}

#[test]
#[ignore = "confined release PTY, unsupported entry and partial permission failure"]
fn stopped_operations() {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    let lab = Lab::new();
    let tree = lab.wd.join("root/batch");
    let locked = tree.join("locked");
    fs::create_dir_all(&locked).unwrap();
    for name in ["a", "locked/b", "z"] {
        fs::write(tree.join(name), b"item").unwrap();
    }
    let socket = tree.join("socket");
    let listener = UnixListener::bind(&socket).unwrap();
    lab.run("one", |s| {
        s.key(b" ", "1 selected");
        s.key(b"W", "Sweep blocked");
        // The socket path and reason share one logical row. A long
        // fixture prefix can wrap the explanation across terminal rows.
        let blocked = s.until("unsupported socket and blocked controls", |screen| {
            let text = screen.split_whitespace().collect::<Vec<_>>().join(" ");
            text.contains(
                "/batch/socket · Only files, directories and symbolic links are supported",
            ) && text.contains("Enter/Esc return")
        });
        assert!(blocked.contains("1 selected · 1 blocked · 0 remaining"));
        assert!(!blocked.contains("Review remaining") && !blocked.contains("Delete"));
        s.key(b"\r", "? help");
    });
    assert_eq!(fs::read_dir(&tree).unwrap().count(), 4);
    drop(listener);
    fs::remove_file(socket).unwrap();
    // Group write is set, but the owner still cannot unlink. Exercise
    // a live denial that the snapshot's mode check cannot predict.
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o575)).unwrap();
    lab.run("one", |s| {
        s.key(b" ", "1 selected");
        s.preview(5);
        s.arm();
        s.key(b"\r", "Partially completed");
        s.wait("2 confirmed removed · 1 failed call · 0 skipped · 2 kept");
        s.wait("0 uncertain · 0 unattempted");
        s.wait("locked/b");
        s.wait("Measurements refreshed");
    });
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!tree.join("a").try_exists().unwrap());
    assert_eq!(fs::read(locked.join("b")).unwrap(), b"item");
    assert!(!tree.join("z").try_exists().unwrap());

    // With no write bit in any class the next scan can offer a subset
    // before calling the adapter. A read-only sibling file is removable.
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    fs::write(tree.join("z"), b"second").unwrap();
    fs::set_permissions(tree.join("z"), fs::Permissions::from_mode(0o444)).unwrap();
    lab.run("one", |s| {
        s.key(b" ", "1 selected");
        s.key(b"W", "Read-only folder");
        s.wait("s Review remaining");
        assert!(tree.join("z").is_file());
        s.key(b"s", "[ Cancel ]    Delete");
        s.wait("Kept parent");
        s.wait("1 entry · 1 root");
        s.sync();
        s.arm();
        s.key(
            b"\r",
            "1 confirmed removed · 0 failed calls · 0 uncertain · 0 unattempted",
        );
        s.wait("Measurements refreshed");
        s.wait("Read-only folder");
    });
    assert!(!tree.join("z").try_exists().unwrap());
    assert_eq!(fs::read(locked.join("b")).unwrap(), b"item");
    assert_eq!(fs::metadata(&locked).unwrap().mode() & 0o777, 0o555);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
}
