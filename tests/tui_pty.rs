//! The real `sweep` binary on a pseudoterminal: the explorer starts, draws,
//! quits on keys and signals, and leaves the terminal exactly as it found
//! it. Output that is not a terminal never receives escape sequences.
//!
//! Fixtures are temporary directories; `HOME` points into one, so nothing
//! reads the developer's data. Waiting is bounded by channel timeouts on
//! the terminal output, not by sleeps.
#![cfg(any(target_os = "macos", target_os = "linux"))]
#![allow(clippy::disallowed_methods)] // builds its own fixtures

use crossbeam_channel::{Receiver, RecvTimeoutError, bounded, unbounded};
#[cfg(target_os = "linux")]
use rustix::event::{PollFd, PollFlags, Timespec};
use rustix::io::ioctl_fionread;
use rustix::process::{Pid, Signal, kill_process};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{Action, Termios, Winsize, tcflow, tcgetattr, tcsetwinsize};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use sweep::tui::terminal::{Await, LEAVE_ALT, PASTE_OFF, Phase, Restoration, SHOW_CURSOR};
use sweep::tui::{Session, Theme};

include!("support/pty.rs");

#[path = "support/application_pty.rs"]
mod applications;

/// A home directory with a cache and a project.
fn home() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let h = std::fs::canonicalize(d.path()).unwrap();
    std::fs::create_dir_all(h.join("Library/Caches/app")).unwrap();
    std::fs::write(h.join("Library/Caches/app/blob"), vec![7u8; 64 * 1024]).unwrap();
    std::fs::create_dir_all(h.join("proj/src")).unwrap();
    std::fs::write(h.join("proj/src/main.rs"), b"fn main() {}\n").unwrap();
    std::fs::write(h.join("proj/big.bin"), vec![1u8; 256 * 1024]).unwrap();
    (d, h)
}

fn sweep(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_sweep"));
    c.env_clear()
        .env("HOME", home)
        .env("HOMEBREW_CACHE", home.join("brew"))
        .env("PATH", "/usr/bin:/bin")
        .env("TERM", "xterm-256color")
        .current_dir(home);
    c
}

const ENTER_ALT: &[u8] = b"\x1b[?1049h";

#[test]
fn explorer_reports_target_fallbacks_after_restoring_the_terminal() {
    let (_d, h) = home();
    std::fs::create_dir(h.join(".npmrc")).unwrap();
    let mut pty = Pty::open(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = sweep(&h)
        .args(["explore", "proj"])
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(pty.stdio())
        .spawn()
        .unwrap();

    pty.wait_for(b"big.bin");
    pty.send(b"q");
    assert!(wait_exit(child).success());
    pty.drain();
    assert_restored(&pty, &before);
    let warning = b"sweep: could not read the settings";
    assert_eq!(count(&pty.seen, warning), 1);
    assert!(position(&pty.seen, LEAVE_ALT) < position(&pty.seen, warning));
    assert!(contains(&pty.seen, b"pkg.npm: not_regular"));
}

#[test]
fn explore_draws_and_q_restores_the_terminal() {
    let (_d, h) = home();
    let mut pty = Pty::open(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = sweep(&h)
        .args(["explore", "proj"])
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(pty.stdio())
        .spawn()
        .unwrap();
    pty.wait_for(ENTER_ALT);
    pty.wait_for(b"big.bin");
    // W is only actionable with a selection. Verify its native wiring
    // without ever opening a confirmation.
    pty.wait_screen(100, 30, |s| {
        s.lines()
            .nth(29)
            .is_some_and(|k| k.contains("q quit") && !k.contains("W Sweep"))
    });
    pty.send(b"W");
    // The binary binds the native backend of each supported platform on a
    // terminal session (LINUX.4 on Linux).
    #[cfg(any(all(target_os = "macos", target_arch = "aarch64"), target_os = "linux"))]
    {
        pty.wait_for(b"Select entries before starting Sweep");
        pty.send(b" ");
        pty.wait_screen(100, 30, |s| {
            s.lines().nth(29).is_some_and(|k| k.contains("W Sweep"))
        });
    }
    #[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
    pty.wait_for(b"Sweep unavailable");
    #[cfg(target_os = "linux")]
    linux_explorer_views(&mut pty);
    // Raw mode while running: no echo, no line buffering.
    let during = tcgetattr(&pty.slave).unwrap();
    assert_ne!(modes(&during), modes(&before), "raw mode while running");
    pty.send(b"j");
    pty.send(b"q");
    let status = wait_exit(child);
    pty.drain();
    assert_eq!(status.code(), Some(0));
    assert_restored(&pty, &before);
}

// The PTY can receive the last cell before the owner records the draw.
// An unbound Ctrl+L wakes the loop even if discarded as early input. The
// next cursor hide proves that the preceding frame has been acknowledged.
fn wait_for_scope_redraw(pty: &mut Pty) {
    let start = pty.seen.len();
    let deadline = Instant::now() + WAIT;
    pty.send(b"\x0c");

    while !contains(&pty.seen[start..], b"\x1b[?25l") {
        let left = deadline.saturating_duration_since(Instant::now());
        pty.seen.extend(pty.rx.recv_timeout(left).unwrap());
    }
}

fn resize_explorer(pty: &Pty, child: &Child, cols: u16, rows: u16) {
    tcsetwinsize(
        &pty.slave,
        Winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        },
    )
    .unwrap();
    kill_process(Pid::from_child(child), Signal::WINCH).unwrap();
}

#[test]
fn age_fields_survive_resize_and_scope_changes_reset_search() {
    let (_dir, home) = home();
    File::open(home.join("proj/big.bin"))
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000))
        .unwrap();
    let mut pty = Pty::open(100, 18);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = child_command("entry-age", &pty, pty.stdio())
        .current_dir(&home)
        .spawn()
        .unwrap();
    pty.wait_screen(100, 18, |s| {
        s.contains("Age >30d") && s.contains("big.bin") && !s.contains("src/")
    });
    pty.send(b"f\x1b[A");
    pty.wait_screen(100, 18, |s| {
        s.contains("Newer than:") && s.contains("Enter apply")
    });
    resize_explorer(&pty, &child, 40, 10);
    pty.wait_screen(40, 10, |s| s.contains("9/9") && s.contains("Esc discard"));
    pty.send(b"\x1b[200~1w\x1b[201~\r");
    pty.wait_screen(40, 10, |s| {
        s.contains("Older duration must be < newer duration")
    });
    pty.send(b"\x15\r");
    pty.wait_screen(40, 10, |s| {
        s.contains("Age >30d") && !s.contains("Newer than:")
    });
    pty.send(b"5f1w\r");
    pty.wait_screen(40, 10, |s| s.contains("Age >1w") && s.contains("big.bin"));
    pty.send(b"Oj\r");
    pty.wait_screen(40, 10, |s| s.contains("Preview") && s.contains("[Scan]"));
    // The preview also guards against Enter arriving before its first draw.
    wait_for_scope_redraw(&mut pty);
    pty.send(b"\r");
    pty.wait_screen(40, 10, |s| {
        s.contains("Age >30d") && s.contains("hidden by filters")
    });
    wait_for_scope_redraw(&mut pty);
    pty.send(b"5");
    pty.wait_screen(40, 10, |s| {
        s.contains("Type to search") && !s.contains("Age >")
    });

    // Return to the project, switch to Tree age, then change the only
    // matching file. The next scan must rebuild the evidence.
    pty.send(b"Ojjj\r");
    pty.wait_screen(40, 10, |s| s.contains("1. proj") && s.contains("[Scan]"));
    wait_for_scope_redraw(&mut pty);
    pty.send(b"\r");
    pty.wait_screen(40, 10, |s| s.contains("Age >30d") && s.contains("big.bin"));
    wait_for_scope_redraw(&mut pty);
    pty.send(b"f\x1b[A\x1b[A\x1b[C\r");
    pty.wait_screen(40, 10, |s| {
        s.contains("Tree Age >30d") && s.contains("big.bin")
    });
    File::open(home.join("proj/big.bin"))
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(3_000_000_000))
        .unwrap();
    pty.send(b"r");
    pty.wait_screen(40, 10, |s| {
        s.contains("Tree Age >30d") && s.contains("hidden by filters") && !s.contains("big.bin")
    });
    pty.send(b"Fbig.bin\r");
    pty.wait_screen(40, 10, |s| {
        s.contains("proj/big.bin") && !s.contains("Age >")
    });
    pty.send(b"q");
    assert_eq!(wait_exit(child).code(), Some(0));
    pty.drain();
    assert_restored(&pty, &before);
}

#[test]
fn tree_and_entry_age_switch_on_a_terminal_without_changing_the_sort() {
    let (_dir, home) = home();

    for (path, seconds) in [
        ("proj/src/main.rs", 3_000_000_000),
        ("proj/src", 1_000_000),
        ("proj/big.bin", 1_000_000),
    ] {
        File::open(home.join(path))
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    }

    let mut pty = Pty::open(100, 24);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = child_command("tree-age", &pty, pty.stdio())
        .current_dir(&home)
        .spawn()
        .unwrap();

    let tree = |s: &str| {
        s.contains("Tree Age <7d")
            && s.contains("sort tree modified ↓")
            && s.contains("src/")
            && s.contains("2065-01-24")
            && !s.contains("big.bin")
    };

    pty.wait_screen(100, 24, tree);
    pty.send(b"f\x1b[A\x1b[D\r");
    pty.wait_screen(100, 24, |s| {
        s.contains("Entry Age <7d")
            && s.contains("sort tree modified ↓")
            && s.contains("hidden by filters")
    });
    pty.send(b"f\x1b[A\x1b[C\r");
    pty.wait_screen(100, 24, tree);

    resize_explorer(&pty, &child, 120, 14);
    pty.wait_screen(120, 14, |s| {
        tree(s) && s.lines().nth(13).is_some_and(|row| row.contains("q quit"))
    });
    pty.send(b"I");
    pty.wait_screen(120, 14, |s| {
        s.contains("Esc back to list") && s.contains("proj/src")
    });
    pty.send(b"\x1b[B");
    pty.wait_screen(120, 14, |s| s.contains("↑1 ↓") && s.contains("src/"));
    resize_explorer(&pty, &child, 119, 14);
    pty.wait_screen(119, 14, |s| {
        s.contains("Details") && s.contains("Esc close")
    });
    resize_explorer(&pty, &child, 120, 14);
    pty.wait_screen(120, 14, |s| {
        s.contains("Esc back to list") && s.contains("↑1 ↓")
    });
    pty.send(b"G");
    pty.wait_screen(120, 14, |s| {
        s.contains("Time coverage") && s.contains("whether to delete")
    });
    pty.send(b"\x1b");
    pty.wait_screen(120, 14, |s| {
        s.contains("Details") && !s.contains("Esc back to list")
    });
    pty.send(b"q");
    assert_eq!(wait_exit(child).code(), Some(0));
    pty.drain();
    assert_restored(&pty, &before);
}

