//! Number, size, duration, time and string formatting with the exact output
//! of the Go prototype (`internal/report/size.go`, Go's `time.Duration`
//! `String`, `strconv.Quote*`, RFC 3339 encoding of `time.Time`).

const SI_UNITS: [&str; 7] = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];

/// Renders `n` bytes with decimal (SI) units, which is what macOS Finder and
/// `du -H` use: 1 KB = 1000 B.
pub fn format_size(n: i64) -> String {
    if n < 0 {
        return format!("-{}", format_size(n.checked_neg().unwrap_or(i64::MAX)));
    }
    if n < 1000 {
        return format!("{n} B");
    }
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1000.0 && u < SI_UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    // Rounding to one decimal can reach 1000.0: promote the unit.
    if (v * 10.0).round() / 10.0 >= 1000.0 && u < SI_UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    format!("{v:.1} {}", SI_UNITS[u])
}

/// [`format_size`] for unsigned byte counts (saturating at `i64::MAX`).
pub fn format_bytes(n: u64) -> String {
    format_size(i64::try_from(n).unwrap_or(i64::MAX))
}

fn unit_factor(unit: &str) -> Option<f64> {
    Some(match unit {
        "" | "b" => 1.0,
        "k" | "kb" => 1e3,
        "m" | "mb" => 1e6,
        "g" | "gb" => 1e9,
        "t" | "tb" => 1e12,
        "p" | "pb" => 1e15,
        "kib" => (1u64 << 10) as f64,
        "mib" => (1u64 << 20) as f64,
        "gib" => (1u64 << 30) as f64,
        "tib" => (1u64 << 40) as f64,
        "pib" => (1u64 << 50) as f64,
        _ => return None,
    })
}

/// Parses sizes such as "500", "100MB", "1.5 GB", "64MiB" or "2g".
/// Unsuffixed K/M/G and KB/MB/GB are decimal; KiB/MiB/GiB are binary.
/// Error messages match the Go prototype.
pub fn parse_size(s: &str) -> Result<u64, String> {
    let t = s.trim();
    let i = t
        .bytes()
        .take_while(|b| b.is_ascii_digit() || *b == b'.')
        .count();
    let (num, rest) = t.split_at(i);
    let unit = rest.trim().to_lowercase();
    if num.is_empty() {
        return Err(format!(
            "invalid size {}: expected a number such as 100MB",
            quote(s.as_bytes())
        ));
    }
    let f: f64 = match go_parse_float(num) {
        Some(f) => f,
        None => {
            return Err(format!(
                "invalid size {}: strconv.ParseFloat: parsing {}: invalid syntax",
                quote(s.as_bytes()),
                quote(num.as_bytes())
            ));
        }
    };
    let Some(mul) = unit_factor(&unit) else {
        return Err(format!(
            "invalid size {}: unknown unit {} (use B, KB, MB, GB, TB or KiB, MiB, GiB, TiB)",
            quote(s.as_bytes()),
            quote(rest.as_bytes())
        ));
    };
    let v = f * mul;
    if v >= i64::MAX as f64 {
        return Err(format!("invalid size {}: too large", quote(s.as_bytes())));
    }
    Ok(v.round() as u64)
}

/// `strconv.ParseFloat` for the digits-and-dots strings `parse_size` passes:
/// at most one dot and at least one digit.
fn go_parse_float(num: &str) -> Option<f64> {
    if num.bytes().filter(|b| *b == b'.').count() > 1 || !num.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    num.parse().ok()
}

/// Renders an integer with thousands separators.
pub fn format_count(n: i64) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3 + 1);
    if n < 0 {
        out.push('-');
    }
    let first = s.len() % 3;
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (i + 3 - first).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// [`format_count`] for unsigned counts.
pub fn format_ucount(n: u64) -> String {
    format_count(i64::try_from(n).unwrap_or(i64::MAX))
}

/// Go's `time.Duration.String` for a non-negative duration in nanoseconds:
/// `0s`, `950ns`, `1.5µs`, `20ms`, `1.5s`, `2m0.5s`, `1h0m0s`.
pub fn go_duration(ns: u64) -> String {
    const US: u64 = 1_000;
    const MS: u64 = 1_000_000;
    const S: u64 = 1_000_000_000;
    if ns == 0 {
        return "0s".to_owned();
    }
    if ns < S {
        return if ns < US {
            format!("{ns}ns")
        } else if ns < MS {
            format!("{}µs", frac(ns, 3))
        } else {
            format!("{}ms", frac(ns, 6))
        };
    }
    let secs_frac = frac(ns, 9); // e.g. "75.5" for 75.5 s
    let total_secs = ns / S;
    let frac_part = secs_frac
        .split_once('.')
        .map(|(_, f)| format!(".{f}"))
        .unwrap_or_default();
    let s = total_secs % 60;
    let m = total_secs / 60 % 60;
    let h = total_secs / 3600;
    if total_secs < 60 {
        format!("{s}{frac_part}s")
    } else if h == 0 {
        format!("{m}m{s}{frac_part}s")
    } else {
        format!("{h}h{m}m{s}{frac_part}s")
    }
}

