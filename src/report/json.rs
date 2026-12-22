//! Writes a report as JSON while serializing it, so the document is never
//! held in memory.

use serde::Serialize;
use serde_json::ser::{Formatter, PrettyFormatter, Serializer};
use std::io::{self, BufWriter, Write};

/// The serializer writes a few bytes at a time. The CLI's own buffer sits
/// behind a `dyn Write` and in front of a line-buffered stdout, so it gets
/// large chunks instead.
const BUFFER: usize = 64 * 1024;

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

/// `PrettyFormatter` (two-space indent) that also escapes U+2028 and U+2029.
/// Go does so even with HTML escaping off.
#[derive(Default)]
struct GoFormatter(PrettyFormatter<'static>);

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
        self.0.begin_array(w)
    }

    fn end_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_array(w)
    }

    fn begin_array_value<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.0.begin_array_value(w, first)
    }

    fn end_array_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_array_value(w)
    }

    fn begin_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_object(w)
    }

    fn end_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_object(w)
    }

    fn begin_object_key<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.0.begin_object_key(w, first)
    }

    fn begin_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_object_value(w)
    }

    fn end_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_object_value(w)
    }
}
