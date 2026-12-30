//! Report tests ported from the Go prototype (`internal/report/report_test.go`),
//! including its two golden JSON documents, which must match byte for byte.
#![allow(clippy::disallowed_methods)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use sweep::platform::Kind;
use sweep::report::{self, Meta, Options, SortKey, TextOptions};
use sweep::scanner::{CancelToken, Engine, ScanOptions};
use sweep::storage::ScanResult;
use sweep::testkit::MemFs;

const FIXED_NOW: u64 = 1_796_551_200; // 2026-12-06T10:00:00Z

fn now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(FIXED_NOW)
}

fn meta() -> Meta {
    let mut m = Meta::new("test", now());
    m.params.workers = 4;
    m
}

fn scan_fs(fs: MemFs, roots: &[&str]) -> ScanResult {
    let o = ScanOptions::new(roots.iter().map(PathBuf::from).collect());
    Engine::new(Arc::new(fs), 4)
        .scan(&o, &CancelToken::new(), None)
        .unwrap()
        .with_timing(now(), Duration::from_millis(1500))
}

fn fixture() -> MemFs {
    let m = MemFs::new();
    m.file("/data/big.bin", 5_000_000, 5_001_000)
        .file("/data/a/mid.bin", 2_000_000, 2_001_000)
        .file("/data/a/deep/small.txt", 10, 4096)
        .file("/data/b/tie1", 1000, 4096)
        .file("/data/b/tie2", 1000, 4096)
        .file("/data/ünï cödé/日本語 file.txt", 7, 4096)
        .file("/data/secret/f", 1, 4096)
        .fail_open("/data/secret", libc::EPERM)
        .file("/data/h1", 100, 8192)
        .link("/data/h1", "/data/a/h2");
    m
}

fn json<T: serde::Serialize>(v: &T) -> String {
    let mut out = Vec::new();
    report::write_json(&mut out, v).unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(
        out == json_in_memory(v),
        "streaming changed the document:\n{out}"
    );
    out
}

/// The writer `write_json` replaced: the whole document as one string, then
/// Go's two escapes. Every report in this suite is compared with it.
fn json_in_memory<T: serde::Serialize>(v: &T) -> String {
    let mut s = serde_json::to_string_pretty(v)
        .unwrap()
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    s.push('\n');
    s
}

fn text_scan(r: &report::ScanReport, home: Option<&str>) -> String {
    let mut out = Vec::new();
    report::write_scan_text(
        r,
        &mut out,
        &TextOptions {
            home: home.map(PathBuf::from),
        },
    )
    .unwrap();
    String::from_utf8(out).unwrap()
}

fn names(r: &report::ScanReport) -> String {
    r.roots[0]
        .entry
        .as_ref()
        .unwrap()
        .children
        .iter()
        .map(|c| c.name)
        .collect::<Vec<_>>()
        .join(",")
}

#[test]
fn fifo_reports_are_identical_to_other_special_entries() {
    compare_special_reports(MemFs::fifo);
}

#[test]
fn socket_reports_are_identical_to_other_special_entries() {
    compare_special_reports(MemFs::socket);
}

fn compare_special_reports(special: for<'a> fn(&'a MemFs, &str) -> &'a MemFs) {
    let render = |create: for<'a> fn(&'a MemFs, &str) -> &'a MemFs| {
        let fs = MemFs::new();
        fs.mkdir_all("/data");
        create(&fs, "/data/input.c");

        fs.link("/data/input.c", "/direct");
        let res = scan_fs(fs, &["/data", "/direct"]);
        // Per-kind counts cover descendants. The direct root still has
        // its own entry and contributes its bytes.
        assert_eq!(res.totals().others, 1);
        assert_eq!(res.totals().files, 0);
        let report = report::build_scan(
            &res,
            Options {
                depth: 1,
                ..Options::default()
            },
            &meta(),
        );
        assert_eq!(report.roots[1].entry.as_ref().unwrap().kind, "other");
        let doc = json(&report);
        let value: serde_json::Value = serde_json::from_str(&doc).unwrap();
        assert_eq!(value["schema_version"], 1);
        (doc, text_scan(&report, None))
    };

    assert_eq!(render(special), render(MemFs::other));
}

#[test]
fn depth_top_min_size_are_view_only() {
    let res = scan_fs(fixture(), &["/data"]);
    let full = *res.totals();
    let r0 = report::build_scan(
        &res,
        Options {
            depth: 0,
            ..Options::default()
        },
        &meta(),
    );
    assert!(
        r0.roots[0].entry.as_ref().unwrap().children.is_empty(),
        "depth 0 must list no children"
    );
    let r1 = report::build_scan(
        &res,
        Options {
            depth: 1,
            top: 2,
            ..Options::default()
        },
        &meta(),
    );
    let e = r1.roots[0].entry.as_ref().unwrap();
    assert_eq!((e.children.len(), e.children_omitted), (2, 4));
    assert_eq!(names(&r1), "big.bin,a");
    let r3 = report::build_scan(
        &res,
        Options {
            depth: 3,
            ..Options::default()
        },
        &meta(),
    );
    assert!(
        r3.roots[0]
            .entry
            .as_ref()
            .unwrap()
            .children
            .iter()
            .nth(1)
            .is_some_and(|a| !a.children.is_empty())
    );
    for r in [&r0, &r1, &r3] {
        assert_eq!(
            (r.totals.allocated_bytes, r.totals.files),
            (full.allocated, full.files),
            "presentation changed totals"
        );
    }
    let rm = report::build_scan(
        &res,
        Options {
            depth: 1,
            min_size: 1_000_000,
            ..Options::default()
        },
        &meta(),
    );
    assert_eq!(
        names(&rm),
        "big.bin,a,secret",
        "unreadable dir must stay visible"
    );
}

