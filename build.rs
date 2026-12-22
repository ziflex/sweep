//! Embeds build metadata for `sweep version`: the git commit and commit date
//! (when building from a git checkout) and the compiler version. Read-only:
//! only `git rev-parse`, `git log` and `rustc --version` are executed.

use std::path::Path;
use std::process::Command;

fn output(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8(out.stdout).ok()?.trim().to_owned()).filter(|s| !s.is_empty())
}

// Cargo can extract a crate under an unrelated checkout (including target/package).
// Only consult Git in a checkout rooted here. Native release exports supply
// both fields explicitly, while a registry build has neither Git nor a date.
fn provenance() -> (Option<String>, Option<String>) {
    if Path::new(".cargo_vcs_info.json").exists() {
        return (None, None);
    }

    let commit = std::env::var("SWEEP_GIT_COMMIT").ok();
    let date = std::env::var("SWEEP_GIT_DATE").ok();

    if commit.is_some() || !Path::new(".git").exists() {
        return (commit, date);
    }

    if let Some(dir) = output("git", &["rev-parse", "--git-dir"]) {
        for f in ["HEAD", "logs/HEAD"] {
            let p = Path::new(&dir).join(f);
            if p.exists() {
                println!("cargo:rerun-if-changed={}", p.display());
            }
        }
    }

    (
        output("git", &["rev-parse", "HEAD"]),
        date.or_else(|| output("git", &["log", "-1", "--format=%cs"])),
    )
}

fn main() {
    for var in ["SWEEP_GIT_COMMIT", "SWEEP_GIT_DATE"] {
        println!("cargo:rerun-if-env-changed={var}");
    }

    println!("cargo:rerun-if-changed=build.rs");

    let (commit, date) = provenance();
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let rustc = output(&rustc, &["--version"])
        .map(|v| v.split_whitespace().take(2).collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    println!(
        "cargo:rustc-env=SWEEP_BUILD_COMMIT={}",
        commit.unwrap_or_default()
    );
    println!(
        "cargo:rustc-env=SWEEP_BUILD_DATE={}",
        date.unwrap_or_default()
    );
    println!("cargo:rustc-env=SWEEP_BUILD_RUSTC={rustc}");
}
