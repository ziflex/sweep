// The release executable under test and its freshness rule, shared by the
// Darwin release PTY cases and `tests/linux_sweep_pty.rs`. Included with
// `include!`, so every path below is fully qualified.

fn binary() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/release/sweep")
}

/// Split a Makefile-style dependency line, honouring backslash escapes.
fn dep_paths(line: &str) -> Vec<std::path::PathBuf> {
    let mut paths = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => cur.extend(chars.next()),
            c if c.is_whitespace() => {
                if !cur.is_empty() {
                    paths.push(std::path::PathBuf::from(std::mem::take(&mut cur)));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        paths.push(std::path::PathBuf::from(cur));
    }
    paths
}

/// A leftover release build would qualify code that is not under test.
/// Refuse an executable older than any input in Cargo's dependency file
/// for it, or one that does not embed this test binary's commit. Checked
/// without executing the binary outside the sandbox.
fn fresh_binary() -> std::path::PathBuf {
    const REBUILD: &str = "run cargo build --locked --release in the default target directory";
    let sweep = binary();
    let built = std::fs::symlink_metadata(&sweep)
        .unwrap_or_else(|e| panic!("{}: {e}; {REBUILD}", sweep.display()));
    assert!(built.is_file(), "{} is not a file", sweep.display());
    let built = built.modified().unwrap();
    let info = std::fs::read_to_string(sweep.with_extension("d"))
        .unwrap_or_else(|e| panic!("dependency file for {}: {e}; {REBUILD}", sweep.display()));
    let rule = info.lines().next().unwrap_or_default();
    let mut paths = dep_paths(rule).into_iter();
    let target = paths.next().unwrap_or_default();
    assert!(
        target.as_os_str().to_string_lossy().ends_with(':'),
        "malformed dependency file for {}",
        sweep.display()
    );
    let inputs: Vec<_> = paths.collect();
    assert!(
        !inputs.is_empty(),
        "no inputs recorded for {}",
        sweep.display()
    );
    for input in inputs {
        let changed = std::fs::symlink_metadata(&input)
            .and_then(|m| m.modified())
            .unwrap_or_else(|e| panic!("{}: {e}; {REBUILD}", input.display()));
        assert!(
            changed <= built,
            "{} changed after {} was built; {REBUILD}",
            input.display(),
            sweep.display()
        );
    }
    let commit = env!("SWEEP_BUILD_COMMIT");
    if !commit.is_empty() {
        let bytes = std::fs::read(&sweep).unwrap();
        assert!(
            bytes.windows(commit.len()).any(|w| w == commit.as_bytes()),
            "{} was not built from commit {commit}; {REBUILD}",
            sweep.display()
        );
    }
    sweep
}