#[test]
fn repeated_scan_renders_preserve_nested_order_and_omissions() {
    let fs = MemFs::new();
    fs.file("/r/tiny", 1, 512)
        .file("/r/wide/z-largest", 1, 8192);

    for i in 0..128 {
        fs.file(&format!("/r/wide/item-{i:03}"), 1, 4096);
    }

    let res = scan_fs(fs, &["/r"]);
    let opts = Options {
        depth: 2,
        top: 3,
        min_size: 4096,
        ..Options::default()
    };
    let report = report::build_scan(&res, opts, &meta());
    let doc = json(&report);
    let text = text_scan(&report, None);

    let parsed: serde_json::Value = serde_json::from_str(&doc).unwrap();
    let root = &parsed["roots"][0]["entry"];
    let wide = &root["children"][0];
    let names: Vec<_> = wide["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["z-largest", "item-000", "item-001"]);
    assert_eq!(root["children_omitted"], 1);
    assert_eq!(root["omitted_allocated_bytes"], 512);
    assert_eq!(wide["children_omitted"], 126);
    assert_eq!(wide["omitted_allocated_bytes"], 126 * 4096);
    assert_eq!(parsed["totals"]["files"], 130);
    assert_eq!(parsed["totals"]["allocated_bytes"], 512 + 8192 + 128 * 4096);

    let mut lines = text.lines();

    for name in names {
        assert!(lines.any(|line| line.ends_with(name)), "{text}");
    }

    assert!(text.contains("... 126 more") && text.contains("... 1 more"));
    assert!(!text.contains("tiny") && !text.contains("item-002"));
    assert_eq!(text_scan(&report, None), text);
    assert_eq!(json(&report), doc);
}

#[test]
fn debugging_a_scan_does_not_expand_children() {
    let res = scan_fs(fixture(), &["/data"]);
    let report = report::build_scan(&res, full_tree(), &meta());
    let debug = format!("{report:?}");
    assert!(!debug.contains("big.bin") && !debug.contains("small.txt"));
}

#[test]
fn sorting_deterministic() {
    let res = scan_fs(fixture(), &["/data"]);
    for _ in 0..5 {
        let r = report::build_scan(
            &res,
            Options {
                depth: 1,
                ..Options::default()
            },
            &meta(),
        );
        assert_eq!(names(&r), "big.bin,a,b,h1,ünï cödé,secret");
    }
    let r = report::build_scan(
        &res,
        Options {
            depth: 1,
            sort: SortKey::Logical,
            ..Options::default()
        },
        &meta(),
    );
    assert_eq!(names(&r), "big.bin,a,b,h1,ünï cödé,secret");
}

#[test]
fn incomplete_is_explicit() {
    let res = scan_fs(fixture(), &["/data"]);
    let r = report::build_scan(
        &res,
        Options {
            depth: 1,
            ..Options::default()
        },
        &meta(),
    );
    assert!(!r.scan.complete && r.totals.lower_bound && r.totals.unreadable == 1);
    let e = r.roots[0].entry.as_ref().unwrap();
    let secret = e.children.iter().find(|c| c.name == "secret").unwrap();
    assert_eq!(secret.state, "unreadable");
    assert!(!secret.complete);
    assert_eq!(r.issues.total, 1);
    assert_eq!(r.issues.by_class.get("operation_not_permitted"), Some(&1));
    let out = text_scan(&r, None);
    for want in [
        "INCOMPLETE",
        "[unreadable]",
        "≥",
        "EPERM",
        "narrower",
        "TOTAL",
    ] {
        assert!(out.contains(want), "text output lacks {want:?}:\n{out}");
    }
}

#[test]
fn missing_root_rendering() {
    let res = scan_fs(fixture(), &["/nope", "/data"]);
    let r = report::build_scan(&res, Options::default(), &meta());
    assert_eq!(r.roots[0].status, "missing");
    assert!(r.roots[0].entry.is_none() && r.roots[0].error.is_some());
    assert!(text_scan(&r, None).contains("[missing]"));
}

#[test]
fn overlap_and_hard_link_totals() {
    let res = scan_fs(fixture(), &["/data", "/data/a"]);
    let r = report::build_scan(&res, Options::default(), &meta());
    assert_eq!(r.roots[1].status, "covered");
    let single = scan_fs(fixture(), &["/data"]);
    let single = report::build_scan(&single, Options::default(), &meta());
    assert_eq!(r.totals, single.totals, "overlap inflated totals");
    assert!(
        r.totals.unique_bytes < r.totals.allocated_bytes,
        "hard link not deduplicated in unique bytes"
    );
    let out = text_scan(&r, None);
    assert!(
        out.contains("inside another requested location") && out.contains("unique"),
        "{out}"
    );
}

#[test]
fn files_counts_measured_paths_before_top_in_both_sort_orders() {
    let fs = MemFs::new();
    fs.file("/r/a-denied", 4, 4096)
        .fail_lstat("/r/a-denied", libc::EACCES)
        .file("/r/ordinary", 2048, 4096)
        .file("/r/one/file", 1024, 8192)
        .link("/r/one/file", "/r/two/file")
        .file("/r/sparse", 4096, 0);
    let scan = scan_fs(fs, &["/r"]);
    let (one, two, ordinary, sparse) = ("/r/one/file", "/r/two/file", "/r/ordinary", "/r/sparse");
    for (sort, expected) in [
        (SortKey::Allocated, [one, two, ordinary, sparse]),
        (SortKey::Logical, [sparse, ordinary, one, two]),
    ] {
        let build = |min_size, top| {
            report::build_files(
                &scan,
                Options {
                    min_size,
                    top,
                    sort,
                    ..Options::default()
                },
                &meta(),
            )
        };
        let all = build(0, 0);
        let paths: Vec<_> = all.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, expected);
        for f in &all.files {
            assert_eq!(f.duplicate_link, f.path == two);
        }
        let first = build(0, 1);
        assert_eq!(first.files.len(), 1);
        assert_eq!(first.files[0].path, expected[0]);
        assert_eq!(first.matched.count, 4);
        assert_eq!(first.matched.allocated_bytes, 20480);
        let positive = build(1, 0);
        assert_eq!(positive.matched.count, 3);
        assert!(positive.files.iter().all(|f| f.path != sparse));
    }
}

#[test]
fn files_report() {
    let res = scan_fs(fixture(), &["/data"]);
    let r = report::build_files(
        &res,
        Options {
            min_size: 5000,
            top: 2,
            ..Options::default()
        },
        &meta(),
    );
    assert_eq!(r.matched.count, 4);
    let paths: Vec<_> = r.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["/data/big.bin", "/data/a/mid.bin"]);
    let all = report::build_files(
        &res,
        Options {
            min_size: 5000,
            ..Options::default()
        },
        &meta(),
    );
    // a/h2 comes first in sorted traversal order and owns the bytes.
    assert_eq!(all.files[3].path, "/data/h1");
    assert!(all.files[3].duplicate_link && all.files[3].nlink == 2 && !all.files[2].duplicate_link);
    let mut out = Vec::new();
    report::write_files_text(&all, &mut out, &TextOptions::default()).unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("hard link"), "{out}");
    assert!(out.contains("2024-01-0"), "local date column: {out}");
    // `files` is never null.
    let none = report::build_files(
        &res,
        Options {
            min_size: u64::MAX / 2,
            ..Options::default()
        },
        &meta(),
    );
    assert!(json(&none).contains("\"files\": []"));
}

