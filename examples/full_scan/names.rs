//! Whether one macOS path can lead to another (study SCOPE.2).
//!
//! Most Mac volumes find `/Users` as `/users` too, and every one of them
//! finds a name with an accent in either of its Unicode forms. Comparing the
//! bytes of two paths therefore proves that they are equal, never that they
//! differ. The answers here depend on the rule of each directory on the way
//! and say so when that is not enough.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

/// How a directory tells the names in it apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Names {
    /// By case as well.
    Exact,
    /// Whatever their case.
    Folded,
    Unknown,
}

/// Whether two names or paths lead to the same place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Same {
    No,
    /// Nothing rules it out.
    Perhaps,
    Yes,
}

/// Whether `target` leads to `point` or below it. `rule` is asked only about
/// directories above `target`, and only when it decides.
pub fn leads_into(target: &Path, point: &Path, rule: impl Fn(&Path) -> Names) -> Same {
    let names = |p: &Path| p.components().filter(|c| *c != Component::RootDir).count();
    let mut same = Same::Yes;

    if names(target) < names(point) {
        return Same::No;
    }

    let mut above = PathBuf::new();

    for (a, b) in target.components().zip(point.components()) {
        match compare(a.as_os_str(), b.as_os_str(), || rule(&above)) {
            Same::No => return Same::No,
            seen => same = same.min(seen),
        }

        above.push(a);
    }

    same
}

fn compare(a: &OsStr, b: &OsStr, rule: impl FnOnce() -> Names) -> Same {
    if a == b {
        return Same::Yes;
    }

    // Unicode has more than one spelling for many characters, some of them
    // in ASCII. Which ones a volume treats alike depends on its version.
    if !(a.is_ascii() && b.is_ascii()) {
        return if can_spell(a, b) && can_spell(b, a) {
            Same::Perhaps
        } else {
            Same::No
        };
    }

    if !a.eq_ignore_ascii_case(b) {
        return Same::No;
    }

    match rule() {
        Names::Exact => Same::No,
        Names::Folded => Same::Yes,
        Names::Unknown => Same::Perhaps,
    }
}

/// Whether an ASCII name `plain` could be another spelling of `name`. No rule
/// for case or accents drops or replaces an ASCII letter, so those of `name`
/// must all be in `plain`, in order. Says nothing about other names.
fn can_spell(plain: &OsStr, name: &OsStr) -> bool {
    let mut letters = plain.as_encoded_bytes().iter();

    !plain.is_ascii()
        || name
            .as_encoded_bytes()
            .iter()
            .filter(|c| c.is_ascii())
            .all(|c| letters.any(|l| l.eq_ignore_ascii_case(c)))
}
