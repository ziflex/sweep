//! Writes a report as JSON while serializing it, so the document is never
//! held in memory.

use serde::Serialize;
use serde_json::ser::{Formatter, Serializer};
use std::io::{self, BufWriter, Write};

/// The serializer writes a few bytes at a time. The CLI's own buffer sits
/// behind a `dyn Write` and in front of a line-buffered stdout, so it gets
/// large chunks instead.
const BUFFER: usize = 64 * 1024;

/// Spaces per nesting level.
const INDENT: usize = 2;

/// Nesting levels whose indent is written together with its line break. A
/// folder adds two, so this covers a file about 30 folders below its root.
const PREPARED_LEVELS: usize = 64;

/// What goes between two values: a comma, a line break and the indent.
static SEPARATOR: [u8; 2 + PREPARED_LEVELS * INDENT] = {
    let mut bytes = [b' '; 2 + PREPARED_LEVELS * INDENT];
    bytes[0] = b',';
    bytes[1] = b'\n';
    bytes
};

/// Writes `v` as indented JSON followed by a newline, byte-compatible with
/// Go's `json.Encoder` with `SetIndent("", "  ")` and `SetEscapeHTML(false)`.
///
/// A write or serialization error can leave a partial document in `w`.
/// This function discards its own pending bytes without retrying. The caller
/// must check the final flush of `w`, which may still hold accepted bytes.
///
/// Passing a buffered writer by value would lose any error on drop.
///
/// ```compile_fail,E0308
/// let out = std::io::BufWriter::new(Vec::new());
/// sweep::report::write_json(out, &42).unwrap();
/// ```
pub fn write_json<W: Write + ?Sized, T: Serialize>(w: &mut W, v: &T) -> io::Result<()> {
    let mut out = BufWriter::with_capacity(BUFFER, w);
    let result = serialize(&mut out, v);
    // Dropping the buffer would retry a failed write, and flushing it would
    // also flush `w`. Taking it apart does neither.
    let (w, tail) = out.into_parts();
    result?;

    w.write_all(&tail.map_err(io::Error::other)?)
}

fn serialize<W: Write, T: Serialize>(mut w: W, v: &T) -> io::Result<()> {
    // The conversion hands back the writer's own error, so the caller still
    // recognizes a broken pipe by its kind.
    v.serialize(&mut Serializer::with_formatter(
        &mut w,
        GoFormatter::default(),
    ))
    .map_err(io::Error::from)?;

    w.write_all(b"\n")
}

/// Writes what `serde_json`'s `PrettyFormatter` writes, and also escapes
/// U+2028 and U+2029. Go does so even with HTML escaping off.
///
/// `PrettyFormatter` writes an indent one level at a time. A large report can
/// be more than half indentation, so here a line break and its indent go out
/// in one piece.
#[derive(Default)]
struct GoFormatter {
    /// Containers open around the next value.
    level: usize,
    /// Whether the innermost open container has a value. An empty one closes
    /// on the line it opened on.
    has_value: bool,
}

impl GoFormatter {
    fn open<W: ?Sized + Write>(&mut self, w: &mut W, bracket: &[u8]) -> io::Result<()> {
        self.level += 1;
        self.has_value = false;
        w.write_all(bracket)
    }

    fn close<W: ?Sized + Write>(&mut self, w: &mut W, bracket: &[u8]) -> io::Result<()> {
        self.level -= 1;

        if self.has_value {
            self.break_line(w, false)?;
        }

        w.write_all(bracket)
    }

    /// Starts a line at the current level, after a comma if `comma` is set.
    fn break_line<W: ?Sized + Write>(&self, w: &mut W, comma: bool) -> io::Result<()> {
        let start = usize::from(!comma);
        let prepared = self.level.min(PREPARED_LEVELS);
        w.write_all(&SEPARATOR[start..2 + prepared * INDENT])?;

        let mut missing = self.level - prepared;

        while missing > 0 {
            let levels = missing.min(PREPARED_LEVELS);
            w.write_all(&SEPARATOR[2..2 + levels * INDENT])?;
            missing -= levels;
        }

        Ok(())
    }
}