#[test]
fn invalid_utf8_paths_and_escaped_names() {
    let m = MemFs::new();
    m.mkdir_all("/r")
        .file_raw(b"/r/bad\xff\xfename", 1, 4096)
        .file("/r/line\nbreak\x1b[31m", 1, 4096);
    let res = scan_fs(m, &["/r"]);
    let r = report::build_scan(
        &res,
        Options {
            depth: 1,
            ..Options::default()
        },
        &meta(),
    );
    let e = r.roots[0].entry.as_ref().unwrap();
    let bad = e
        .children
        .iter()
        .find(|c| !c.path_b64.is_empty())
        .expect("invalid UTF-8 path carried as path_b64");
    assert_eq!(bad.path_b64, "L3IvYmFk//5uYW1l");
    assert_eq!(bad.path, "/r/bad\u{FFFD}\u{FFFD}name");
    let j = json(&r);
    serde_json::from_str::<serde_json::Value>(&j).unwrap();
    let out = text_scan(&r, None);
    assert!(
        !out.contains("\x1b[31m") && !out.contains("line\nbreak"),
        "control characters leaked: {out:?}"
    );
    assert!(out.contains(r#""bad\xff\xfename""#), "{out}");
}

#[test]
fn unicode_and_whitespace_text() {
    let res = scan_fs(fixture(), &["/data"]);
    let r = report::build_scan(
        &res,
        Options {
            depth: 2,
            ..Options::default()
        },
        &meta(),
    );
    let out = text_scan(&r, None);
    assert!(
        out.contains("日本語 file.txt") && out.contains("ünï cödé"),
        "{out}"
    );
}

#[test]
fn home_abbreviation_respects_path_boundaries() {
    let m = MemFs::new();
    m.file("/home/u/.cache/x", 1, 4096)
        .file("/home/user2/x", 1, 4096);
    let res = scan_fs(m, &["/home/u/.cache", "/home/user2"]);
    let out = text_scan(
        &report::build_scan(&res, Options::default(), &meta()),
        Some("/home/u"),
    );
    assert!(out.contains("~/.cache"), "{out}");
    assert!(
        out.contains("/home/user2") && !out.contains("~ser2"),
        "{out}"
    );
}

#[test]
fn issues_are_capped_and_ordered() {
    let m = MemFs::new();
    for i in 0..250 {
        m.file(&format!("/x/d{i:03}/f"), 1, 1)
            .fail_open(&format!("/x/d{i:03}"), libc::EACCES);
    }

    let res = scan_fs(m, &["/x"]);
    let r = report::build_scan(&res, Options::default(), &meta());
    assert_eq!(
        (r.issues.total, r.issues.items.len(), r.issues.truncated),
        (250, 200, true)
    );
    assert_eq!(r.issues.items[0].path, "/x/d000");
    assert_eq!(r.issues.items[0].message, "open: permission denied");
}

#[test]
fn root_symlink_is_reported_not_followed() {
    let m = MemFs::new();
    m.file("/real/f", 1, 4096).symlink("/link", "/real");
    let res = scan_fs(m, &["/link"]);
    let r = report::build_scan(
        &res,
        Options {
            depth: 1,
            ..Options::default()
        },
        &meta(),
    );
    let e = r.roots[0].entry.as_ref().unwrap();
    assert_eq!(
        (e.kind, r.roots[0].status),
        (Kind::Symlink.as_str(), "scanned")
    );
    assert!(r.roots[0].error.is_none(), "the root itself was scanned");
    let it = &r.issues.items[0];
    assert_eq!(
        (it.path.as_str(), it.op, it.class, it.warning),
        ("/link", "resolve", "symlink_not_followed", true)
    );
    assert_eq!(r.issues.by_class.get("warning"), Some(&1));
    assert!(
        r.scan.complete,
        "a warning does not make the scan incomplete"
    );
}

/// Whether `UPDATE_GOLDEN` may rewrite `name`. The `go-*` documents were
/// produced by the Go prototype and are the compatibility reference
/// (docs/json-output.md). A difference there is a regression in the code,
/// never a file to regenerate.
fn rewritable(name: &str) -> bool {
    !name.starts_with("go-")
}

fn golden(name: &str, got: &str) {
    let path = format!("{}/tests/golden/{name}", env!("CARGO_MANIFEST_DIR"));

    let hint = if rewritable(name) {
        if std::env::var_os("UPDATE_GOLDEN").is_some() {
            std::fs::write(&path, got).unwrap();
        }

        "UPDATE_GOLDEN=1 to rewrite"
    } else {
        "the Go compatibility reference is never rewritten: fix the output"
    };

    let want = std::fs::read_to_string(&path).unwrap();
    assert!(
        got == want,
        "{name} differs from golden ({hint})\n--- got ---\n{got}"
    );
}

#[test]
fn the_go_reference_goldens_are_never_rewritten() {
    let dir = format!("{}/tests/golden", env!("CARGO_MANIFEST_DIR"));
    let mut reference = Vec::new();

    for entry in std::fs::read_dir(dir).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();

        if !rewritable(&name) {
            reference.push(name);
        }
    }

    reference.sort();
    assert_eq!(reference, ["go-files.golden.json", "go-scan.golden.json"]);
    assert!(rewritable("scan.golden.txt") && rewritable("disk.golden.json"));
}

/// The Go prototype's golden documents, unchanged: same fixture, same bytes.
#[test]
fn scan_json_matches_go_golden() {
    let res = scan_fs(fixture(), &["/data", "/missing"]);
    let r = report::build_scan(
        &res,
        Options {
            depth: 2,
            top: 4,
            ..Options::default()
        },
        &meta(),
    );
    golden("go-scan.golden.json", &json(&r));
}

#[test]
fn files_json_matches_go_golden() {
    let res = scan_fs(fixture(), &["/data"]);
    let r = report::build_files(
        &res,
        Options {
            min_size: 5000,
            top: 3,
            ..Options::default()
        },
        &meta(),
    );
    golden("go-files.golden.json", &json(&r));
}

fn full_tree() -> Options {
    Options {
        depth: usize::MAX,
        ..Options::default()
    }
}

/// Names that need escapes, at the start, in the middle and at the end of a
/// string and next to other escapes. U+2027 and `€` share leading bytes with
/// the two separators but stay as they are.
fn awkward_names() -> MemFs {
    let m = MemFs::new();
    m.mkdir_all("/r")
        .file("/r/\u{2028}\u{2029}", 1, 4096)
        .file("/r/a\u{2028}b\u{2029}", 2, 4096)
        .file("/r/\u{2029}\"\\\n\u{2028}\t<&>", 3, 4096)
        .file("/r/\u{2027}€ 日本語 \u{7f}\x01", 4, 4096)
        .file("/r/dir\u{2028}/\u{2028}", 5, 4096)
        .file_raw(b"/r/bad\xff\xe2\x80", 6, 4096)
        .file_raw(b"/r/\xe2\x80\xa8\xfe", 7, 4096);
    m
}

#[test]
fn streamed_json_escapes_line_separators_and_invalid_utf8() {
    let res = scan_fs(awkward_names(), &["/r"]);
    let doc = json(&report::build_scan(&res, full_tree(), &meta()));
    assert!(!doc.contains(['\u{2028}', '\u{2029}']));

    for want in [
        r#""name": "\u2028\u2029""#,
        r#""name": "a\u2028b\u2029""#,
        r#""name": "\u2029\"\\\n\u2028\t<&>""#,
        r#""path": "/r/dir\u2028/\u2028""#,
        "\"name\": \"\u{2027}€ 日本語 \u{7f}\\u0001\"",
        "\"name\": \"bad\u{FFFD}\u{FFFD}\u{FFFD}\"",
        "\"name\": \"\\u2028\u{FFFD}\"",
    ] {
        assert!(doc.contains(want), "no {want} in:\n{doc}");
    }

    let parsed: serde_json::Value = serde_json::from_str(&doc).unwrap();
    let children = parsed["roots"][0]["entry"]["children"].as_array().unwrap();
    assert!(children.iter().any(|c| c["name"] == "a\u{2028}b\u{2029}"));

    let files = report::build_files(&res, Options::default(), &meta());
    assert_eq!(json(&files).matches(r"\u2028").count(), 6);
}

#[test]
fn streamed_json_of_empty_and_unusual_documents() {
    // Missing default targets are not roots, so nothing is left to list.
    let mut m = meta();
    m.default_targets = true;
    let res = scan_fs(MemFs::new(), &["/missing"]);
    let doc = json(&report::build_scan(&res, full_tree(), &m));
    assert!(doc.contains("\"roots\": [],") && doc.ends_with("\n}\n"));
    let doc = json(&report::build_files(&res, Options::default(), &m));
    assert!(doc.contains("\"files\": [],"));

    let fs = MemFs::new();
    fs.mkdir_all("/empty");
    let res = scan_fs(fs, &["/empty"]);
    let doc = json(&report::build_scan(&res, full_tree(), &meta()));
    assert!(!doc.contains("children"));

    // Containers no report nests this way today, and separators in keys.
    let value = serde_json::json!({
        "": [], "\u{2028}": {}, "nested": [[], {}, [[1, -2.5, null]], {"\u{2029}k": "\u{2029}"}],
    });
    json(&value);
    json(&"\u{2028}");
}

/// Accepts `limit` bytes, then fails. Records what a caller must not do.
struct Limited {
    limit: usize,
    kind: std::io::ErrorKind,
    bytes: Vec<u8>,
    largest: usize,
    failures: usize,
    flushes: usize,
}

impl Limited {
    fn new(limit: usize, kind: std::io::ErrorKind) -> Limited {
        Limited {
            limit,
            kind,
            bytes: Vec::new(),
            largest: 0,
            failures: 0,
            flushes: 0,
        }
    }
}

impl std::io::Write for Limited {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let room = self.limit - self.bytes.len();
        self.largest = self.largest.max(buf.len());

        if room == 0 {
            self.failures += 1;
            return Err(std::io::Error::new(self.kind, "device full"));
        }

        self.bytes.extend_from_slice(&buf[..buf.len().min(room)]);
        Ok(buf.len().min(room))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.flushes += 1;
        Ok(())
    }
}

