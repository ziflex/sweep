//! Opt-in tool queries (`sweep --probe`).
//!
//! The queries used by the registry — `go env`, `npm config get cache`,
//! `brew --cache`, `brew --prefix` — are intended to only read configuration,
//! but the tools are third-party programs whose behaviour cannot be
//! established as read-only (`go` may download a toolchain selected by
//! `GOTOOLCHAIN`; `npm` and `brew` may write logs, update checks or analytics
//! state). They therefore never run unless the user asks for them, and when
//! they do they run hardened:
//!
//! * standard input closed, standard error discarded, standard output capped
//!   at 64 KiB;
//! * working directory `/` (no project-level `go.mod`/`.npmrc` is picked up);
//! * `GOTOOLCHAIN=local` (never download a toolchain), `HOMEBREW_NO_AUTO_UPDATE`,
//!   `HOMEBREW_NO_ANALYTICS`, `HOMEBREW_NO_ENV_HINTS`,
//!   `npm_config_update_notifier=false`, `NO_UPDATE_NOTIFIER`;
//! * killed after [`PROBE_TIMEOUT`]; a non-zero exit, a timeout or a
//!   non-absolute answer falls back to the default.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Bounds every tool query.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

const MAX_OUTPUT: u64 = 64 * 1024;

/// Runs `name args…` as described in the module documentation and returns
/// its standard output if it exits successfully within `timeout`.
pub fn exec_probe(name: &str, args: &[&str], timeout: Duration) -> Option<String> {
    let mut child = Command::new(name)
        .args(args)
        .current_dir("/")
        .env("GOTOOLCHAIN", "local")
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .env("HOMEBREW_NO_ANALYTICS", "1")
        .env("HOMEBREW_NO_ENV_HINTS", "1")
        .env("npm_config_update_notifier", "false")
        .env("NO_UPDATE_NOTIFIER", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.take(MAX_OUTPUT).read_to_string(&mut s);
        let _ = tx.send(s);
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    if !status.is_some_and(|s| s.success()) {
        return None;
    }
    // The pipe normally closes when the child exits; a grandchild that
    // inherited it could keep it open, so the read is bounded by the same
    // deadline (the reader thread then ends when the pipe finally closes).
    rx.recv_timeout(
        deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(50)),
    )
    .ok()
}