#[test]
fn scope_preview_resizes_cancels_and_returns_to_both_projects() {
    let (_dir, home) = home();
    let mut pty = Pty::open(100, 18);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = child_command("scope", &pty, pty.stdio())
        .current_dir(&home)
        .spawn()
        .unwrap();

    pty.wait_screen(100, 18, |s| {
        s.contains("Selected paths (2)") && s.contains("O Change scope")
    });
    pty.send(b" Oj\r");
    pty.wait_screen(100, 18, |s| {
        s.contains("Preview · Home") && s.contains("[Cancel]")
    });
    resize_explorer(&pty, &child, 40, 10);
    pty.wait_screen(40, 10, |s| {
        s.lines().nth(9).is_some_and(|row| row.contains("Esc back"))
            && s.contains("Clears 1 mark")
            && s.contains("[Cancel]")
    });
    wait_for_scope_redraw(&mut pty);
    pty.send(b"\r");
    pty.wait_screen(40, 10, |s| {
        s.contains("Selected paths (2)") && s.contains("1 selected")
    });
    pty.send(b"Oj\r");
    pty.wait_screen(40, 10, |s| s.contains("[Cancel]"));
    pty.send(b"\x1b[C");
    pty.wait_screen(40, 10, |s| s.contains("[Scan]"));
    pty.send(b"\r");
    pty.wait_screen(40, 10, |s| s.contains("proj/") && s.contains("Library/"));
    wait_for_scope_redraw(&mut pty);
    pty.send(b"1");
    pty.wait_screen(40, 10, |s| {
        s.contains("Home directory") && !s.contains("1 selected")
    });
    pty.send(b"Ojjj\r");
    pty.wait_screen(40, 10, |s| {
        s.contains("1. proj") && s.contains("2. Library")
    });
    resize_explorer(&pty, &child, 100, 18);
    pty.wait_screen(100, 18, |s| {
        s.contains("Active · Home directory")
            && s.contains("[Scan]")
            && s.lines()
                .nth(17)
                .is_some_and(|row| row.contains("Esc back"))
    });
    pty.send(b"\x1b[D");
    pty.wait_screen(100, 18, |s| s.contains("[Cancel]"));
    pty.send(b"\x1b[C");
    pty.wait_screen(100, 18, |s| s.contains("[Scan]"));
    pty.send(b"\r");
    pty.wait_screen(100, 18, |s| {
        s.contains("Selected paths (2)")
            && s.contains("proj")
            && s.contains("Library")
            && !s.contains("Preview")
            && !s.contains("1 selected")
    });
    wait_for_scope_redraw(&mut pty);
    pty.send(b"q");
    assert_eq!(wait_exit(child).code(), Some(0));
    pty.drain();
    assert_restored(&pty, &before);
}

#[test]
fn ctrl_c_during_scope_change_keeps_browsing_the_marked_result() {
    let mut pty = Pty::open(80, 18);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = spawn_child("scope-cancel", &pty, pty.stdio());
    pty.wait_screen(80, 18, |s| s.contains("alpha.bin"));
    pty.send(b" Oj\r");
    pty.wait_screen(80, 18, |s| s.contains("[Cancel]"));
    pty.send(b"\t");
    pty.wait_screen(80, 18, |s| s.contains("[Scan]"));
    pty.send(b"\r");
    pty.wait_screen(80, 18, |s| {
        s.contains("Pending · Home") && s.contains("alpha.bin")
    });
    pty.send(b"\x03");
    pty.wait_screen(80, 18, |s| s.contains("original scan retained"));
    wait_for_scope_redraw(&mut pty);
    pty.send(b"4");
    pty.wait_screen(80, 18, |s| {
        s.contains("1 selected") && s.contains("alpha.bin")
    });
    pty.send(b"q");
    assert_eq!(wait_exit(child).code(), Some(0));
    pty.drain();
    assert_restored(&pty, &before);
}

/// Linux, with an entry marked: the Selection view announces permanent
/// deletion after confirmation (no review is started here; the confined
/// release smoke in tests/linux_sweep_pty.rs confirms one), and Largest
/// Files, Review and help stay available. `L` needs a selected unit.
#[cfg(target_os = "linux")]
fn linux_explorer_views(pty: &mut Pty) {
    pty.send(b"4");
    pty.wait_screen(100, 30, |s| {
        s.contains("Sweep permanently deletes after confirmation") && s.contains("big.bin")
    });
    pty.send(b"3");
    pty.send(b"t0\r");
    pty.wait_screen(100, 30, |s| s.contains("big.bin") && s.contains("main.rs"));
    pty.send(b"7");
    pty.wait_screen(100, 30, |s| {
        s.contains("READ-ONLY") && !s.contains("L inspect")
    });
    pty.send(b"V");
    // The Review header can appear while the plan is still loading.
    // L needs the plan and an empty selection to report the refusal.
    pty.wait_screen(100, 30, |s| {
        s.contains("READ-ONLY REVIEW SUMMARY") && !s.contains("L inspect")
    });
    pty.send(b"L");
    pty.wait_screen(100, 30, |s| {
        s.contains("only potential cleanup candidates can be selected")
    });
    // The summary and list share a header. Wait for the summary to close
    // so a lone Esc and the following key cannot read as an Alt chord.
    pty.send(b"\x1b");
    pty.wait_screen(100, 30, |s| {
        s.contains("READ-ONLY REVIEW") && !s.contains("READ-ONLY REVIEW SUMMARY")
    });
    pty.send(b"?");
    pty.wait_screen(100, 30, |s| s.contains("\u{250c} Help"));
    pty.send(b"G");
    pty.wait_screen(100, 30, |s| {
        s.contains("Sweep keeps sockets and their parent folders.")
            && s.contains("s reviews all eligible siblings")
            && s.contains("Cancel restores your marks.")
    });
    pty.send(b"\x1b");
    pty.wait_screen(100, 30, |s| !s.contains("\u{250c} Help"));
}

/// A Cargo project outside the system temporary directory (a registered
/// location that would block its unit).
#[cfg(target_os = "linux")]
fn cargo_home() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let h = std::fs::canonicalize(d.path()).unwrap();
    let target = h.join("projects/app/target");
    std::fs::create_dir_all(target.join("debug")).unwrap();
    std::fs::write(
        h.join("projects/app/Cargo.toml"),
        b"[package]\nname = \"fixture\"\nversion = \"0.0.1\"\n",
    )
    .unwrap();
    std::fs::write(target.join("CACHEDIR.TAG"), b"fixture").unwrap();
    std::fs::write(target.join("debug/out"), vec![1u8; 64 * 1024]).unwrap();
    (d, h)
}

/// LINUX.3: `L` runs the native observers on a real Cargo unit and reports
/// interval-scoped evidence; nothing is established. Quitting, and SIGTERM
/// during an inspection, restore the terminal.
#[cfg(target_os = "linux")]
#[test]
fn linux_live_inspection_reports_and_restores() {
    for signal in [false, true] {
        let (_d, h) = cargo_home();
        let mut pty = Pty::open(120, 40);
        let before = tcgetattr(&pty.slave).unwrap();
        let child = sweep(&h)
            .args(["explore", "projects"])
            .stdin(pty.stdio())
            .stdout(pty.stdio())
            .stderr(pty.stdio())
            .spawn()
            .unwrap();
        pty.wait_for(ENTER_ALT);
        pty.wait_for(b" sweep ");
        // Review needs the classification of the finished scan.
        pty.wait_screen(120, 40, |s| s.contains("rust/project"));
        pty.send(b"7");
        pty.wait_screen(120, 40, |s| {
            s.contains("READ-ONLY REVIEW") && s.contains("projects/app/target")
        });
        pty.send(b"A");
        pty.send(b"V");
        pty.wait_screen(120, 40, |s| {
            s.lines().nth(39).is_some_and(|k| k.contains("L inspect"))
        });
        pty.send(b"L");
        if signal {
            Command::new("kill")
                .args(["-TERM", &child.id().to_string()])
                .status()
                .unwrap();
            let status = wait_exit(child);
            pty.drain();
            assert_eq!(status.code(), Some(130));
            assert_restored(&pty, &before);
            continue;
        }
        pty.wait_screen(120, 40, |s| {
            s.contains("Completed live observations")
                && s.contains("projects/app/target · Insufficient ·")
                && !s.contains("Established")
        });
        pty.send(b"q");
        let status = wait_exit(child);
        pty.drain();
        assert_eq!(status.code(), Some(0));
        assert_restored(&pty, &before);
    }
}

/// Waits until the explorer has read everything typed so far.
fn wait_input_read(pty: &Pty) {
    let deadline = Instant::now() + WAIT;
    loop {
        // On Linux typed bytes reach the terminal's queue asynchronously;
        // polling it delivers the ones still on their way.
        #[cfg(target_os = "linux")]
        rustix::event::poll(
            &mut [PollFd::new(&pty.slave, PollFlags::IN)],
            Some(&Timespec::default()),
        )
        .unwrap();

        if ioctl_fionread(&pty.slave).unwrap() == 0 {
            return;
        }

        assert!(Instant::now() < deadline, "typed keys were not read");
        std::thread::yield_now();
    }
}