#[test]
fn caller_observes_a_buffered_write_failure_on_flush() {
    use std::io::{BufWriter, ErrorKind, Write};

    let res = scan_fs(fixture(), &["/data"]);
    let report = report::build_scan(&res, full_tree(), &meta());
    let doc = json_in_memory(&report);
    let sink = Limited::new(doc.len() - 1, ErrorKind::StorageFull);
    let mut out = BufWriter::with_capacity(doc.len() + 1, sink);

    report::write_json(&mut out, &report).unwrap();
    assert!(out.get_ref().bytes.is_empty());
    assert_eq!(out.buffer(), doc.as_bytes());

    let error = out.flush().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::StorageFull);
    let (sink, pending) = out.into_parts();
    assert_eq!(sink.failures, 1);
    assert_eq!(pending.unwrap(), b"\n");
}

#[test]
fn a_failed_write_ends_the_document_and_keeps_its_error() {
    use std::io::ErrorKind::{BrokenPipe, StorageFull};

    let m = MemFs::new();

    for i in 0..500 {
        m.file(&format!("/data/d{}/file-{i:03}", i % 7), i, 4096);
    }

    let res = scan_fs(m, &["/data"]);
    let r = report::build_scan(&res, full_tree(), &meta());
    let doc = json(&r);
    let len = doc.len();
    assert!(len > 3 * 64 * 1024, "{len} bytes do not outgrow the buffer");

    // Within the first chunk, later while serializing, and in the tail down
    // to the final newline.
    for limit in [0, 1, 65_536, 65_537, 2 * 65_536 + 9, len - 2, len - 1] {
        for kind in [StorageFull, BrokenPipe] {
            let mut w = Limited::new(limit, kind);
            let error = report::write_json(&mut w, &r).unwrap_err();
            assert_eq!(
                (error.kind(), error.to_string()),
                (kind, "device full".into())
            );
            assert!(
                w.bytes == doc.as_bytes()[..limit],
                "not a prefix at {limit}"
            );
            assert_eq!((w.failures, w.flushes), (1, 0), "limit {limit}");
        }
    }

    let mut w = Limited::new(len, StorageFull);
    report::write_json(&mut w, &r).unwrap();
    assert!(w.bytes == doc.as_bytes());
    assert_eq!((w.failures, w.flushes), (0, 0), "flushing is the caller's");
    assert!(w.largest <= 64 * 1024, "wrote {} bytes at once", w.largest);
}

/// No report type can fail to serialize. If one ever does, the document is
/// already partly written: the error must surface and nothing may follow.
#[test]
fn a_serialization_error_can_leave_part_of_the_document() {
    struct Item(usize);

    impl serde::Serialize for Item {
        fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            if self.0 == 0 {
                return Err(serde::ser::Error::custom("item rejected"));
            }

            s.serialize_str("a string long enough to fill the buffer")
        }
    }

    for (items, partial) in [(1, false), (10_000, true)] {
        let v: Vec<Item> = (0..=items).rev().map(Item).collect();
        let mut w = Limited::new(usize::MAX, std::io::ErrorKind::Other);
        let error = report::write_json(&mut w, &v).unwrap_err();
        assert_eq!(error.to_string(), "item rejected");
        assert_ne!(error.kind(), std::io::ErrorKind::BrokenPipe);
        assert_eq!(!w.bytes.is_empty(), partial);
        assert!(serde_json::from_slice::<serde_json::Value>(&w.bytes).is_err());
        assert_eq!(w.flushes, 0);
    }
}

#[test]
fn json_schema_shape() {
    let res = scan_fs(fixture(), &["/data"]);
    let v: serde_json::Value = serde_json::from_str(&json(&report::build_scan(
        &res,
        Options {
            depth: 1,
            ..Options::default()
        },
        &meta(),
    )))
    .unwrap();
    assert_eq!(v["schema_version"], 1);
    assert_eq!(v["kind"], "scan");
    assert_eq!(v["scan"]["follow_symlinks"], false);
    for k in [
        "tool",
        "generated_at",
        "scan",
        "presentation",
        "totals",
        "roots",
        "issues",
    ] {
        assert!(v.get(k).is_some(), "missing top-level key {k}");
    }
}

