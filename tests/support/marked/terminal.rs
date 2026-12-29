//! Monotonic observations by the PTY owner. Consume every complete draw,
//! including two delivered by one read or a delimiter split across reads.
use super::{Group, Job, Pty, WAIT};
use crossbeam_channel::RecvTimeoutError;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

const END: &[u8] = b"\x1b[?25l";
const CANCEL: &str = "[ Cancel ]    Delete";
const DELETE: &str = "Cancel    [ Delete ]";

pub struct Screen<'a> {
    pub(super) pty: &'a mut Pty,
    group: &'a mut Group,
    frames: Frames,
    reads: usize,
}

impl<'a> Screen<'a> {
    pub fn new(pty: &'a mut Pty, group: &'a mut Group) -> Self {
        Self {
            pty,
            group,
            frames: Frames::new(),
            reads: 0,
        }
    }

    pub fn ready(&mut self) {
        self.wait("scan", |s| s.contains("? help") && s.contains("batch"));
    }

    pub fn prepare(&mut self, job: Job, wd: &Path) -> (Duration, Duration) {
        let shape = job.shape;
        let marks = shape.roots.len();
        let mut keys = vec![b' '; marks];
        keys.push(b'4');
        let summary = format!("{marks} selected (0 inside");
        let start = Instant::now();
        self.pty.send(&keys);
        self.wait("settled selection", |s| {
            s.contains(&summary) && s.contains("Unique within the selection ")
        });
        let selection = start.elapsed();

        let start = Instant::now();
        self.pty.send(b"W");
        let screen = self.wait("review", |s| focused(s, CANCEL));
        let review = start.elapsed();
        let counts = format!(
            "{} entries · {marks} root{}",
            shape.entries(),
            if marks == 1 { "" } else { "s" }
        );
        assert!(screen.lines().nth(1).unwrap().trim().starts_with(&counts));

        for root in shape.roots {
            let path = wd.join(root);
            let row = format!("directory + contents  {}", path.display());
            assert!(screen.lines().any(|s| s.trim() == row), "wrong root");
        }

        self.redraw(CANCEL);

        if job.reference {
            self.pty.send(b"\r");
            self.wait("cancelled", |s| {
                s.contains(&summary) && s.contains("? help")
            });

            self.quit();
        } else {
            self.pty.send(b"\x1b[C");
            self.wait("arm", |s| focused(s, DELETE));
            self.redraw(DELETE);
        }

        (selection, review)
    }

    pub fn quit(&mut self) {
        self.pty.send(b"q");
        let end = Instant::now() + WAIT;

        while !super::contains(&self.pty.seen, super::LEAVE_ALT) {
            assert!(Instant::now() < end, "timeout at quit");
            self.receive(Duration::from_millis(100));
        }
    }

    fn redraw(&mut self, pattern: &str) {
        self.pty.send(b"g");
        self.wait("redraw", |s| focused(s, pattern));
    }

    pub fn confirm(&mut self, first: &Path, entries: usize) -> Value {
        self.group.checkpoint();
        assert!(fs::symlink_metadata(first).unwrap().is_file());
        let mut first_absent = None;
        let mut polls = 0;
        let mut report = None;
        let receipt =
            format!("{entries} confirmed removed · 0 failed calls · 0 uncertain · 0 unattempted");
        let start = Instant::now();
        self.pty.send(b"\r");

        loop {
            assert!(start.elapsed() < WAIT * 3, "report/refresh timed out");

            if first_absent.is_none() {
                polls += 1;

                match fs::symlink_metadata(first) {
                    Ok(m) => assert!(m.is_file()),
                    Err(e) if e.raw_os_error() == Some(libc::ENOENT) => {
                        first_absent = Some(start.elapsed());
                    }
                    Err(e) => panic!("first observation failed: {e}"),
                }
            }

            if let Some(frame) = self.frames.next(&self.pty.seen) {
                if !frame
                    .lines()
                    .next()
                    .is_some_and(|s| s.trim() == "Sweep report")
                {
                    continue;
                }

                let now = start.elapsed();
                let (elapsed, read) = *report.get_or_insert((now, self.reads));
                assert!(valid_receipt(&frame, &receipt), "unexpected receipt");

                if frame.contains("Measurements refreshed") {
                    let first = first_absent.expect("no ENOENT before report");
                    assert!(first <= elapsed);
                    return json!({
                        "first_ns": first.as_nanos(), "polls": polls,
                        "execution_ns": elapsed.as_nanos(), "refresh_ns": (now - elapsed).as_nanos(),
                        "fresh_ns": now.as_nanos(), "coalesced": read == self.reads,
                        "confirmed": entries
                    });
                }
            } else {
                let interval = if first_absent.is_none() {
                    Duration::from_micros(200)
                } else {
                    Duration::from_millis(100)
                };

                self.receive(interval);
            }
        }
    }