/// A key and a resize that arrive together both take effect without further
/// input. Crossterm's default source reported only the first of them: the key
/// then waited for the next one, or the resize was lost.
#[test]
fn a_key_and_a_resize_arriving_together_both_act() {
    let (_d, h) = home();
    let mut pty = Pty::open(120, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = child_command("resize", &pty, pty.stdio())
        .current_dir(&h)
        .spawn()
        .unwrap();
    pty.wait_for(b"big.bin");
    // Details are a side panel only from 120 columns.
    pty.send(b"i");
    pty.wait_screen(120, 30, |s| {
        s.contains("Details") && s.contains("allocated · sort")
    });

    // Hold the input thread between two polls: the next frame blocks in its
    // write, and more keys than the event loop takes before that frame (65)
    // plus the input channel (64) leave the thread waiting to hand one over.
    tcflow(&pty.slave, Action::OOff).unwrap();
    fill_output(&pty.path);
    pty.send(&[b'j'; 200]);
    wait_input_read(&pty);

    tcsetwinsize(
        &pty.slave,
        Winsize {
            ws_row: 30,
            ws_col: 100,
            ws_xpixel: 0,
            ws_ypixel: 0,
        },
    )
    .unwrap();
    kill_process(Pid::from_child(&child), Signal::WINCH).unwrap();
    pty.send(b"m");

    // Both wait for the thread's next poll. Nothing else is typed.
    tcflow(&pty.slave, Action::OOn).unwrap();
    pty.wait_screen(100, 30, |s| {
        s.contains("logical · sort") && !s.contains("Details")
    });

    pty.send(b"q");
    assert_eq!(wait_exit(child).code(), Some(0));
    pty.drain();
    assert_restored(&pty, &before);
}

#[test]
fn ctrl_c_and_quit_leave_a_sane_terminal() {
    let (_d, h) = home();
    let mut pty = Pty::open(80, 24);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = sweep(&h)
        .args(["explore", "--workers", "1", "proj", "Library"])
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(pty.stdio())
        .spawn()
        .unwrap();
    pty.wait_for(ENTER_ALT);
    // The first frame (text of later frames arrives as diffs, split by
    // cursor moves, so only whole first-frame text is matched).
    pty.wait_for(b" sweep ");
    // Ctrl+C arrives as a key (raw mode): cancels a running scan or quits.
    pty.send(b"\x03");
    pty.send(b"q");
    let status = wait_exit(child);
    pty.drain();
    assert!(matches!(status.code(), Some(0) | Some(130)), "{status:?}");
    assert_restored(&pty, &before);
}

#[test]
fn sigterm_restores_the_terminal_and_exits_130() {
    let (_d, h) = home();
    let mut pty = Pty::open(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = sweep(&h)
        .args(["explore", "proj"])
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(pty.stdio())
        .spawn()
        .unwrap();
    pty.wait_for(b"big.bin");
    Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    let status = wait_exit(child);
    pty.drain();
    assert_eq!(status.code(), Some(130));
    assert_restored(&pty, &before);
}

/// Waits until the child has read everything sent to the terminal. On Linux
/// a write to the master reaches the line discipline from a kernel worker,
/// which `poll` on the slave completes first, so "not readable" always means
/// "already read".
fn wait_consumed(pty: &Pty) {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let deadline = Instant::now() + WAIT;
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };

    while poll(&mut [PollFd::new(&pty.slave, PollFlags::IN)], Some(&now)).unwrap() > 0 {
        assert!(Instant::now() < deadline, "the input was not read");
        std::thread::yield_now();
    }
}

#[test]
fn sigterm_exits_while_a_terminal_read_is_blocked() {
    // The start of an escape sequence (Alt+[ sends just this) is not an
    // event yet: crossterm goes back to a `read` without a timeout, and no
    // key follows to end it. The input thread cannot notice the stop flag.
    let (_d, h) = home();
    let mut pty = Pty::open(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = sweep(&h)
        .args(["explore", "proj"])
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(pty.stdio())
        .spawn()
        .unwrap();
    pty.wait_for(b"big.bin");
    pty.send(b"\x1b[");
    wait_consumed(&pty);

    kill_process(Pid::from_child(&child), Signal::TERM).unwrap();
    let status = wait_exit(child);
    pty.drain();
    assert_eq!(status.code(), Some(130));
    assert_restored(&pty, &before);
}

fn assert_launch_theme(cmd: &mut Command, ready: &[u8], expected: Theme) {
    let mut pty = Pty::open(80, 24);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = cmd
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(pty.stdio())
        .spawn()
        .unwrap();
    pty.wait_for(ENTER_ALT);
    pty.wait_for(ready);
    pty.send(b"q");
    assert_eq!(wait_exit(child).code(), Some(0));
    pty.drain();
    assert_restored(&pty, &before);
    let has = |seq: &[u8]| contains(&pty.seen, seq);
    match expected {
        Theme::Midnight => assert!(has(b"48;2;11;9;40"), "{cmd:?}"),
        Theme::Paper => assert!(has(b"48;2;255;249;239"), "{cmd:?}"),
        Theme::Terminal => {
            // ANSI foreground (bar or warning), with the terminal's own background.
            assert!(has(b"38;5;"), "{cmd:?}");
            assert!(!has(b"38;2;") && !has(b"48;"), "{cmd:?}");
        }
        Theme::Mono => assert!(!has(b"38;") && !has(b"48;"), "{cmd:?}"),
    }
}

#[test]
fn broom_uses_inline_png_only_on_direct_supported_terminals() {
    let (_d, h) = home();
    let dark = include_str!("../assets/tui/broom-midnight.b64");
    let light = include_str!("../assets/tui/broom-paper.b64");
    let pane = Some(("WEZTERM_PANE", "0"));
    let swapped = Some(("TERM_PROGRAM_VERSION", "3.6.4"));
    let legacy = Some(("TERM_PROGRAM_VERSION", "3.5.5"));
    let unknown = Some(("TERM_PROGRAM_VERSION", ""));

    // Cell pixels and the expected PNG. An 80×100 placement needs 12
    // extra rows on each side of the 96px square. A 100×80 one needs
    // 12 extra columns. Unknown pixel sizes use the square itself.
    for (program, theme, extra, width, png) in [
        ("iTerm.app", "midnight", None, 80, Some((8, 20, dark, 36))),
        ("iTerm.app", "paper", swapped, 80, Some((10, 16, light, 60))),
        ("iTerm.app", "paper", legacy, 80, None),
        ("iTerm.app", "midnight", unknown, 80, None),
        ("WezTerm", "paper", pane, 80, Some((8, 20, light, 36))),
        ("WezTerm", "midnight", pane, 80, Some((0, 0, dark, 48))),
        ("WezTerm", "paper", None, 80, None),
        ("iTerm.app", "midnight", Some(("TMUX", "1")), 80, None),
        ("iTerm.app", "paper", Some(("TERM", "screen")), 80, None),
        ("iTerm.app", "midnight", Some(("SSH_TTY", "tty")), 80, None),
        ("iTerm.app", "paper", Some(("NO_COLOR", "1")), 80, None),
        ("iTerm.app", "terminal", None, 80, None),
        ("iTerm.app", "mono", None, 80, None),
        ("iTerm.app", "midnight", None, 63, None),
        ("unknown", "midnight", None, 80, None),
        ("unknown", "paper", None, 80, None),
    ] {
        let mut pty = Pty::open(width, 24);
        let before = tcgetattr(&pty.slave).unwrap();
        let mut cmd = child_command("broom", &pty, pty.stdio());

        cmd.current_dir(&h)
            .env("TERM_PROGRAM", program)
            .env("TERM_PROGRAM_VERSION", "3.6.5")
            .env("SWEEP_THEME", theme);

        if let Some((key, value)) = extra {
            cmd.env(key, value);
        }

        if let Some((w, h, _, _)) = png {
            tcsetwinsize(
                &pty.slave,
                Winsize {
                    ws_row: 24,
                    ws_col: width,
                    ws_xpixel: width * w,
                    ws_ypixel: 24 * h,
                },
            )
            .unwrap();
        }

        let child = cmd.spawn().unwrap();
        let id = 0x5300_0000 | child.id();
        pty.wait_screen(width, 24, |s| s.contains("big.bin"));

        if let Some((_, _, images, index)) = png {
            let data = images.lines().nth(index).unwrap();
            let image = broom_command(program, id, extra == swapped, data);
            check_inline_brooms(&mut pty, &image, theme);
        } else if program == "unknown" {
            assert!(contains(&pty.seen, "▄█".as_bytes()), "missing scan broom");
            pty.send(b"?");
            pty.wait_screen(width, 24, |s| {
                s.contains("quit (close dialogs first)") && s.contains("▄█")
            });
            pty.send(b"\x1b");
            pty.wait_screen(width, 24, |s| s.contains("big.bin") && !s.contains("▄█"));
        }

        pty.send(b"q");
        assert!(wait_exit(child).success());
        pty.drain();
        assert_restored(&pty, &before);

        let blocks = width >= 64
            && !matches!(theme, "terminal" | "mono")
            && extra != Some(("NO_COLOR", "1"))
            && png.is_none();
        assert_eq!(contains(&pty.seen, "▄█".as_bytes()), blocks, "{cmd:?}");

        // Once on the initial scan and once per visit to the top of Help.
        let wez = png.is_some() && program == "WezTerm";
        let iterm = png.is_some() && program == "iTerm.app";
        assert_eq!(
            count(&pty.seen, b"\x1b]1337;File="),
            3 * usize::from(wez),
            "{cmd:?}"
        );
        assert_eq!(
            count(&pty.seen, b"\x1b_G"),
            6 * usize::from(iterm),
            "{cmd:?}"
        );
        assert_eq!(
            count(&pty.seen, overlay_removal(id).as_bytes()),
            3 * usize::from(iterm),
            "{cmd:?}"
        );
    }
}

fn broom_command(program: &str, id: u32, swapped: bool, data: &str) -> String {
    if program == "WezTerm" {
        return format!(
            "\x1b]1337;File=inline=1;width=10;height=5;preserveAspectRatio=0:{data}\x07"
        );
    }

    let size = if swapped { "c=5,r=10" } else { "c=10,r=5" };
    format!("\x1b_Ga=T,f=100,i={id},p={id},{size},C=1,q=2;{data}\x1b\\")
}

fn overlay_removal(id: u32) -> String {
    format!("\x1b_Ga=d,d=I,i={id},q=2;\x1b\\")
}

fn check_inline_brooms(pty: &mut Pty, image: &str, theme: &str) {
    let canvas = match theme {
        "midnight" => vt100::Color::Rgb(11, 9, 40),
        "paper" => vt100::Color::Rgb(255, 249, 239),
        _ => unreachable!(),
    };

    let mut parser = vt100::Parser::new(24, 80, 0);
    let mut start = position(&pty.seen, ENTER_ALT).unwrap();
    let results = position(&pty.seen, b"big.bin").unwrap();

    for (x, y, show, hide) in [(68, 2, "", ""), (67, 1, "?", "j"), (67, 1, "g", "\x1b")] {
        if !show.is_empty() {
            pty.send(show.as_bytes());
            pty.wait_screen(80, 24, |s| s.contains("quit (close dialogs first)"));
            pty.send(hide.as_bytes());
            pty.wait_screen(80, 24, |s| !s.contains("quit (close dialogs first)"));
        }

        let cursor = format!("\x1b[{};{}H", y + 5, x + 11);
        let expected = format!("\x1b[{};{}H{image}{cursor}", y + 1, x + 1);
        let output = &pty.seen;
        let offset = start
            + position(&output[start..], expected.as_bytes())
                .unwrap_or_else(|| panic!("missing {theme} broom at ({x}, {y})"));
        let end = offset + expected.len();
        assert_eq!(end < results, y == 2);
        parser.process(&output[start..offset]);

        // The transparent background must reveal only the themed cells.
        for row in y..y + 5 {
            for col in x..x + 10 {
                let cell = parser.screen().cell(row, col).unwrap();
                assert_eq!(cell.bgcolor(), canvas);
                assert!(cell.contents().trim().is_empty());
            }

            parser.process(format!("\x1b[{};{}H##########", row + 1, x + 1).as_bytes());
        }

        if image.starts_with("\x1b_G") {
            assert_eq!(count(&output[end..], b"\x1b_Ga=d,d=I,i="), 1);
        }

        parser.process(&output[end - cursor.len()..]);
        assert!(
            !parser.screen().contents().contains('#'),
            "stale image cells"
        );
        start = output.len();
    }

    assert!(parser.screen().contents().contains("big.bin"));
}

#[test]
fn iterm_broom_clears_on_resize_and_before_restoration_on_signal() {
    let (_d, h) = home();
    let mut pty = Pty::open(80, 24);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = child_command("broom", &pty, pty.stdio())
        .current_dir(&h)
        .env("TERM_PROGRAM", "iTerm.app")
        .env("TERM_PROGRAM_VERSION", "3.7.0")
        .env("SWEEP_THEME", "midnight")
        .spawn()
        .unwrap();
    let removal = overlay_removal(0x5300_0000 | child.id());
    let pid = Pid::from_child(&child);

    let resize = |pty: &Pty, width| {
        tcsetwinsize(
            &pty.slave,
            Winsize {
                ws_col: width,
                ws_row: 24,
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        )
        .unwrap();
        kill_process(pid, Signal::WINCH).unwrap();
    };

    pty.wait_screen(80, 24, |s| s.contains("big.bin"));
    pty.send(b"?");
    pty.wait_screen(80, 24, |s| s.contains("quit (close dialogs first)"));
    pty.seen.clear();
    resize(&pty, 63);
    pty.wait_for(removal.as_bytes());
    pty.seen.clear();
    resize(&pty, 80);
    pty.wait_for(b"\x1b_Ga=T");

    kill_process(pid, Signal::TERM).unwrap();
    assert_eq!(wait_exit(child).code(), Some(130));
    pty.drain();
    assert_restored(&pty, &before);
    let cleaned = position(&pty.seen, removal.as_bytes()).unwrap();
    assert!(cleaned < position(&pty.seen, LEAVE_ALT).unwrap());
    assert_eq!(count(&pty.seen, removal.as_bytes()), 1);
}

#[test]
fn explore_uses_midnight_by_default_and_respects_overrides() {
    let (_d, h) = home();
    let plain = &["explore", "proj"][..];
    let before = &["explore", "--no-theme", "proj"][..];
    let after = &["explore", "proj", "--no-theme"][..];
    for (args, theme, no_color, expected) in [
        (plain, None, None, Theme::Midnight),
        (before, None, None, Theme::Terminal),
        (after, Some("paper"), None, Theme::Terminal),
        (plain, Some("terminal"), None, Theme::Terminal),
        (plain, Some("midnight"), Some(""), Theme::Midnight),
        (plain, Some("paper"), None, Theme::Paper),
        (plain, Some("mono"), None, Theme::Mono),
        (plain, Some("midnight"), Some("0"), Theme::Mono),
        (before, Some("paper"), Some("1"), Theme::Mono),
    ] {
        let mut cmd = sweep(&h);
        if let Some(value) = theme {
            cmd.env("SWEEP_THEME", value);
        }
        if let Some(value) = no_color {
            cmd.env("NO_COLOR", value);
        }
        assert_launch_theme(cmd.args(args), b"big.bin", expected);
    }
}

// HOME does not redirect the four fixed macOS targets. Keep their
// metadata and contents outside this test, even on a developer machine.
#[cfg(target_os = "macos")]
fn restricted_defaults(home: &Path, term: &str) -> Command {
    let mut c = Command::new("/usr/bin/sandbox-exec");
    c.args([
        "-p",
        r#"(version 1)
        (allow default)
        (deny file-read* (subpath "/Library/Caches") (subpath "/Library/Logs")
            (subpath "/private/var/folders") (subpath "/private/var/tmp")
            (subpath "/private/etc/homebrew") (subpath "/opt/homebrew"))"#,
        env!("CARGO_BIN_EXE_sweep"),
    ])
    .env_clear()
    .env("TERM", term)
    .env("HOME", home)
    .env("TMPDIR", home)
    .env("GOENV", "off")
    .env("HOMEBREW_CACHE", home.join("brew-cache"))
    .env("HOMEBREW_PREFIX", home.join("brew"))
    .env("PATH", "/usr/bin:/bin")
    .current_dir(home);
    c
}

#[cfg(target_os = "macos")]
#[test]
fn terminal_capabilities_control_report_progress_and_exploration() {
    let d = tempfile::tempdir_in("/private/tmp").unwrap();
    let h = d.path();
    std::fs::create_dir_all(h.join("Library/Caches/app")).unwrap();
    for args in [&["--json"][..], &["--no-theme", "--json"]] {
        let check = restricted_defaults(h, "dumb").args(args).output().unwrap();
        assert!(check.status.success());
        assert!(!check.stdout.contains(&0x1b));
        let j: serde_json::Value = serde_json::from_slice(&check.stdout).unwrap();
        assert_eq!(j["issues"]["by_class"]["operation_not_permitted"], 4);
        assert_eq!(j["scan"]["complete"], false);
    }
    for (term, args, progress, code) in [
        ("dumb", &[][..], false, 0),
        ("dumb", &["--no-theme"], false, 0),
        ("dumb", &["explore", "--no-theme", "."], false, 1),
        ("dumb", &["scan", "."], false, 0),
        ("dumb", &["explore", "."], false, 1),
        ("xterm", &["scan", "."], true, 0),
        ("xterm", &["--no-progress"], false, 0),
        ("xterm", &["scan", ".", "--no-progress"], false, 0),
    ] {
        let mut p = Pty::open(100, 30);
        let before = tcgetattr(&p.slave).unwrap();
        let child = restricted_defaults(h, term)
            .args(args)
            .stdin(p.stdio())
            .stdout(p.stdio())
            .stderr(p.stdio())
            .spawn()
            .unwrap();
        assert_eq!(wait_exit(child).code(), Some(code));
        p.drain();
        assert_eq!(modes(&before), modes(&tcgetattr(&p.slave).unwrap()));
        assert!(!contains(&p.seen, ENTER_ALT));
        assert!(contains(
            &p.seen,
            if code == 0 {
                b"Scanned "
            } else {
                b"interactive terminal"
            }
        ));
        assert_eq!(contains(&p.seen, b"\x1b[K"), progress, "{term} {args:?}");
        assert_eq!(p.seen.contains(&0x1b), progress);
    }
    assert_launch_theme(
        &mut restricted_defaults(h, "xterm"),
        b" sweep ",
        Theme::Midnight,
    );
    for paper in [false, true] {
        let mut cmd = restricted_defaults(h, "xterm");
        if paper {
            cmd.env("SWEEP_THEME", "paper");
        }
        // Wait for the confined scan's warning so Terminal can be distinguished from Mono.
        assert_launch_theme(cmd.arg("--no-theme"), b"38;5;", Theme::Terminal);
    }

    for (term, args) in [
        ("xterm", &[][..]),
        ("xterm", &["--no-theme"]),
        ("dumb", &[]),
    ] {
        let mut p = Pty::open(100, 30);
        let out = restricted_defaults(h, term)
            .args(args)
            .stdin(p.stdio())
            .stdout(Stdio::piped())
            .stderr(p.stdio())
            .output()
            .unwrap();
        p.drain();
        assert!(out.status.success() && contains(&out.stdout, b"Scanned "));
        assert!(!out.stdout.contains(&0x1b));
        assert_eq!(p.seen.contains(&0x1b), term == "xterm");
    }
}

/// Linux: the same capability decisions on named paths. Bare `sweep` reads
/// the fixed system targets (`/tmp`, `/var/tmp`), which a fake `HOME`
/// cannot redirect and no unprivileged sandbox hides; the ignored test
/// below covers it.
#[cfg(target_os = "linux")]
#[test]
fn terminal_capabilities_control_report_progress_and_exploration() {
    let (_d, h) = home();
    for (term, args, progress, code) in [
        ("dumb", &["scan", "proj"][..], false, 0),
        ("dumb", &["explore", "--no-theme", "proj"], false, 1),
        ("dumb", &["explore", "proj"], false, 1),
        ("xterm", &["scan", "proj"], true, 0),
        ("xterm", &["scan", "proj", "--no-progress"], false, 0),
    ] {
        let mut p = Pty::open(100, 30);
        let before = tcgetattr(&p.slave).unwrap();
        let child = sweep(&h)
            .env("TERM", term)
            .args(args)
            .stdin(p.stdio())
            .stdout(p.stdio())
            .stderr(p.stdio())
            .spawn()
            .unwrap();
        assert_eq!(wait_exit(child).code(), Some(code), "{term} {args:?}");
        p.drain();
        assert_eq!(modes(&before), modes(&tcgetattr(&p.slave).unwrap()));
        assert!(!contains(&p.seen, ENTER_ALT));
        assert!(contains(
            &p.seen,
            if code == 0 {
                b"Scanned "
            } else {
                b"interactive terminal"
            }
        ));
        assert_eq!(contains(&p.seen, b"\x1b[K"), progress, "{term} {args:?}");
        assert_eq!(p.seen.contains(&0x1b), progress, "{term} {args:?}");
    }

    // Report on a pipe, progress on the terminal's standard error.
    for term in ["xterm", "dumb"] {
        let mut p = Pty::open(100, 30);
        let out = sweep(&h)
            .env("TERM", term)
            .args(["scan", "proj"])
            .stdin(p.stdio())
            .stdout(Stdio::piped())
            .stderr(p.stdio())
            .output()
            .unwrap();
        p.drain();
        assert!(out.status.success() && contains(&out.stdout, b"Scanned "));
        assert!(!out.stdout.contains(&0x1b));
        assert_eq!(p.seen.contains(&0x1b), term == "xterm");
    }

    // A piped standard input refuses the explorer before any terminal setup.
    let mut p = Pty::open(100, 30);
    let before = tcgetattr(&p.slave).unwrap();
    let out = sweep(&h)
        .args(["explore", "proj"])
        .stdin(Stdio::piped())
        .stdout(p.stdio())
        .stderr(p.stdio())
        .output()
        .unwrap();
    p.drain();
    assert_eq!(out.status.code(), Some(1));
    assert!(contains(&p.seen, b"interactive terminal"));
    assert!(!p.seen.contains(&0x1b));
    assert_eq!(modes(&before), modes(&tcgetattr(&p.slave).unwrap()));
}

/// Ignored by default: bare `sweep` scans the default targets, and some of
/// them are system locations (`/Library/Caches`, `/opt/homebrew`, ... on
/// macOS; `/tmp`, `/var/tmp` on Linux) that a fake `HOME` cannot redirect. Metadata only; it quits after the first
/// frame. Run with `cargo test --test tui_pty -- --ignored`.
#[test]
#[ignore = "reads system default targets (metadata only)"]
fn bare_sweep_on_a_terminal_opens_the_explorer() {
    let (_d, h) = home();
    let mut pty = Pty::open(120, 40);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = sweep(&h)
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(pty.stdio())
        .spawn()
        .unwrap();
    pty.wait_for(ENTER_ALT);
    pty.wait_for(b" sweep ");
    pty.wait_for(b"48;2;11;9;40");
    pty.send(b"q");
    let status = wait_exit(child);
    pty.drain();
    assert_eq!(status.code(), Some(0));
    assert_restored(&pty, &before);

    // With standard output redirected, the same command prints the report.
    let out = sweep(&h)
        .stdin(pty.stdio())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    // A default target every host of the platform has.
    #[cfg(target_os = "macos")]
    let present = "macOS caches";
    #[cfg(target_os = "linux")]
    let present = "System temp (/tmp)";
    assert!(text.contains(present), "{text}");
    assert!(
        !out.stdout.contains(&0x1b),
        "escape bytes in the piped report"
    );
}

/// Standard output that is not a terminal gets the plain report or a
/// diagnostic (`explore`), never control sequences, even with a terminal on
/// stdin and stderr.
#[test]
fn piped_output_never_gets_escape_sequences() {
    let (_d, h) = home();
    let pty = Pty::open(100, 30);
    for args in [
        &["scan", "proj"][..],
        &["files", "proj"],
        &["scan", "--json", "proj"],
    ] {
        let out = sweep(&h)
            .env("TERM_PROGRAM", "iTerm.app")
            .env("TERM_PROGRAM_VERSION", "3.7.0")
            .env("SWEEP_THEME", "paper")
            .args(args)
            .stdin(pty.stdio())
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        assert!(!out.stdout.is_empty());
        assert!(!out.stdout.contains(&0x1b), "{args:?}: escape bytes");
    }

    let out = sweep(&h)
        .env("TERM_PROGRAM", "iTerm.app")
        .env("TERM_PROGRAM_VERSION", "3.7.0")
        .env("SWEEP_THEME", "paper")
        .args(["explore", "proj"])
        .stdin(pty.stdio())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("interactive terminal"));
}

// ------------------------------------------------- session restoration

fn count(hay: &[u8], needle: &[u8]) -> usize {
    hay.windows(needle.len()).filter(|w| *w == needle).count()
}

#[test]
fn session_restore_emits_each_recorded_sequence_once() {
    let mut pty = Pty::open(80, 24);
    let s = Session::without_raw_mode(pty.slave.try_clone().unwrap());
    s.mark_for_test(true, true, true);
    assert_eq!(s.restore(), Restoration::Restored);
    assert_eq!(s.restore(), Restoration::Restored); // nothing left
    pty.wait_for(LEAVE_ALT);
    pty.drain();
    assert_eq!(pty.seen, [PASTE_OFF, SHOW_CURSOR, LEAVE_ALT].concat());
    assert!(!s.changed());
}

#[test]
fn session_restore_undoes_only_what_was_changed() {
    let mut pty = Pty::open(80, 24);
    let s = Session::without_raw_mode(pty.slave.try_clone().unwrap());
    s.mark_for_test(true, false, false); // initialization stopped after the alternate screen
    assert_eq!(s.restore(), Restoration::Restored);
    pty.wait_for(LEAVE_ALT);
    pty.drain();
    assert_eq!(pty.seen, LEAVE_ALT);
}

/// Fills the output queue of the terminal at `path` through a separate,
/// non-blocking open (its own open file description, so the session's
/// descriptor stays blocking): the next write to the terminal blocks until
/// the master side reads. Filler bytes contain no escape and no newline.
///
/// Linux moves queued output to the master's line discipline from a kernel
/// worker, which frees room after `EAGAIN` without waking writers (`poll`
/// stays quiet). The queue is full once a round of writes, a moment after
/// the previous one, accepts nothing.
fn fill_output(path: &Path) {
    use std::os::unix::fs::OpenOptionsExt;
    let mut nb = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .unwrap();
    let filler = [b'.'; 512];
    loop {
        let mut accepted = 0;
        // Linux takes a request of at most 256 bytes from recycled buffers
        // past the queue's memory limit: large writes stop first, single
        // bytes exhaust what remains.
        for chunk in [&filler[..], &filler[..1]] {
            loop {
                match nb.write(chunk) {
                    Ok(n) => accepted += n,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(e) => panic!("filling the terminal: {e}"),
                }
            }
        }
        if accepted == 0 {
            return;
        }
        let _ = crossbeam_channel::after(Duration::from_millis(100)).recv();
    }
}

/// A session on a paused, full terminal whose first restoration blocks in
/// its write after claiming restoration.
fn blocked_restoration() -> (Pty, Arc<Session>, std::thread::JoinHandle<Restoration>) {
    let pty = Pty::open_paused(80, 24);
    let s = Arc::new(Session::without_raw_mode(pty.slave.try_clone().unwrap()));
    s.mark_for_test(true, true, true);
    fill_output(&pty.path);
    let first = {
        let s = s.clone();
        std::thread::spawn(move || s.restore_within(WAIT))
    };
    assert!(s.await_for(Await::Claimed, WAIT));
    (pty, s, first)
}

#[test]
fn claimed_restoration_is_not_completion() {
    // The reviewed defect: the first restorer claimed restoration and is
    // blocked in its write; the emergency path must wait for it rather
    // than conclude that nothing is left to restore.
    let (mut pty, s, first) = blocked_restoration();
    let emergency = {
        let s = s.clone();
        std::thread::spawn(move || s.restore_within(WAIT))
    };
    assert!(s.await_for(Await::Waiters(1), WAIT));
    assert_eq!(s.phase(), Phase::Restoring);
    assert!(
        !emergency.is_finished(),
        "returned before restoration completed"
    );
    pty.resume();
    assert_eq!(first.join().unwrap(), Restoration::Restored);
    assert_eq!(emergency.join().unwrap(), Restoration::Restored);
    pty.wait_for(LEAVE_ALT);
    pty.drain();
    for seq in [PASTE_OFF, SHOW_CURSOR, LEAVE_ALT] {
        assert_eq!(count(&pty.seen, seq), 1);
    }
    // Repeated requests after completion change nothing.
    assert_eq!(s.restore(), Restoration::Restored);
    pty.drain();
    assert_eq!(count(&pty.seen, LEAVE_ALT), 1);
}

#[test]
fn emergency_wait_is_bounded_and_never_reports_success_early() {
    let (mut pty, s, first) = blocked_restoration();
    assert_eq!(
        s.restore_within(Duration::from_millis(50)),
        Restoration::TimedOut
    );
    assert_eq!(s.phase(), Phase::Restoring);
    pty.resume();
    assert_eq!(first.join().unwrap(), Restoration::Restored);
    assert_eq!(s.phase(), Phase::Restored);
}

#[test]
fn concurrent_restores_all_wait_for_completion() {
    let (mut pty, s, first) = blocked_restoration();
    let others: Vec<_> = (0..7)
        .map(|_| {
            let s = s.clone();
            std::thread::spawn(move || s.restore_within(WAIT))
        })
        .collect();
    assert!(s.await_for(Await::Waiters(7), WAIT));
    assert!(others.iter().all(|h| !h.is_finished()));
    pty.resume();
    assert_eq!(first.join().unwrap(), Restoration::Restored);
    for h in others {
        assert_eq!(h.join().unwrap(), Restoration::Restored);
    }
    pty.wait_for(LEAVE_ALT);
    pty.drain();
    for seq in [PASTE_OFF, SHOW_CURSOR, LEAVE_ALT] {
        assert_eq!(count(&pty.seen, seq), 1);
    }
}

// ------------------------------------------- child sessions with faults
//
// The test binary re-executes itself (`--exact child`) with
// `SWEEP_PTY_CHILD=<case>`; the child runs `sweep::tui::run` on an
// in-memory filesystem with the pseudoterminal as its standard streams
// (or standard error redirected to a file) and with injected faults.

use std::os::fd::AsFd;
use std::sync::Arc;
use sweep::scanner::{CancelToken, Engine, Exclude};
use sweep::testkit::MemFs;
use sweep::tui::state::Measure;
use sweep::tui::{Config, DriverEnv, ScanRequest, Scope, TuiSlot};

/// Writes through to `inner`, failing or panicking as the case asks.
struct Faulty<W: Write> {
    inner: W,
    case: String,
    flushes: usize,
}

impl<W: Write> Write for Faulty<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.case == "init-fail" && contains(buf, b"\x1b[?25l") {
            return Err(std::io::Error::other("injected write failure"));
        }
        if self.case == "init-panic" && contains(buf, ENTER_ALT) {
            panic!("injected panic while entering the alternate screen");
        }
        self.inner.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.flushes += 1;
        // Four flushes initialize the terminal; later ones end frames.
        if self.flushes == 7 {
            match self.case.as_str() {
                "ui-panic" => panic!("injected panic on the terminal thread"),
                "render-fail" => return Err(std::io::Error::other("injected render failure")),
                _ => {}
            }
        }
        self.inner.flush()
    }
}

