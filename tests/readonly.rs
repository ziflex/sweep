//! Backstop for the read-only guarantee (the primary guard is clippy's
//! `disallowed-methods`, see clippy.toml): in each of the two native removal
//! adapters, Darwin and Linux, only one reviewed statement can use the
//! removal primitive. Catches what a method lint cannot: raw `libc` calls,
//! open flags, `use` renames and grouped imports, a spawned process, a
//! second way to the executor and a second confirmation token.
//!
//! Comments and test-only code are ignored (see `EXEMPT`). Each list has a
//! negative control that runs through the same matcher as the scan.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const FORBIDDEN: &[&str] = &[
    // std
    "fs::remove_file",
    "fs::remove_dir",
    "fs::rename",
    "fs::write",
    "fs::copy",
    "fs::create_dir",
    "fs::hard_link",
    "fs::set_permissions",
    "File::create",
    "OpenOptions",
    "unix::fs::symlink",
    "unix::fs::chown",
    "unix::fs::lchown",
    "set_modified",
    "set_times",
    // rustix / libc
    "unlinkat",
    "renameat",
    "mkdirat",
    "symlinkat",
    "linkat",
    "fchmod",
    "chmod(",
    "chown(",
    "ftruncate",
    "::truncate",
    "utimes",
    "utimensat",
    "futimens",
    "setattrlist",
    "exchangedata",
    "clonefile",
    "copyfile",
    "unlink(",
    "rmdir(",
    "rename(",
    "mkdir(",
    "mkfifo",
    "mknod",
    "O_WRONLY",
    "O_RDWR",
    "O_CREAT",
    "O_TRUNC",
    "O_APPEND",
    "OFlags::WRONLY",
    "OFlags::RDWR",
    "OFlags::CREATE",
    "OFlags::TRUNC",
    "OFlags::APPEND",
    // Linux: inode flags, extended attributes, allocation and copies.
    "ioctl_setflags",
    "setxattr",
    "removexattr",
    "fallocate",
    "copy_file_range",
];