impl Formatter for GoFormatter {
    fn write_string_fragment<W: ?Sized + Write>(
        &mut self,
        w: &mut W,
        fragment: &str,
    ) -> io::Result<()> {
        // Both separators start with this byte in UTF-8. Few other
        // characters do, and searching for one byte is fast.
        if !fragment.as_bytes().contains(&0xE2) {
            return w.write_all(fragment.as_bytes());
        }

        let mut start = 0;

        for (at, separator) in fragment.match_indices(['\u{2028}', '\u{2029}']) {
            w.write_all(&fragment.as_bytes()[start..at])?;
            w.write_all(if separator == "\u{2028}" {
                b"\\u2028"
            } else {
                b"\\u2029"
            })?;
            start = at + separator.len();
        }

        w.write_all(&fragment.as_bytes()[start..])
    }

    fn begin_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.open(w, b"[")
    }

    fn end_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.close(w, b"]")
    }

    fn begin_array_value<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.break_line(w, !first)
    }

    fn end_array_value<W: ?Sized + Write>(&mut self, _: &mut W) -> io::Result<()> {
        self.has_value = true;
        Ok(())
    }

    fn begin_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.open(w, b"{")
    }

    fn end_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.close(w, b"}")
    }

    fn begin_object_key<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.break_line(w, !first)
    }

    fn begin_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        w.write_all(b": ")
    }

    fn end_object_value<W: ?Sized + Write>(&mut self, _: &mut W) -> io::Result<()> {
        self.has_value = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// Compares with `serde_json`'s own `PrettyFormatter`.
    #[track_caller]
    fn check<T: Serialize>(v: &T) -> String {
        let mut out = Vec::new();
        write_json(&mut out, v).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert_eq!(out, serde_json::to_string_pretty(v).unwrap() + "\n");
        out
    }

    /// `depth` arrays and objects inside each other, with two values in the
    /// innermost one. One value elsewhere keeps the document small for Miri.
    fn nested(depth: usize) -> Value {
        (1..depth).fold(json!([{}, 1]), |inner, i| {
            if i % 2 == 0 {
                Value::Array(vec![inner])
            } else {
                Value::Object([("a".to_owned(), inner)].into_iter().collect())
            }
        })
    }

    #[test]
    fn empty_containers_match_serde_json() {
        assert_eq!(check(&json!([])), "[]\n");
        assert_eq!(check(&json!({})), "{}\n");
        assert_eq!(check(&json!([[], {}])), "[\n  [],\n  {}\n]\n");
        assert_eq!(
            check(&json!({"a": {}, "b": []})),
            "{\n  \"a\": {},\n  \"b\": []\n}\n"
        );

        // An empty container last, first and alone in its parent.
        check(&json!([1, []]));
        check(&json!([{}, 1]));
        check(&json!([[[{}]]]));
        check(&json!({"a": {"b": {"c": []}}}));
    }

    #[test]
    fn nested_containers_match_serde_json() {
        // Values before and after a nested container, at every level.
        check(&json!([1, [2, [3, {"a": 4}], [], 5], 6]));
        check(&json!({"a": 1, "b": {"c": [{}, {"d": 2}, 3], "e": {}}, "f": 4}));
    }

    #[test]
    fn a_sequence_of_unknown_length_matches_serde_json() {
        struct Below(u32);

        impl Serialize for Below {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                // `filter` hides the length, as the report's children do.
                s.collect_seq((0..3).filter(|n| *n < self.0))
            }
        }

        assert_eq!(check(&Below(0)), "[]\n");
        assert_eq!(check(&[Below(2), Below(0), Below(1)]).lines().count(), 10);
    }

    #[test]
    fn nesting_deeper_than_the_prepared_indent_matches_serde_json() {
        check(&nested(2 * PREPARED_LEVELS + 1));
    }

    #[test]
    fn a_line_break_and_its_indent_are_one_write() {
        struct Pieces(Vec<Vec<u8>>);

        impl Write for Pieces {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0.push(bytes.to_vec());
                Ok(bytes.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        // Pieces that hold nothing but indentation, split from their line.
        let split = |depth| {
            let mut pieces = Pieces(Vec::new());
            serialize(&mut pieces, &nested(depth)).unwrap();
            let blank = |p: &&Vec<u8>| p.iter().all(|b| *b == b' ');
            pieces.0.iter().filter(blank).count()
        };

        assert_eq!(split(PREPARED_LEVELS), 0);
        // One level more: the two innermost values.
        assert_eq!(split(PREPARED_LEVELS + 1), 2);
    }
}