/// The Linux table with every presence state: 26 targets, no macOS
/// location or wording, and the same JSON schema as on macOS.
#[test]
fn linux_targets_goldens() {
    use sweep::targets::{self, Env, Presence};
    let ts = targets::resolve(&Env {
        platform: sweep::platform::Platform::Linux,
        home: PathBuf::from("/home/u"),
        getenv: &|_| None,
        read_file: &|_| None,
        probe: None,
    });
    assert_eq!(ts.len(), 26);
    let st: Vec<Presence> = ts
        .iter()
        .enumerate()
        .map(|(i, _)| [Presence::Present, Presence::Missing, Presence::Inaccessible][i % 3])
        .collect();
    let tr = report::build_targets(&ts, &st, &meta(), sweep::platform::Platform::Linux);
    let doc = json(&tr);
    golden("targets-linux.golden.json", &doc);
    let mut out = Vec::new();
    report::write_targets_text(
        &tr,
        &mut out,
        &TextOptions {
            home: Some("/home/u".into()),
        },
    )
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    golden("targets-linux.golden.txt", &text);
    for s in [&doc, &text] {
        assert!(!s.contains("macOS") && !s.contains("Library"), "{s}");
    }

    // A discovery gap is an added, optional field and a marked row. Without
    // one the document and the text are the goldens above, byte for byte.
    let none: Vec<Option<sweep::targets::ConfigError>> = vec![None; ts.len()];
    let unchanged = report::build_targets(&ts, &st, &meta(), sweep::platform::Platform::Linux)
        .with_discovery_gaps(&none);
    assert_eq!(json(&unchanged), doc);
    let mut gaps = none;
    gaps[1] = Some(sweep::targets::ConfigError::Incomplete);
    let gapped = report::build_targets(&ts, &st, &meta(), sweep::platform::Platform::Linux)
        .with_discovery_gaps(&gaps);
    let v: serde_json::Value = serde_json::from_str(&json(&gapped)).unwrap();

    for (i, row) in v["targets"].as_array().unwrap().iter().enumerate() {
        let gap = row.get("discovery_gap").and_then(|g| g.as_str());
        assert_eq!(gap, (i == 1).then_some("incomplete"), "{row}");
    }

    let mut out = Vec::new();
    report::write_targets_text(
        &gapped,
        &mut out,
        &TextOptions {
            home: Some("/home/u".into()),
        },
    )
    .unwrap();
    let marked = String::from_utf8(out).unwrap();
    let rows: Vec<&str> = marked
        .lines()
        .filter(|l| l.contains("[not read:"))
        .collect();
    assert_eq!(rows.len(), 1, "{marked}");
    assert!(
        rows[0].trim_start().starts_with(ts[1].id) && rows[0].ends_with("[not read: incomplete]")
    );
    assert!(marked.ends_with("the path shown is a fallback.\n"));
    assert!(!text.contains("fallback"));

    // The same keys as the macOS document.
    let darwin = report::build_targets(&ts, &st, &meta(), sweep::platform::Platform::Darwin);
    let keys = |d: &str| {
        let v: serde_json::Value = serde_json::from_str(d).unwrap();
        v.as_object().unwrap().keys().cloned().collect::<Vec<_>>()
    };
    assert_eq!(keys(&doc), keys(&json(&darwin)));
}

#[test]
fn targets_and_disk_goldens() {
    use sweep::platform::Volume;
    use sweep::targets::{self, Env, Presence};
    let ts = targets::resolve(&Env {
        platform: sweep::platform::Platform::Darwin,
        home: PathBuf::from("/home/u"),
        getenv: &|_| None,
        read_file: &|_| None,
        probe: None,
    });
    let st: Vec<Presence> = ts
        .iter()
        .enumerate()
        .map(|(i, _)| [Presence::Present, Presence::Missing, Presence::Inaccessible][i % 3])
        .collect();
    let tr = report::build_targets(&ts, &st, &meta(), sweep::platform::Platform::Darwin);
    golden("targets.golden.json", &json(&tr));
    let mut out = Vec::new();
    report::write_targets_text(
        &tr,
        &mut out,
        &TextOptions {
            home: Some("/home/u".into()),
        },
    )
    .unwrap();
    golden("targets.golden.txt", &String::from_utf8(out).unwrap());

    let vols = [
        Volume {
            mount_point: "/System/Volumes/Data".into(),
            device: "/dev/disk3s5".into(),
            fs_type: "apfs".into(),
            total: 994_662_584_320,
            used: 743_000_000_000,
            available: 229_000_000_000,
            important: None,
            read_only: false,
            local: true,
        },
        Volume {
            mount_point: "/Volumes/Empty".into(),
            device: "/dev/disk9s1".into(),
            fs_type: "exfat".into(),
            total: 1_000_000,
            used: 1_000_000,
            available: 0,
            important: None,
            read_only: true,
            local: true,
        },
    ];
    let dr = report::build_disk(&vols, &meta(), sweep::platform::Platform::Darwin);
    golden("disk.golden.json", &json(&dr));
    let mut out = Vec::new();
    report::write_disk_text(&dr, &mut out, &TextOptions::default()).unwrap();
    golden("disk.golden.txt", &String::from_utf8(out).unwrap());

    let mut data = vols[0].clone();
    data.available = 258_855_690_240;
    data.used = 735_806_894_080;
    let original = json(&report::build_disk(
        std::slice::from_ref(&data),
        &meta(),
        sweep::platform::Platform::Darwin,
    ));
    data.important = Some(332_514_689_342);
    let estimated = report::build_disk(&[data], &meta(), sweep::platform::Platform::Darwin);
    assert_eq!(json(&estimated), original);
    let mut out = Vec::new();
    report::write_disk_text(&estimated, &mut out, &TextOptions::default()).unwrap();
    golden(
        "disk-important.golden.txt",
        &String::from_utf8(out).unwrap(),
    );
}

/// `sweep disk` on Linux: the home filesystem, a removable disk, a bind
/// mount of the home device (explicit paths are not deduplicated by
/// device) and Btrfs; the same JSON v1 shape with the Linux notes.
#[test]
fn linux_disk_goldens() {
    use sweep::platform::{Platform, Volume};
    let vol =
        |mount_point: &str, device: &str, fs_type: &str, total: u64, used: u64, available: u64| {
            Volume {
                mount_point: mount_point.into(),
                device: device.into(),
                fs_type: fs_type.into(),
                total,
                used,
                available,
                important: None,
                read_only: false,
                local: true,
            }
        };
    let vols = [
        vol(
            "/",
            "/dev/nvme0n1p2",
            "ext4",
            502_468_108_288,
            201_000_000_000,
            275_000_000_000,
        ),
        vol(
            "/media/u/USB",
            "/dev/sdb1",
            "exfat",
            64_000_000_000,
            1_000_000,
            63_999_000_000,
        ),
        vol(
            "/srv/bind",
            "/dev/nvme0n1p2",
            "ext4",
            502_468_108_288,
            201_000_000_000,
            275_000_000_000,
        ),
        vol(
            "/mnt/pool",
            "/dev/sdc1",
            "btrfs",
            4_000_000_000_000,
            1_000_000_000_000,
            2_900_000_000_000,
        ),
    ];
    let dr = report::build_disk(&vols, &meta(), Platform::Linux);
    golden("disk-linux.golden.json", &json(&dr));
    let mut out = Vec::new();
    report::write_disk_text(&dr, &mut out, &TextOptions::default()).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(!text.contains("macOS") && !text.contains("APFS"), "{text}");
    golden("disk-linux.golden.txt", &text);
    // Same keys as the macOS document: only the notes differ.
    let darwin = report::build_disk(&vols, &meta(), Platform::Darwin);
    let keys = |d: &str| {
        let v: serde_json::Value = serde_json::from_str(d).unwrap();
        v.as_object().unwrap().keys().cloned().collect::<Vec<_>>()
    };
    assert_eq!(keys(&json(&dr)), keys(&json(&darwin)));
    assert_ne!(dr.notes, darwin.notes);
}

#[test]
fn scan_text_golden() {
    let res = scan_fs(fixture(), &["/data", "/missing", "/data/a"]);
    let r = report::build_scan(
        &res,
        Options {
            depth: 2,
            top: 4,
            ..Options::default()
        },
        &meta(),
    );
    golden("scan.golden.txt", &text_scan(&r, None));
}

// ------------------------------------------------------------- artifacts

