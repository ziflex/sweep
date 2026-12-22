//! Exclusion patterns with the semantics of Go's `filepath.Match` (the
//! reference implementation's matcher), on raw bytes.
//!
//! * `*` matches any sequence of non-`/` characters, `?` one non-`/` character;
//! * `[...]` is a character class (`[^...]` negates, `a-z` ranges, `\` escapes);
//! * `\c` matches `c` literally.
//!
//! A pattern containing `/` is matched against the full path, any other
//! pattern against the entry name. Malformed patterns are rejected up front.
//! Invalid UTF-8 bytes in names are matched as single opaque characters.

use crate::home::{self, HomeExclusions};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::Arc;

/// A pattern could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid exclude pattern {pattern:?}: {reason}")]
pub struct PatternError {
    pub pattern: String,
    pub reason: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Lit(u32),
    Any,
    Star,
    Class { neg: bool, ranges: Vec<(u32, u32)> },
}

/// One compiled pattern.
#[derive(Debug, Clone)]
struct Pattern {
    toks: Vec<Tok>,
    full_path: bool,
}

/// A compiled set of exclusion patterns.
#[derive(Debug, Clone, Default)]
pub struct Exclude {
    raw: Vec<String>,
    pats: Vec<Pattern>,
    pub(crate) replay: Option<Arc<HomeExclusions>>,
}

/// Decodes one character: valid UTF-8 scalar, or an invalid byte mapped to a
/// private value above the Unicode range (so it only matches itself).
fn next_char(s: &[u8]) -> (u32, usize) {
    let len = match s[0] {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        _ => 0,
    };
    if len > 0
        && s.len() >= len
        && let Ok(st) = std::str::from_utf8(&s[..len])
        && let Some(c) = st.chars().next()
    {
        return (c as u32, len);
    }
    (0x11_0000 + u32::from(s[0]), 1)
}

fn chars(s: &[u8]) -> Vec<u32> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let (c, n) = next_char(&s[i..]);
        out.push(c);
        i += n;
    }
    out
}

fn compile(p: &str) -> Result<Vec<Tok>, &'static str> {
    let cs = chars(p.as_bytes());
    let mut toks = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        match cs[i] {
            0x2a => {
                // Consecutive stars are equivalent to one.
                if toks.last() != Some(&Tok::Star) {
                    toks.push(Tok::Star);
                }
                i += 1;
            }
            0x3f => {
                toks.push(Tok::Any);
                i += 1;
            }
            0x5c => {
                let c = *cs.get(i + 1).ok_or("trailing backslash")?;
                toks.push(Tok::Lit(c));
                i += 2;
            }
            0x5b => {
                i += 1;
                let mut neg = false;
                if cs.get(i) == Some(&0x5e) {
                    neg = true;
                    i += 1;
                }
                let mut ranges = Vec::new();
                let mut first = true;
                loop {
                    let c = *cs.get(i).ok_or("unterminated character class")?;
                    if c == 0x5d && !first {
                        i += 1;
                        break;
                    }
                    first = false;
                    let lo = read_class_char(&cs, &mut i)?;
                    let mut hi = lo;
                    if cs.get(i) == Some(&0x2d) && cs.get(i + 1).is_some_and(|&c| c != 0x5d) {
                        i += 1;
                        hi = read_class_char(&cs, &mut i)?;
                        if hi < lo {
                            return Err("invalid character range");
                        }
                    }
                    ranges.push((lo, hi));
                }
                toks.push(Tok::Class { neg, ranges });
            }
            c => {
                toks.push(Tok::Lit(c));
                i += 1;
            }
        }
    }
    Ok(toks)
}

fn read_class_char(cs: &[u32], i: &mut usize) -> Result<u32, &'static str> {
    let c = *cs.get(*i).ok_or("unterminated character class")?;
    if c == 0x5c {
        let e = *cs.get(*i + 1).ok_or("trailing backslash")?;
        *i += 2;
        return Ok(e);
    }
    if c == 0x2d || c == 0x5d {
        // Go rejects an unescaped '-' or ']' at this position.
        return Err("bad character class");
    }
    *i += 1;
    Ok(c)
}

fn tok_matches(t: &Tok, c: u32) -> bool {
    match t {
        Tok::Lit(l) => *l == c,
        Tok::Any => c != u32::from(b'/'),
        Tok::Class { neg, ranges } => {
            if c == u32::from(b'/') {
                return false;
            }
            ranges.iter().any(|&(lo, hi)| lo <= c && c <= hi) != *neg
        }
        Tok::Star => false,
    }
}

