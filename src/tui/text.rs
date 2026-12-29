//! Terminal-safe text: file names are untrusted bytes. Everything shown on
//! screen goes through [`display`] (control, bidi and format characters and
//! invalid UTF-8 are escaped, so a name can neither drive the terminal nor
//! look identical to a different name) and is then fitted to a column width
//! without splitting wide characters.

use crate::report::{format_bytes, safe};
use std::borrow::Cow;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Safe display form of raw name or path bytes (see [`crate::report::safe`]).
pub fn display(bytes: &[u8]) -> String {
    safe(bytes)
}

/// Safe display form of a path with `home` abbreviated to `~` at a `/`
/// boundary.
pub fn display_path(bytes: &[u8], home: &[u8]) -> String {
    if !home.is_empty()
        && (bytes == home || (bytes.starts_with(home) && bytes.get(home.len()) == Some(&b'/')))
    {
        // Escape the remainder on its own so `~` is never inside quotes.
        return format!("~{}", safe(&bytes[home.len()..]));
    }
    safe(bytes)
}

/// Display width in terminal columns.
pub fn width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

/// Truncates `s` to at most `w` columns, ending in `…` when cut.
pub fn fit(s: &str, w: usize) -> Cow<'_, str> {
    if width(s) <= w {
        return Cow::Borrowed(s);
    }
    if w == 0 {
        return Cow::Borrowed("");
    }
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let cw = c.width().unwrap_or(0);
        if used + cw > w - 1 {
            break;
        }
        out.push(c);
        used += cw;
    }
    out.push('…');
    Cow::Owned(out)
}

/// Truncates `s` from the left to at most `w` columns, starting with `…`
/// when cut (keeps the most specific end of a path visible).
pub fn fit_left(s: &str, w: usize) -> Cow<'_, str> {
    if width(s) <= w {
        return Cow::Borrowed(s);
    }
    if w == 0 {
        return Cow::Borrowed("");
    }
    let mut tail: Vec<char> = Vec::new();
    let mut used = 0;
    for c in s.chars().rev() {
        let cw = c.width().unwrap_or(0);
        if used + cw > w - 1 {
            break;
        }
        tail.push(c);
        used += cw;
    }
    let mut out = String::with_capacity(tail.len() + 3);
    out.push('…');
    out.extend(tail.into_iter().rev());
    Cow::Owned(out)
}

/// `s` padded with spaces (or truncated) to exactly `w` columns.
pub fn pad(s: &str, w: usize) -> String {
    let f = fit(s, w);
    let mut out = f.into_owned();
    let n = width(&out);
    out.extend(std::iter::repeat_n(' ', w.saturating_sub(n)));
    out
}

/// `s` right-aligned in `w` columns.
pub fn rpad(s: &str, w: usize) -> String {
    let f = fit(s, w);
    let n = width(&f);
    let mut out = " ".repeat(w.saturating_sub(n));
    out.push_str(&f);
    out
}

/// A size with `≥` when it is a lower bound.
pub fn size(n: u64, lower_bound: bool) -> String {
    if lower_bound {
        format!("≥ {}", format_bytes(n))
    } else {
        format_bytes(n)
    }
}

/// Horizontal bar for `fraction` (0..=1) in `w` columns, using eighth blocks.
pub fn bar(fraction: f64, w: usize) -> String {
    const PARTS: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];
    let f = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let eighths = (f * (w as f64) * 8.0).round() as usize;
    let full = eighths / 8;
    let mut out = "█".repeat(full.min(w));
    if full < w {
        let rem = eighths % 8;
        let mut used = full;
        if rem > 0 {
            out.push(PARTS[rem]);
            used += 1;
        }
        out.extend(std::iter::repeat_n(' ', w - used));
    }
    out
}

/// Percentage with one decimal, or blank when the total is zero.
pub fn percent(part: u64, total: u64) -> String {
    if total == 0 {
        return String::new();
    }
    format!("{:.1}%", part as f64 * 100.0 / total as f64)
}

/// Human age relative to the installed scan start.
pub fn age(ns: i64, now_ns: i128) -> String {
    if ns == 0 {
        return String::new();
    }

    let d = now_ns - i128::from(ns);

    if d < 0 {
        return "in the future".into();
    }

    let s = d / 1_000_000_000;
    match s {
        0..60 => format!("{s}s ago"),
        60..3600 => format!("{}m ago", s / 60),
        3600..86_400 => format!("{}h ago", s / 3600),
        86_400..31_536_000 => format!("{}d ago", s / 86_400),
        _ => format!("{}y ago", s / 31_536_000),
    }
}

/// `YYYY-MM-DD` (UTC) of a timestamp, blank when unavailable (0).
pub fn date(ns: i64) -> String {
    if ns == 0 {
        String::new()
    } else {
        crate::report::units::utc_date(ns.div_euclid(1_000_000_000))
    }
}

/// Removes control characters from pasted or typed input (inputs are a
/// single line and never interpreted).
pub fn clean_input(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_names_are_escaped() {
        let s = display(b"evil\x1b[2Jname");
        assert!(!s.contains('\x1b'));
        assert_ne!(display(b"a\xff"), display(b"a\xfe"));
        assert_ne!(display("a\u{202e}b".as_bytes()), "a\u{202e}b");
        assert_eq!(display("ünï cödé".as_bytes()), "ünï cödé");
    }

    #[test]
    fn home_is_abbreviated_at_boundaries() {
        assert_eq!(display_path(b"/Users/bob/x", b"/Users/bob"), "~/x");
        assert_eq!(display_path(b"/Users/bob", b"/Users/bob"), "~");
        assert_eq!(
            display_path(b"/Users/bobby/x", b"/Users/bob"),
            "/Users/bobby/x"
        );
        assert!(display_path(b"/Users/bob/\x1b", b"/Users/bob").starts_with("~\""));
    }

    #[test]
    fn fitting_respects_wide_characters() {
        assert_eq!(fit("hello", 5), "hello");
        assert_eq!(fit("hello", 4), "hel…");
        assert_eq!(fit("日本語ファイル", 6), "日本…");
        assert!(width(&fit("日本語ファイル", 6)) <= 6);
        assert_eq!(fit_left("/a/b/c/d", 5), "…/c/d");
        assert!(width(&fit_left("日本語/ファイル", 5)) <= 5);
        assert_eq!(pad("ab", 4), "ab  ");
        assert_eq!(rpad("ab", 4), "  ab");
        assert_eq!(fit("x", 0), "");
    }

    #[test]
    fn bars_and_percentages() {
        assert_eq!(bar(1.0, 4), "████");
        assert_eq!(bar(0.0, 4), "    ");
        assert_eq!(bar(0.5, 4), "██  ");
        assert_eq!(width(&bar(0.33, 7)), 7);
        assert_eq!(bar(f64::NAN, 2), "  ");
        assert_eq!(percent(1, 4), "25.0%");
        assert_eq!(percent(1, 0), "");
        assert_eq!(size(1500, true), "≥ 1.5 KB");
    }

    #[test]
    fn ages() {
        let now = 100 * 86_400 * 1_000_000_000;
        assert_eq!(age(now - 30 * 1_000_000_000, i128::from(now)), "30s ago");
        assert_eq!(
            age(now - 3 * 86_400 * 1_000_000_000, i128::from(now)),
            "3d ago"
        );
        assert_eq!(age(0, i128::from(now)), "");
        assert_eq!(clean_input("a\u{1b}b\nc"), "abc");
    }
}