fn artifacts_fixture() -> MemFs {
    let m = MemFs::new();
    m.file("/h/work/app/Cargo.toml", 100, 4096)
        .file("/h/work/app/src/main.rs", 100, 4096)
        .file("/h/work/app/target/CACHEDIR.TAG", 10, 4096)
        .file("/h/work/app/target/debug/app", 2_000_000, 2_000_000)
        .file("/h/work/mix/Cargo.toml", 1, 4096)
        .file("/h/work/mix/pom.xml", 1, 4096)
        .file("/h/work/mix/target/z", 300_000, 300_000)
        .file("/h/work/web/package.json", 100, 4096)
        .file("/h/work/web/node_modules/dep/index.js", 500_000, 500_000)
        .file("/h/work/lone/target/x", 250_000, 250_000)
        .file("/h/.claude/projects/a/s.jsonl", 50_000, 50_000)
        .file("/h/.claude/settings.json", 100, 4096)
        .file("/h/.claude/odd/blob", 9_000, 9_000)
        .file("/h/.cargo/registry/cache/c.crate", 400_000, 400_000)
        .file("/h/.cargo/registry/src/i/dep-1/Cargo.toml", 100, 4096)
        .file("/h/.cargo/registry/src/i/dep-1/target/x", 100, 4096)
        .file("/h/locked/f", 1, 4096)
        .fail_open("/h/locked", libc::EPERM);
    m
}

fn artifacts_report(
    sel: sweep::classify::Selector,
    by: sweep::classify::GroupBy,
    unclassified: bool,
) -> report::ArtifactsReport {
    artifacts_report_of(artifacts_fixture(), &["/h"], sel, by, unclassified)
}

fn artifacts_report_of(
    fs: MemFs,
    roots: &[&str],
    sel: sweep::classify::Selector,
    by: sweep::classify::GroupBy,
    unclassified: bool,
) -> report::ArtifactsReport {
    use sweep::classify::{Locations, Summary, classify};
    let res = scan_fs(fs, roots);
    let targets = sweep::targets::resolve(&sweep::targets::Env {
        platform: sweep::platform::Platform::Darwin,
        home: PathBuf::from("/h"),
        getenv: &|_| None,
        read_file: &|_| None,
        probe: None,
    });
    let locs = Locations::from_targets(
        sweep::platform::Platform::Darwin,
        std::path::Path::new("/h"),
        &targets,
    );
    let cls = classify(&res, &locs, 1, &|| false).unwrap();
    let sum = Summary::compute(&res, &cls, &|| false).unwrap();
    report::build_artifacts(
        &res,
        &cls,
        &sum,
        &report::ArtifactOptions {
            top: 0,
            min_size: 0,
            sort: SortKey::Allocated,
            group_by: by,
            selector: sel,
            unclassified,
        },
        &meta(),
        0,
    )
    .unwrap()
}

#[test]
fn artifacts_report_respects_claude_config_override() {
    use sweep::classify::{GroupBy, Locations, Summary, classify};
    let fs = MemFs::new();
    fs.file("/h/.claude.json", 1, 1)
        .file("/h/.claude/.claude.json", 1, 1)
        .file("/h/custom/.claude.json", 1, 1)
        .mkdir_all("/h/wrong/.claude.json");
    let res = scan_fs(fs, &["/h"]);
    for override_dir in [
        None,
        Some("/h/.claude"),
        Some("/h/custom"),
        Some("/h/wrong"),
    ] {
        let targets = sweep::targets::resolve(&sweep::targets::Env {
            platform: sweep::platform::Platform::Darwin,
            home: "/h".into(),
            getenv: &|k| {
                override_dir
                    .filter(|_| k == "CLAUDE_CONFIG_DIR")
                    .map(str::to_owned)
            },
            read_file: &|_| None,
            probe: None,
        });
        let locs = Locations::from_targets(
            sweep::platform::Platform::Darwin,
            std::path::Path::new("/h"),
            &targets,
        );
        let cls = classify(&res, &locs, 1, &|| false).unwrap();
        let sum = Summary::compute(&res, &cls, &|| false).unwrap();
        let opts = report::ArtifactOptions {
            top: 0,
            min_size: 0,
            sort: SortKey::Allocated,
            group_by: GroupBy::Ecosystem,
            selector: Default::default(),
            unclassified: false,
        };
        let out = report::build_artifacts(&res, &cls, &sum, &opts, &meta(), 0).unwrap();
        assert!(
            out.artifacts
                .iter()
                .any(|r| r.rule == "claude.global-config" && r.path == "/h/.claude.json")
        );
        let nested: Vec<_> = out
            .artifacts
            .iter()
            .filter(|r| r.rule == "claude.config-dir-global-config")
            .map(|r| r.path.clone())
            .collect();
        assert_eq!(
            nested,
            override_dir
                .filter(|p| *p != "/h/wrong")
                .map(|p| format!("{p}/.claude.json"))
                .into_iter()
                .collect::<Vec<_>>()
        );
    }
}

/// The report refuses a classification or summary of another scan result,
/// even one of the same filesystem with the same number of entries.
#[test]
fn artifacts_report_refuses_derived_data_of_another_scan() {
    use sweep::classify::{ComputeError, GroupBy, Locations, Selector, Summary, classify};
    let a = scan_fs(artifacts_fixture(), &["/h"]);
    let b = scan_fs(artifacts_fixture(), &["/h"]);
    assert_eq!(a.len(), b.len());
    let locs = Locations::from_targets(
        sweep::platform::Platform::Darwin,
        std::path::Path::new("/h"),
        &[],
    );
    let (ca, cb) = (
        classify(&a, &locs, 1, &|| false).unwrap(),
        classify(&b, &locs, 1, &|| false).unwrap(),
    );
    let (sa, sb) = (
        Summary::compute(&a, &ca, &|| false).unwrap(),
        Summary::compute(&b, &cb, &|| false).unwrap(),
    );
    let o = report::ArtifactOptions {
        top: 0,
        min_size: 0,
        sort: SortKey::Allocated,
        group_by: GroupBy::Ecosystem,
        selector: Selector::default(),
        unclassified: true,
    };
    for (c, s) in [(&cb, &sa), (&ca, &sb), (&cb, &sb)] {
        assert_eq!(
            report::build_artifacts(&a, c, s, &o, &meta(), 0).err(),
            Some(ComputeError::Mismatch)
        );
    }
    assert!(report::build_artifacts(&a, &ca, &sa, &o, &meta(), 0).is_ok());
}

#[test]
fn artifacts_goldens() {
    use sweep::classify::{GroupBy, Selector};
    let r = artifacts_report(Selector::default(), GroupBy::Ecosystem, false);
    golden("artifacts.golden.json", &json(&r));
    let mut out = Vec::new();
    report::write_artifacts_text(
        &r,
        &mut out,
        &TextOptions {
            home: Some(PathBuf::from("/h")),
        },
    )
    .unwrap();
    golden("artifacts.golden.txt", &String::from_utf8(out).unwrap());
}