/// Glob match with single-star backtracking (linear for typical patterns).
fn matches(toks: &[Tok], s: &[u32]) -> bool {
    let (mut p, mut i) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while i < s.len() {
        if p < toks.len() {
            match &toks[p] {
                Tok::Star => {
                    star = Some((p, i));
                    p += 1;
                    continue;
                }
                t if tok_matches(t, s[i]) => {
                    p += 1;
                    i += 1;
                    continue;
                }
                _ => {}
            }
        }
        // Backtrack: let the last star absorb one more (non-'/') character.
        match star {
            Some((sp, si)) if s[si] != u32::from(b'/') => {
                p = sp + 1;
                i = si + 1;
                star = Some((sp, si + 1));
            }
            _ => return false,
        }
    }
    toks[p..].iter().all(|t| *t == Tok::Star)
}

impl Exclude {
    /// Compiles patterns, rejecting malformed ones.
    pub fn new<S: AsRef<str>>(patterns: &[S]) -> Result<Exclude, PatternError> {
        Self::with_home(patterns, None)
    }

    /// Only the CLI expands tilde expressions. Ordinary library callers
    /// and the glob parser retain their original treatment of tilde.
    pub(crate) fn with_home<S: AsRef<str>>(
        patterns: &[S],
        home: Option<&Path>,
    ) -> Result<Self, PatternError> {
        let mut result = Self::default();

        for pattern in patterns {
            let p = pattern.as_ref();
            let error = |reason| PatternError {
                pattern: p.to_owned(),
                reason,
            };
            if let Some(home) = home
                && let Some(rest) = home::suffix(p.as_bytes())
            {
                let path = home::join(home, rest);
                let bytes = path.as_os_str().as_bytes();
                // The split consumes only ASCII separators. Decode the prefix
                // just like entry names, including opaque non-UTF-8 bytes.
                let prefix = &bytes[..bytes.len() - rest.len()];
                let mut toks: Vec<_> = chars(prefix).into_iter().map(Tok::Lit).collect();
                toks.extend(compile(&p[p.len() - rest.len()..]).map_err(error)?);
                result.pats.push(Pattern {
                    toks,
                    full_path: true,
                });
                result.raw.push(path.to_string_lossy().into_owned());
                result.replay.get_or_insert_with(|| {
                    Arc::new(HomeExclusions {
                        home: home.to_owned(),
                        patterns: patterns.iter().map(|s| s.as_ref().to_owned()).collect(),
                    })
                });
            } else {
                result.pats.push(Pattern {
                    toks: compile(p).map_err(error)?,
                    full_path: p.contains('/'),
                });
                result.raw.push(p.to_owned());
            }
        }

        Ok(result)
    }