/// Test-only files: the in-memory filesystem and unit-test modules declared
/// as `#[cfg(test)] mod tests;` (they create fixtures in temporary directories).
const EXEMPT: &[&str] = &[
    "src/testkit.rs",
    "src/execute/fixtures.rs",
    "src/execute/linux_fixtures.rs",
    "src/targets/tests.rs",
    "src/storage/tests.rs",
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Source text with `//` comments removed (string literals containing `//`
/// are rare enough here; a false positive only makes the test stricter).
fn code_only(src: &str) -> String {
    src.lines()
        .map(|l| match l.find("//") {
            Some(i) => &l[..i],
            None => l,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// The read-only call contains the substring "linkat". Strip only the
// fully qualified call token so a mutation on the same line is still caught.
fn contains_api(line: &str, pattern: &str) -> bool {
    if pattern == "linkat" {
        return line
            .replace("rustix::fs::readlinkat_raw(", "(")
            .contains(pattern);
    }
    line.contains(pattern)
}

#[test]
fn link_guard_distinguishes_descriptor_reads() {
    let read = "rustix::fs::readlinkat_raw(fd,name,buf)";
    assert!(!contains_api(read, "linkat"));
    for mutation in ["libc::linkat(", "use rustix::fs::linkat as l", "linkat("] {
        assert!(contains_api(&format!("{read}; {mutation}"), "linkat"));
    }
}

/// The reviewed native adapters (docs/execution.md, *Guarding the native
/// operation*): one per platform, each with exactly one dispatch bound to a
/// consumed step. Every other file stays under the full scan.
const ADAPTERS: &[&str] = &[
    "src/platform/darwin/removal.rs",
    "src/platform/linux/removal.rs",
];
const DISPATCH: &str = "rustix::fs::unlinkat(&b.fd, b.name.as_c_str(), flags)";

fn reviewed(rel: &str, code: &str) -> String {
    if ADAPTERS.contains(&rel) {
        code.replacen(DISPATCH, "REVIEWED_CALL", 1)
    } else {
        code.to_owned()
    }
}

#[test]
fn dispatch_exception_is_single_and_local() {
    // Negative controls: a second dispatch, an alias and another receiver
    // remain visible in an adapter; no other file is exempt at all.
    let mixed = format!("{DISPATCH} + {DISPATCH} + use rustix::fs::unlinkat as x");
    let receiver = "rustix::fs::unlinkat(&parent, b.name.as_c_str(), flags)";
    for adapter in ADAPTERS {
        assert_eq!(reviewed(adapter, &mixed).matches("unlinkat").count(), 2);
        assert_eq!(reviewed(adapter, receiver), receiver);
    }
    for rel in [
        "src/scanner/mod.rs",
        "src/platform/linux/mod.rs",
        "src/platform/linux/live.rs",
        "src/platform/darwin/mod.rs",
        "src/execute/mod.rs",
    ] {
        assert_eq!(reviewed(rel, DISPATCH), DISPATCH);
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for adapter in ADAPTERS {
        let code = code_only(&std::fs::read_to_string(root.join(adapter)).unwrap());
        assert_eq!(code.matches(DISPATCH).count(), 1, "{adapter}");
        assert_eq!(code.matches("unlinkat").count(), 1, "{adapter}");
        assert_eq!(
            code.matches("allow(clippy::disallowed_methods)").count(),
            1,
            "{adapter}"
        );
    }
    // The Linux adapter's dispatch lies in its product code, which the
    // Linux guards scan (they stop at the first test attribute).
    let linux = linux_sources();
    let (_, product) = linux
        .iter()
        .find(|(rel, _)| rel == ADAPTERS[1])
        .expect("Linux adapter not scanned");
    assert_eq!(product.matches(DISPATCH).count(), 1);
    let lib = code_only(&std::fs::read_to_string(root.join("src/lib.rs")).unwrap());
    assert!(lib.lines().any(|l| l == "mod execute;"));
}

#[test]
fn product_sources_use_no_mutating_filesystem_api() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    files.push(root.join("build.rs"));
    assert!(files.len() > 10, "source tree not found");

    let mut hits = Vec::new();
    for f in &files {
        let rel = f.strip_prefix(root).unwrap().to_string_lossy().into_owned();
        if EXEMPT.contains(&rel.as_str()) {
            continue;
        }
        let code = code_only(&std::fs::read_to_string(f).unwrap());
        // Inline unit-test modules (always last in a file) may build
        // fixtures; product code may not. `#[cfg(test)] mod tests;`
        // declarations do not end the scan: those files are scanned on their own.
        let code = match code.find("#[cfg(test)]\nmod tests {") {
            Some(i) => &code[..i],
            None => &code[..],
        };

        // Exactly one private bridge may import the executor. No TUI
        // module can name the native adapter or the grant.
        let code = if rel == BRIDGE_FILE {
            assert_eq!(code.matches(BRIDGE).count(), 1);
            code.replacen(BRIDGE, "", 1)
        } else {
            code.to_owned()
        };
        if !rel.starts_with("src/execute/") && !ADAPTERS.contains(&rel.as_str()) {
            let reached = executor_reach(&code);
            assert!(reached.is_empty(), "{rel} reaches {reached:?}");
        }
        let code = reviewed(&rel, &code);
        for (n, line) in code.lines().enumerate() {
            for pat in FORBIDDEN {
                if contains_api(line, pat) {
                    hits.push(format!("{rel}:{}: `{pat}`: {}", n + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        hits.is_empty(),
        "mutating filesystem API in product code:\n{}",
        hits.join("\n")
    );
}

/// The one import of the executor outside `src/execute` and the adapters.
const BRIDGE_FILE: &str = "src/tui/sweep.rs";
const BRIDGE: &str = "use crate::execute as engine;";

/// Every path the `use` statements of `code` import, with groups expanded
/// and aliases dropped: `use a::{b, c::{self, d as e}};` gives `a::b`,
/// `a::c` and `a::c::d`. Text that only looks like an import is read as
/// one, which can only make a guard stricter.
fn imported_paths(code: &str) -> Vec<String> {
    fn expand(tree: &str, prefix: &str, out: &mut Vec<String>) {
        let tree = tree.trim();
        let Some(open) = tree.find('{') else {
            let leaf = tree.split(" as ").next().unwrap_or(tree).trim();

            match leaf {
                "" => {}
                // Prose after the word `use`, not a path.
                _ if leaf.contains(' ') => {}
                "self" => out.push(prefix.trim_end_matches("::").to_owned()),
                _ => out.push(format!("{prefix}{leaf}")),
            }

            return;
        };
        let prefix = format!("{prefix}{}", tree[..open].trim());
        let close = tree.rfind('}').filter(|&close| close > open);
        let group = &tree[open + 1..close.unwrap_or(tree.len())];
        let (mut depth, mut start) = (0usize, 0);

        for (i, c) in group.char_indices() {
            match c {
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => {
                    expand(&group[start..i], &prefix, out);
                    start = i + 1;
                }
                _ => {}
            }
        }

        expand(&group[start..], &prefix, out);
    }

    let flat = code.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = Vec::new();

    for (i, _) in flat.match_indices("use ") {
        let keyword = flat[..i]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        if keyword {
            let statement = flat[i + 4..].split(';').next().unwrap_or("");
            expand(statement, "", &mut out);
        }
    }

    out
}

/// How `code` names the executor, a removal adapter or the grant: in a
/// path, or through an import, however it is grouped or renamed.
fn executor_reach(code: &str) -> Vec<String> {
    let mut found: Vec<String> = [
        "execute::",
        "crate::execute",
        "removal::",
        "::removal",
        "AuthorizedRequest",
    ]
    .iter()
    .filter(|pattern| code.contains(**pattern))
    .map(|pattern| (*pattern).to_owned())
    .collect();

    for path in imported_paths(code) {
        let segments: Vec<&str> = path.split("::").collect();
        // The module itself: `crate::execute`, `super::execute`, a child of either.
        let module = segments
            .iter()
            .position(|s| *s == "execute")
            .is_some_and(|at| {
                segments[..at]
                    .iter()
                    .all(|s| matches!(*s, "crate" | "super" | "self"))
            });
        if module || segments.contains(&"removal") || segments.contains(&"AuthorizedRequest") {
            found.push(path);
        }
    }

    found
}

#[test]
fn executor_guard_sees_grouped_and_renamed_imports() {
    for reaching in [
        "use crate::execute;",
        "use crate::execute as e;",
        "use crate::{scanner, execute};",
        "use crate::{scanner, execute as e, storage};",
        "use crate::{\n    scanner,\n    execute::{self, Request},\n};",
        "use super::execute;",
        "use super::{app, execute as e};",
        "use super::super::execute::Request;",
        "pub(crate) use crate::execute::*;",
        "fn f() { use crate::execute as e; }",
        "let x = crate::execute::authorize();",
        "use crate::platform::linux::{live, removal};",
        "use crate::platform::{darwin::{removal as r}};",
        "use super::removal;",
        "use crate::execute::native::{AuthorizedRequest as A};",
        "type T = AuthorizedRequest;",
    ] {
        assert!(!executor_reach(reaching).is_empty(), "missed: {reaching}");
    }

    // Other things named `execute` are not the executor.
    for unrelated in [
        "use ratatui::crossterm::execute;",
        "use super::query::execute;",
        "use crate::tui::{query::execute, review};",
        "fn execute(q: &Query) {}\nlet a = execute(q);\nlet b = super::review::execute(q);",
        "execute!(t.backend_mut(), Hide)",
        "pub(crate) mod removal;",
        "let causes = 3;",
    ] {
        assert_eq!(
            executor_reach(unrelated),
            Vec::<String>::new(),
            "{unrelated}"
        );
    }

    assert_eq!(
        imported_paths("pub use a::{b, c::{self, d as e}, f::*};\nuse g as h;"),
        ["a::b", "a::c", "a::c::d", "a::f::*", "g"]
    );
    assert_eq!(executor_reach(BRIDGE), ["crate::execute", "crate::execute"]);
}

/// Product code of one source file: no comments, no inline test module.
fn product_code(src: &str) -> String {
    let code = code_only(src);
    match code.find("#[cfg(test)]\nmod tests {") {
        Some(i) => code[..i].to_owned(),
        None => code,
    }
}

/// Every product source under `src`: what the program is built from. Files
/// that hold only tests or fixtures are left out.
fn product_sources() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    files.sort();
    let sources: Vec<_> = files
        .iter()
        .map(|f| f.strip_prefix(root).unwrap().to_string_lossy().into_owned())
        .filter(|rel| !EXEMPT.contains(&rel.as_str()) && !rel.ends_with("tests.rs"))
        .map(|rel| {
            let code = product_code(&std::fs::read_to_string(root.join(&rel)).unwrap());
            (rel, code)
        })
        .collect();
    assert!(sources.len() > 60, "source tree not found");
    sources
}

/// The only file that may start a process: the supervised, opt-in probe
/// (docs/targets.md). Its import lines and its one spawn are reviewed here.
const PROBE: &str = "src/targets/probe.rs";
const PROBE_REVIEWED: &[&str] = &[
    "use std::os::unix::process::CommandExt;",
    "use std::process::{Child, Command, Stdio};",
    "Command::new(name)",
    ".spawn()",
];

/// How `code` could start or replace a process.
fn process_starts(code: &str) -> Vec<String> {
    let mut found: Vec<String> = [
        "Command::new",
        "process::Command",
        "CommandExt",
        ".spawn()",
        ".exec(",
        "posix_spawn",
        "execv",
        "execl",
        "fexecve",
        "fork(",
        "libc::system",
        "popen(",
    ]
    .iter()
    .filter(|pattern| code.contains(**pattern))
    .map(|pattern| (*pattern).to_owned())
    .collect();

    for path in imported_paths(code) {
        let segments: Vec<&str> = path.split("::").collect();
        let started = segments
            .iter()
            .any(|s| matches!(*s, "Command" | "CommandExt" | "Child"));
        // `std::process` as a module, or everything in it.
        let module = matches!(
            segments.as_slice(),
            ["std", "process"] | ["std", "process", "*"]
        );
        if (segments.contains(&"process") && started) || module {
            found.push(path);
        }
    }

    found
}

/// Sweep never delegates work to another program (AGENTS.md). The one
/// exception is the probe, where exactly one statement spawns.
#[test]
fn only_the_probe_starts_a_process() {
    let mut probe = None;

    for (rel, code) in product_sources() {
        if rel == PROBE {
            let mut rest = code;

            for reviewed in PROBE_REVIEWED {
                assert_eq!(rest.matches(reviewed).count(), 1, "{rel}: {reviewed}");
                rest = rest.replacen(reviewed, "", 1);
            }

            probe = Some(rest);
            continue;
        }

        let starts = process_starts(&code);
        assert!(starts.is_empty(), "{rel} can start a process: {starts:?}");
    }

    // Nothing beyond the reviewed lines, so a second spawn is visible.
    let rest = probe.expect("probe not scanned");
    assert_eq!(process_starts(&rest), Vec::<String>::new(), "{PROBE}");
}

/// The build script is no part of the program. It runs while Cargo builds,
/// through one helper, and only to read the commit and the compiler version.
#[test]
fn the_build_script_only_reads_build_metadata() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let build = product_code(&std::fs::read_to_string(root.join("build.rs")).unwrap());
    assert_eq!(
        build
            .matches("Command::new(cmd).args(args).output()")
            .count(),
        1
    );
    assert_eq!(
        build.matches("Command").count(),
        2,
        "the import and one use"
    );
    assert_eq!(
        build.matches(".spawn(").count() + build.matches(".status(").count(),
        0
    );
    let calls: Vec<&str> = call_args(&build, "output(")
        .into_iter()
        .filter(|args| !args.is_empty() && !args.starts_with("cmd:"))
        .collect();
    assert_eq!(
        calls,
        [
            r#""git", &["rev-parse", "--git-dir"]"#,
            r#""git", &["rev-parse", "HEAD"]"#,
            r#""git", &["log", "-1", "--format=%cs"]"#,
            r#"&rustc, &["--version"]"#,
        ]
    );
}

#[test]
fn process_guard_sees_every_way_to_start_one() {
    for starting in [
        "std::process::Command::new(\"rm\")",
        "use std::process::Command;",
        "use std::process::{Command as C, Stdio};",
        "use std::{fs, process::{self, Command}};",
        "use std::process::Child;",
        "use std::process;",
        "use std::process::*;",
        "use std::os::unix::process::CommandExt as _;",
        "let child = tool.spawn();",
        "let child = probe::command(name)\n    .spawn()?;",
        "command.exec();",
        "libc::posix_spawnp(a, b, c, d, e, f)",
        "libc::execve(path, argv, envp)",
        "libc::execl(path, arg)",
        "rustix::runtime::fexecve(fd, argv, envp)",
        "unsafe { libc::fork() }",
        "libc::system(command.as_ptr())",
        "libc::popen(command, mode)",
    ] {
        assert!(!process_starts(starting).is_empty(), "missed: {starting}");
    }

    // Threads, accessors and this process's own identity start nothing.
    for unrelated in [
        "std::thread::Builder::new().spawn(move || run())",
        "s.spawn(move || resolve(target));",
        "std::process::exit(EXIT_INTERRUPTED);",
        "use std::process::ExitCode;",
        "use rustix::process::{getegid, geteuid, getgid, getuid};",
        "use crate::qualify::process::{Start, Use, inventory_with, note};",
        "fn command(platform: Platform) -> clap::Command {",
        "if result.status() == engine::Status::Denied {}",
        "catch_unwind(AssertUnwindSafe(|| exec(&q, &cancelled)))",
        "Command => \"command\",",
    ] {
        assert_eq!(
            process_starts(unrelated),
            Vec::<String>::new(),
            "{unrelated}"
        );
    }

    // Each reviewed line of the probe is one the guard would otherwise report.
    for reviewed in PROBE_REVIEWED {
        assert!(!process_starts(reviewed).is_empty(), "{reviewed}");
    }
}

/// The confirmation token is created by one statement, in the private
/// confirmation transition, and cannot be copied or defaulted into being.
#[test]
fn the_confirmation_token_is_created_once() {
    const DEFINITION: &str = "#[derive(Debug)]\npub(crate) struct Affirmed(());";
    const CREATION: &str = "Action::Commit(Affirmed(()), dispatch)";
    let mut uses = Vec::new();

    for (rel, code) in product_sources() {
        for built in token_constructions(&code) {
            uses.push((rel.clone(), built));
        }

        if rel == BRIDGE_FILE {
            assert_eq!(code.matches(DEFINITION).count(), 1, "token definition");
            assert_eq!(code.matches(CREATION).count(), 1, "token creation");
        }
    }

    let token = |line: &str| (BRIDGE_FILE.to_owned(), line.to_owned());
    assert_eq!(
        uses,
        [
            token("pub(crate) struct Affirmed(());"),
            token("s.action = Some(Action::Commit(Affirmed(()), dispatch));"),
        ]
    );
}

/// Every line where `code` builds the token or gives it another way into
/// being.
fn token_constructions(code: &str) -> Vec<String> {
    code.lines()
        .filter(|line| {
            ["Affirmed(", "Affirmed {", "for Affirmed", "Affirmed::"]
                .iter()
                .any(|pattern| line.contains(pattern))
        })
        .map(|line| line.trim().to_owned())
        .collect()
}

#[test]
fn token_guard_sees_other_constructions() {
    for forged in [
        "let t = Affirmed(());",
        "let t = super::Affirmed(());",
        "Affirmed { 0: () }",
        "impl Clone for Affirmed {}",
        "impl Default for Affirmed {}",
        "let t = Affirmed::default();",
    ] {
        assert!(!token_constructions(forged).is_empty(), "missed: {forged}");
    }

    // Naming the type moves a token that exists. It creates none.
    for naming in [
        "Commit(Affirmed),",
        "pub(crate) use sweep::Affirmed;",
        "fn interactive(request: Request, _decision: crate::tui::Affirmed) -> Self {",
    ] {
        assert_eq!(
            token_constructions(naming),
            Vec::<String>::new(),
            "{naming}"
        );
    }
}

#[test]
fn directories_are_opened_read_only() {
    // The Darwin provider opens directories read-only, never following links.
    let src = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/platform/darwin/mod.rs"),
    )
    .unwrap();
    assert!(src.contains("O_NOFOLLOW_ANY"));
    assert!(src.contains("DIRECTORY"));
}

/// Product code of the Linux provider (inline unit tests cut off).
fn linux_sources() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src/platform/linux"), &mut files);
    files.sort();
    files
        .iter()
        .map(|f| {
            let rel = f.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            let code = code_only(&std::fs::read_to_string(f).unwrap());
            let product = match code.find("#[cfg(test)]") {
                Some(i) => code[..i].to_owned(),
                None => code,
            };
            (rel, product)
        })
        .collect()
}

/// The argument lists of every call to `callee` in `code`.
fn call_args<'a>(code: &'a str, callee: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    for (start, _) in code.match_indices(callee) {
        let args = &code[start + callee.len()..];
        let mut depth = 1usize;
        let end = args
            .char_indices()
            .find(|&(_, c)| {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                depth == 0
            })
            .map_or(args.len(), |(i, _)| i);
        out.push(&args[..end]);
    }
    out
}

/// LINUX.0a L2: every directory the Linux provider opens is opened
/// read-only with `openat2(RESOLVE_NO_SYMLINKS)` (no component of the path
/// may be a symbolic link), never with `RESOLVE_NO_XDEV`, which would turn
/// a mount on the path into an error instead of a measured boundary. Every
/// examination refuses to follow the final link or trigger an automount.
///
/// Opening never triggers an automount either: a path is opened only with
/// `O_PATH` and without `O_DIRECTORY` (either flag set would mount an
/// untriggered automount point), and the directory itself is opened as
/// `"."` relative to that verified descriptor, never by path. A directory
/// without search permission is reopened through `/proc/self/fd/N` instead,
/// the one open that follows links, and verified again. The configuration
/// walk's prefixes (`platform::linux::config`) share that `O_PATH` open.
///
/// The other opens are leaves, never directories: the configuration
/// reader's (docs/targets.md, *Configuration read contract*): read-only,
/// non-blocking, never a controlling terminal, never a link; and the mount
/// table (`platform::linux::mounts`): the same flags, through the kernel's
/// `/proc/self` link but never a magic link, verified as procfs on the
/// descriptor. Only the mount reader measures a filesystem (`statvfs`).
#[test]
fn linux_directories_are_opened_read_only() {
    const CONFIG: &str = "src/platform/linux/config.rs";
    const MOUNTS: &str = "src/platform/linux/mounts.rs";
    const PROCESSES: &str = "src/platform/linux/processes.rs";
    const REMOVAL: &str = "src/platform/linux/removal.rs";
    let sources = linux_sources();
    assert!(sources.len() >= 3, "Linux provider sources not found");
    let mut opens = 0;
    let mut path_opens = 0;
    let mut proc_reopens = 0;
    let mut leaves = 0;
    let mut examinations = 0;
    let mut magic = 0;
    for (rel, code) in &sources {
        assert!(!code.contains("NO_XDEV"), "{rel} uses RESOLVE_NO_XDEV");
        for open in [
            "::openat(",
            "::open(",
            "OpenOptions",
            "File::open",
            "Dir::read_from",
        ] {
            assert!(!code.contains(open), "{rel} opens with {open}");
        }
        for args in call_args(code, "rustix::fs::openat2(") {
            opens += 1;
            for write in ["WRONLY", "RDWR", "CREATE", "TRUNC", "APPEND", "TMPFILE"] {
                assert!(
                    !args.contains(&format!("OFlags::{write}")),
                    "{rel}: openat2 with {write}: {args}"
                );
            }
            // The single exception: an unsearchable directory is reopened
            // through its own descriptor link, then verified again.
            let proc_link = args.contains("link.as_str()");
            if proc_link {
                proc_reopens += 1;
                assert!(
                    code.contains("\"/proc/self/fd/{}\"") && args.contains("ResolveFlags::empty()"),
                    "{rel}: unexpected descriptor-link reopen: {args}"
                );
            } else if rel == MOUNTS {
                assert!(args.contains("MOUNTINFO"), "{rel}: {args}");
                assert!(code.contains("const MOUNTINFO: &str = \"/proc/self/mountinfo\";"));
                assert!(code.contains("rustix::fs::PROC_SUPER_MAGIC"), "{rel}");
                assert!(
                    args.contains("ResolveFlags::NO_MAGICLINKS"),
                    "{rel}: openat2 without NO_MAGICLINKS: {args}"
                );
            } else {
                assert!(
                    args.contains("ResolveFlags::NO_SYMLINKS"),
                    "{rel}: openat2 without NO_SYMLINKS: {args}"
                );
            }
            if args.contains("OFlags::PATH") {
                path_opens += 1;
                assert!(
                    !args.contains("OFlags::DIRECTORY"),
                    "{rel}: O_PATH with O_DIRECTORY triggers automounts: {args}"
                );
            } else if args.contains("OFlags::DIRECTORY") {
                assert!(
                    args.contains("OFlags::RDONLY"),
                    "{rel}: openat2 without RDONLY: {args}"
                );
                let (dirfd, rest) = args.split_once(',').unwrap();
                assert!(
                    proc_link || (dirfd.trim() != "CWD" && rest.trim_start().starts_with("\".\"")),
                    "{rel}: a directory is opened by path, not as \".\" of a verified \
                     O_PATH descriptor: {args}"
                );
            } else {
                leaves += 1;
                assert!(
                    rel == CONFIG || rel == MOUNTS || rel == PROCESSES,
                    "{rel}: unexpected leaf: {args}"
                );
                if rel == PROCESSES {
                    assert!(code.contains("rustix::fs::PROC_SUPER_MAGIC"), "{rel}");
                }
                for flag in [
                    "OFlags::RDONLY",
                    "OFlags::NONBLOCK",
                    "OFlags::NOCTTY",
                    "OFlags::NOFOLLOW",
                ] {
                    assert!(args.contains(flag), "{rel}: openat2 without {flag}: {args}");
                }
            }
        }
        let measures = call_args(code, "rustix::fs::statvfs(").len();
        if rel == MOUNTS {
            assert_eq!(measures, 1, "{rel}");
        } else {
            assert_eq!(measures, 0, "{rel} measures a filesystem");
        }
        for args in call_args(code, "rustix::fs::statx(") {
            examinations += 1;
            // The single examination that follows a link: a procfs magic
            // link (`cwd`, `root`, `fd/<n>`, `ns/pid`) resolved to the
            // object without opening it.
            if rel == PROCESSES && args.trim() == "dir, name, AtFlags::NO_AUTOMOUNT, statx::REQUEST"
            {
                magic += 1;
                assert!(code.contains("fn stat_link(dir: impl AsFd, name: &Path)"));
                continue;
            }
            assert!(
                args.contains("NO_AUTOMOUNT"),
                "{rel}: statx may automount: {args}"
            );
            assert!(
                args.contains("SYMLINK_NOFOLLOW") || args.contains("EMPTY_PATH"),
                "{rel}: statx may follow a link: {args}"
            );
        }
    }
    // Opens: `open_path` (shared by the probe, `open_dir`, the
    // configuration walk's prefixes and the live walk), the `"."` open
    // (`open_admitted`, shared by `open_dir` and the live walk), the
    // descriptor-link reopen, the configuration walk's leaf, the mount
    // table and the procfs records of the process observer.
    // Examinations: `stat_fd` (probe, `open_dir` and the reopen),
    // `stat_path`, the per-entry examination, the configuration walk's two
    // (relative to a verified parent, and of an open descriptor), the
    // mount ID of a measured path, and the live observer's three (an open
    // descriptor, an `O_PATH` descriptor before it is opened, and a root
    // entry relative to its verified parent), the process observer's
    // magic-link examination and the removal adapter's one (`examine`: an
    // entry relative to its verified parent, or an open descriptor). The
    // adapter opens nothing itself: it reuses `open_path` and
    // `open_admitted`.
    assert_eq!(
        (opens, path_opens, proc_reopens, leaves, examinations, magic),
        (6, 1, 1, 3, 11, 1)
    );
    let removal = sources
        .iter()
        .find(|(rel, _)| rel == REMOVAL)
        .map(|(_, code)| code)
        .expect("Linux removal adapter not scanned");
    assert!(call_args(removal, "rustix::fs::openat2(").is_empty());
    assert_eq!(call_args(removal, "rustix::fs::statx(").len(), 1);
    assert!(removal.contains("fn examine(dir: &OwnedFd, name: &CStr)"));
    // The only ioctl reads the inode flags of an open directory (name
    // confirmation in the live observer).
    let ioctls: Vec<_> = sources
        .iter()
        .flat_map(|(rel, code)| code.match_indices("ioctl").map(move |_| rel.as_str()))
        .collect();
    for (rel, code) in &sources {
        for (i, _) in code.match_indices("ioctl") {
            assert!(
                code[i..].starts_with("ioctl_getflags("),
                "{rel}: unexpected ioctl: {}",
                &code[i..(i + 40).min(code.len())]
            );
        }
    }
    assert_eq!(ioctls, ["src/platform/linux/live.rs"]);
}

/// Keep the Linux module’s unsafe-code ban in force across its entire source tree.
#[test]
fn linux_provider_has_no_unsafe_code() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let module = std::fs::read_to_string(root.join("src/platform/linux/mod.rs")).unwrap();
    assert!(module.contains("#![forbid(unsafe_code)]"));
    let mut files = Vec::new();
    rust_files(&root.join("src/platform/linux"), &mut files);
    for f in files {
        let code = code_only(&std::fs::read_to_string(&f).unwrap());
        let code = code.replace("forbid(unsafe_code)", "");
        assert!(!code.contains("unsafe"), "{} contains unsafe", f.display());
    }
}

/// The mutation scan covers the Linux provider (its product code, without
/// any exemption), including the unit-test helpers that are not cut off.
#[test]
fn mutation_scan_covers_the_linux_provider() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    let linux: Vec<String> = files
        .iter()
        .map(|f| f.strip_prefix(root).unwrap().to_string_lossy().into_owned())
        .filter(|rel| rel.starts_with("src/platform/linux/"))
        .collect();
    for name in [
        "mod.rs",
        "reader.rs",
        "statx.rs",
        "config.rs",
        "mounts.rs",
        "live.rs",
        "processes.rs",
        "removal.rs",
    ] {
        let rel = format!("src/platform/linux/{name}");
        assert!(linux.contains(&rel), "{rel} is not scanned");
        assert!(!EXEMPT.contains(&rel.as_str()), "{rel} is exempt");
    }
}

/// The cleanup-policy layer is pure (docs/policy.md, *Layering*): no
/// filesystem, process, thread, environment or global state, and no path
/// to the scanner, the target registry or the platform layer.
#[test]
fn policy_layer_is_pure() {
    assert_pure_layer("policy", &[]);
}

#[test]
fn planning_layer_is_pure() {
    assert_pure_layer("plan", &[]);
}

/// What classification reads from outside the pure layers: the resolved
/// registry as plain data and the registry's static identifiers, never the
/// resolver; the byte view of a name; and its one table, built once from
/// constants and never changed. The last entry is a label, not a type.
const CLASSIFY_READS: &[&str] = &[
    "use crate::targets::{Source, Target};",
    "crate::targets::Evidence",
    "crate::targets::Resolution",
    "crate::targets::Source",
    "crate::targets::registry_ids(",
    "crate::targets::context_ids(",
    "use std::os::unix::ffi::OsStrExt;",
    "use std::sync::LazyLock;",
    "static ALL: LazyLock<Vec<Rule>> = LazyLock::new(|| {",
    "\"Cloud storage (File Provider)\"",
];

/// The explorer's runtime: the code that owns threads, channels and the
/// terminal. It holds the state and may not change it behind `update`.
const RUNTIME: [&str; 7] = [
    "src/tui/mod.rs",
    "src/tui/driver.rs",
    "src/tui/input.rs",
    "src/tui/live.rs",
    "src/tui/query.rs",
    "src/tui/terminal.rs",
    "src/tui/sweep/worker.rs",
];

/// The whole way into the explorer state: the first scan, one message at a
/// time, and the two outputs that are taken once.
const STATE_CHANGES: [&str; 4] = ["start", "update", "take_effects", "take_sweep_action"];

/// Questions the runtime may ask. Each takes `&self`.
const STATE_READS: [&str; 9] = [
    "accept_sweep_input",
    "confirming_sweep",
    "fallbacks",
    "needs_tick",
    "sweep_awaits",
    "sweep_binds",
    "sweep_current",
    "sweep_reported",
    "sweep_running",
];

/// Fields the runtime may read, never write.
const STATE_FIELDS: [&str; 2] = ["exit", "size"];

/// Whether `rest` continues an expression by assigning to it.
fn assigns(rest: &str) -> bool {
    let rest = rest.trim_start();
    let compound = ["+=", "-=", "*=", "/=", "%=", "|=", "&=", "^=", "<<=", ">>="];

    compound.iter().any(|op| rest.starts_with(op))
        || (rest.starts_with('=') && !rest.starts_with("==") && !rest.starts_with("=>"))
}

/// Every way `code` reaches the explorer state that the runtime may not
/// use: a method or field outside the lists above, a write through the
/// state, or a mutable borrow of it.
fn state_reaches(code: &str) -> Vec<String> {
    let name = |c: char| c.is_alphanumeric() || c == '_';
    let mut hits = Vec::new();

    for (at, _) in code.match_indices(".app") {
        let rest = &code[at + ".app".len()..];

        // A longer name such as `.apply_effects()` is not the state.
        if rest.starts_with(name) {
            continue;
        }

        let before = &code[..at];
        let receiver = before.trim_end_matches(|c: char| name(c) || c == '.');
        let line = before.lines().count().max(1);
        let mut report = |what: &str| hits.push(format!("line {line}: {what}"));

        if receiver.trim_end().ends_with("&mut") {
            report("mutable borrow of the state");
            continue;
        }

        // rustfmt may put the member on the next line.
        let Some(member) = rest.trim_start().strip_prefix('.') else {
            if assigns(rest) {
                report("the state is replaced");
            }

            continue;
        };
        let member_name: String = member.chars().take_while(|&c| name(c)).collect();
        let after = &member[member_name.len()..];

        if after.starts_with('(') {
            if !STATE_CHANGES.contains(&member_name.as_str())
                && !STATE_READS.contains(&member_name.as_str())
            {
                report(&format!("method `{member_name}`"));
            }
        } else if !STATE_FIELDS.contains(&member_name.as_str()) {
            report(&format!("field `{member_name}`"));
        } else if assigns(after) || (after.starts_with('.') && !after.starts_with(".is_some()")) {
            report(&format!("field `{member_name}` is not only read"));
        }
    }

    hits
}

/// `App::update` is the only place the explorer state changes
/// (docs/tui.md). The runtime starts it, sends it messages and takes its
/// outputs. It asks questions through `&self` and writes nothing.
#[test]
fn the_runtime_changes_explorer_state_only_through_update() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |rel: &str| std::fs::read_to_string(root.join(rel)).unwrap();
    let mut reached = 0;

    for rel in RUNTIME {
        let code = product_code(&read(rel));
        reached += code.matches(".app.").count();
        assert_eq!(state_reaches(&code), Vec::<String>::new(), "{rel}");
    }

    assert!(reached > 10, "the runtime's use of the state was not found");

    // The lists are honest about which entry can change the state, and a
    // shared reference cannot change it from inside.
    let state = [
        "src/tui/app.rs",
        "src/tui/sweep.rs",
        "src/tui/state.rs",
        "src/tui/review.rs",
        "src/tui/diagnostics.rs",
    ]
    .map(|rel| product_code(&read(rel)))
    .concat();

    for entry in STATE_CHANGES {
        assert!(state.contains(&format!("fn {entry}(&mut self")), "{entry}");
    }

    for question in STATE_READS {
        assert!(
            state.contains(&format!("fn {question}(&self")),
            "{question}"
        );
    }

    for interior in ["Cell<", "Mutex<", "RwLock<", "Atomic", "OnceLock<"] {
        assert!(!state.contains(interior), "interior mutability: {interior}");
    }
}

#[test]
fn state_guard_sees_every_way_past_update() {
    for bypass in [
        "self.app.sweep.page = Page::Closed;",
        "self.app.clock = Instant::now();",
        "self.app.block_sweep(message, None);",
        "self.app\n            .swept(record, projection);",
        "let a = &mut self.app;",
        "helper(&mut rt.app);",
        "rt.app.exit = Some(0);",
        "rt.app.exit.take();",
        "rt.app.size.0 += 1;",
        "self.app = App::new(cfg, now);",
        "if self.app.sweep.page == Page::Running {}",
    ] {
        assert!(!state_reaches(bypass).is_empty(), "missed: {bypass}");
    }

    for allowed in [
        "self.app.update(msg, Instant::now());",
        "self.app\n            .update(Msg::Sweep(Event(signal)), Instant::now());",
        "for e in self.app.take_effects() {}",
        "let Some(action) = self.app.take_sweep_action() else { return };",
        "views::render(f, &rt.app)",
        "while !cond(&self.rt.app) {}",
        "if rt.app.exit.is_some() {}",
        "if let Some(code) = rt.app.exit {}",
        "if (size.width, size.height) != rt.app.size {}",
        "if rt.app.size == (0, 0) {}",
        "self.apply_effects();",
        "let tick = if self.app.needs_tick() { after(TICK) } else { never() };",
    ] {
        assert_eq!(state_reaches(allowed), Vec::<String>::new(), "{allowed}");
    }
}

/// Classification is pure as well (docs/classification.md): the same rules,
/// apart from the reviewed data types above.
#[test]
fn classification_layer_is_pure() {
    assert_pure_layer("classify", CLASSIFY_READS);
}

#[test]
fn purity_guard_reports_what_a_pure_layer_cannot_do() {
    for impure in [
        "let text = std::fs::read_to_string(path)?;",
        "std::process::exit(1)",
        "std::thread::spawn(run);",
        "let home = std::env::var(\"HOME\");",
        "static CACHE: Mutex<Vec<u8>> = Mutex::new(Vec::new());",
        "static SEEN: OnceLock<bool> = OnceLock::new();",
        "use crate::scanner::Engine;",
        "use crate::targets::resolve_targets;",
        "let found = crate::targets::probe::run_probes(&names);",
        "use crate::platform::linux::Native;",
        "fn read<P: Provider>(p: &P) {}",
        "unsafe { libc::getpid() }",
        "use std::os::unix::fs::MetadataExt;",
        "let out = tool.output()?;",
        "std::fs::remove_file(path)",
    ] {
        assert!(!impurities(impure, &[]).is_empty(), "missed: {impure}");
        // The reviewed reads of classification excuse none of it.
        assert!(
            !impurities(impure, CLASSIFY_READS).is_empty(),
            "excused: {impure}"
        );
    }

    for reviewed in CLASSIFY_READS {
        assert!(!impurities(reviewed, &[]).is_empty(), "{reviewed}");
        assert_eq!(impurities(reviewed, CLASSIFY_READS), Vec::<&str>::new());
    }

    assert_eq!(
        impurities("#![forbid(unsafe_code)]", &[]),
        Vec::<&str>::new()
    );
}

/// The impure things one line of a pure layer names, once the `reviewed`
/// texts are set aside.
fn impurities(line: &str, reviewed: &[&str]) -> Vec<&'static str> {
    const IMPURE: &[&str] = &[
        "std::fs",
        "std::process",
        "std::thread",
        "std::env",
        "std::net",
        "process::",
        "Command::new",
        "Mutex",
        "RwLock",
        "Cell<",
        "static mut",
        "LazyLock",
        "OnceLock",
        "thread_local",
        "crate::scanner",
        "crate::targets",
        "crate::tui",
        "crate::cli",
        "platform::darwin",
        "platform::linux",
        "Provider",
        "unsafe",
        // No execution surface (A18): sweep never delegates cleanup.
        "std::os",
        "libc",
        "rustix",
        ".spawn(",
        ".output(",
        ".status(",
        "exec(",
        "remove_file",
        "remove_dir",
    ];
    let mut line = line.replace("forbid(unsafe_code)", "");

    for text in reviewed {
        line = line.replace(text, "");
    }

    IMPURE
        .iter()
        .copied()
        .filter(|pattern| line.contains(pattern))
        .collect()
}

fn assert_pure_layer(module: &str, reviewed: &[&str]) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src").join(module), &mut files);
    assert!(files.len() >= 2, "{module} sources not found");
    let mut hits = Vec::new();
    for f in &files {
        let rel = f.strip_prefix(root).unwrap().to_string_lossy().into_owned();
        if rel.ends_with("tests.rs") {
            continue;
        }
        let code = code_only(&std::fs::read_to_string(f).unwrap());
        for (n, line) in code.lines().enumerate() {
            for pat in impurities(line, reviewed) {
                hits.push(format!("{rel}:{}: `{pat}`: {}", n + 1, line.trim()));
            }
        }
    }
    assert!(
        hits.is_empty(),
        "impure {module} code:\n{}",
        hits.join("\n")
    );
}

