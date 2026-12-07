//! Local calendar date of a Unix timestamp (for the `files` text report, which
//! shows modification dates in the user's time zone like `ls` does).

/// `YYYY-MM-DD` in the local time zone, or `None` if the conversion fails.
pub fn local_date(unix_secs: i64) -> Option<String> {
    let t: libc::time_t = unix_secs;
    // SAFETY: `libc::tm` is a plain C struct of integers and a pointer
    // (`tm_zone`); the all-zero bit pattern is a valid value for every field
    // (a null `tm_zone`), and `localtime_r` overwrites it before we read it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers refer to live, properly aligned locals for the
    // duration of the call; `localtime_r` is the re-entrant variant and writes
    // only into `tm`. It returns null on failure, which we check.
    let r = unsafe { libc::localtime_r(&t, &mut tm) };
    if r.is_null() {
        return None;
    }
    Some(format!(
        "{:04}-{:02}-{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn formats_a_date() {
        // Mid-day UTC: the same calendar day in every time zone within ±11h.
        let d = super::local_date(1_704_196_800).unwrap(); // 2024-01-02T12:00:00Z
        assert!(
            d == "2024-01-02" || d == "2024-01-01" || d == "2024-01-03",
            "{d}"
        );
        assert_eq!(d.len(), 10);
    }
}
