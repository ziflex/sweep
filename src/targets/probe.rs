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
//! * standard input closed, standard error discarded, working directory `/`
//!   (no project-level `go.mod`/`.npmrc` is picked up);
//! * `GOTOOLCHAIN=local` (never download a toolchain), `HOMEBREW_NO_AUTO_UPDATE`,
//!   `HOMEBREW_NO_ANALYTICS`, `HOMEBREW_NO_ENV_HINTS`,
//!   `npm_config_update_notifier=false`, `NO_UPDATE_NOTIFIER`;
//! * the tool is the leader of its own process group;
//! * standard output larger than 64 KiB is **rejected**, not truncated;
//! * a non-zero exit, invalid UTF-8, a timeout ([`PROBE_TIMEOUT`]) or
//!   cancellation falls back to the default.
//!
//! Lifecycle guarantees (no helper threads, no async runtime): the calling
//! thread multiplexes the non-blocking output pipe, the deadline and the
//! cancellation predicate with `poll(2)` in steps of at most [`STEP`]. The
//! tool is always reaped before the function returns. When the tool exits,
//! or on timeout, oversized output or cancellation, its whole process group
//! is killed; the group is signalled while the tool is still unreaped (a
//! zombie keeps its PID and group id reserved), so the signal cannot reach
//! an unrelated process that reused the id. A descendant that leaves the
//! group (`setsid`) cannot be killed this way, but it can no longer hold
//! the caller: the read end of the pipe is closed on return.

use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};

/// Bounds every tool query.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Largest accepted standard output; anything longer is rejected.
pub const MAX_OUTPUT: usize = 64 * 1024;

/// Longest the supervising loop blocks before re-checking the deadline and
/// the cancellation predicate.
const STEP: Duration = Duration::from_millis(10);

/// Runs `name args…` as described in the module documentation and returns
/// its standard output if it exits successfully within `timeout`.
pub fn exec_probe(name: &str, args: &[&str], timeout: Duration) -> Option<String> {
    exec_probe_cancellable(name, args, timeout, &|| false)
}

