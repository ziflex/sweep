//! One private process group per leg. As in targets::probe, never reap its
//! leader while we might still need to signal the group.
use super::{Pty, WAIT};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::process::{
    Pid, Signal, WaitId, WaitIdOptions, WaitIdStatus, kill_process_group, waitid,
};
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, ChildStderr, Command, ExitStatus};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub struct Retired {
    pub status: Option<ExitStatus>,
    pub log: Option<String>,
    pub stopped: bool,
}

pub struct Group {
    child: Option<Child>,
    stop: Arc<AtomicBool>,
}

impl Group {
    pub fn spawn(command: &mut Command, stop: &Arc<AtomicBool>) -> Self {
        assert!(!stop.load(Ordering::SeqCst));
        let child = command.process_group(0).spawn().unwrap();

        Self {
            child: Some(child),
            stop: Arc::clone(stop),
        }
    }

    pub fn checkpoint(&self) {
        assert!(!self.stop.load(Ordering::SeqCst), "interrupted");
    }

    pub fn release_reference(&mut self) {
        self.checkpoint();
        let input = self.child.as_mut().unwrap().stdin.take();
        input.unwrap().write_all(&[1]).unwrap();
    }

    pub fn running(&self) {
        self.checkpoint();
        assert!(!self.exited(), "launcher exited early");
    }

    pub fn wait(&self, pty: &mut Pty) {
        let end = Instant::now() + WAIT * 3;

        while !self.exited() {
            self.checkpoint();
            assert!(Instant::now() < end, "child did not finish");

            if let Ok(bytes) = pty.rx.recv_timeout(Duration::from_millis(20)) {
                pty.seen.extend(bytes);
            }
        }
    }

    pub fn retire(mut self) -> Retired {
        let clean = matches!(self.observe(), Ok(Some(s)) if s.exit_status() == Some(0));
        let mut child = self.child.take().unwrap();

        // The fixed launcher emits its one result only after reaping every
        // child. A normal exit with this record and EOF needs no signal.
        // Signalling an empty group can return EPERM on Darwin.
        let mut log = None;

        if clean {
            log = child.stderr.take().and_then(diagnostics);

            if log
                .as_deref()
                .and_then(|s| s.lines().last())
                .is_some_and(|s| s.starts_with("PERF6A "))
            {
                return Retired {
                    status: child.wait().ok(),
                    log,
                    stopped: true,
                };
            }
        }

        // A child holding stderr can outlive a failed launcher. Stop it
        // while the unreaped leader still reserves the group ID.
        let (status, stopped) = stop_and_reap(&mut child);
        let log = log.or_else(|| child.stderr.take().and_then(diagnostics));
        Retired {
            status,
            log,
            stopped,
        }
    }

    fn exited(&self) -> bool {
        self.observe().unwrap().is_some()
    }

    fn observe(&self) -> Result<Option<WaitIdStatus>, Errno> {
        let pid = Pid::from_child(self.child.as_ref().unwrap());
        let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;

        loop {
            match waitid(WaitId::Pid(pid), options) {
                Err(Errno::INTR) => continue,
                result => return result,
            }
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            stop_and_reap(&mut child);
        }
    }
}

/// Installed only in a one-leg supervisor process. Keep the handlers until
/// it exits so another interrupt cannot bypass the final checks.
pub fn interrupt_flag() -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));

    for signal in [SIGINT, SIGTERM, SIGHUP] {
        signal_hook::flag::register(signal, Arc::clone(&stop)).unwrap();
    }

    stop
}

fn stop_and_reap(child: &mut Child) -> (Option<ExitStatus>, bool) {
    let group = Pid::from_child(child);
    let stopped = kill_process_group(group, Signal::KILL);
    let _ = child.kill();
    (
        child.wait().ok(),
        matches!(stopped, Ok(()) | Err(Errno::SRCH)),
    )
}

// The group signal can precede the last writer's exit. Require EOF, but
// never block on an inherited pipe or accept a truncated result.
fn diagnostics(mut pipe: ChildStderr) -> Option<String> {
    rustix::io::ioctl_fionbio(&pipe, true).ok()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut log = Vec::new();
    let mut chunk = [0_u8; 1024];

    while log.len() < 16_384 && Instant::now() < deadline {
        match pipe.read(&mut chunk) {
            Ok(0) => return String::from_utf8(log).ok(),
            Ok(n) => log.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                let left = deadline.saturating_duration_since(Instant::now());
                let timeout = Timespec::try_from(left).ok()?;
                poll(&mut [PollFd::new(&pipe, PollFlags::IN)], Some(&timeout)).ok()?;
            }
            Err(_) => return None,
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::Stdio;

    fn helper(role: &str) -> Command {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "process::tests::launcher_failure_and_interrupt_retire_the_group",
            "--nocapture",
        ])
        .env_clear()
        .env("PERF6A_TEST_ROLE", role);
        cmd
    }

    // A harmless writer inherits stderr and blocks on the owner's open
    // pipe. Only group shutdown can produce EOF before the owner releases it.
    #[test]
    fn launcher_failure_and_interrupt_retire_the_group() {
        match std::env::var("PERF6A_TEST_ROLE").as_deref() {
            Ok("complete") => eprintln!("PERF6A {{}}"),
            Ok("writer") => {
                eprintln!("holding");
                block();
            }
            Ok(role @ ("exit" | "block")) => {
                let _writer = helper("writer").spawn().unwrap();

                if role == "block" {
                    block();
                }

                std::process::exit(17);
            }
            Ok("owner") => {
                // Process-wide signal handlers belong only in this child.
                let stop = interrupt_flag();
                check_retirement("complete", &stop);
                check_retirement("exit", &stop);
                check_retirement("block", &stop);
                println!("all retired");
            }
            _ => {
                let output = helper("owner").output().unwrap();
                assert!(output.status.success(), "{output:?}");
                assert!(
                    String::from_utf8(output.stdout)
                        .unwrap()
                        .contains("all retired")
                );
            }
        }
    }

    fn block() {
        let mut byte = [0];
        let _ = std::io::stdin().read(&mut byte);
    }

    fn check_retirement(role: &str, stop: &Arc<AtomicBool>) {
        let mut cmd = helper(role);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut group = Group::spawn(&mut cmd, stop);
        let child = group.child.as_mut().unwrap();
        let gate = child.stdin.take().unwrap();
        let pipe = child.stderr.as_ref().unwrap();
        let timeout = Timespec::try_from(WAIT).unwrap();
        assert_eq!(
            poll(&mut [PollFd::new(pipe, PollFlags::IN)], Some(&timeout)),
            Ok(1)
        );

        if role != "block" {
            let end = Instant::now() + WAIT;
            while !group.exited() {
                assert!(Instant::now() < end);
                std::thread::yield_now();
            }
        } else {
            assert!(!group.exited());
            signal_hook::low_level::raise(SIGINT).unwrap();
            assert!(std::panic::catch_unwind(|| group.checkpoint()).is_err());
        }

        let Retired {
            status,
            log,
            stopped,
        } = group.retire();
        assert!(stopped);

        if role == "complete" {
            assert_eq!(log.as_deref(), Some("PERF6A {}\n"));
            assert!(status.unwrap().success());
            return;
        }

        assert_eq!(log.as_deref(), Some("holding\n"));

        if role == "exit" {
            assert_eq!(status.unwrap().code(), Some(17));
        } else {
            assert_eq!(status.unwrap().signal(), Some(libc::SIGKILL));
        }

        drop(gate);
    }
}