#[test]
fn artifacts_groups_reconcile_for_every_partition() {
    use sweep::classify::{GroupBy, Selector};
    for by in GroupBy::ALL {
        let r = artifacts_report(Selector::default(), by, false);
        let u = r.accounting.unclassified.unwrap();
        let sum: u64 = r
            .accounting
            .groups
            .iter()
            .map(|g| g.exclusive.allocated_bytes)
            .sum::<u64>()
            + u.allocated_bytes;
        assert_eq!(sum, r.totals.allocated_bytes, "{by:?}");
        let logical: u64 = r
            .accounting
            .groups
            .iter()
            .map(|g| g.exclusive.logical_bytes)
            .sum::<u64>()
            + u.logical_bytes;
        assert_eq!(logical, r.totals.logical_bytes, "{by:?}");
        assert!(r.accounting.reconciles);
        // Incomplete storage stays a lower bound, never zero.
        assert!(r.totals.lower_bound);
        assert!(
            r.accounting
                .groups
                .iter()
                .any(|g| g.exclusive.incomplete > 0)
                || u.incomplete > 0
        );
    }
}

#[test]
fn artifacts_conflict_is_reported_as_ambiguous_with_alternatives() {
    use sweep::classify::{GroupBy, Selector};
    let r = artifacts_report(Selector::default(), GroupBy::Confidence, false);
    let row = r
        .artifacts
        .iter()
        .find(|a| a.path == "/h/work/mix/target")
        .unwrap();
    assert_eq!(row.confidence, "ambiguous");
    assert!(row.also.iter().any(|a| a.confidence == "ambiguous"));
    // Opaque stores do not make projects: nothing is found inside the registry.
    assert!(r.artifacts.iter().all(|a| !a.path.contains("dep-1")));
    // A lone `target` is not an artifact.
    assert!(r.artifacts.iter().all(|a| a.path != "/h/work/lone/target"));
}

// ----------------------------------------- narrow scans and requested roots
// (docs/classification.md, *Registered locations and narrow scans*)

fn claude_fs() -> MemFs {
    let m = MemFs::new();
    m.file("/h/.claude/projects/p1/session.jsonl", 40_000, 40_960)
        .file("/h/.claude/projects/p1/other.jsonl", 9_000, 12_288)
        .file("/h/.claude/history.jsonl", 100, 4096)
        .file("/h/.claude/settings.json", 100, 4096);
    m
}

fn artifacts_of(roots: &[&str]) -> report::ArtifactsReport {
    use sweep::classify::{GroupBy, Selector};
    artifacts_report_of(
        claude_fs(),
        roots,
        Selector::default(),
        GroupBy::Kind,
        false,
    )
}

fn text_of(r: &report::ArtifactsReport) -> String {
    let mut out = Vec::new();
    report::write_artifacts_text(
        r,
        &mut out,
        &TextOptions {
            home: Some(PathBuf::from("/h")),
        },
    )
    .unwrap();
    String::from_utf8(out).unwrap()
}

fn row<'a>(r: &'a report::ArtifactsReport, path: &str) -> &'a report::ArtifactRow {
    r.artifacts
        .iter()
        .find(|a| a.path == path)
        .unwrap_or_else(|| panic!("no artifact at {path}"))
}