/// Classification never depends on cleanup policy.
#[test]
fn classification_does_not_import_policy() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src/classify"), &mut files);
    for f in &files {
        let code = code_only(&std::fs::read_to_string(f).unwrap());
        assert!(
            !code.contains("policy::") && !code.contains("crate::policy"),
            "{} refers to the policy layer",
            f.display()
        );
    }
}

/// What the library re-exports at its root: the name, and the component
/// it comes from. `crate::Home` names `home`.
const REEXPORTS: [(&str, &str); 1] = [("Home", "home")];

/// The names between backticks in one table cell.
fn ticked(cell: &str) -> Vec<String> {
    cell.split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

/// The import table of docs/architecture.md: each row's component and the
/// components it may name.
fn documented_imports() -> BTreeMap<String, BTreeSet<String>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let doc = std::fs::read_to_string(root.join("docs/architecture.md")).unwrap();
    let table = doc
        .split("| Component | Imports |\n")
        .nth(1)
        .expect("docs/architecture.md has the import table");
    let mut rows = BTreeMap::new();

    for row in table.lines().skip(1).take_while(|l| l.starts_with('|')) {
        let mut cells = row.trim_matches('|').split('|').map(ticked);
        let component = cells.next().unwrap_or_default();
        let imports = cells.next().unwrap_or_default();
        assert_eq!(component.len(), 1, "one component per row: {row}");
        let repeated = rows.insert(component[0].clone(), imports.into_iter().collect());
        assert!(repeated.is_none(), "{row} is listed twice");
    }

    rows
}