fn child_session(fs: &Arc<MemFs>, case: &str, slot: &Arc<TuiSlot>) -> i32 {
    if case == "qualify-cancel" {
        fs.file("/r/Cargo.toml", 1, 0)
            .file("/r/target/CACHEDIR.TAG", 0, 0);
    }
    let cfg = Config {
        request: ScanRequest {
            scope: Scope::Paths(vec![PathBuf::from("/r")]),
            exclude: Exclude::default(),
            exclude_raw: Vec::new(),
            cross_devices: false,
            probe: false,
        },
        measure: Measure::Allocated,
        min_size: 0,
        home: "/home/u".into(),
        age: Default::default(),
        sort: Default::default(),
        theme: sweep::tui::Theme::Mono,
        platform: sweep::platform::Platform::Darwin,
    };
    let env = DriverEnv {
        platform: sweep::platform::Platform::Darwin,
        home: "/home/u".into(),
        getenv: Arc::new(|_: &str| None),
        read_file: Arc::new(|_, _| Ok(sweep::targets::ConfigRead::absent())),
        probe: Arc::new(|_, _, _| None),
        important_capacity: None,
        volume_of: Arc::new(|_: &Path| {
            Err(sweep::platform::FsError::os(
                sweep::platform::SysOp::Lstat,
                libc::ENOENT,
            ))
        }),
    };
    let mut out = Faulty {
        inner: std::io::stdout(),
        case: case.to_string(),
        flushes: 0,
    };
    let tty = std::io::stdout().as_fd().try_clone_to_owned().unwrap();
    let session = Arc::new(Session::new(tty));
    let o = sweep::tui::run_with_runtime(
        || {
            let mut rt = sweep::tui::Runtime::new(
                Engine::new(fs.clone(), 2),
                cfg,
                env,
                std::time::Instant::now(),
            )?;
            if case == "qualify-cancel" {
                rt.set_inspector(sweep::tui::live::Inspect(Arc::new(|_, stop, progress| {
                    progress(sweep::qualify::Progress::Processes);
                    let _ = sweep::targets::resolve_observed(
                        sweep::platform::Platform::Darwin,
                        "/fixture".into(),
                        &|_| None,
                        &|_, _| {
                            // Simulate a non-interruptible configuration call in this child.
                            std::thread::park();
                            Err(sweep::targets::ConfigError::Cancelled)
                        },
                        None,
                        stop,
                    );
                    Err("fixture released".into())
                })));
            }
            Ok(rt)
        },
        &mut out,
        session,
        slot.clone(),
        &CancelToken::new(),
    );
    for d in &o.diagnostics {
        eprintln!("diagnostic: {d}");
    }
    match o.result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

#[test]
fn child() {
    let Ok(case) = std::env::var("SWEEP_PTY_CHILD") else {
        return; // only meaningful as a re-executed child
    };

    // These cases never draw, so the measured size does not matter. One
    // reopens the terminal by path: when it also leads a session, the
    // parent's descriptor is unusable on macOS once the child exits.
    if case.starts_with("life-") {
        lifecycle_child(&case);
    }

    // Crossterm asks /dev/tty for the size before trying stdout. Drop
    // the runner's controlling terminal so it measures our PTY instead.
    rustix::process::setsid().unwrap();

    if matches!(
        case.as_str(),
        "resize" | "resize-review" | "broom" | "scope" | "entry-age" | "tree-age"
    ) {
        use std::os::unix::process::CommandExt;

        let mut explorer = sweep(&std::env::current_dir().unwrap());
        explorer.args(["explore", "proj"]);

        if case == "scope" {
            explorer.arg("Library");
        } else if case == "entry-age" {
            explorer.args(["--older-than", "30d"]);
        } else if case == "tree-age" {
            explorer.args([
                "--age-source",
                "tree",
                "--newer-than",
                "7d",
                "--sort",
                "tree-modified",
            ]);
        } else if case == "resize-review" {
            explorer.args(["--exclude", "review-gap"]);
        } else if case == "broom" {
            for key in [
                "TERM",
                "TERM_PROGRAM",
                "TERM_PROGRAM_VERSION",
                "WEZTERM_PANE",
                "SWEEP_THEME",
                "TMUX",
                "SSH_TTY",
                "NO_COLOR",
            ] {
                if let Some(value) = std::env::var_os(key) {
                    explorer.env(key, value);
                }
            }
        }

        panic!("could not exec the explorer: {}", explorer.exec());
    }

    let fs = Arc::new(MemFs::new());
    fs.mkdir_all("/r/bad")
        .file("/r/alpha.bin", 1 << 20, 1 << 20)
        .file("/r/beta.bin", 1 << 19, 1 << 19);
    if case == "provider-panic" {
        fs.panic_on_open("/r/bad");
    }

    // Hold Home until the session ends, regardless of input timing.
    let _scope_gate = (case == "scope-cancel").then(|| {
        fs.mkdir_all("/home/u");
        fs.gate("/home/u")
    });
    let slot = TuiSlot::new();
    let code = child_session(&fs, &case, &slot);
    if case == "twice" {
        let again = child_session(&fs, &case, &slot);
        assert_eq!(again, 0);
        // The previous panic hook is back: a later panic prints normally.
        let _ = std::thread::spawn(|| panic!("after-sessions panic")).join();
    }
    eprintln!("child-exit {code}");
    std::process::exit(code);
}

fn child_command(case: &str, pty: &Pty, stderr: Stdio) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "child", "--nocapture", "--test-threads=1", "-q"])
        .env_clear()
        .env("SWEEP_PTY_CHILD", case)
        .env("SWEEP_PTY_PATH", &pty.path)
        .env("TERM", "xterm-256color")
        .env("RUST_BACKTRACE", "0")
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(stderr);
    command
}

