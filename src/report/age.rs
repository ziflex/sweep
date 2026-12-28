//! Relative bounds belong to the view. Resolve them once per query against
//! the immutable scan start, including when a rescan replaces the tree.

use crate::storage::Node;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct AgeFilter {
    older: Option<Span>,
    newer: Option<Span>,
}

impl AgeFilter {
    pub fn parse(older: Option<&str>, newer: Option<&str>) -> Result<Self, AgeError> {
        let older = older.map(|s| Span::parse(s, "older")).transpose()?;
        let newer = newer.map(|s| Span::parse(s, "newer")).transpose()?;

        if let (Some(a), Some(b)) = (older, newer)
            && a.nanos() >= b.nanos()
        {
            return Err(AgeError::Range);
        }

        Ok(Self { older, newer })
    }

    pub fn active(self) -> bool {
        self.older.is_some() || self.newer.is_some()
    }

    pub fn older_than(self) -> Option<String> {
        self.older.map(|v| v.to_string())
    }

    pub fn newer_than(self) -> Option<String> {
        self.newer.map(|v| v.to_string())
    }

    pub(crate) fn at(self, started: SystemTime) -> Cutoffs {
        let reference = timestamp_ns(started);
        Cutoffs {
            before: self.older.map(|span| reference - span.nanos()),
            after: self.newer.map(|span| reference - span.nanos()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AgeError {
    #[error("Use 2h, 3d or 1w for the {0} bound")]
    Invalid(&'static str),
    #[error("The {0} age is too large")]
    Overflow(&'static str),
    #[error("Older duration must be < newer duration")]
    Range,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Span {
    value: u64,
    unit: char,
}

impl Span {
    fn parse(s: &str, field: &'static str) -> Result<Self, AgeError> {
        let invalid = AgeError::Invalid(field);
        let Some(unit @ ('h' | 'd' | 'w')) = s.chars().next_back() else {
            return Err(invalid);
        };

        let digits = &s[..s.len() - 1];

        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid);
        }

        let value = digits.parse().map_err(|_| AgeError::Overflow(field))?;

        if value == 0 {
            return Err(invalid);
        }

        let span = Self { value, unit };

        // Accept exactly the whole-second range of std::time::Duration.
        if value.checked_mul(span.seconds_per_unit()).is_none() {
            return Err(AgeError::Overflow(field));
        }

        Ok(span)
    }

    fn seconds_per_unit(self) -> u64 {
        match self.unit {
            'h' => 3600,
            'd' => 86400,
            _ => 604800,
        }
    }

    fn nanos(self) -> i128 {
        i128::from(self.value) * i128::from(self.seconds_per_unit()) * 1_000_000_000
    }
}

impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.value, self.unit)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Cutoffs {
    before: Option<i128>,
    after: Option<i128>,
}

impl Cutoffs {
    /// Call only after the view's other eligibility checks.
    pub(crate) fn accepts(self, node: &Node<'_>, unknown: &mut usize) -> bool {
        match self.compare(node.has_meta(), node.mtime_ns()) {
            Outcome::Match => true,
            Outcome::Outside => false,
            Outcome::Unknown => {
                *unknown += 1;
                false
            }
        }
    }

    fn compare(self, has_meta: bool, mtime: i64) -> Outcome {
        if self.before.is_none() && self.after.is_none() {
            return Outcome::Match;
        }

        if !has_meta || mtime == 0 {
            return Outcome::Unknown;
        }

        let time = i128::from(mtime);

        if self.before.is_some_and(|cut| time >= cut) || self.after.is_some_and(|cut| time <= cut) {
            Outcome::Outside
        } else {
            Outcome::Match
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Match,
    Outside,
    Unknown,
}

/// Even the full u64 seconds range of a Duration fits in signed i128 nanos.
pub(crate) fn timestamp_ns(t: SystemTime) -> i128 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn duration_grammar_and_ranges() {
        for s in [
            "",
            "0h",
            "1",
            " 1d",
            "+1w",
            "-1d",
            "2.3h",
            "1d1h",
            "1m",
            "1D",
            "日",
            "日d",
            "18446744073709551615w",
            "18446744073709551616h",
        ] {
            assert!(AgeFilter::parse(Some(s), None).is_err(), "{s}");
            assert!(AgeFilter::parse(None, Some(s)).is_err(), "{s}");
        }

        for (a, b) in [("1w", "7d"), ("24h", "1d"), ("2d", "47h")] {
            assert_eq!(AgeFilter::parse(Some(a), Some(b)), Err(AgeError::Range));
        }

        assert!(AgeFilter::parse(Some("23h"), Some("1d")).is_ok());
    }

    #[test]
    fn strict_cutoffs_and_unknown_times() {
        use Outcome::*;
        let start = UNIX_EPOCH + Duration::from_secs(1_769_860_800);
        let t = i64::try_from(timestamp_ns(start)).unwrap();
        let day = 86_400_000_000_000;
        let older = AgeFilter::parse(Some("7d"), None).unwrap().at(start);
        let newer = AgeFilter::parse(None, Some("30d")).unwrap().at(start);
        let both = AgeFilter::parse(Some("7d"), Some("30d")).unwrap().at(start);

        for offset in [-1, 0, 1] {
            let a = t - 7 * day + offset;
            let b = t - 30 * day + offset;
            assert_eq!(older.compare(true, a) == Match, offset < 0);
            assert_eq!(newer.compare(true, b) == Match, offset > 0);
            assert_eq!(both.compare(true, a) == Match, offset < 0);
            assert_eq!(both.compare(true, b) == Match, offset > 0);
        }

        for filter in [older, newer, both] {
            assert_eq!(filter.compare(true, 0), Unknown);
            assert_eq!(filter.compare(false, t), Unknown);
        }

        assert_eq!(older.compare(true, t + 1), Outside);
        assert_eq!(newer.compare(true, t + 1), Match);
        assert_eq!(both.compare(true, t + 1), Outside);
        assert_eq!(AgeFilter::default().at(start).compare(false, 0), Match);
        let past = UNIX_EPOCH - Duration::from_nanos(1);
        assert_eq!(timestamp_ns(past), -1);
        let huge = AgeFilter::parse(Some("5000000000000000h"), None)
            .unwrap()
            .at(past);
        assert_eq!(huge.compare(true, i64::MIN), Outside);
        assert_eq!(older.compare(true, i64::MIN), Match);
    }
}