/// The top-level components `code` names, however it writes the path:
/// inline, imported, grouped, renamed, re-exported or by climbing out with
/// `super`. `library` is how the file names the crate root (`crate`, or
/// `sweep` in the binary) and `depth` how many modules deep the file is,
/// so a `super` chain that long reaches the root. Text that only looks like
/// a path is read as one, which can only make the guard stricter.
fn components_named(
    code: &str,
    library: &str,
    depth: usize,
    components: &[String],
) -> BTreeSet<String> {
    let component = |name: &str| {
        REEXPORTS
            .iter()
            .find(|(export, _)| *export == name)
            .map(|(_, from)| (*from).to_owned())
            .or_else(|| components.iter().find(|c| *c == name).cloned())
    };

    // The component a path names once it has reached the crate root.
    let from_root = |path: &str| {
        let name: String = path
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        component(&name)
    };

    // What follows the crate root in `path`, when `path` starts there.
    let below_root = |path: &str| -> Option<String> {
        if let Some(rest) = path.strip_prefix(&format!("{library}::")) {
            return Some(rest.to_owned());
        }

        let mut rest = path;
        let mut climbed = 0;

        while let Some(next) = rest.strip_prefix("super::") {
            rest = next;
            climbed += 1;
        }

        (climbed > 0 && climbed >= depth).then(|| rest.to_owned())
    };

    let flat = code
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(" ::", "::")
        .replace(":: ", "::");
    let mut named = BTreeSet::new();

    for start in [library, "super"] {
        for (i, _) in flat.match_indices(&format!("{start}::")) {
            let word = flat[..i]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == ':'));

            if word {
                named.extend(below_root(&flat[i..]).and_then(|rest| from_root(&rest)));
            }
        }
    }

    for path in imported_paths(code) {
        named.extend(below_root(&path).and_then(|rest| from_root(&rest)));
    }

    named
}

