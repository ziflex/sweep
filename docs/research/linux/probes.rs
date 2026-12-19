//! External experiments on disposable fixtures. No Provider, traversal, or product entry point.
#![forbid(unsafe_code)]

use rustix::fs::{
    self as rx, AtFlags as At, CWD, Dir, Mode, OFlags as O, ResolveFlags as R,
    StatxAttributes as Attr, StatxFlags as X,
};
use rustix::io::Errno;
use serde_json::Value;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;
use sweep::platform::{ErrClass, Kind, Meta};
use sweep::storage::{ChildSpec, RootRecord, RootStatus, ScanBuilder, ScanInfo, State};
use sweep::{cli, report, scanner, testkit::MemFs};
use tempfile::tempdir;

const DIR: O = O::RDONLY.union(O::DIRECTORY).union(O::CLOEXEC);
const NOFOLLOW: At = At::SYMLINK_NOFOLLOW.union(At::NO_AUTOMOUNT);
const WANT: X = X::BASIC_STATS.union(X::BTIME).union(X::MNT_ID);

#[test]
fn b1_open_and_replacement() {
    let temp = tempdir().unwrap();
    let p = temp.path().canonicalize().unwrap();
    fs::create_dir_all(p.join("parent/leaf")).unwrap();
    fs::write(p.join("parent/leaf/item"), b"old").unwrap();
    symlink("parent", p.join("alias")).unwrap();
    let parent = p.join("alias").canonicalize().unwrap();
    assert_eq!(parent, p.join("parent"));
    let link = rx::statx(CWD, p.join("alias"), NOFOLLOW, WANT).unwrap();
    assert_eq!(
        rx::FileType::from_raw_mode(link.stx_mode.into()),
        rx::FileType::Symlink
    );
    let last = rx::openat2(CWD, p.join("alias"), DIR, Mode::empty(), R::NO_SYMLINKS);
    assert_eq!(last.unwrap_err(), Errno::LOOP);
    let path = parent.join("leaf");
    let held = rx::openat2(CWD, &path, DIR, Mode::empty(), R::NO_SYMLINKS).unwrap();
    let before = rx::fstat(&held).unwrap();
    let old_entry = rx::statat(&held, "item", NOFOLLOW).unwrap();

    // A deterministic swap between discovery and reopening. The new link even
    // reaches the original object. Identity alone would accept this change.
    fs::rename(&parent, p.join("moved")).unwrap();
    symlink("moved", &parent).unwrap();
    let lax = rx::open(&path, DIR | O::NOFOLLOW, Mode::empty()).unwrap();
    let via_link = rx::fstat(&lax).unwrap();
    assert_eq!(
        (before.st_dev, before.st_ino),
        (via_link.st_dev, via_link.st_ino)
    );
    let strict = rx::openat2(CWD, &path, DIR, Mode::empty(), R::NO_SYMLINKS);
    assert_eq!(strict.unwrap_err(), Errno::LOOP);
    fs::rename(&parent, p.join("saved-link")).unwrap();
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("item"), b"newer").unwrap();
    let replacement = rx::openat2(CWD, &path, DIR, Mode::empty(), R::NO_SYMLINKS).unwrap();
    let after = rx::fstat(&replacement).unwrap();
    assert_ne!((before.st_dev, before.st_ino), (after.st_dev, after.st_ino));
    assert_eq!(
        rx::statat(&held, "item", NOFOLLOW).unwrap().st_ino,
        old_entry.st_ino
    );
    assert_ne!(
        rx::statat(&replacement, "item", NOFOLLOW).unwrap().st_ino,
        old_entry.st_ino
    );
    println!(
        "parent resolved, final link retained, O_NOFOLLOW accepted linked ancestor with original ID, openat2 NO_SYMLINKS rejected both link cases (ELOOP), fstat distinguished real replacement, held fd stayed on old entry"
    );
}