    pub(crate) fn for_scan(scan: &crate::storage::ScanResult) -> Result<Self, PatternError> {
        match &scan.home_exclusions {
            Some(inputs) => Self::with_home(&inputs.patterns, Some(&inputs.home)),
            None => Self::new(&scan.info().exclude),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.pats.is_empty()
    }

    /// Patterns as given.
    pub fn patterns(&self) -> &[String] {
        &self.raw
    }

    /// Whether any pattern needs the full path (callers can avoid building
    /// paths otherwise).
    pub fn needs_path(&self) -> bool {
        self.pats.iter().any(|p| p.full_path)
    }

    /// Whether an entry with this name (and full path, if needed) is excluded.
    pub fn is_excluded(&self, name: &[u8], full_path: Option<&[u8]>) -> bool {
        if self.pats.is_empty() {
            return false;
        }
        let name_chars = chars(name);
        let mut path_chars: Option<Vec<u32>> = None;
        for p in &self.pats {
            let hit = if p.full_path {
                match full_path {
                    Some(fp) => matches(&p.toks, path_chars.get_or_insert_with(|| chars(fp))),
                    None => false,
                }
            } else {
                matches(&p.toks, &name_chars)
            };
            if hit {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(p: &str, s: &str) -> bool {
        matches(&compile(p).unwrap(), &chars(s.as_bytes()))
    }

    #[test]
    fn literal_home_and_glob_suffix_survive_replay() {
        use crate::storage::{ScanBuilder, ScanInfo};
        use std::ffi::OsStr;
        let home = Path::new(OsStr::from_bytes(b"/dev[1]?*\\\xff"));
        let patterns = ["~///cache/*.log", "plain", r"\~"];
        let original = Exclude::with_home(&patterns, Some(home)).unwrap();
        let info = ScanInfo {
            exclude: original.patterns().to_vec(),
            ..Default::default()
        };
        let mut scan = ScanBuilder::new().finish(vec![], info);
        scan.home_exclusions = original.replay.clone();
        let replay = Exclude::for_scan(&scan).unwrap();

        for matcher in [original, replay] {
            assert!(matcher.is_excluded(b"a.log", Some(b"/dev[1]?*\\\xff/cache/a.log")));
            assert!(!matcher.is_excluded(b"a.log", Some(b"/dev[1]?*\\\xfe/cache/a.log")));
            assert!(!matcher.is_excluded(b"a.log", Some(b"/other/cache/a.log")));
            assert!(matcher.is_excluded(b"plain", None));
            assert!(matcher.is_excluded(b"~", None));
        }

        let root = Exclude::with_home(&["~//cache/*"], Some(Path::new("/"))).unwrap();
        assert!(root.is_excluded(b"x", Some(b"/cache/x")));
        assert!(!root.is_excluded(b"x", Some(b"//cache/x")));
        let bare = Exclude::with_home(&["~//"], Some(home)).unwrap();
        assert!(bare.is_excluded(b"unused", Some(home.as_os_str().as_bytes())));
        let base = crate::Home::from("/home");
        assert_eq!(
            base.expand(Path::new("~///../x")).unwrap().as_os_str(),
            "/home/../x"
        );
    }

    #[test]
    fn a_scan_keeps_its_home_exclusions_for_replay() {
        use crate::scanner::{CancelToken, Engine, ScanOptions};
        let home = Path::new("/r/dev[1]");
        let fs = crate::testkit::MemFs::new();
        fs.file("/r/dev[1]/cache/a.log", 1, 1)
            .file("/r/dev1/cache/a.log", 2, 2);
        let mut options = ScanOptions::new(vec!["/r".into()]);
        options.exclude = Exclude::with_home(&["~/cache/*.log"], Some(home)).unwrap();
        let scan = Engine::new(Arc::new(fs), 2)
            .scan(&options, &CancelToken::new(), None)
            .unwrap();
        assert_eq!(scan.totals().skipped, 1);

        // The displayed pattern alone would match the sibling instead.
        let replay = Exclude::for_scan(&scan).unwrap();
        assert!(replay.is_excluded(b"a.log", Some(b"/r/dev[1]/cache/a.log")));
        assert!(!replay.is_excluded(b"a.log", Some(b"/r/dev1/cache/a.log")));
    }

    #[test]
    fn go_filepath_match_cases() {
        // Cases from Go's path/filepath match_test.go.
        assert!(m("abc", "abc"));
        assert!(m("*", "abc"));
        assert!(m("*c", "abc"));
        assert!(!m("a*", "ab/c"));
        assert!(m("a*/b", "abc/b"));
        assert!(!m("a*/b", "a/c/b"));
        assert!(m("a*b*c*d*e*/f", "axbxcxdxe/f"));
        assert!(m("a*b*c*d*e*/f", "axbxcxdxexxx/f"));
        assert!(!m("a*b*c*d*e*/f", "axbxcxdxe/xxx/f"));
        assert!(!m("a*b*c*d*e*/f", "axbxcxdxexxx/fff"));
        assert!(m("a*b?c*x", "abxbbxdbxebxczzx"));
        assert!(!m("a*b?c*x", "abxbbxdbxebxczzy"));
        assert!(m("ab[c]", "abc"));
        assert!(m("ab[b-d]", "abc"));
        assert!(!m("ab[e-g]", "abc"));
        assert!(!m("ab[^c]", "abc"));
        assert!(!m("ab[^b-d]", "abc"));
        assert!(m("ab[^e-g]", "abc"));
        assert!(m("a\\*b", "a*b"));
        assert!(!m("a\\*b", "ab"));
        assert!(m("a?b", "a☺b"));
        assert!(m("a[^a]b", "a☺b"));
        assert!(!m("a???b", "a☺b"));
        assert!(m("[a-ζ]*", "α"));
        assert!(!m("*[a-ζ]", "A"));
        assert!(!m("a?b", "a/b"));
        assert!(!m("a*b", "a/b"));
        assert!(m("[\\]a]", "]"));
        assert!(m("[\\-]", "-"));
        assert!(m("[x\\-]", "x"));
        assert!(m("[x\\-]", "-"));
        assert!(!m("[x\\-]", "z"));
        assert!(m("[\\-x]", "x"));
        assert!(m("*x", "xxx"));
    }

    #[test]
    fn bad_patterns() {
        for p in [
            "[", "[^", "[^bc", "a[", "\\", "[a-]", "[-]", "[x-]", "[]a]", "[a-b-c]", "[\\]",
        ] {
            assert!(Exclude::new(&[p]).is_err(), "{p} should be rejected");
        }
        assert!(Exclude::new(&["[a-b]", "*.log", "node_modules"]).is_ok());
    }

    #[test]
    fn name_vs_full_path() {
        let e = Exclude::new(&["node_modules", "/r/build", "*.log"]).unwrap();
        assert!(e.is_excluded(b"node_modules", Some(b"/x/y/node_modules")));
        assert!(e.is_excluded(b"build", Some(b"/r/build")));
        assert!(!e.is_excluded(b"build", Some(b"/r/sub/build")));
        assert!(e.is_excluded(b"a.log", None));
        assert!(!e.is_excluded(b"main.go", Some(b"/r/main.go")));
        assert!(e.needs_path());
    }

    #[test]
    fn invalid_utf8_names() {
        let e = Exclude::new(&["bad*"]).unwrap();
        assert!(e.is_excluded(b"bad\xff\xfe", None));
        let q = Exclude::new(&["a?b"]).unwrap();
        assert!(q.is_excluded(b"a\xffb", None));
    }
}
