//! Native probe lifecycle. Run with --release --test probe_pty -- measure
//! for repeated observations, including survivors on a broken build.
#![allow(clippy::disallowed_methods)] // private fixture only

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn main() {}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn main() {
    native::run();
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod native {
    use crossbeam_channel::{Receiver, RecvTimeoutError, bounded, unbounded};
    use rustix::event::{PollFd, PollFlags, poll};
    use rustix::io::Errno;
    use rustix::process::{Pid, Signal, getpgrp, getpid, kill_process, test_kill_process};
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    use rustix::termios::{Termios, Winsize, tcgetattr, tcsetwinsize};
    use std::fs::{self, File};
    use std::io::{Read, Write};
    use std::os::fd::OwnedFd;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::time::{Duration, Instant};
    use sweep::tui::terminal::{LEAVE_ALT, PASTE_OFF, SHOW_CURSOR};

    include!("support/pty.rs");

    // A tool and its worker share a group, but have independent gates.
    // Losing the test connection (even on panic) tells both to exit. No
    // cleanup signal is ever sent to a PID read from a readiness record.
    fn tool(worker: bool) {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let mut gate = UnixStream::connect(home.join("gate")).unwrap();
        gate.set_read_timeout(Some(WAIT)).unwrap();
        let mut child = (!worker).then(|| {
            Command::new(std::env::current_exe().unwrap())
                .arg("worker")
                .spawn()
                .unwrap()
        });
        let pid = getpid().as_raw_pid();
        writeln!(gate, "{pid} {}", getpgrp().as_raw_pid()).unwrap();
        let mut command = [0];
        let released = gate.read_exact(&mut command).is_ok();
        if let Some(child) = &mut child {
            child.wait().unwrap();
        }
        if released {
            fs::write(home.join(pid.to_string()), command).unwrap();
            if !worker {
                println!("/fixture/go\n/fixture/mod\n{}/root/fresh", home.display());
            }
        }
    }

    struct Member {
        pid: Pid,
        group: Pid,
        gate: UnixStream,
    }

    impl Member {
        fn ready(listener: &UnixListener) -> Self {
            let timeout = WAIT.try_into().unwrap();
            assert_eq!(
                poll(&mut [PollFd::new(listener, PollFlags::IN)], Some(&timeout)).unwrap(),
                1
            );
            let (gate, _) = listener.accept().unwrap();
            gate.set_read_timeout(Some(WAIT)).unwrap();
            let mut record = String::new();
            std::io::BufRead::read_line(&mut std::io::BufReader::new(&gate), &mut record).unwrap();
            let (pid, group) = record.strip_suffix('\n').unwrap().split_once(' ').unwrap();
            let parse = |s: &str| Pid::from_raw(s.parse().unwrap()).unwrap();
            Self {
                pid: parse(pid),
                group: parse(group),
                gate,
            }
        }

        fn gone(&self) -> bool {
            test_kill_process(self.pid) == Err(Errno::SRCH)
        }
    }

    fn ready(listener: &UnixListener, count: usize) -> Vec<Member> {
        let members: Vec<_> = (0..2 * count).map(|_| Member::ready(listener)).collect();
        let leaders: Vec<_> = members.iter().filter(|m| m.pid == m.group).collect();
        assert_eq!(leaders.len(), count);
        for leader in leaders {
            assert_eq!(members.iter().filter(|m| m.group == leader.pid).count(), 2);
        }
        assert!(members.iter().all(|m| !m.gone()));
        members
    }

    fn wait_gone(members: &[Member], deadline: Instant) {
        while !members.iter().all(Member::gone) {
            assert!(Instant::now() < deadline, "fixture survived cancellation");
            std::thread::yield_now();
        }
    }

    struct Sweep(Option<Child>);
    impl Drop for Sweep {
        fn drop(&mut self) {
            if let Some(child) = &mut self.0 {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Case {
        Quit,
        Cancel,
        Retry,
        Parallel,
        Hup,
        Int,
        Burst,
        Passive,
        Disabled,
    }

    fn exercise(case: Case, measure: bool) -> Duration {
        use Case::*;
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let root = home.join("root");
        fs::create_dir_all(root.join("fresh")).unwrap();
        fs::write(root.join("fresh/file"), b"data").unwrap();
        let listener = UnixListener::bind(home.join("gate")).unwrap();
        let exe = std::env::current_exe().unwrap();
        for tool in ["go", "npm", "brew"] {
            std::os::unix::fs::symlink(&exe, home.join(tool)).unwrap();
        }

        let mut pty = Pty::open(150, 32);
        assert!(pty.path.is_absolute());
        let before = tcgetattr(&pty.slave).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_sweep"));
        cmd.env_clear()
            .env("HOME", &home)
            .env("SWEEP_PTY_CHILD", "probe")
            .current_dir(&home)
            .env("PATH", &home)
            .env("GOENV", "off")
            .env("TERM", "xterm-256color")
            .env("HOMEBREW_CACHE", home.join("brew-cache"))
            .env("HOMEBREW_PREFIX", home.join("prefix"))
            .arg("explore");
        if !matches!(case, Parallel | Passive | Disabled) {
            cmd.env("npm_config_cache", home.join("npm-cache"));
        }
        if case != Passive {
            cmd.arg("--probe");
        }
        if case == Disabled {
            cmd.arg("--no-probe");
        }
        let launched = Instant::now();
        let mut sweep = Sweep(Some(
            cmd.arg(&root)
                .stdin(pty.stdio())
                .stdout(pty.stdio())
                .stderr(pty.stdio())
                .spawn()
                .unwrap(),
        ));
        let child = sweep.0.as_mut().unwrap();
        pty.wait_for(b"\x1b[?1049h");
        let passive = matches!(case, Passive | Disabled);
        if passive {
            pty.wait_for(b"fresh");
        }
        let mut members = ready(
            &listener,
            if passive {
                0
            } else if case == Parallel {
                2
            } else {
                1
            },
        );
        let start = Instant::now();
        match case {
            Hup | Int | Burst => {
                let pid = Pid::from_child(child);
                if case == Burst {
                    kill_process(pid, Signal::TERM).unwrap();
                }
                kill_process(
                    pid,
                    if case == Int {
                        Signal::INT
                    } else {
                        Signal::HUP
                    },
                )
                .unwrap();
            }
            Cancel | Retry => {
                pty.send(b"\x03");
                pty.wait_screen(150, 32, |s| {
                    s.contains("interrupted during target discovery")
                });
                if measure {
                    // Match the reviewer's observation interval, after the interrupted frame.
                    let _ = crossbeam_channel::after(Duration::from_millis(100)).recv();
                    println!(
                        "alive before q: {}",
                        members.iter().filter(|m| !m.gone()).count()
                    );
                } else {
                    // A normal three-second probe timeout cannot satisfy cancellation.
                    wait_gone(&members, launched + sweep::targets::PROBE_TIMEOUT);
                    assert!(launched.elapsed() < sweep::targets::PROBE_TIMEOUT);
                }
                assert!(child.try_wait().unwrap().is_none());
                if case == Retry {
                    pty.send(b"r");
                    let mut fresh = ready(&listener, 1);
                    for m in &mut fresh {
                        m.gate.write_all(b"r").unwrap();
                    }
                    pty.wait_screen(150, 32, |s| s.contains("fresh"));
                    pty.send(b"6");
                    pty.wait_screen(150, 32, |s| {
                        s.contains("Storage by ecosystem") && s.contains(" Go")
                    });
                    pty.send(b"\r");
                    pty.wait_screen(150, 32, |s| {
                        s.contains("/root/fresh") && s.contains("go/cache")
                    });
                    wait_gone(&fresh, Instant::now() + WAIT);
                }
                pty.send(b"q");
            }
            _ => pty.send(b"q"),
        }
        let status = wait_exit(sweep.0.take().unwrap());
        let elapsed = start.elapsed();
        let survivors = members.iter().filter(|m| !m.gone()).count();
        let leaders = members
            .iter()
            .filter(|m| m.pid == m.group && !m.gone())
            .count();
        // Now allow any survivors to prove they could still produce output.
        for m in &mut members {
            let _ = m.gate.write_all(b"x");
        }
        wait_gone(&members, Instant::now() + Duration::from_secs(3));
        let late = members
            .iter()
            .filter(|m| home.join(m.pid.as_raw_pid().to_string()).exists())
            .count();
        println!(
            "{case:?} {elapsed:?} {status} surviving leaders={leaders} members={survivors} late markers={late}"
        );
        pty.drain();
        assert_restored(&pty, &before);
        assert_eq!(
            status.code(),
            Some(if matches!(case, Hup | Int | Burst) {
                130
            } else {
                0
            })
        );
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        if !measure && case != Burst {
            assert_eq!((leaders, late), (0, 0));
        }
        elapsed
    }

    pub fn run() {
        use Case::*;
        let arg = std::env::args().nth(1);
        if std::env::var("SWEEP_PTY_CHILD").as_deref() == Ok("probe") {
            return tool(arg.as_deref() == Some("worker"));
        }
        match arg.as_deref() {
            Some("measure") => {
                for case in [Quit, Cancel] {
                    let mut times = [Duration::ZERO; 10];
                    for time in &mut times {
                        *time = exercise(case, true);
                    }
                    times.sort();
                    println!(
                        "{case:?} n=10 median={:?} max={:?}",
                        (times[4] + times[5]) / 2,
                        times[9]
                    );
                }
                exercise(Burst, true);
            }
            filter => {
                for case in [
                    Quit, Cancel, Retry, Parallel, Hup, Int, Burst, Passive, Disabled,
                ] {
                    if filter.is_none_or(|f| f.starts_with('-') || format!("{case:?}").contains(f))
                    {
                        exercise(case, false);
                    }
                }
            }
        }
    }
}