#[test]
fn b2_boundaries_and_optional_attributes() {
    let root = rx::statx(CWD, "/", NOFOLLOW, WANT).unwrap();
    assert!(X::from_bits_retain(root.stx_mask).contains(X::MNT_ID));
    let mut same_dev_boundary = false;
    // Only fixed public mount-point metadata. No directory listing or file reads.
    for path in ["/tmp", "/proc"] {
        let x = rx::statx(CWD, path, NOFOLLOW, WANT).unwrap();
        let bits = X::from_bits_retain(x.stx_mask);
        let same_dev =
            (x.stx_dev_major, x.stx_dev_minor) == (root.stx_dev_major, root.stx_dev_minor);
        let boundary = x.stx_mnt_id != root.stx_mnt_id;
        assert!(bits.contains(X::MNT_ID));
        assert!(x.stx_attributes_mask.contains(Attr::MOUNT_ROOT));
        assert_eq!(x.stx_attributes.contains(Attr::MOUNT_ROOT), boundary);
        let no_cross = rx::openat2(CWD, path, DIR, Mode::empty(), R::NO_SYMLINKS | R::NO_XDEV);
        if boundary {
            assert_eq!(no_cross.unwrap_err(), Errno::XDEV);
            same_dev_boundary |= same_dev;
        } else {
            no_cross.unwrap();
        }
        let fd = rx::openat2(CWD, path, DIR, Mode::empty(), R::NO_SYMLINKS).unwrap();
        let on_fd = rx::statx(&fd, "", At::EMPTY_PATH, WANT).unwrap();
        assert_eq!(on_fd.stx_mnt_id, x.stx_mnt_id);
        println!(
            "{path} vs / same_device={same_dev} distinct_mount={boundary} NO_XDEV_rejected={boundary} btime_present={} mask=0x{:x}",
            bits.contains(X::BTIME),
            x.stx_mask
        );
    }
    if !same_dev_boundary {
        println!("SKIP same-device boundary control, /tmp is not a same-device mount here");
    }
    let dev = rx::statx(CWD, "/dev", NOFOLLOW, WANT).unwrap();
    let null = rx::statx(CWD, "/dev/null", NOFOLLOW, WANT).unwrap();
    for x in [dev, null] {
        assert!(X::from_bits_retain(x.stx_mask).contains(X::MNT_ID));
    }
    println!(
        "/dev/null vs /dev (metadata only) non-directory distinct_mount={} mount_root={}",
        dev.stx_mnt_id != null.stx_mnt_id,
        null.stx_attributes_mask.contains(Attr::MOUNT_ROOT)
            && null.stx_attributes.contains(Attr::MOUNT_ROOT)
    );
}