/// `v / 10^prec` with the fraction printed without trailing zeros.
fn frac(v: u64, prec: u32) -> String {
    let p = 10u64.pow(prec);
    let (int, f) = (v / p, v % p);
    if f == 0 {
        return int.to_string();
    }
    let digits = format!("{f:0width$}", width = prec as usize);
    format!("{int}.{}", digits.trim_end_matches('0'))
}

/// Go's `time.Duration.Round(m)` for non-negative values (halves round up).
pub fn round_ns(d: u64, m: u64) -> u64 {
    let r = d % m;
    if r + r < m { d - r } else { d - r + m }
}

/// RFC 3339 with nanoseconds, UTC, trailing zeros of the fraction removed
/// (Go's `time.RFC3339Nano` as used by `encoding/json`).
///
/// Full-tree reports format up to three times per entry, so the digits are
/// written directly instead of through `format!`.
pub fn rfc3339_utc(ns: i64) -> String {
    let secs = ns.div_euclid(1_000_000_000);
    let nanos = ns.rem_euclid(1_000_000_000) as u32;
    let (y, mo, d) = civil_from_days(secs.div_euclid(86_400));
    let sod = secs.rem_euclid(86_400) as u32;

    // `i64` nanoseconds span the years 1677 to 2262: always four digits.
    let mut s = String::with_capacity("YYYY-MM-DDThh:mm:ss.nnnnnnnnnZ".len());
    push_digits(&mut s, y as u32, 1000);
    s.push('-');
    push_digits(&mut s, mo, 10);
    s.push('-');
    push_digits(&mut s, d, 10);
    s.push('T');
    push_digits(&mut s, sod / 3600, 10);
    s.push(':');
    push_digits(&mut s, sod / 60 % 60, 10);
    s.push(':');
    push_digits(&mut s, sod % 60, 10);

    if nanos != 0 {
        s.push('.');
        push_digits(&mut s, nanos, 100_000_000);
        s.truncate(s.trim_end_matches('0').len());
    }

    s.push('Z');
    s
}

/// Appends the decimal digits of `v` from the place value `place` (a power
/// of ten) down to the units, with leading zeros. Higher digits are dropped.
fn push_digits(s: &mut String, v: u32, mut place: u32) {
    while place > 0 {
        s.push(char::from(b'0' + (v / place % 10) as u8));
        place /= 10;
    }
}