    fn wait(&mut self, what: &str, check: impl Fn(&str) -> bool) -> String {
        let end = Instant::now() + WAIT * 3;

        loop {
            assert!(Instant::now() < end, "timeout at {what}");

            if let Some(screen) = self.frames.next(&self.pty.seen) {
                if check(&screen) {
                    return screen;
                }
            } else {
                self.receive(Duration::from_millis(100));
            }
        }
    }

    fn receive(&mut self, interval: Duration) {
        self.group.checkpoint();
        match self.pty.rx.recv_timeout(interval) {
            Ok(bytes) => {
                self.pty.seen.extend(bytes);
                self.reads += 1;
                assert!(self.pty.seen.len() <= 32 << 20);
            }
            Err(RecvTimeoutError::Timeout) => self.group.running(),
            Err(RecvTimeoutError::Disconnected) => panic!("lost PTY"),
        }
    }
}

struct Frames {
    parser: vt100::Parser,
    parsed: usize,
}

impl Frames {
    fn new() -> Self {
        Self {
            parser: vt100::Parser::new(24, 120, 0),
            parsed: 0,
        }
    }

    fn next(&mut self, bytes: &[u8]) -> Option<String> {
        let chunk = &bytes[self.parsed..];
        let len = chunk.windows(END.len()).position(|w| w == END)? + END.len();
        self.parser.process(&chunk[..len]);
        self.parsed += len;
        Some(self.parser.screen().contents())
    }
}

fn focused(screen: &str, pattern: &str) -> bool {
    let mut rows = screen.lines().rev();
    screen.contains("PERMANENT DELETION · NO UNDO")
        && rows.next().is_some_and(|s| s.contains("Enter select"))
        && rows.next().is_some_and(|s| s.trim().starts_with(pattern))
}

fn valid_receipt(screen: &str, expected: &str) -> bool {
    let mut lines = screen.lines().skip(1);
    lines.next().is_some_and(|s| s.trim() == "Removal complete")
        && lines.next().is_some_and(|s| s.trim() == expected)
}

#[test]
fn exact_receipt_and_focused_buttons() {
    let receipt = "10 confirmed removed · 0 failed calls · 0 uncertain · 0 unattempted";
    let report = format!("Sweep report\n Removal complete\n {receipt}");
    assert!(valid_receipt(&report, receipt));
    assert!(!valid_receipt(&report.replace("10 ", "110 "), receipt));
    assert!(!valid_receipt(
        &report.replace("0 uncertain", "1 uncertain"),
        receipt
    ));
    assert!(!valid_receipt(
        &report.replace("Removal complete", "Partially completed"),
        receipt
    ));

    let prompt = format!("PERMANENT DELETION · NO UNDO\n {CANCEL}   1 / 4\n Enter select");
    assert!(focused(&prompt, CANCEL));
    assert!(!focused(&prompt, DELETE));
    assert!(!focused(&format!("{prompt}\nother"), CANCEL));
}

#[test]
fn complete_frames_in_order_even_when_split_or_coalesced() {
    let mut frames = Frames::new();
    let mut bytes = b"Sweep report".to_vec();
    bytes.extend(&END[..3]);
    assert!(frames.next(&bytes).is_none());
    bytes.extend(&END[3..]);
    bytes.extend(b"\r\nMeasurements refreshed");
    bytes.extend(END);
    assert_eq!(frames.next(&bytes).unwrap(), "Sweep report");
    assert!(
        frames
            .next(&bytes)
            .unwrap()
            .contains("Measurements refreshed")
    );
    assert!(frames.next(&bytes).is_none());
}