#[test]
fn b3_errors_and_descriptor_bounds() {
    let temp = tempdir().unwrap();
    let p = temp.path().canonicalize().unwrap();
    let locked = p.join("denied");
    fs::create_dir(&locked).unwrap();
    fs::write(locked.join("hidden"), b"fixture").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0)).unwrap();
    let denied = rx::openat2(CWD, &locked, DIR, Mode::empty(), R::NO_SYMLINKS);
    let child = rx::statx(CWD, locked.join("hidden"), NOFOLLOW, WANT);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(denied.unwrap_err(), Errno::ACCESS);
    assert_eq!(child.unwrap_err(), Errno::ACCESS);
    assert_eq!(
        ErrClass::from_errno(Errno::ACCESS.raw_os_error()),
        ErrClass::Permission
    );
    let many = p.join("many");
    fs::create_dir(&many).unwrap();
    let n = 2 * scanner::BATCH + 1;
    for i in 0..n {
        File::create(many.join(i.to_string())).unwrap();
    }
    let count = || fs::read_dir("/proc/self/fd").unwrap().count();
    let initial = count();
    for _ in 0..24 {
        let fd = rx::openat2(CWD, &many, DIR, Mode::empty(), R::NO_SYMLINKS).unwrap();
        let mut d = Dir::new(fd).unwrap();
        assert_eq!(count(), initial + 1);
        let mut entries = 0;
        while let Some(e) = d.read() {
            let e = e.unwrap();
            if !matches!(e.file_name().to_bytes(), b"." | b"..") {
                entries += 1;
            }
        }
        assert_eq!(entries, n);
        assert_eq!(count(), initial + 1);
    }
    assert_eq!(count(), initial);
    // A RawDir borrows its scratch buffer. Dropping it mid-buffer loses the
    // unread tail. Compare a premature drop with draining each refill.
    let lost = {
        let fd = rx::openat2(CWD, &many, DIR, Mode::empty(), R::NO_SYMLINKS).unwrap();
        let mut buf = [std::mem::MaybeUninit::uninit(); 8192];
        let mut seen = 0;
        while seen < n {
            let mut it = rx::RawDir::new(&fd, &mut buf);
            let start = seen;
            while seen - start < scanner::BATCH {
                let Some(e) = it.next() else { break };
                if !matches!(e.unwrap().file_name().to_bytes(), b"." | b"..") {
                    seen += 1;
                }
            }
            if start == seen {
                break;
            }
        }
        n - seen
    };
    let mut refills = 0;
    {
        let fd = rx::openat2(CWD, &many, DIR, Mode::empty(), R::NO_SYMLINKS).unwrap();
        let mut buf = [std::mem::MaybeUninit::uninit(); 4096];
        let mut seen = std::collections::BTreeSet::new();
        'read: loop {
            let mut it = rx::RawDir::new(&fd, &mut buf);
            loop {
                let Some(entry) = it.next() else { break 'read };
                let entry = entry.unwrap();
                let name = entry.file_name().to_bytes();
                if !matches!(name, b"." | b"..") {
                    assert!(seen.insert(name.to_owned()));
                }
                if it.is_buffer_empty() {
                    refills += 1;
                    break;
                }
            }
        }
        assert_eq!(seen.len(), n);
        assert_eq!(count(), initial + 1);
    }
    assert_eq!(count(), initial);
    println!(
        "RawDir 8 KiB dropped at {} entries lost {lost}/{n} names. Draining 4 KiB refills ({refills} total) kept {n}/{n} distinct names, fd delta +1 during and 0 after",
        scanner::BATCH
    );
    let fd = rx::openat2(CWD, &many, DIR, Mode::empty(), R::NO_SYMLINKS).unwrap();
    let mut d = Dir::new(fd).unwrap();
    let file = d
        .by_ref()
        .map(Result::unwrap)
        .find(|e| e.file_name().to_bytes() == b"0")
        .unwrap();
    fs::rename(many.join("0"), p.join("moved")).unwrap();
    let missing = rx::statx(d.fd().unwrap(), file.file_name(), NOFOLLOW, WANT);
    assert_eq!(missing.unwrap_err(), Errno::NOENT);
    assert_eq!(
        ErrClass::from_errno(Errno::NOENT.raw_os_error()),
        ErrClass::Vanished
    );
    println!(
        "mode 000 open and child lookup EACCES, listed name moved before statx ENOENT, {n} entries x 24 Dir::new passes, fd delta +1 during and 0 after"
    );
}