/// `YYYY-MM-DD` of a UTC time.
pub fn utc_date(secs: i64) -> String {
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// Days since 1970-01-01 → (year, month, day), proleptic Gregorian
/// (H. Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Approximation of Go's `unicode.IsPrint` (`graphic == false`) or
/// `unicode.IsGraphic` (`graphic == true`) without Unicode tables: control,
/// format, private-use, line/paragraph separator characters and non-ASCII
/// spaces are rejected; unassigned code points are treated as printable.
fn printable(c: char, graphic: bool) -> bool {
    let u = c as u32;
    if c == ' ' {
        return true;
    }
    if c.is_control() {
        return false;
    }
    let space_sep = matches!(
        u,
        0xA0 | 0x1680 | 0x2000..=0x200A | 0x202F | 0x205F | 0x3000
    );
    if space_sep {
        return graphic;
    }
    let format = matches!(u,
        0xAD | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x890..=0x891 | 0x8E2 | 0x180E
        | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF
        | 0xFFF9..=0xFFFB | 0x110BD | 0x110CD | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3
        | 0x1D173..=0x1D17A | 0xE0001 | 0xE0020..=0xE007F);
    let private = matches!(u, 0xE000..=0xF8FF | 0xF0000..=0xFFFFD | 0x100000..=0x10FFFD);
    let separator = matches!(u, 0x2028 | 0x2029);
    let nonchar = (u & 0xFFFE) == 0xFFFE || matches!(u, 0xFDD0..=0xFDEF);
    !(format || private || separator || nonchar)
}

/// `strconv.Quote` (`graphic == false`) / `strconv.QuoteToGraphic`
/// (`graphic == true`) over raw bytes.
fn quote_with(s: &[u8], graphic: bool) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for chunk in s.utf8_chunks() {
        for c in chunk.valid().chars() {
            match c {
                '"' | '\\' => {
                    out.push('\\');
                    out.push(c);
                }
                c if printable(c, graphic) => out.push(c),
                '\u{7}' => out.push_str("\\a"),
                '\u{8}' => out.push_str("\\b"),
                '\u{c}' => out.push_str("\\f"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\u{b}' => out.push_str("\\v"),
                c if (c as u32) < 0x20 || c as u32 == 0x7F => {
                    out.push_str(&format!("\\x{:02x}", c as u32))
                }
                c if (c as u32) < 0x10000 => out.push_str(&format!("\\u{:04x}", c as u32)),
                c => out.push_str(&format!("\\U{:08x}", c as u32)),
            }
        }
        for b in chunk.invalid() {
            out.push_str(&format!("\\x{b:02x}"));
        }
    }
    out.push('"');
    out
}

/// `strconv.Quote` (Go's `%q`).
pub fn quote(s: &[u8]) -> String {
    quote_with(s, false)
}

/// Makes a path or name safe for a terminal: returned unchanged if it is
/// valid UTF-8 consisting of printable characters and spaces, otherwise
/// quoted with escapes (`strconv.QuoteToGraphic`), so a hostile file name
/// cannot move the cursor, change colours or reorder text.
pub fn safe(s: &[u8]) -> String {
    match std::str::from_utf8(s) {
        Ok(v) if v.chars().all(|c| printable(c, false)) => v.to_owned(),
        _ => quote_with(s, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_format() {
        for (n, want) in [
            (0, "0 B"),
            (999, "999 B"),
            (1000, "1.0 KB"),
            (1500, "1.5 KB"),
            (999_949, "999.9 KB"),
            (999_950, "1.0 MB"),
            (1_000_000, "1.0 MB"),
            (1_234_567_890, "1.2 GB"),
            (5_000_000_000_000, "5.0 TB"),
            (-2000, "-2.0 KB"),
            (i64::MAX, "9.2 EB"),
        ] {
            assert_eq!(format_size(n), want, "{n}");
        }
    }

    #[test]
    fn size_parse() {
        for (s, want) in [
            ("0", 0),
            ("500", 500),
            ("100MB", 100_000_000),
            ("100 mb", 100_000_000),
            ("1.5GB", 1_500_000_000),
            ("2g", 2_000_000_000),
            ("64MiB", 64 << 20),
            ("1KiB", 1024),
            ("1k", 1000),
            ("500B", 500),
            (" 10 TB ", 10_000_000_000_000),
            (".5MB", 500_000),
        ] {
            assert_eq!(parse_size(s), Ok(want), "{s:?}");
        }
        for bad in [
            "",
            "MB",
            "-5MB",
            "10XB",
            "1.2.3MB",
            "99999999999999999999PB",
            "ten",
            ".",
        ] {
            assert!(parse_size(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            parse_size("10XB").unwrap_err(),
            "invalid size \"10XB\": unknown unit \"XB\" (use B, KB, MB, GB, TB or KiB, MiB, GiB, TiB)"
        );
        assert_eq!(
            parse_size("1.2.3MB").unwrap_err(),
            "invalid size \"1.2.3MB\": strconv.ParseFloat: parsing \"1.2.3\": invalid syntax"
        );
        assert_eq!(
            parse_size("ten").unwrap_err(),
            "invalid size \"ten\": expected a number such as 100MB"
        );
    }

    #[test]
    fn count_format() {
        for (n, want) in [
            (0, "0"),
            (999, "999"),
            (1000, "1,000"),
            (1_234_567, "1,234,567"),
            (-1234, "-1,234"),
            (100_000, "100,000"),
        ] {
            assert_eq!(format_count(n), want);
        }
    }

    #[test]
    fn durations_match_go() {
        for (ns, want) in [
            (0, "0s"),
            (950, "950ns"),
            (1_500, "1.5µs"),
            (20_000_000, "20ms"),
            (1_234_567, "1.234567ms"),
            (1_500_000_000, "1.5s"),
            (60_000_000_000, "1m0s"),
            (62_500_000_000, "1m2.5s"),
            (3_600_000_000_000, "1h0m0s"),
            (3_723_010_000_000, "1h2m3.01s"),
        ] {
            assert_eq!(go_duration(ns), want, "{ns}");
        }
        assert_eq!(round_ns(1_234_000_000, 10_000_000), 1_230_000_000);
        assert_eq!(round_ns(1_235_000_000, 10_000_000), 1_240_000_000);
    }

    #[test]
    fn rfc3339() {
        assert_eq!(
            rfc3339_utc(1_704_164_645_000_000_000),
            "2024-01-02T03:04:05Z"
        );
        assert_eq!(
            rfc3339_utc(1_704_164_645_120_000_000),
            "2024-01-02T03:04:05.12Z"
        );
        assert_eq!(rfc3339_utc(1), "1970-01-01T00:00:00.000000001Z");
        assert_eq!(rfc3339_utc(-1_000_000_000), "1969-12-31T23:59:59Z");
        assert_eq!(rfc3339_utc(951_782_400_000_000_000), "2000-02-29T00:00:00Z");
        assert_eq!(utc_date(1_704_164_645), "2024-01-02");
    }

    /// The `format!` version that [`rfc3339_utc`] replaced.
    fn rfc3339_reference(ns: i64) -> String {
        let secs = ns.div_euclid(1_000_000_000);
        let nanos = ns.rem_euclid(1_000_000_000);
        let (y, mo, d) = civil_from_days(secs.div_euclid(86_400));
        let sod = secs.rem_euclid(86_400);
        let mut s = format!(
            "{y:04}-{mo:02}-{d:02}T{:02}:{:02}:{:02}",
            sod / 3600,
            sod / 60 % 60,
            sod % 60
        );

        if nanos != 0 {
            let f = format!("{nanos:09}");
            s.push('.');
            s.push_str(f.trim_end_matches('0'));
        }

        s.push('Z');
        s
    }

    #[test]
    fn rfc3339_matches_reference_at_edges() {
        const S: i64 = 1_000_000_000;

        for (ns, want) in [
            (i64::MIN, "1677-09-21T00:12:43.145224192Z"),
            (i64::MAX, "2262-04-11T23:47:16.854775807Z"),
            (0, "1970-01-01T00:00:00Z"),
            (-1, "1969-12-31T23:59:59.999999999Z"),
            (100_000_000, "1970-01-01T00:00:00.1Z"),
            (10, "1970-01-01T00:00:00.00000001Z"),
            (-2_203_891_200 * S, "1900-03-01T00:00:00Z"),
            (-2_203_891_200 * S - 1, "1900-02-28T23:59:59.999999999Z"),
            (1_709_164_800 * S, "2024-02-29T00:00:00Z"),
            (1_735_689_600 * S - 1, "2024-12-31T23:59:59.999999999Z"),
            (1_735_689_600 * S, "2025-01-01T00:00:00Z"),
        ] {
            assert_eq!(rfc3339_utc(ns), want, "{ns}");
            assert_eq!(rfc3339_reference(ns), want, "{ns}");
        }

        // Every fraction length, on both sides of the epoch.
        let powers = (0..=18).map(|exp| 10_i64.pow(exp));
        for ns in powers.flat_map(|p| [p, p - 1, 1 - p, -p]) {
            assert_eq!(rfc3339_utc(ns), rfc3339_reference(ns), "{ns}");
        }
    }

    #[test]
    fn rfc3339_matches_reference_over_the_range() {
        // A fixed walk over all of `i64`: the odd stride never repeats a value.
        let mut ns = i64::MIN;

        for _ in 0..100_000 {
            ns = ns.wrapping_add(0x1E37_79B9_7F4A_7C15);
            assert_eq!(rfc3339_utc(ns), rfc3339_reference(ns), "{ns}");

            // The walk rarely meets a short fraction, so shorten this one.
            let millis = ns - ns % 1_000_000;
            assert_eq!(rfc3339_utc(millis), rfc3339_reference(millis), "{millis}");
        }
    }

    #[test]
    fn quoting_matches_go() {
        assert_eq!(
            safe("plain ünï cödé 日本語".as_bytes()),
            "plain ünï cödé 日本語"
        );
        assert_eq!(safe(b"line\nbreak\x1b[31m"), r#""line\nbreak\x1b[31m""#);
        assert_eq!(safe(b"bad\xff\xfename"), r#""bad\xff\xfename""#);
        assert_eq!(safe("rtl\u{202e}txt".as_bytes()), "\"rtl\\u202etxt\"");
        assert_eq!(safe("nb\u{a0}sp".as_bytes()), "\"nb\u{a0}sp\""); // graphic: kept inside quotes
        assert_eq!(safe(b"q\"uote"), "q\"uote");
        assert_eq!(safe("tab\there\u{7f}".as_bytes()), r#""tab\there\x7f""#);
        assert_eq!(quote("x\u{10ffff}".as_bytes()), r#""x\U0010ffff""#);
    }
}
