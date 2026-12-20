//! Backstop for the read-only guarantee (the primary guard is clippy's
//! `disallowed-methods`, see clippy.toml): only one reviewed statement can use
//! the Darwin removal primitive. Catches what a method lint cannot: raw `libc`
//! calls, open flags, and `use` renames.
//!
//! Comments and test-only code are ignored (see `EXEMPT`).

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
    // Inode flags (Linux; the wrapper and the raw `FS_IOC_SETFLAGS` /
    // `FS_IOC32_SETFLAGS` request), extended attributes, allocation and copies.
    "ioctl_setflags",
    "SETFLAGS",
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

// Reading inode flags or extended attributes stays allowed: no forbidden
// pattern matches a read-only counterpart, and every mutation is still caught.
#[test]
fn flag_and_xattr_guards_distinguish_reads() {
    let flagged = |line: &str| FORBIDDEN.iter().any(|p| contains_api(line, p));
    for read in [
        "rustix::fs::ioctl_getflags(dir)",
        "rustix::fs::getxattr(path, name, buf)",
        "rustix::fs::lgetxattr(path, name, buf)",
        "rustix::fs::fgetxattr(fd, name, buf)",
        "rustix::fs::listxattr(path, buf)",
        "rustix::fs::llistxattr(path, buf)",
        "rustix::fs::flistxattr(fd, buf)",
        "libc::getxattr(path, name, value, size, 0, 0)",
        "libc::fgetxattr(fd, name, value, size, 0, 0)",
        "libc::listxattr(path, list, size, 0)",
        "libc::ioctl(fd, libc::FS_IOC_GETFLAGS, &mut flags)",
        "libc::ioctl(fd, libc::FS_IOC32_GETFLAGS, &mut flags)",
    ] {
        assert!(!flagged(read), "read-only call rejected: {read}");
    }
    for mutation in [
        "rustix::fs::ioctl_setflags(fd, flags)",
        "rustix::fs::setxattr(path, name, value, flags)",
        "rustix::fs::lsetxattr(path, name, value, flags)",
        "rustix::fs::fsetxattr(fd, name, value, flags)",
        "rustix::fs::removexattr(path, name)",
        "rustix::fs::lremovexattr(path, name)",
        "rustix::fs::fremovexattr(fd, name)",
        "rustix::fs::fallocate(fd, mode, 0, len)",
        "rustix::fs::copy_file_range(src, None, dst, None, len)",
        "libc::lsetxattr(path, name, value, size, 0)",
        "libc::fremovexattr(fd, name, 0)",
        "libc::posix_fallocate(fd, 0, len)",
        "libc::copy_file_range(src, null, dst, null, len, 0)",
        "libc::ioctl(fd, libc::FS_IOC_SETFLAGS, &flags)",
        "libc::ioctl(fd, libc::FS_IOC32_SETFLAGS, &flags)",
        "use rustix::fs::fsetxattr as set",
    ] {
        assert!(flagged(mutation), "mutation allowed: {mutation}");
    }
}

const ADAPTER: &str = "src/platform/darwin/removal.rs";
const DISPATCH: &str = "rustix::fs::unlinkat(&b.fd, b.name.as_c_str(), flags)";

fn reviewed(rel: &str, code: &str) -> String {
    if rel == ADAPTER {
        code.replacen(DISPATCH, "REVIEWED_CALL", 1)
    } else {
        code.to_owned()
    }
}

#[test]
fn dispatch_exception_is_single_and_local() {
    let mixed = format!("{DISPATCH} + {DISPATCH} + use rustix::fs::unlinkat as x");
    assert_eq!(reviewed(ADAPTER, &mixed).matches("unlinkat").count(), 2);
    assert_eq!(reviewed("src/scanner/mod.rs", DISPATCH), DISPATCH);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let adapter = code_only(&std::fs::read_to_string(root.join(ADAPTER)).unwrap());
    assert_eq!(adapter.matches(DISPATCH).count(), 1);
    assert_eq!(
        adapter.matches("allow(clippy::disallowed_methods)").count(),
        1
    );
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
        let code = if rel == "src/tui/sweep.rs" {
            let bridge = "use crate::execute as engine;";
            assert_eq!(code.matches(bridge).count(), 1);
            code.replacen(bridge, "", 1)
        } else {
            code.to_owned()
        };
        if !rel.starts_with("src/execute/") && rel != ADAPTER {
            for forbidden in [
                "execute::",
                "crate::execute",
                "removal::",
                "::removal",
                "AuthorizedRequest",
            ] {
                assert!(!code.contains(forbidden), "{rel} reaches {forbidden}");
            }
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
    // entry relative to its verified parent), and the process observer's
    // magic-link examination.
    assert_eq!(
        (opens, path_opens, proc_reopens, leaves, examinations, magic),
        (6, 1, 1, 3, 10, 1)
    );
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
    assert_pure_layer("policy");
}

#[test]
fn planning_layer_is_pure() {
    assert_pure_layer("plan");
}

fn assert_pure_layer(module: &str) {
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
            for pat in IMPURE {
                if line.contains(pat) && !line.contains("forbid(unsafe_code)") {
                    hits.push(format!("{rel}:{}: `{pat}`: {}", n + 1, line.trim()));
                }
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
