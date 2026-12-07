//! Backstop for the read-only guarantee (the primary guard is clippy's
//! `disallowed-methods`, see clippy.toml): no product source file may mention
//! a filesystem-mutating API. Catches what a method lint cannot: raw `libc`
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
];

/// Test-only files: the in-memory filesystem and unit-test modules declared
/// as `#[cfg(test)] mod tests;` (they create fixtures in temporary directories).
const EXEMPT: &[&str] = &[
    "src/testkit.rs",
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
        for (n, line) in code.lines().enumerate() {
            for pat in FORBIDDEN {
                if line.contains(pat) {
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