fn spawn_child(case: &str, pty: &Pty, stderr: Stdio) -> Child {
    child_command(case, pty, stderr).spawn().unwrap()
}

fn position(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[test]
fn recoverable_provider_panic_keeps_the_interface_and_reports_afterwards() {
    let mut pty = Pty::open(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = spawn_child("provider-panic", &pty, pty.stdio());
    pty.wait_for(ENTER_ALT);
    pty.wait_for(b"alpha.bin");
    // The worker panicked and the scan recovered: still in the explorer.
    assert!(
        !contains(&pty.seen, LEAVE_ALT),
        "terminal restored too early"
    );
    assert!(
        !contains(&pty.seen, b"injected provider panic"),
        "printed into the UI"
    );
    let during = tcgetattr(&pty.slave).unwrap();
    assert_ne!(modes(&during), modes(&before), "still in raw mode");
    // Browsing still works.
    pty.send(b"?");
    pty.wait_for(b"Help");
    pty.send(b"q");
    pty.send(b"q");
    let status = wait_exit(child);
    pty.drain();
    assert_eq!(status.code(), Some(0));
    assert_restored(&pty, &before);
    let restored_at = position(&pty.seen, LEAVE_ALT).unwrap();
    let reported_at = position(&pty.seen, b"injected provider panic").expect("reported");
    assert!(reported_at > restored_at, "reported only after restoration");
}

#[test]
fn panic_on_the_terminal_thread_restores_before_reporting() {
    let mut pty = Pty::open(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("errors.log");
    let child = spawn_child("ui-panic", &pty, Stdio::from(File::create(&log).unwrap()));
    pty.wait_for(ENTER_ALT);
    // Force frames until the injected panic.
    let deadline = Instant::now() + WAIT;
    while !contains(&pty.seen, LEAVE_ALT) && Instant::now() < deadline {
        pty.send(b"j");
        if let Ok(c) = pty.rx.recv_timeout(Duration::from_millis(100)) {
            pty.seen.extend(c);
        }
    }
    let status = wait_exit(child);
    pty.drain();
    assert_eq!(status.code(), Some(101), "the panic propagates");
    assert_restored(&pty, &before);
    let errors = std::fs::read(&log).unwrap();
    assert!(contains(&errors, b"injected panic on the terminal thread"));
    assert!(!errors.contains(&0x1b), "escape bytes in redirected stderr");
}

#[test]
fn terminal_initialization_failure_undoes_what_was_done() {
    let mut pty = Pty::open(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = spawn_child("init-fail", &pty, pty.stdio());
    let status = wait_exit(child);
    pty.drain();
    assert_eq!(status.code(), Some(1));
    // The alternate screen was entered, then hiding the cursor failed:
    // both are undone, bracketed paste was never enabled.
    assert!(contains(&pty.seen, ENTER_ALT));
    assert!(contains(&pty.seen, LEAVE_ALT));
    assert!(contains(&pty.seen, SHOW_CURSOR));
    let after = tcgetattr(&pty.slave).unwrap();
    assert_eq!(modes(&after), modes(&before), "raw mode undone");
    assert!(contains(&pty.seen, b"injected write failure"));
}

#[test]
fn rendering_failure_restores_and_reports() {
    let mut pty = Pty::open(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = spawn_child("render-fail", &pty, pty.stdio());
    pty.wait_for(ENTER_ALT);
    let deadline = Instant::now() + WAIT;
    while !contains(&pty.seen, b"child-exit") && Instant::now() < deadline {
        pty.send(b"j");
        if let Ok(c) = pty.rx.recv_timeout(Duration::from_millis(100)) {
            pty.seen.extend(c);
        }
    }
    let status = wait_exit(child);
    pty.drain();
    assert_eq!(status.code(), Some(1));
    assert_restored(&pty, &before);
    let restored_at = position(&pty.seen, LEAVE_ALT).unwrap();
    let reported_at = position(&pty.seen, b"injected render failure").expect("reported");
    assert!(reported_at > restored_at);
}

#[test]
fn repeated_sessions_restore_each_time_and_the_panic_hook() {
    let mut pty = Pty::open(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = spawn_child("twice", &pty, pty.stdio());
    for _ in 0..2 {
        let start = pty.seen.len();
        let deadline = Instant::now() + WAIT;
        while !contains(&pty.seen[start..], b"alpha.bin") && Instant::now() < deadline {
            if let Ok(c) = pty.rx.recv_timeout(Duration::from_millis(100)) {
                pty.seen.extend(c);
            }
        }
        pty.send(b"q");
        let deadline = Instant::now() + WAIT;
        while count(&pty.seen[start..], LEAVE_ALT) == 0 && Instant::now() < deadline {
            if let Ok(c) = pty.rx.recv_timeout(Duration::from_millis(100)) {
                pty.seen.extend(c);
            }
        }
    }
    let status = wait_exit(child);
    pty.drain();
    assert_eq!(status.code(), Some(0));
    assert_eq!(count(&pty.seen, ENTER_ALT), 2);
    assert_eq!(count(&pty.seen, LEAVE_ALT), 2);
    assert_restored(&pty, &before);
    // Printed by the original hook, not captured by a stale session.
    assert!(contains(&pty.seen, b"after-sessions panic"));
}

// ------------------------------------- the binary with stderr redirected

fn explore_with_redirected_stderr(h: &Path, pty: &Pty, log: &Path) -> Child {
    sweep(h)
        .args(["explore", "proj"])
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(Stdio::from(File::create(log).unwrap()))
        .spawn()
        .unwrap()
}

#[test]
fn redirected_stderr_quit_and_signals_restore_the_terminal() {
    let (_d, h) = home();
    // Also exercise a burst. The gated child below proves escalation
    // independently of how fast the real explorer can leave on its own.
    for how in ["q", "INT", "TERM", "HUP", "TERM HUP"] {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("errors.log");
        let mut pty = Pty::open(100, 30);
        let before = tcgetattr(&pty.slave).unwrap();
        let child = explore_with_redirected_stderr(&h, &pty, &log);
        pty.wait_for(b"big.bin");
        let pid = Pid::from_child(&child);
        match how {
            "q" => pty.send(b"q"),
            "INT" => kill_process(pid, Signal::INT).unwrap(),
            "TERM" => kill_process(pid, Signal::TERM).unwrap(),
            "HUP" => kill_process(pid, Signal::HUP).unwrap(),
            _ => {
                kill_process(pid, Signal::TERM).unwrap();
                kill_process(pid, Signal::HUP).unwrap();
            }
        }
        let status = wait_exit(child);
        pty.drain();
        let want = if how == "q" { 0 } else { 130 };
        assert_eq!(status.code(), Some(want), "{how}");
        assert_restored(&pty, &before);
        let errors = std::fs::read(&log).unwrap();
        assert!(
            !errors.contains(&0x1b),
            "{how}: escape bytes in redirected stderr"
        );
    }
}

#[test]
fn panic_while_initializing_restores_without_waiting_for_itself() {
    // The panic hook runs on the owner while its own terminal operation is
    // in flight: restoration must not wait for that operation.
    let mut pty = Pty::open(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("errors.log");
    let child = spawn_child("init-panic", &pty, Stdio::from(File::create(&log).unwrap()));
    let status = wait_exit(child);
    pty.drain();
    assert_eq!(status.code(), Some(101), "the panic propagates");
    // Recorded before it was attempted, so the alternate screen is left
    // even though the panic interrupted entering it.
    assert_eq!(count(&pty.seen, LEAVE_ALT), 1);
    assert!(
        !contains(&pty.seen, b"\x1b[?25l"),
        "nothing after the panic"
    );
    let after = tcgetattr(&pty.slave).unwrap();
    assert_eq!(modes(&after), modes(&before), "raw mode undone");
    let errors = std::fs::read(&log).unwrap();
    assert!(contains(&errors, b"injected panic while entering"));
    assert!(!errors.contains(&0x1b), "escape bytes in redirected stderr");
}

// ------------------------------------- restoration lifecycle in a child
//
// `life-*` children own a real terminal (raw mode on the pseudoterminal)
// and reproduce one interleaving each, with the forced exit the binary
// performs on a second termination signal: `emergency_restore_within`,
// then `exit(130)`. Their standard error is a pipe the parent reads.

use sweep::tui::terminal::TerminalGuard;

const HIDE: &[u8] = b"\x1b[?25l";
const PASTE_ON: &[u8] = b"\x1b[?2004h";

/// Standard output that holds the write hiding the cursor (an
/// initialization step in flight) as the case asks.
struct Gated {
    inner: std::io::Stdout,
    session: Arc<Session>,
    case: String,
    seen: Option<crossbeam_channel::Sender<()>>,
}

impl Write for Gated {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if contains(buf, HIDE)
            && let Some(tx) = self.seen.take()
        {
            let _ = tx.send(());
            if self.case == "life-init-race" {
                // Complete the step only once restoration was claimed.
                assert!(self.session.await_for(Await::Claimed, WAIT));
            } else {
                // Never completes: the process exits around it.
                loop {
                    std::thread::park();
                }
            }
        }
        self.inner.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// The binary's emergency path on its own thread (`main.rs`).
fn emergency(slot: &Arc<TuiSlot>, wait: Duration) -> std::thread::JoinHandle<()> {
    let slot = slot.clone();
    std::thread::spawn(move || {
        let r = slot.emergency_restore_within(wait);
        eprintln!("emergency {r:?}");
        std::process::exit(130);
    })
}

fn lifecycle_child(case: &str) -> ! {
    let tty = std::io::stdout().as_fd().try_clone_to_owned().unwrap();
    let session = Arc::new(Session::new(tty));
    let slot = TuiSlot::new();
    match case {
        "life-signals" | "life-stderr" | "life-stderr-diagnostic" | "life-diagnostic" => {
            let cancel = CancelToken::new();
            let _listener = sweep::cli::install_signals(cancel.clone(), slot.clone()).unwrap();
            let mut out = std::io::stdout();
            let _guard = TerminalGuard::enter(&mut out, session, slot).unwrap();
            eprintln!("listening");
            let deadline = Instant::now() + WAIT;
            while !cancel.is_cancelled() {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }

            if case.ends_with("-diagnostic") {
                let _ = std::thread::spawn(|| panic!("forced exit fixture")).join();
            }

            if case.starts_with("life-stderr") {
                // Tell the parent through the PTY only once the writer owns
                // stderr. The parent keeps the pipe open but never drains it.
                let mut err = std::io::stderr().lock();
                println!("writer ready");
                loop {
                    err.write_all(&[b'x'; 4096]).unwrap();
                }
            }

            eprintln!("cancelled");
            // No normal teardown or pending report. Only a second delivery
            // can restore this terminal and exit 130.
            std::thread::park_timeout(WAIT);
        }
        "life-restore-race" => {
            let mut out = std::io::stdout();
            let _guard = TerminalGuard::enter(&mut out, session.clone(), slot.clone()).unwrap();
            // The normal restoration claims and then blocks in its write.
            fill_output(Path::new(&std::env::var_os("SWEEP_PTY_PATH").unwrap()));
            let s = session.clone();
            std::thread::spawn(move || {
                let _ = s.restore();
            });
            assert!(session.await_for(Await::Claimed, WAIT));
            let e = emergency(&slot, WAIT);
            assert!(session.await_for(Await::Waiters(1), WAIT));
            eprintln!("emergency-waiting");
            let _ = e.join();
        }
        "life-init-race" | "life-init-stuck" => {
            let wait = if case == "life-init-race" {
                WAIT
            } else {
                Duration::from_millis(200)
            };
            let (tx, rx) = bounded(1);
            let slot2 = slot.clone();
            let e = std::thread::spawn(move || {
                rx.recv().unwrap();
                let _ = emergency(&slot2, wait).join();
            });
            let mut out = Gated {
                inner: std::io::stdout(),
                session: session.clone(),
                case: case.to_owned(),
                seen: Some(tx),
            };
            let r = TerminalGuard::enter(&mut out, session.clone(), slot.clone()).map(drop);
            eprintln!("enter: {r:?}");
            let _ = e.join();
        }
        _ => {}
    }
    eprintln!("unexpected end of {case}");
    std::process::exit(2)
}

/// Spawns a `life-*` child; its standard error arrives on the receiver.
fn spawn_life(case: &str, pty: &Pty) -> (Child, Receiver<Vec<u8>>) {
    let mut child = spawn_child(case, pty, Stdio::piped());
    let mut err = child.stderr.take().unwrap();
    let (tx, rx) = unbounded();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n @ 1..) = err.read(&mut buf) {
            if tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    (child, rx)
}

/// Collects standard error until `needle` appeared.
fn stderr_until(rx: &Receiver<Vec<u8>>, seen: &mut Vec<u8>, needle: &[u8]) {
    let deadline = Instant::now() + WAIT;
    while !contains(seen, needle) {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(c) => seen.extend(c),
            Err(_) => panic!(
                "{:?} not on stderr: {}",
                String::from_utf8_lossy(needle),
                String::from_utf8_lossy(seen)
            ),
        }
    }
}

fn stderr_rest(rx: &Receiver<Vec<u8>>, seen: &mut Vec<u8>) {
    while let Ok(c) = rx.recv_timeout(WAIT) {
        seen.extend(c);
    }
}

#[test]
fn term_then_hup_forces_exit_with_the_owner_parked() {
    let mut pty = Pty::open(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let (child, err) = spawn_life("life-signals", &pty);
    let pid = Pid::from_child(&child);
    let mut stderr = Vec::new();
    stderr_until(&err, &mut stderr, b"listening");
    kill_process(pid, Signal::TERM).unwrap();
    stderr_until(&err, &mut stderr, b"cancelled");
    assert_ne!(modes(&tcgetattr(&pty.slave).unwrap()), modes(&before));
    kill_process(pid, Signal::HUP).unwrap();
    assert_eq!(wait_exit(child).code(), Some(130));
    pty.drain();
    stderr_rest(&err, &mut stderr);
    assert!(!stderr.contains(&0x1b));
    assert_restored(&pty, &before);
    for seq in [PASTE_OFF, SHOW_CURSOR, LEAVE_ALT] {
        assert_eq!(count(&pty.seen, seq), 1);
    }
}

#[test]
fn repeated_signals_exit_even_when_stderr_is_blocked() {
    for case in ["life-stderr", "life-stderr-diagnostic"] {
        let mut pty = Pty::open(100, 30);
        let before = tcgetattr(&pty.slave).unwrap();
        let child = spawn_child(case, &pty, Stdio::piped());
        let pid = Pid::from_child(&child);
        pty.wait_for(PASTE_ON);
        kill_process(pid, Signal::TERM).unwrap();
        pty.wait_for(b"writer ready");
        assert!(ioctl_fionread(child.stderr.as_ref().unwrap()).unwrap() > 0);
        kill_process(pid, Signal::HUP).unwrap();
        assert_eq!(wait_exit(child).code(), Some(130));
        pty.drain();
        assert_restored(&pty, &before);
    }
}

#[test]
fn repeated_signals_deliver_pending_diagnostics_when_stderr_is_writable() {
    let mut pty = Pty::open(100, 30);
    let (child, err) = spawn_life("life-diagnostic", &pty);
    let pid = Pid::from_child(&child);
    let mut stderr = Vec::new();
    stderr_until(&err, &mut stderr, b"listening");
    kill_process(pid, Signal::TERM).unwrap();
    stderr_until(&err, &mut stderr, b"cancelled");
    kill_process(pid, Signal::HUP).unwrap();
    assert_eq!(wait_exit(child).code(), Some(130));
    pty.drain();
    stderr_rest(&err, &mut stderr);
    assert_eq!(count(&stderr, b"forced exit fixture"), 1);
}

#[test]
fn forced_exit_waits_for_a_restoration_in_progress() {
    // Normal restoration claimed and is blocked in its terminal write when
    // the emergency path runs: the process must not exit until the
    // terminal is restored.
    let mut pty = Pty::open_paused(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let (child, err) = spawn_life("life-restore-race", &pty);
    let mut stderr = Vec::new();
    stderr_until(&err, &mut stderr, b"emergency-waiting");
    pty.resume();
    let status = wait_exit(child);
    pty.drain();
    stderr_rest(&err, &mut stderr);
    assert_eq!(status.code(), Some(130));
    assert_restored(&pty, &before);
    for seq in [PASTE_OFF, SHOW_CURSOR, LEAVE_ALT] {
        assert_eq!(count(&pty.seen, seq), 1);
    }
    assert!(
        contains(&stderr, b"emergency Restored"),
        "{}",
        String::from_utf8_lossy(&stderr)
    );
    assert!(!stderr.contains(&0x1b), "escape bytes on stderr");
}

#[test]
fn forced_exit_during_initialization_waits_for_the_step_in_flight() {
    // The emergency path claims restoration while hiding the cursor is in
    // flight: the step completes first, the undo follows it, and the
    // remaining step (bracketed paste) is never applied.
    let mut pty = Pty::open(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let (child, err) = spawn_life("life-init-race", &pty);
    let status = wait_exit(child);
    pty.drain();
    let mut stderr = Vec::new();
    stderr_rest(&err, &mut stderr);
    assert_eq!(
        status.code(),
        Some(130),
        "{}",
        String::from_utf8_lossy(&stderr)
    );
    // Undone exactly what was applied (bracketed paste never was).
    let after = tcgetattr(&pty.slave).unwrap();
    assert_eq!(modes(&after), modes(&before), "raw mode undone");
    assert!(!contains(&pty.seen, PASTE_OFF));
    let hidden = position(&pty.seen, HIDE).expect("cursor hidden");
    assert!(position(&pty.seen, SHOW_CURSOR).unwrap() > hidden);
    assert!(position(&pty.seen, LEAVE_ALT).unwrap() > hidden);
    assert!(!contains(&pty.seen, PASTE_ON), "applied after restoration");
    assert_eq!(count(&pty.seen, LEAVE_ALT), 1);
    assert!(
        contains(&stderr, b"emergency Restored"),
        "{}",
        String::from_utf8_lossy(&stderr)
    );
    assert!(!stderr.contains(&0x1b), "escape bytes on stderr");
}

#[test]
fn forced_exit_with_a_stuck_step_restores_attributes_and_reports_failure() {
    // A terminal write that never completes: the emergency path gives up
    // after its bound, restores the terminal attributes, writes no
    // sequence behind the stuck write and reports a failure, not success.
    let mut pty = Pty::open(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let (child, err) = spawn_life("life-init-stuck", &pty);
    let status = wait_exit(child);
    pty.drain();
    let mut stderr = Vec::new();
    stderr_rest(&err, &mut stderr);
    assert_eq!(
        status.code(),
        Some(130),
        "{}",
        String::from_utf8_lossy(&stderr)
    );
    assert!(contains(&pty.seen, ENTER_ALT));
    assert!(!contains(&pty.seen, LEAVE_ALT), "documented limitation");
    let after = tcgetattr(&pty.slave).unwrap();
    assert_eq!(modes(&after), modes(&before), "raw mode undone");
    assert!(
        contains(&stderr, b"emergency Failed"),
        "{}",
        String::from_utf8_lossy(&stderr)
    );
    assert!(!stderr.contains(&0x1b), "escape bytes on stderr");
}

#[test]
fn live_qualification_cancels_and_restores_while_worker_is_blocked() {
    let mut pty = Pty::open(120, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = spawn_child("qualify-cancel", &pty, Stdio::null());
    pty.wait_for(b"alpha.bin");
    pty.send(b"7");
    pty.wait_for(b"/target");
    pty.send(b"AV");
    pty.wait_for(b"SUMMARY");
    pty.send(b"L");
    // The diff can skip letters already present on the summary screen.
    pty.wait_screen(120, 30, |s| s.contains("Inspecting process resources"));
    pty.send(b"xq");
    assert_eq!(wait_exit(child).code(), Some(0));
    pty.drain();
    assert_restored(&pty, &before);
}

#[test]
fn cleanup_review_restores_the_terminal_without_mutation() {
    let (_d, h) = home();
    std::fs::write(
        h.join("proj/Cargo.toml"),
        "[package]\nname='fixture'\nversion='0.1.0'\n",
    )
    .unwrap();
    std::fs::create_dir_all(h.join("proj/target")).unwrap();
    std::fs::write(h.join("proj/target/CACHEDIR.TAG"), "").unwrap();
    // One intentionally unobserved sibling blocks the Cargo unit on
    // both registered Darwin temp storage and a custom TMPDIR.
    std::fs::write(h.join("proj/target/review-gap"), b"excluded").unwrap();
    let artifact = h.join("proj/target/object");
    std::fs::write(&artifact, b"review fixture").unwrap();
    let before_bytes = std::fs::read(&artifact).unwrap();
    let mut pty = Pty::open(120, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = child_command("resize-review", &pty, pty.stdio())
        .current_dir(&h)
        .spawn()
        .unwrap();
    pty.wait_for(b"big.bin");
    pty.send(b"I");
    pty.wait_screen(120, 30, |s| {
        s.contains("Details") && s.lines().nth(29).is_some_and(|k| k.contains("Esc back"))
    });
    pty.send(b"7");
    pty.wait_for(b"READ-ONLY");
    let resize = |pty: &mut Pty, cols, rows| {
        tcsetwinsize(
            &pty.slave,
            Winsize {
                ws_row: rows,
                ws_col: cols,
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        )
        .unwrap();
        kill_process(Pid::from_child(&child), Signal::WINCH).unwrap();
    };
    resize(&mut pty, 39, 9);
    pty.wait_for(b"Terminal"); // cursor moves can split words at blank cells
    pty.seen.clear();
    resize(&mut pty, 80, 16);
    pty.wait_for(b"priority");
    pty.send(b"D");
    pty.wait_for(b"overlap;");
    pty.seen.clear();
    // Potential → Selected → Blocked (the excluded sibling above).
    pty.send(b"vv");
    pty.wait_for(b"/target");
    pty.send(b"Wx"); // Manual Sweep is unavailable throughout Review.
    pty.send(b"q");
    assert_eq!(wait_exit(child).code(), Some(0));
    pty.drain();
    assert_restored(&pty, &before);
    assert_eq!(std::fs::read(&artifact).unwrap(), before_bytes);
}

#[test]
fn unavailable_home_rejects_defaults_before_terminal_setup_and_allows_explicit_browsing() {
    let (_dir, h) = home();

    for (args, value, reason) in [
        (&[][..], None, "unset"),
        (&["explore"][..], Some(""), "empty"),
        (&["--home"][..], None, "unset"),
        (&["explore", "--home"][..], Some("proj"), "relative"),
        (
            &["explore", "proj", "~//proj"][..],
            Some("proj"),
            "relative",
        ),
    ] {
        let mut pty = Pty::open(100, 30);
        let before = tcgetattr(&pty.slave).unwrap();
        let mut cmd = sweep(&h);
        cmd.env_remove("HOME");

        if let Some(v) = value {
            cmd.env("HOME", v);
        }

        let mut child = cmd
            .args(args)
            .stdin(pty.stdio())
            .stdout(pty.stdio())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut err = child.stderr.take().unwrap();
        assert_eq!(wait_exit(child).code(), Some(1));
        let mut stderr = String::new();
        err.read_to_string(&mut stderr).unwrap();
        assert_eq!(
            stderr,
            format!("sweep: HOME is {reason}. Set HOME to an absolute path.\n")
        );
        pty.drain();
        assert!(pty.seen.is_empty());
        assert_eq!(modes(&before), modes(&tcgetattr(&pty.slave).unwrap()));
    }

    let mut pty = Pty::open(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = sweep(&h)
        .env_remove("HOME")
        .args(["explore", "proj"])
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(pty.stdio())
        .spawn()
        .unwrap();
    pty.wait_for(b"big.bin");
    std::fs::write(h.join("proj/after-rescan"), b"updated").unwrap();
    pty.send(b"r");
    pty.wait_for(b"after-rescan");
    pty.send(b"q");
    assert_eq!(wait_exit(child).code(), Some(0));
    pty.drain();
    assert_restored(&pty, &before);
}

/// Home and an explicit path can scan exactly the same directory. Overview
/// must preserve how it was chosen, including after a rescan.
#[test]
fn home_flag_explores_and_rescans_only_the_home_directory() {
    let (_dir, base) = home();
    let h = base.join("proj");
    std::fs::write(base.join("neighbor-file"), b"outside").unwrap();

    for (args, added, label) in [
        (&["--home"][..], "added-first", "Home directory"),
        (&["explore", "--home"][..], "added-second", "Home directory"),
        (
            &["explore", h.to_str().unwrap()][..],
            "added-third",
            "Selected path",
        ),
    ] {
        let mut pty = Pty::open(100, 30);
        let before = tcgetattr(&pty.slave).unwrap();
        let child = sweep(&h)
            .current_dir(&base)
            .args(args)
            .stdin(pty.stdio())
            .stdout(pty.stdio())
            .stderr(pty.stdio())
            .spawn()
            .unwrap();
        pty.wait_for(ENTER_ALT);
        pty.wait_for(b"big.bin");

        let overview = |s: &str| {
            if !s.contains("% Location") {
                return false;
            }

            assert!(s.lines().nth(1).unwrap().contains(label), "{s}");
            s.lines().any(|line| line.trim_end().ends_with(" ~"))
        };

        pty.send(b"1");
        pty.wait_screen(100, 30, overview);
        pty.send(b"2");
        pty.wait_screen(100, 30, |s| s.contains("big.bin"));
        std::fs::write(h.join(added), b"new").unwrap();
        pty.send(b"r");
        pty.wait_screen(100, 30, |s| s.contains(added));
        pty.send(b"1");
        pty.wait_screen(100, 30, overview);
        pty.send(b"q");
        assert_eq!(wait_exit(child).code(), Some(0));
        pty.drain();
        assert_restored(&pty, &before);

        for outside in [&b"neighbor-file"[..], b"Library"] {
            assert!(!contains(&pty.seen, outside), "{args:?}");
        }
    }
}

#[test]
fn home_symlink_is_explained_in_overview_before_and_after_rescan() {
    let (_dir, base) = home();
    let link = base.join("home-link");
    std::fs::create_dir(base.join("target")).unwrap();
    std::fs::write(base.join("target/payload"), vec![1u8; 1 << 20]).unwrap();

    for (args, w, h) in [
        (&["--home"][..], 40, 10),
        (&["explore", "--home"][..], 100, 12),
    ] {
        std::os::unix::fs::symlink("target", &link).unwrap();
        let mut pty = Pty::open(w, h);
        let before = tcgetattr(&pty.slave).unwrap();
        let child = sweep(&link)
            .current_dir(&base)
            .args(args)
            .stdin(pty.stdio())
            .stdout(pty.stdio())
            .stderr(pty.stdio())
            .spawn()
            .unwrap();

        let overview = |s: &str| {
            if !s.contains("Location") {
                return false;
            }

            assert!(s.contains("Home · symlink not followed"), "{s}");
            assert!(s.contains("Measured link only · target unscanned"), "{s}");
            assert!(s.contains("e Diagnostics"), "{s}");
            true
        };

        pty.wait_for(ENTER_ALT);
        pty.send(b"1");
        pty.wait_screen(w, h, overview);
        pty.send(b"e");
        pty.wait_screen(w, h, |s| s.contains("Symlink not followed"));
        pty.send(b"\x1b");
        pty.wait_screen(w, h, overview);

        // Change the stored link text so the old frame cannot satisfy the rescan check.
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("./target", &link).unwrap();
        pty.send(b"r");
        pty.wait_screen(w, h, |s| s.contains("logical 8 B") && overview(s));
        pty.send(b"q");
        assert_eq!(wait_exit(child).code(), Some(0));
        pty.drain();
        assert_restored(&pty, &before);
        std::fs::remove_file(&link).unwrap();
    }
}