/// `sweep artifacts ~/.claude` and `sweep artifacts ~/.claude ~/.claude/projects`
/// observe the same entries and must say the same.
#[test]
fn a_redundant_covered_root_does_not_change_the_artifacts_report() {
    let a = artifacts_of(&["/h/.claude"]);
    let b = artifacts_of(&["/h/.claude", "/h/.claude/projects"]);
    let c = artifacts_of(&["/h/.claude/projects", "/h/.claude"]);
    for r in [&a, &b, &c] {
        let s = row(r, "/h/.claude/projects");
        assert_eq!(
            (s.rule, s.confidence, s.provenance),
            ("claude.sessions", "recognized", "observed")
        );
    }
    let rows = |r: &report::ArtifactsReport| {
        r.artifacts
            .iter()
            .map(|a| {
                (
                    a.path.clone(),
                    a.rule,
                    a.confidence,
                    a.provenance,
                    a.allocated_bytes,
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(rows(&a), rows(&b));
    assert_eq!(rows(&a), rows(&c));
    assert!(!text_of(&b).contains("outside the scan"));
}

/// `sweep artifacts ~/.claude/projects/p1/session.jsonl` keeps the context
/// of the enclosing location, labelled as context, with only its own bytes.
#[test]
fn a_file_scan_inside_a_location_is_context_with_its_own_bytes() {
    let r = artifacts_of(&["/h/.claude/projects/p1/session.jsonl"]);
    assert_eq!(r.artifacts.len(), 1);
    let a = &r.artifacts[0];
    assert_eq!(
        (a.rule, a.confidence, a.provenance),
        ("claude.sessions", "inferred", "location-outside-scan")
    );
    assert_eq!(
        a.allocated_bytes, 40_960,
        "the file, not the enclosing artifact"
    );
    assert_eq!(a.entries, 1);
    assert_eq!(r.totals.allocated_bytes, 40_960);
    let u = r.accounting.unclassified.as_ref();
    assert!(u.is_none_or(|u| u.allocated_bytes == 0));
    assert!(r.accounting.reconciles);
    assert!(text_of(&r).contains("context only: location outside the scan"));
    // A scan of the directory around it says the same about the directory.
    let d = artifacts_of(&["/h/.claude/projects/p1"]);
    let da = row(&d, "/h/.claude/projects/p1");
    assert_eq!(
        (da.rule, da.confidence, da.provenance),
        (a.rule, a.confidence, a.provenance)
    );
    // Direct recognition of the location from its parent is not context.
    let p = artifacts_of(&["/h/.claude/projects"]);
    assert_eq!(
        row(&p, "/h/.claude/projects").provenance,
        "anchor-outside-scan"
    );
    assert!(text_of(&p).contains("anchor outside the scan"));
}

#[test]
fn pl26_and_pl27_plan_report_goldens_and_lossless_paths() {
    let fs = MemFs::new();
    let raw = b"/work/build\xff\n\x1b[31m";
    let artifact = [raw.as_slice(), b"/target"].concat();
    fs.mkdir_all_raw(&[artifact.as_slice(), b"/debug"].concat());
    fs.file_raw(&[raw.as_slice(), b"/Cargo.toml"].concat(), 16, 64)
        .file_raw(&[artifact.as_slice(), b"/CACHEDIR.TAG"].concat(), 4, 0)
        .file_raw(&[artifact.as_slice(), b"/debug/app"].concat(), 800, 4096)
        .file("/work/inferred/Cargo.toml", 2, 128)
        .mkdir_all("/work/inferred/target");
    let scan = scan_fs(fs, &["/work"]);
    let loc = sweep::classify::Locations::from_targets(
        sweep::platform::Platform::Darwin,
        std::path::Path::new("/work"),
        &[],
    );
    let cls = sweep::classify::classify(&scan, &loc, 0, &|| false).unwrap();
    let plan = sweep::plan::Plan::build(&scan, &cls, &|| false).unwrap();
    let mut selection = plan.selection();
    let potential = plan
        .candidates()
        .iter()
        .find(|c| c.status() == sweep::plan::Status::Potential)
        .unwrap();
    selection.select(&plan, potential.id()).unwrap();
    let report = report::build_plan(
        &plan,
        &selection,
        report::PlanOptions {
            top: 0,
            min_size: 0,
        },
        &meta(),
        &|| false,
    )
    .unwrap();
    let j = json(&report);
    let doc: serde_json::Value = serde_json::from_str(&j).unwrap();
    assert_eq!(doc["counts"]["potential"], 1);
    assert_eq!(doc["candidates"][0]["path_b64"], report::b64(&artifact));
    assert_eq!(
        doc["selection"]["savings"]["observed_file_allocation_upper_bound_bytes"],
        4096
    );
    let mut out = Vec::new();
    report::write_plan_text(
        &report,
        &mut out,
        &TextOptions {
            home: Some("/work".into()),
        },
    )
    .unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("Potential candidates: 1") && out.contains("Selected for review: 1"));
    assert!(!out.contains('\x1b') && out.contains(r#"\xff\n\x1b"#));
    let wire_summaries = doc["diagnostic_summaries"].as_array().unwrap();
    assert_eq!(wire_summaries.len(), plan.diagnostic_summaries().len());
    for (summary, wire) in plan.diagnostic_summaries().iter().zip(wire_summaries) {
        assert_eq!(wire["status"], summary.status.as_str());
        assert_eq!(wire["reason"], summary.reason.as_str());
        assert_eq!(wire["candidate_count"], summary.candidate_count);
        assert_eq!(wire["observation_count"], summary.observation_count);
        assert!(out.contains(&format!(
            "{} — {} candidate{}, {} observation{}",
            summary.reason.label(),
            summary.candidate_count,
            if summary.candidate_count == 1 {
                ""
            } else {
                "s"
            },
            summary.observation_count,
            if summary.observation_count == 1 {
                ""
            } else {
                "s"
            },
        )));
    }
    let filtered = report::build_plan(
        &plan,
        &selection,
        report::PlanOptions {
            top: 1,
            min_size: u64::MAX,
        },
        &meta(),
        &|| false,
    )
    .unwrap();
    let filtered = serde_json::to_value(filtered).unwrap();
    for key in [
        "counts",
        "selection",
        "all_potential",
        "outstanding_requirements",
        "diagnostic_summaries",
    ] {
        assert_eq!(doc[key], filtered[key], "{key}");
    }
    assert!(
        filtered["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["selected"] == false)
    );
    golden("plan.golden.json", &j);
    golden("plan.golden.txt", &out);
}

#[test]
fn pa18_empty_and_diagnostic_only_plans() {
    for diagnostic in [false, true] {
        let fs = MemFs::new();
        fs.mkdir_all("/home");
        if diagnostic {
            fs.file("/home/.codex/auth.json", 32, 64);
        }
        let scan = scan_fs(fs, &["/home"]);
        let loc = sweep::classify::Locations {
            platform: Some(sweep::platform::Platform::Darwin),
            home: b"/home".to_vec(),
            targets: vec![(
                "ai.codex.home",
                b"/home/.codex".to_vec(),
                sweep::targets::Source::Default,
            )],
        };
        let cls = sweep::classify::classify(&scan, &loc, 0, &|| false).unwrap();
        let plan = sweep::plan::Plan::build(&scan, &cls, &|| false).unwrap();
        let report = report::build_plan(
            &plan,
            &plan.selection(),
            report::PlanOptions {
                top: 0,
                min_size: u64::MAX,
            },
            &meta(),
            &|| false,
        )
        .unwrap();
        let doc = serde_json::to_value(&report).unwrap();
        assert_eq!(doc["counts"]["potential"], 0);
        assert_eq!(doc["all_potential"]["units"], 0);
        assert!(doc["candidates"].as_array().unwrap().is_empty());
        let summaries = doc["diagnostic_summaries"].as_array().unwrap();
        assert_eq!(summaries.is_empty(), !diagnostic);
        if diagnostic {
            assert!(summaries.iter().any(|s| s["reason"] == "protected"));
        }
        let mut text = Vec::new();
        report::write_plan_text(&report, &mut text, &TextOptions::default()).unwrap();
        let text = String::from_utf8(text).unwrap();
        assert_eq!(text.contains("Other policy-backed diagnostics"), diagnostic);
        assert!(text.contains("No potential cleanup units were established"));
    }
}

#[test]
fn age_context_respects_each_roots_depth_and_counts_unknown_nodes_once() {
    let fs = MemFs::new();
    fs.file("/r/a/b/old", 10, 4096)
        .set_mtime("/r/a/b/old", 1)
        .set_mtime("/r", i64::MAX)
        .set_mtime("/r/a", i64::MAX)
        .set_mtime("/r/a/b", 0)
        .file("/r/a/lost", 10, 4096)
        .fail_lstat("/r/a/lost", libc::EACCES)
        .file("/r/a/small", 1, 1)
        .set_mtime("/r/a/small", 0);
    let scan = scan_fs(fs, &["/r", "/r/a", "/r/a", "/missing"]);
    let opts = Options {
        depth: 2,
        top: 0,
        min_size: 4096,
        age: report::AgeFilter::parse(Some("1d"), None).unwrap(),
        ..Options::default()
    };
    let tree = report::build_scan(&scan, opts, &meta());
    let doc = json(&tree);
    assert_eq!(doc, json(&tree));
    let v: serde_json::Value = serde_json::from_str(&doc).unwrap();
    let roots = &v["roots"];
    assert_eq!(roots[0]["entry"]["children_omitted"], 1);
    assert_eq!(roots[0]["entry"]["omitted_allocated_bytes"], 4097);
    assert_eq!(roots[1]["status"], "covered");
    assert_eq!(roots[2]["status"], "duplicate");
    assert_eq!(roots[3]["status"], "missing");
    assert_eq!(roots[1]["entry"], roots[2]["entry"]);
    let context = &roots[1]["entry"]["children"][0];
    assert_eq!(context["age_context"], true);
    assert_eq!(context["children"][0]["name"], "old");
    assert!(context["children"][0].get("age_context").is_none());
    assert_eq!(tree.presentation.unknown_mtime, 2);
    assert_eq!(tree.issues.total, 2);
    assert!(tree.totals.lower_bound);
    let output = text_scan(&tree, None);
    assert!(output.contains("b  [context, modification time unknown]"));
    assert!(output.contains("2 unknown"));

    let raw = report::build_scan(
        &scan,
        Options {
            age: Default::default(),
            ..opts
        },
        &meta(),
    );
    assert_eq!(tree.totals, raw.totals);
    assert!(!json(&raw).contains("age_context"));
    assert_eq!(
        report::build_files(&scan, opts, &meta())
            .presentation
            .unknown_mtime,
        0
    );
}

#[test]
fn a_small_requested_root_does_not_create_empty_context_under_another_root() {
    let fs = MemFs::new();
    fs.file("/r/a/small", 1, 1)
        .file("/r/a/large", 4096, 4096)
        .set_mtime("/r/a/small", 1)
        .set_mtime("/r/a/large", i64::MAX)
        .set_mtime("/r/a", i64::MAX);
    let scan = scan_fs(fs, &["/r", "/r/a/small"]);
    let options = Options {
        depth: 2,
        min_size: 4096,
        age: report::AgeFilter::parse(Some("1d"), None).unwrap(),
        ..Options::default()
    };
    let report = report::build_scan(&scan, options, &meta());
    let root = report.roots[0].entry.as_ref().unwrap();
    assert!(root.children.is_empty());
    assert_eq!(root.omitted_allocated_bytes, 4097);
    let covered = report.roots[1].entry.as_ref().unwrap();
    assert_eq!(covered.path, "/r/a/small");
    assert!(!covered.age_context);
}

#[path = "support/tree_time.rs"]
mod tree_time;