/// [`exec_probe`] that also stops (killing the tool's process group) as
/// soon as `cancelled` returns true; it is polled at least every [`STEP`].
pub fn exec_probe_cancellable(
    name: &str,
    args: &[&str],
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Option<String> {
    if cancelled() {
        return None;
    }
    let deadline = Instant::now() + timeout;
    let mut child = spawn(name, args)?;
    let out = supervise(&mut child, deadline, cancelled)?;
    String::from_utf8(out).ok().filter(|_| !cancelled())
}

fn spawn(name: &str, args: &[&str]) -> Option<Child> {
    Command::new(name)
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
        .process_group(0)
        .spawn()
        .ok()
}

enum Drained {
    /// The pipe is empty for now.
    Pending,
    /// Every writer has closed the pipe.
    Eof,
    /// More than [`MAX_OUTPUT`] bytes, or a read error.
    Reject,
}

/// Reads everything currently available from the non-blocking pipe.
fn drain(fd: &impl rustix::fd::AsFd, out: &mut Vec<u8>) -> Drained {
    let mut chunk = [0u8; 8192];
    loop {
        match rustix::io::read(fd, &mut chunk) {
            Ok(0) => return Drained::Eof,
            Ok(n) => {
                out.extend_from_slice(&chunk[..n]);
                if out.len() > MAX_OUTPUT {
                    return Drained::Reject;
                }
            }
            Err(Errno::INTR) => {}
            Err(Errno::AGAIN) => return Drained::Pending,
            Err(_) => return Drained::Reject,
        }
    }
}

/// Whether the child has exited, *without* reaping it (`WNOWAIT`), so its
/// process-group id stays reserved while the rest of the group is killed.
/// `None` if the kernel cannot tell.
fn exited(pid: Pid) -> Option<bool> {
    let opts = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    loop {
        match waitid(WaitId::Pid(pid), opts) {
            Ok(st) => return Some(st.is_some()),
            Err(Errno::INTR) => {}
            Err(_) => return None,
        }
    }
}

/// Kills the group (the child is still unreaped, so the id is ours), then
/// the child itself, and reaps it.
fn terminate(child: &mut Child, pgid: Pid) {
    let _ = kill_process_group(pgid, Signal::KILL);
    let _ = child.kill();
    let _ = child.wait();
}

/// Collects the child's output until it exits, the deadline passes or
/// `cancelled` returns true. The child is reaped on every path.
fn supervise(
    child: &mut Child,
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Option<Vec<u8>> {
    let pgid = Pid::from_child(child);
    // Spawning itself can race cancellation. The leader is still ours
    // even if it has already exited, so signal the group before reaping.
    if cancelled() {
        terminate(child, pgid);
        return None;
    }
    let Some(stdout) = child.stdout.take() else {
        terminate(child, pgid);
        return None;
    };
    if rustix::io::ioctl_fionbio(&stdout, true).is_err() {
        terminate(child, pgid);
        return None;
    }
    let mut out = Vec::new();
    let mut eof = false;
    loop {
        if !eof {
            match drain(&stdout, &mut out) {
                Drained::Pending => {}
                Drained::Eof => eof = true,
                Drained::Reject => {
                    terminate(child, pgid);
                    return None;
                }
            }
        }
        match exited(pgid) {
            Some(true) => {
                // Lingering group members are not waited for: kill them
                // while the zombie leader still pins the group id, take what
                // they already wrote, then reap.
                let _ = kill_process_group(pgid, Signal::KILL);
                let complete = eof || !matches!(drain(&stdout, &mut out), Drained::Reject);
                let status = child.wait().ok()?;
                return (complete && status.success()).then_some(out);
            }
            Some(false) => {}
            None => {
                // waitid is unusable here; fall back to a reaping check and
                // forgo the group kill (the id may be reused once reaped).
                if let Ok(Some(status)) = child.try_wait() {
                    let complete = eof || !matches!(drain(&stdout, &mut out), Drained::Reject);
                    return (complete && status.success()).then_some(out);
                }
            }
        }
        let now = Instant::now();
        if now >= deadline || cancelled() {
            terminate(child, pgid);
            return None;
        }
        let step = (deadline - now).min(STEP);
        if eof {
            // The pipe is closed but the child lives on: poll would return
            // at once (POLLHUP), so wait for the exit with a plain step.
            std::thread::sleep(step);
        } else {
            let timeout = Timespec::try_from(step).unwrap_or(Timespec {
                tv_sec: 0,
                tv_nsec: 10_000_000,
            });
            let mut fds = [PollFd::new(&stdout, PollFlags::IN)];
            let _ = poll(&mut fds, Some(&timeout));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORT: Duration = Duration::from_millis(200);
    /// Generous bound for "returned promptly" on a loaded CI runner.
    const PROMPT: Duration = Duration::from_secs(2);

    fn sh(script: &str, timeout: Duration) -> Option<String> {
        exec_probe("/bin/sh", &["-c", script], timeout)
    }

    /// Runs `/bin/sh -c script` through `supervise` and reports whether the
    /// child was reaped afterwards.
    fn supervised(
        script: &str,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> (Option<Vec<u8>>, bool) {
        let mut child = spawn("/bin/sh", &["-c", script]).expect("spawn /bin/sh");
        let pid = Pid::from_child(&child);
        let out = supervise(&mut child, Instant::now() + timeout, cancelled);
        let opts = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        let reaped = matches!(waitid(WaitId::Pid(pid), opts), Err(Errno::CHILD));
        (out, reaped)
    }

    fn pid_in(out: &str) -> Pid {
        let raw: i32 = out.trim().parse().expect("pid");
        Pid::from_raw(raw).expect("non-zero pid")
    }

    /// The process has gone within `PROMPT`: killed and reaped by init, or
    /// a zombie that an init which does not reap (in some containers) keeps
    /// (Linux `/proc/<pid>/stat` state `Z` or `X`).
    fn gone(pid: Pid) -> bool {
        let zombie = || {
            std::fs::read_to_string(format!("/proc/{}/stat", pid.as_raw_nonzero()))
                .ok()
                .and_then(|s| {
                    s.rsplit_once(')')
                        .map(|(_, state)| state.trim_start().starts_with(['Z', 'X']))
                })
                .unwrap_or(false)
        };
        let end = Instant::now() + PROMPT;
        while Instant::now() < end {
            if rustix::process::test_kill_process(pid) == Err(Errno::SRCH) || zombie() {
                return true;
            }
            std::thread::yield_now();
        }
        false
    }

    #[test]
    fn success_and_failure() {
        assert_eq!(sh("printf hello", PROBE_TIMEOUT).as_deref(), Some("hello"));
        assert_eq!(sh("printf partial; exit 3", PROBE_TIMEOUT), None);
        assert_eq!(sh("printf '\\377'", PROBE_TIMEOUT), None, "invalid UTF-8");
        assert_eq!(
            exec_probe("sweep-no-such-tool-xyz", &[], PROBE_TIMEOUT),
            None
        );
    }

    #[test]
    fn output_limit_rejects_instead_of_truncating() {
        let exact = format!("head -c {MAX_OUTPUT} /dev/zero");
        assert_eq!(sh(&exact, PROBE_TIMEOUT).map(|s| s.len()), Some(MAX_OUTPUT));
        let over = format!("head -c {} /dev/zero", MAX_OUTPUT + 1);
        assert_eq!(sh(&over, PROBE_TIMEOUT), None);
        // A tool that never stops writing is rejected promptly, not at the
        // deadline.
        let t = Instant::now();
        let (out, reaped) = supervised(
            "while :; do echo yyyyyyyyyyyyyyyy; done",
            PROBE_TIMEOUT * 10,
            &|| false,
        );
        assert_eq!(out, None);
        assert!(reaped);
        assert!(t.elapsed() < PROMPT, "{:?}", t.elapsed());
    }

    #[test]
    fn timeout_kills_and_reaps() {
        let t = Instant::now();
        let (out, reaped) = supervised("sleep 30", SHORT, &|| false);
        assert_eq!(out, None);
        assert!(reaped, "child must be reaped");
        assert!(t.elapsed() < SHORT + PROMPT, "{:?}", t.elapsed());
    }

    #[test]
    fn cancellation_either_side_of_spawn() {
        // A failed spawn alone would also return None.
        let checked = std::cell::Cell::new(false);
        let out = exec_probe_cancellable("/sweep-no-such-tool", &[], SHORT, &|| {
            checked.set(true);
            true
        });
        assert!(checked.get() && out.is_none());

        // Model cancellation inside spawn, with even a successful exit
        // already pending. Never publish its output or abandon the leader.
        let exe = std::env::current_exe().unwrap();
        let mut child = spawn(
            exe.to_str().unwrap(),
            &["--list", "--exact", "no_such_test"],
        )
        .unwrap();
        let pid = Pid::from_child(&child);
        let until = Instant::now() + PROMPT;
        while exited(pid) != Some(true) {
            if Instant::now() >= until {
                terminate(&mut child, pid);
                panic!("expected a pending exit");
            }
            std::thread::yield_now();
        }
        assert_eq!(
            supervise(&mut child, Instant::now() + SHORT, &|| true),
            None
        );
        let opts = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG;
        assert!(matches!(waitid(WaitId::Pid(pid), opts), Err(Errno::CHILD)));
    }

    #[test]
    fn cancellation_is_prompt() {
        let start = Instant::now();
        let cancel_at = start + SHORT;
        let (out, reaped) = supervised("sleep 30", Duration::from_secs(60), &|| {
            Instant::now() >= cancel_at
        });
        assert_eq!(out, None);
        assert!(reaped);
        assert!(start.elapsed() < SHORT + PROMPT, "{:?}", start.elapsed());
    }

    #[test]
    fn descendant_holding_stdout_does_not_pin_the_probe() {
        // The tool exits at once but leaves a background child that keeps
        // the pipe open: the answer arrives without waiting for it, and the
        // descendant is killed with the group.
        let t = Instant::now();
        let out = sh("sleep 30 & echo $!", Duration::from_secs(60)).expect("answer");
        assert!(t.elapsed() < PROMPT, "{:?}", t.elapsed());
        assert!(gone(pid_in(&out)), "background descendant must be killed");

        // The tool itself hangs while a descendant holds the pipe: the
        // deadline still applies and the whole group dies.
        let t = Instant::now();
        let (out, reaped) = supervised("sleep 30 & sleep 30", SHORT, &|| false);
        assert_eq!(out, None);
        assert!(reaped);
        assert!(t.elapsed() < SHORT + PROMPT, "{:?}", t.elapsed());
    }

    #[test]
    fn descendant_escaping_the_group_cannot_pin_the_probe() {
        // `setsid` takes the descendant out of the probe's process group, so
        // it survives the group kill while holding the pipe; the probe must
        // still answer promptly. perl is the only portable way to call
        // setsid(2) from a script; skip where it is absent.
        if exec_probe("perl", &["-e", "print 1"], PROBE_TIMEOUT).is_none() {
            return;
        }
        let script = "use POSIX; my $p = fork(); \
                      if ($p == 0) { POSIX::setsid(); sleep 5; exit 0 } print $p";
        let t = Instant::now();
        let out = exec_probe("perl", &["-e", script], Duration::from_secs(60)).expect("answer");
        assert!(t.elapsed() < PROMPT, "{:?}", t.elapsed());
        let _ = rustix::process::kill_process(pid_in(&out), Signal::KILL);
    }

    #[test]
    fn repeated_failing_probes_leak_no_descriptors_or_children() {
        const CHILD: &str = "SWEEP_PROBE_FDS_CHILD";
        const TEST: &str =
            "targets::probe::tests::repeated_failing_probes_leak_no_descriptors_or_children";
        const COMPLETE: &str = "probe descriptor checks completed";

        fn open_fds() -> usize {
            std::fs::read_dir("/dev/fd").unwrap().count()
        }

        // /dev/fd covers the whole process. Concurrent PTY fixtures can
        // open more descriptors than the leak threshold between samples.
        if std::env::var_os(CHILD).is_none() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST, "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains(COMPLETE),
                "{output:?}"
            );
            return;
        }

        let before = open_fds();
        for i in 0..50 {
            let script = match i % 4 {
                0 => "sleep 30",
                1 => "exit 1",
                2 => "sleep 30 & sleep 30",
                _ => "while :; do echo yyyyyyyyyyyyyyyy; done",
            };
            let (out, reaped) = supervised(script, Duration::from_millis(20), &|| false);
            assert_eq!(out, None, "{script}");
            assert!(reaped, "{script}");
        }

        // A leak here would be one pipe per iteration (≥ 50).
        let after = open_fds();
        assert!(
            after < before + 20,
            "descriptors grew from {before} to {after}"
        );
        println!("{COMPLETE}");
    }
}