/// The modules of a product source below the crate root: `src/a/b.rs` and
/// `src/a/b/mod.rs` are both `["a", "b"]`.
fn module_path(rel: &str) -> Vec<String> {
    let path = rel.trim_start_matches("src/").trim_end_matches(".rs");
    path.split('/')
        .filter(|segment| *segment != "mod")
        .map(str::to_owned)
        .collect()
}

/// Every import between components is one docs/architecture.md lists, and
/// every listed one exists. The documented rules that follow from the
/// table (nothing but `tui::sweep` and the native adapters names the
/// executor, `classify` never names `policy`, `home` names nothing, no
/// product source names the test kit) hold because the table does.
#[test]
fn components_import_only_what_the_architecture_lists() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let documented = documented_imports();
    let mut components: Vec<String> = std::fs::read_dir(root.join("src"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .map(|name| name.trim_end_matches(".rs").to_owned())
        .filter(|name| name != "lib")
        .collect();
    components.sort();

    // Every component has a row, except the test kit, which has none
    // because nothing may name it.
    for c in components.iter().filter(|c| *c != "testkit") {
        assert!(documented.contains_key(c), "no row for `{c}`");
    }

    let exports = std::fs::read_to_string(root.join("src/lib.rs")).unwrap();
    let exports: Vec<_> = code_only(&exports)
        .lines()
        .filter(|l| l.trim_start().starts_with("pub use "))
        .map(|l| l.trim().to_owned())
        .collect();
    assert_eq!(exports, ["pub use home::Home;"], "update REEXPORTS");

    let mut actual: BTreeMap<String, BTreeSet<String>> = documented
        .keys()
        .map(|k| (k.clone(), BTreeSet::new()))
        .collect();

    for (rel, code) in product_sources() {
        let modules = module_path(&rel);

        // The crate root only declares the components, and a `tests`
        // module is compiled for tests alone.
        if rel == "src/lib.rs" || modules.iter().any(|m| m == "tests") {
            continue;
        }

        // The row with the longest path this file lies under.
        let row = (1..=modules.len())
            .rev()
            .map(|n| modules[..n].join("::"))
            .find(|path| documented.contains_key(path))
            .unwrap_or_else(|| panic!("{rel} belongs to no documented component"));

        let library = if rel == "src/main.rs" {
            "sweep"
        } else {
            "crate"
        };

        let mut named = components_named(&code, library, modules.len(), &components);
        named.remove(&modules[0]);
        actual.entry(row).or_default().extend(named);
    }

    for (component, listed) in &documented {
        let found = &actual[component];
        let unlisted: Vec<_> = found.difference(listed).collect();
        let gone: Vec<_> = listed.difference(found).collect();
        assert!(
            unlisted.is_empty() && gone.is_empty(),
            "`{component}` names {unlisted:?} without a row entry and no longer names {gone:?} \
             (docs/architecture.md, Imports between components)"
        );
    }
}

#[test]
fn import_guard_sees_every_way_to_name_a_component() {
    let components: Vec<String> = ["cli", "execute", "home", "plan", "policy", "storage"]
        .map(str::to_owned)
        .to_vec();

    let named = |code: &str, library: &str, depth: usize| -> Vec<String> {
        components_named(code, library, depth, &components)
            .into_iter()
            .collect()
    };

    assert_eq!(
        named("let r = crate::policy::Reason::Kept;", "crate", 1),
        ["policy"]
    );
    assert_eq!(
        named("use crate::{storage::State, policy as rules};", "crate", 1),
        ["policy", "storage"]
    );
    assert_eq!(
        named("use crate :: \n execute as engine;", "crate", 2),
        ["execute"]
    );
    assert_eq!(named("fn f(home: &crate::Home) {}", "crate", 1), ["home"]);
    assert_eq!(named("use sweep::cli::{self, Deps};", "sweep", 1), ["cli"]);

    // A `super` chain as long as the file is deep reaches the root.
    assert_eq!(
        named("use super::super::execute::Request;", "crate", 2),
        ["execute"]
    );
    assert_eq!(named("super::plan::build(scan)", "crate", 1), ["plan"]);
    assert_eq!(
        named("use super::{super::storage, plan};", "crate", 2),
        ["storage"]
    );

    // A sibling module, another crate and a longer word are not components.
    assert!(named("use super::plan::Report;", "crate", 2).is_empty());
    assert!(
        named(
            "use serde::storage; let x = mycrate::policy::A;",
            "crate",
            1
        )
        .is_empty()
    );
    assert!(named("use crate::tui::policy;", "crate", 1).is_empty());

    assert_eq!(
        module_path("src/platform/linux/mod.rs"),
        ["platform", "linux"]
    );
    assert_eq!(
        module_path("src/tui/sweep/worker.rs"),
        ["tui", "sweep", "worker"]
    );
    assert_eq!(module_path("src/home.rs"), ["home"]);
}

/// Paths that clippy.toml marks `allow-invalid`: Clippy accepts a name it
/// cannot resolve there, so a misspelled or renamed entry would silently
/// guard nothing. Each is imported here on the platform that has it, which
/// fails the build when the name is wrong.
macro_rules! platform_only {
    ($(#[$cfg:meta] $module:ident: [$($($segment:ident)::+),+ $(,)?])+) => {
        $(
            #[$cfg]
            #[allow(unused_imports)]
            mod $module {
                $(use $($segment)::+;)+
            }
        )+

        /// The same paths as text, for every platform.
        const PLATFORM_ONLY: &[&str] = &[$($(stringify!($($segment)::+)),+),+];
    };
}

platform_only! {
    #[cfg(target_os = "macos")]
    macos_only: [libc::setattrlist]
    #[cfg(target_os = "linux")]
    linux_only: [
        rustix::fs::ioctl_setflags,
        rustix::fs::setxattr,
        rustix::fs::lsetxattr,
        rustix::fs::fsetxattr,
        rustix::fs::removexattr,
        rustix::fs::lremovexattr,
        rustix::fs::fremovexattr,
        rustix::fs::fallocate,
        rustix::fs::copy_file_range,
    ]
}

/// The `path` of every `disallowed-methods` entry in `clippy`, and whether
/// the entry is marked `allow-invalid`.
fn disallowed(clippy: &str) -> Vec<(String, bool)> {
    clippy
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("{ path = \""))
        .map(|line| {
            let path = line["{ path = \"".len()..].split('"').next().unwrap();
            (path.to_owned(), line.contains("allow-invalid = true"))
        })
        .collect()
}

#[test]
fn unresolved_lint_paths_are_pinned_where_they_exist() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let entries = disallowed(&std::fs::read_to_string(root.join("clippy.toml")).unwrap());
    assert!(entries.len() > 50, "clippy.toml not read");
    let mut unresolved: Vec<&str> = entries
        .iter()
        .filter(|(_, allowed)| *allowed)
        .map(|(path, _)| path.as_str())
        .collect();
    let mut pinned: Vec<String> = PLATFORM_ONLY
        .iter()
        .map(|path| path.replace(' ', ""))
        .collect();
    unresolved.sort_unstable();
    pinned.sort();
    assert_eq!(unresolved, pinned);
    // No entry twice, and every line of the list was understood.
    let mut paths: Vec<&str> = entries.iter().map(|(path, _)| path.as_str()).collect();
    paths.sort_unstable();
    paths.dedup();
    assert_eq!(paths.len(), entries.len());
    let clippy = std::fs::read_to_string(root.join("clippy.toml")).unwrap();
    assert_eq!(clippy.matches("path = ").count(), entries.len());
    // Controls: the reader tells the two kinds apart.
    assert_eq!(
        disallowed(
            "  { path = \"a::b\", reason = \"r\" },\n{ path = \"c::d\", reason = \"r\", allow-invalid = true },\n# { path = \"e\" }"
        ),
        [("a::b".to_owned(), false), ("c::d".to_owned(), true)]
    );
}

