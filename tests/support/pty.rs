const WAIT: Duration = Duration::from_secs(20);

/// Terminal modes that must survive a session unchanged. `PENDIN` is
/// left out: the BSD tty driver sets it itself whenever canonical mode is
/// switched back on ("retype pending input") and clears it at the next
/// read; it is not a mode the explorer changes.
fn modes(t: &Termios) -> String {
    let mut local = t.local_modes;
    local.remove(rustix::termios::LocalModes::PENDIN);
    format!(
        "{:?} {:?} {:?} {:?}",
        t.input_modes, t.output_modes, t.control_modes, local
    )
}

struct Pty {
    master: File,
    slave: OwnedFd,
    /// Path of the slave device.
    path: PathBuf,
    rx: Receiver<Vec<u8>>,
    seen: Vec<u8>,
    /// Holds the reader back until dropped ([`Pty::resume`]).
    paused: Option<crossbeam_channel::Sender<()>>,
}

impl Pty {
    fn open(cols: u16, rows: u16) -> Pty {
        let mut p = Pty::open_paused(cols, rows);
        p.resume();
        p
    }

    /// A pseudoterminal whose output is not read until [`Pty::resume`]:
    /// once its output queue is full ([`fill_output`]), writes to the
    /// slave block — a deterministic barrier inside a terminal write.
    fn open_paused(cols: u16, rows: u16) -> Pty {
        let m = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
        grantpt(&m).unwrap();
        unlockpt(&m).unwrap();
        let name = ptsname(&m, Vec::new()).unwrap();
        let path = PathBuf::from(name.to_str().unwrap());
        let slave: OwnedFd = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap()
            .into();
        tcsetwinsize(
            &slave,
            Winsize {
                ws_row: rows,
                ws_col: cols,
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        )
        .unwrap();
        let master = File::from(m);
        let mut reader = master.try_clone().unwrap();
        let (tx, rx) = unbounded();
        let (pause, paused) = bounded::<()>(0);
        std::thread::spawn(move || {
            let _ = paused.recv(); // until resumed
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        Pty {
            master,
            slave,
            path,
            rx,
            seen: Vec::new(),
            paused: Some(pause),
        }
    }

    /// Starts reading the output.
    fn resume(&mut self) {
        self.paused = None;
    }

    fn stdio(&self) -> Stdio {
        Stdio::from(self.slave.try_clone().unwrap())
    }

    /// Collects output until `needle` appeared (anywhere so far).
    fn wait_for(&mut self, needle: &[u8]) {
        let deadline = Instant::now() + WAIT;
        while !contains(&self.seen, needle) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(chunk) => self.seen.extend(chunk),
                Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => panic!(
                    "{:?} did not appear; output so far:\n{}",
                    String::from_utf8_lossy(needle),
                    String::from_utf8_lossy(&self.seen)
                ),
            }
        }
    }

    // Ratatui hides the cursor after the last cell diff on every draw,
    // even a redraw with unchanged content. Only inspect complete frames.
    fn wait_screen(&mut self, cols: u16, rows: u16, check: impl Fn(&str) -> bool) {
        let mut parser = vt100::Parser::new(rows, cols, 0);
        let mut start = 0;
        let deadline = Instant::now() + WAIT;
        loop {
            parser.process(&self.seen[start..]);
            start = self.seen.len();
            if self.seen.ends_with(b"\x1b[?25l") && check(&parser.screen().contents()) {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let chunk = self.rx.recv_timeout(left).unwrap_or_else(|e| {
                panic!("waiting for frame: {e:?}\n{}", parser.screen().contents())
            });
            self.seen.extend(chunk);
        }
    }

    /// Collects whatever arrives until the reader goes quiet for a moment
    /// after the child exited (the slave stays open here).
    fn drain(&mut self) {
        while let Ok(chunk) = self.rx.recv_timeout(Duration::from_millis(200)) {
            self.seen.extend(chunk);
        }
    }

    fn send(&mut self, bytes: &[u8]) {
        self.master.write_all(bytes).unwrap();
        self.master.flush().unwrap();
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn wait_exit(mut child: Child) -> ExitStatus {
    let (tx, rx) = bounded(1);
    let pid = child.id();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait());
    });
    match rx.recv_timeout(WAIT) {
        Ok(status) => status.unwrap(),
        Err(_) => {
            let _ = Command::new("kill")
                .args(["-KILL", &pid.to_string()])
                .status();
            panic!("sweep did not exit");
        }
    }
}

fn assert_restored(pty: &Pty, before: &Termios) {
    for (what, seq) in [
        ("leave the alternate screen", LEAVE_ALT),
        ("show the cursor", SHOW_CURSOR),
        ("disable bracketed paste", PASTE_OFF),
    ] {
        assert!(contains(&pty.seen, seq), "did not {what}");
    }
    let after = tcgetattr(&pty.slave).unwrap();
    assert_eq!(modes(&after), modes(before), "terminal modes changed");
}