#[test]
fn b4_removed_directory_and_search_permission() {
    let temp = tempdir().unwrap();
    let p = temp.path().canonicalize().unwrap();
    let target = p.join("empty");
    fs::create_dir(&target).unwrap();
    let open = || rx::openat2(CWD, &target, DIR, Mode::empty(), R::NO_SYMLINKS).unwrap();
    let mut normal = Dir::new(open()).unwrap();
    let raw_fd = open();
    fs::remove_dir(&target).unwrap(); // Only this freshly created empty fixture.
    let mut buf = [std::mem::MaybeUninit::uninit(); 8192];
    let mut raw = rx::RawDir::new(&raw_fd, &mut buf);
    let err = raw.next().transpose().map(|v| v.is_none());
    let end = normal.read().transpose().map(|v| v.is_none());
    println!(
        "after rmdir first read (true means EOF) Dir={end:?}, RawDir={err:?}, fd nlink={}",
        rx::fstat(&raw_fd).unwrap().st_nlink
    );
    if matches!(err, Err(Errno::NOENT)) {
        assert_eq!(end, Ok(true));
    }

    let d = p.join("read-only");
    fs::create_dir(&d).unwrap();
    fs::write(d.join("record"), b"data").unwrap();
    fs::set_permissions(&d, fs::Permissions::from_mode(0o400)).unwrap();
    let mut names =
        Dir::new(rx::openat2(CWD, &d, DIR, Mode::empty(), R::NO_SYMLINKS).unwrap()).unwrap();
    let record = names
        .by_ref()
        .map(Result::unwrap)
        .find(|e| e.file_name().to_bytes() == b"record")
        .unwrap();
    let error = rx::statx(names.fd().unwrap(), record.file_name(), NOFOLLOW, WANT).unwrap_err();
    fs::set_permissions(&d, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(error, Errno::ACCESS);
    println!(
        "mode 0400 readdir d_type={:?}, statx denied (EACCES)",
        record.file_type()
    );
}

fn du(p: &Path, flags: &[&str]) -> u64 {
    let output = Command::new("du")
        .args(["-s", "-B1"])
        .args(flags)
        .arg("--")
        .arg(p)
        .output()
        .unwrap();
    assert!(output.status.success());
    std::str::from_utf8(&output.stdout)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn b5_flat_snapshot_against_du() {
    // A fixed list, not a filesystem walk. Compare the raw numbers independently
    // and feed this one-level snapshot into the existing builder and renderers.
    let temp = tempdir().unwrap();
    let p = temp.path().canonicalize().unwrap();
    let raw = OsStr::from_bytes(b"raw-\xff");
    fs::write(p.join("a"), vec![0xab; 6000]).unwrap();
    fs::hard_link(p.join("a"), p.join("b")).unwrap();
    fs::write(p.join(raw), b"x").unwrap();
    fs::write(p.join("esc-\x1b"), b"xy").unwrap();
    let mut sparse = File::create(p.join("sparse")).unwrap();
    sparse.seek(SeekFrom::Start((16 << 20) - 1)).unwrap();
    sparse.write_all(&[1]).unwrap();
    sparse.sync_all().unwrap();
    drop(sparse);
    symlink("a", p.join("link")).unwrap();
    symlink("absent", p.join("dangling")).unwrap();
    symlink("cycle", p.join("cycle")).unwrap();
    rx::mkfifoat(CWD, p.join("pipe"), Mode::RUSR | Mode::WUSR).unwrap();
    let fd = rx::openat2(CWD, &p, DIR, Mode::empty(), R::NO_SYMLINKS).unwrap();
    let mut rows = Vec::new();
    let names = [
        OsStr::new("."),
        OsStr::new("a"),
        OsStr::new("b"),
        OsStr::new("cycle"),
        OsStr::new("dangling"),
        OsStr::new("esc-\x1b"),
        OsStr::new("link"),
        OsStr::new("pipe"),
        raw,
        OsStr::new("sparse"),
    ];
    for name in names {
        let x = rx::statx(&fd, name, NOFOLLOW, WANT).unwrap();
        let s = rx::statat(&fd, name, NOFOLLOW).unwrap();
        let fields = X::from_bits_retain(x.stx_mask);
        assert!(fields.contains(X::BASIC_STATS | X::MNT_ID));
        let dev = rx::makedev(x.stx_dev_major, x.stx_dev_minor);
        assert_eq!(
            (dev, x.stx_ino, x.stx_nlink as u64),
            (s.st_dev, s.st_ino, s.st_nlink)
        );
        assert_eq!(
            (x.stx_size, x.stx_blocks),
            (s.st_size as u64, s.st_blocks as u64)
        );
        let kind = match rx::FileType::from_raw_mode(x.stx_mode.into()) {
            rx::FileType::RegularFile => Kind::File,
            rx::FileType::Directory => Kind::Dir,
            rx::FileType::Symlink => Kind::Symlink,
            rx::FileType::Fifo => Kind::Other,
            _ => panic!("unexpected fixture kind"),
        };
        let ns = |t: rx::StatxTimestamp| t.tv_sec * 1_000_000_000 + i64::from(t.tv_nsec);
        let m = Meta {
            dev,
            ino: x.stx_ino,
            nlink: x.stx_nlink,
            mode: x.stx_mode & 0o7777,
            kind,
            size: x.stx_size,
            allocated: x.stx_blocks * 512,
            btime: if fields.contains(X::BTIME) {
                ns(x.stx_btime)
            } else {
                0
            },
            ctime: ns(x.stx_ctime),
            atime: ns(x.stx_atime),
            mtime: ns(x.stx_mtime),
            mount_point: false,
        };
        rows.push((name.as_bytes(), m));
    }
    let a = rows[1].1;
    let b = rows[2].1;
    assert_eq!((a.id(), a.btime, a.nlink), (b.id(), b.btime, 2));
    let sp = rows.last().unwrap().1;
    assert!(sp.allocated < sp.size);
    let mut build = ScanBuilder::new();
    let root = build
        .add_tree(b"/case", &rows[0].1, State::Scanned)
        .unwrap();
    build
        .add_children(
            root,
            rows[1..].iter().map(|(name, m)| ChildSpec {
                name,
                meta: Some(m),
                kind: m.kind,
                state: State::Scanned,
            }),
        )
        .unwrap();
    let root = RootRecord {
        requested: "/case".into(),
        path: Some("/case".into()),
        status: RootStatus::Scanned,
        node: Some(root),
        issue: None,
    };
    let result = build.finish(vec![root], ScanInfo::default());
    let t = result.totals();
    let (apparent, all, once) = (
        du(&p, &["--apparent-size", "--count-links"]),
        du(&p, &["--count-links"]),
        du(&p, &[]),
    );
    let independent_sum: u64 = names
        .iter()
        .map(|n| fs::symlink_metadata(p.join(n)).unwrap().len())
        .sum();
    assert_eq!(t.logical, independent_sum);
    // GNU du versions differ on whether directory length is included.
    let own = rows[0].1.size;
    assert!(apparent == t.logical || apparent + own == t.logical);
    println!(
        "logical={} (sum of lstat lengths), du apparent={apparent}, directory size={own}",
        t.logical
    );
    assert_eq!((t.allocated, t.unique), (all, once));
    assert_eq!(all - once, a.allocated);
    let opts = report::Options {
        depth: 1,
        top: 0,
        ..Default::default()
    };
    let meta = report::Meta::new("fixture", UNIX_EPOCH);
    let scan = report::build_scan(&result, opts, &meta);
    let files = report::build_files(&result, opts, &meta);
    let mut text = vec![];
    report::write_scan_text(&scan, &mut text, &Default::default()).unwrap();
    report::write_files_text(&files, &mut text, &Default::default()).unwrap();
    assert!(!text.contains(&0x1b));
    let mut one = vec![];
    let mut two = vec![];
    report::write_json(&mut one, &scan).unwrap();
    report::write_json(&mut two, &files).unwrap();
    let tree: Value = serde_json::from_slice(&one).unwrap();
    let list: Value = serde_json::from_slice(&two).unwrap();
    for doc in [&tree, &list] {
        assert_eq!(doc["schema_version"], 1);
        assert_eq!(doc["scan"]["complete"], true);
    }
    assert_eq!(tree["totals"]["symlinks"], 3);
    assert_eq!(tree["totals"]["others"], 1);
    assert_eq!(list["matched"]["count"], 5);
    assert_eq!(
        list["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["duplicate_link"] == true)
            .count(),
        1
    );
    for items in [&tree["roots"][0]["entry"]["children"], &list["files"]] {
        assert!(
            items
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["path_b64"] == "L2Nhc2UvcmF3Lf8=")
        );
    }
    println!(
        "10 statx vs fstatat matches incl. directory. btime={}/10. sparse logical={} allocated={}. hard-link pair nlink=2 allocation={}",
        rows.iter().filter(|r| r.1.btime != 0).count(),
        sp.size,
        sp.allocated,
        a.allocated
    );
    println!(
        "ScanBuilder vs GNU du (bytes) allocated={all} unique={once}. JSON v1 scan/files, 5 regular paths, 1 duplicate, 3 links, 1 FIFO, path_b64 and text escaping OK"
    );
}

struct Run {
    code: i32,
    json: Value,
    cfg: usize,
    probes: usize,
    diagnostics: String,
}

// CLI control, not a Linux scanner. The only Provider here is stock MemFs.
fn cli_case(args: &[&str], raw_root: bool, cancelled: bool) -> Run {
    let f = Arc::new(MemFs::new());
    f.file("/case/a", 50, 4096)
        .link("/case/a", "/case/b")
        .set_btime("/case/a", 0)
        .file_raw(b"/case/raw-\xff", 7, 4096)
        .file("/denied/record", 4, 4096)
        .fail_lstat("/denied/record", Errno::ACCESS.raw_os_error())
        .file("/unreadable/child/item", 2, 4096)
        .fail_open("/unreadable/child", Errno::ACCESS.raw_os_error())
        .mount_same_device("/case/boundary")
        .file("/case/boundary/skipped", 100, 4096)
        .symlink("/link", "/case");
    let raw = OsStr::from_bytes(b"/case/raw-\xff");
    let mut argv: Vec<_> = args.iter().map(OsString::from).collect();
    if raw_root {
        argv.push(raw.into());
    }
    argv.push("--json".into());
    let cnt = Arc::new(AtomicUsize::new(0));
    let ext = Arc::new(AtomicUsize::new(0));
    let reads = cnt.clone();
    let probes = ext.clone();
    let (mut out, mut err) = (vec![], vec![]);
    let cancel = scanner::CancelToken::new();
    if cancelled {
        cancel.cancel();
    }
    let code = cli::run(
        &mut cli::Deps {
            provider: &|_| Ok(f.clone()),
            stdout: &mut out,
            stderr: &mut err,
            getenv: Arc::new(|_| None),
            read_file: Arc::new(move |_, _| {
                reads.fetch_add(1, Ordering::SeqCst);
                Ok(sweep::targets::ConfigRead::absent())
            }),
            probe: Arc::new(move |_, _| {
                probes.fetch_add(1, Ordering::SeqCst);
                None
            }),
            home: "/synthetic".into(),
            version: cli::Version::default(),
            now: UNIX_EPOCH,
            progress: false,
            interactive: false,
            cancel,
            volume_of: Arc::new(|_| panic!("volume lookup")),
            volumes: &|| panic!("volume list"),
            tui: sweep::tui::TuiSlot::new(),
            terminal_fd: &|| panic!("terminal"),
        },
        &argv,
    );
    let json = serde_json::from_slice(&out).unwrap();
    Run {
        code,
        json,
        cfg: cnt.load(Ordering::SeqCst),
        probes: ext.load(Ordering::SeqCst),
        diagnostics: String::from_utf8(err).unwrap(),
    }
}

#[test]
fn c1_command_dependencies_and_identity() {
    for cmd in ["scan", "files", "artifacts", "plan"] {
        let r = cli_case(&[cmd, "/case"], false, false);
        assert_eq!(r.code, 0);
        assert_eq!(r.json["schema_version"], 1);
        assert_eq!(r.json["kind"], cmd);
        assert_eq!(r.probes, 0);
        assert_eq!(r.cfg == 0, matches!(cmd, "scan" | "files"));
        println!(
            "explicit {cmd} config callbacks={} tool callbacks={}",
            r.cfg, r.probes
        );
    }
    let mut runs = vec![];
    for workers in ["1", "4", "8"] {
        let mut doc = cli_case(
            &["scan", "/case", "/case", "/case/b", "--workers", workers],
            false,
            false,
        )
        .json;
        assert_eq!(doc["roots"][1]["status"], "duplicate");
        assert_eq!(doc["roots"][2]["status"], "covered");
        assert_eq!(doc["roots"][2]["entry"]["path"], "/case/b");
        assert_eq!(doc["roots"][2]["entry"]["unique_bytes"], 0);
        assert!(doc["roots"][2]["entry"].get("created_at").is_none());
        assert_eq!(doc["scan"]["complete"], true);
        assert_eq!(doc["totals"]["allocated_bytes"], 12288);
        assert_eq!(doc["totals"]["unique_bytes"], 8192);
        assert_eq!(doc["totals"]["skipped"], 1);
        for k in ["workers", "duration_ms", "started_at"] {
            doc["scan"].as_object_mut().unwrap().remove(k);
        }
        runs.push(doc);
    }
    assert!(runs.windows(2).all(|pair| pair[0] == pair[1]));
    let raw = cli_case(&["scan"], true, false);
    assert_eq!(raw.code, 0);
    assert_eq!(raw.json["roots"][0]["path_b64"], "L2Nhc2UvcmF3Lf8=");
    let link = cli_case(&["scan", "/link"], false, false);
    assert_eq!(link.json["issues"]["by_class"]["warning"], 1);
    assert_eq!(
        link.json["issues"]["items"][0]["class"],
        "symlink_not_followed"
    );
    assert_eq!(link.json["totals"]["files"], 0);
    println!(
        "MemFs 1/4/8 workers agree after workers/time removal, weak hard links, duplicate and covered roots, mount skip, final link warning and non-UTF-8 argv OK"
    );
}

#[test]
fn c2_missing_metadata_and_cancel() {
    let scan = cli_case(&["scan", "/denied"], false, false);
    let files = cli_case(&["files", "/denied", "--min-size", "0"], false, false);
    for r in [&scan, &files] {
        assert_eq!(r.code, 0);
        assert_eq!(r.json["scan"]["complete"], false);
        assert_eq!(r.json["issues"]["by_class"]["permission_denied"], 1);
        assert!(r.diagnostics.contains("incomplete"));
    }
    let entry = &scan.json["roots"][0]["entry"]["children"][0];
    assert_eq!(entry["state"], "unreadable");
    assert_eq!(entry["complete"], false);
    assert_eq!(scan.json["totals"]["lower_bound"], true);
    assert_eq!(files.json["matched"]["count"], 1);
    let row = &files.json["files"][0];
    assert_eq!(row["logical_bytes"], 0);
    assert_eq!(row["allocated_bytes"], 0);
    assert!(row.get("state").is_none());
    println!(
        "MemFs EACCES on 4-byte regular file. scan entry state={}, files --min-size 0 row={row}, both incomplete with issue and exit 0",
        entry["state"]
    );
    let dir = cli_case(&["scan", "/unreadable"], false, false);
    assert_eq!(dir.json["totals"]["unreadable"], 1);
    assert_eq!(dir.json["totals"]["lower_bound"], true);
    let missing = cli_case(&["scan", "/absent"], false, false);
    assert_eq!(missing.code, 1);
    assert_eq!(missing.json["roots"][0]["status"], "missing");
    let partial = cli_case(&["scan", "/case"], false, true);
    assert_eq!(partial.code, 130);
    assert_eq!(partial.json["scan"]["interrupted"], true);
    assert_eq!(partial.json["scan"]["complete"], false);
    println!(
        "MemFs denied directory lower bound, missing root exit 1, pre-cancelled token interrupted JSON exit 130"
    );
}