/// A18: tool lifecycle is research evidence only. `Lifecycle` has no
/// method besides its constructor, assessments do not carry it, and nothing
/// in the policy layer reads it outside validation.
#[test]
fn lifecycle_evidence_has_no_execution_surface() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let model = code_only(&std::fs::read_to_string(root.join("src/policy/model.rs")).unwrap());
    let start = model.find("impl Lifecycle {").expect("impl Lifecycle");
    let body = &model[start..];
    let end = body.find("\n}").expect("end of impl");
    let fns: Vec<&str> = body[..end].lines().filter(|l| l.contains("fn ")).collect();
    assert_eq!(fns.len(), 1, "{fns:?}");
    assert!(fns[0].contains("const fn new"), "{fns:?}");
    let resolve = code_only(&std::fs::read_to_string(root.join("src/policy/resolve.rs")).unwrap());
    assert!(
        !resolve.contains("lifecycle"),
        "resolution reads lifecycle evidence"
    );
    assert!(
        !resolve.contains("Lifecycle"),
        "resolution reads lifecycle evidence"
    );
}

#[test]
fn qualification_has_only_read_only_native_observation() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = vec![
        root.join("src/platform/darwin/live.rs"),
        root.join("src/platform/darwin/config.rs"),
        root.join("src/platform/darwin/processes.rs"),
        root.join("src/platform/linux/live.rs"),
        root.join("src/platform/linux/config.rs"),
        root.join("src/platform/linux/reader.rs"),
        root.join("src/platform/linux/mounts.rs"),
        root.join("src/platform/linux/processes.rs"),
        root.join("src/platform/procfs.rs"),
    ];
    for f in &files {
        assert!(f.exists(), "{} is missing", f.display());
    }
    rust_files(&root.join("src/qualify"), &mut files);
    for f in files {
        if f.ends_with("tests.rs") {
            continue;
        }
        let src = std::fs::read_to_string(&f).unwrap();
        let product = code_only(src.split("#[cfg(test)]\nmod tests {").next().unwrap());
        for forbidden in [
            "Command::new",
            "std::process::Command",
            "run_probes",
            "libc::kill",
            "task_for_pid",
            "mach_vm_read",
            "F_SETLK",
            "LOCK_EX",
            "LOCK_SH",
            "SIGSTOP",
            "SIGTERM",
            "serde::Deserialize",
            // Linux: no tracing, memory or process-argument reads, and no
            // privileged mapping links.
            "PTRACE_",
            "ptrace(",
            "process_vm_readv",
            "\"mem\"",
            "\"cmdline\"",
            "\"environ\"",
            "\"map_files\"",
            "\"comm\"",
            "pidfd_send_signal",
        ] {
            assert!(
                !product.contains(forbidden),
                "{} uses {forbidden}",
                f.display()
            );
        }
    }
}
