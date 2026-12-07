//! The self-overwriting progress line on stderr (interactive terminals only).

use crate::report::{format_bytes, format_ucount};
use crate::scanner::Progress;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// `$COLUMNS` if it is at least 40, else 100.
pub(super) fn terminal_width(getenv: &dyn Fn(&str) -> Option<String>) -> usize {
    getenv("COLUMNS")
        .and_then(|c| c.trim().parse::<usize>().ok())
        .filter(|n| *n >= 40)
        .unwrap_or(100)
}

pub(super) struct Printer<'a> {
    w: &'a mut dyn Write,
    home: PathBuf,
    width: usize,
    drawn: bool,
}

impl<'a> Printer<'a> {
    pub(super) fn new(w: &'a mut dyn Write, home: PathBuf, width: usize) -> Printer<'a> {
        Printer {
            w,
            home,
            width,
            drawn: false,
        }
    }

    /// `~` abbreviation at a `/` boundary only (the Go prototype used a bare
    /// prefix test, turning `/Users/bobby` into `~by` for home `/Users/bob`).
    fn abbreviate(&self, p: &Path) -> String {
        let s = p.as_os_str().as_bytes();
        let h = self.home.as_os_str().as_bytes();
        if !h.is_empty() && (s == h || (s.starts_with(h) && s.get(h.len()) == Some(&b'/'))) {
            return format!("~{}", String::from_utf8_lossy(&s[h.len()..]));
        }
        String::from_utf8_lossy(s).into_owned()
    }

    pub(super) fn update(&mut self, p: &Progress) {
        if p.done {
            return;
        }
        let line = match p.stalled.first() {
            Some(s) => format!(
                "Waiting {:.0}s on {} (is macOS asking for permission, or is a network/cloud volume slow? Ctrl+C to stop)",
                s.waiting.as_secs_f64(),
                self.abbreviate(&s.path)
            ),
            None => format!(
                "Scanning... {} entries, {}, {:.0}s  {}",
                format_ucount(p.entries),
                format_bytes(p.allocated),
                p.elapsed.as_secs_f64(),
                p.current
                    .as_deref()
                    .map(|c| self.abbreviate(c))
                    .unwrap_or_default()
            ),
        };
        let line = sanitize(&line, self.width);
        let _ = write!(self.w, "\r\x1b[K{line}");
        let _ = self.w.flush();
        self.drawn = true;
    }

    pub(super) fn clear(&mut self) {
        if self.drawn {
            let _ = write!(self.w, "\r\x1b[K");
            let _ = self.w.flush();
        }
    }
}

/// Replaces control characters (a hostile file name must not rewrite the
/// terminal) and truncates to `width - 1` characters with an ellipsis.
fn sanitize(line: &str, width: usize) -> String {
    let chars: Vec<char> = line
        .chars()
        .map(|c| {
            if (c as u32) < 0x20 || c as u32 == 0x7f || c.is_control() {
                '?'
            } else {
                c
            }
        })
        .collect();
    if chars.len() > width.saturating_sub(1) {
        let mut s: String = chars[..width.saturating_sub(2)].iter().collect();
        s.push('…');
        s
    } else {
        chars.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::Stall;
    use std::time::Duration;

    #[test]
    fn line_is_sanitized_truncated_and_abbreviated() {
        let mut out = Vec::new();
        {
            let mut p = Printer::new(&mut out, PathBuf::from("/Users/bob"), 40);
            p.update(&Progress {
                entries: 1234,
                current: Some(PathBuf::from("/Users/bob/evil\x1b[2Jname")),
                ..Progress::default()
            });
        }
        let s = String::from_utf8(out).unwrap();
        assert!(s.starts_with("\r\x1b[K"));
        let body = &s[4..];
        assert!(!body.contains('\x1b'), "{body:?}");
        assert_eq!(body.chars().count(), 39);
        assert!(body.ends_with('…'));
        assert!(body.contains("1,234"));

        let mut out = Vec::new();
        {
            let mut p = Printer::new(&mut out, PathBuf::from("/Users/bob"), 200);
            p.update(&Progress {
                stalled: vec![Stall {
                    path: PathBuf::from("/Users/bobby/x"),
                    waiting: Duration::from_secs(4),
                }],
                ..Progress::default()
            });
            p.clear();
        }
        let s = String::from_utf8(out).unwrap();
        assert!(s.contains("Waiting 4s on /Users/bobby/x"), "{s}");
        assert!(s.ends_with("\r\x1b[K"));
    }

    #[test]
    fn width_from_columns() {
        assert_eq!(terminal_width(&|_| Some("120".into())), 120);
        assert_eq!(terminal_width(&|_| Some("10".into())), 100);
        assert_eq!(terminal_width(&|_| None), 100);
    }
}
