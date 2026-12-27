//! Finds the filesystem that holds the home directory without mounting
//! anything (study SCOPE.2).
//!
//! `realpath` looks up every component, and a lookup below an automount
//! point mounts it. This walk asks the mount inventory about each component
//! first and stops before one it must not enter. It follows links itself, so
//! a link cannot lead past that check. Stopping leaves home unpinned with a
//! reason, never with a guess.

use crate::scope::Reason;
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};
use sweep::platform::{ErrClass, FsError};
use sweep::report::safe;

/// Linux's own limit for one lookup.
const MAX_LINKS: usize = 40;

/// Lookups of single components.
pub trait Walk {
    /// A directory reached so far.
    type Dir;

    fn root(&self) -> Result<Self::Dir, FsError>;

    /// Examines the last component of `path`, which is an entry of `from`.
    /// Must neither follow a link nor trigger an automount.
    fn step(&self, from: &Self::Dir, path: &Path) -> Result<Step<Self::Dir>, FsError>;
}

pub enum Step<D> {
    Dir(D),
    Link(PathBuf),
    Other,
}

/// Why the home filesystem is not known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unknown {
    Unset,
    Relative,
    /// Not looked up, because of what is mounted there.
    Stopped(PathBuf, Reason),
    Failed(PathBuf, FsError),
    NotDirectory(PathBuf),
    TooManyLinks,
}

impl std::fmt::Display for Unknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let shown = |p: &Path| safe(p.as_os_str().as_encoded_bytes());

        match self {
            Unknown::Unset => f.write_str("HOME is not set"),
            Unknown::Relative => f.write_str("HOME is not an absolute path"),
            Unknown::Stopped(at, why) => {
                write!(f, "not looked up below {} ({why})", shown(at))
            }
            Unknown::Failed(at, e) => match e.class {
                ErrClass::Changed => write!(f, "the mounts changed at {}", shown(at)),
                _ => write!(f, "{}: {}", shown(at), e.reason()),
            },
            Unknown::NotDirectory(at) => write!(f, "{} is not a directory", shown(at)),
            Unknown::TooManyLinks => f.write_str("too many levels of symbolic links"),
        }
    }
}

/// The absolute home directory with its links resolved. `barrier` says why
/// nothing at or below a path may be looked up. It is asked before every
/// lookup and answers without one below that path.
pub fn resolve<W: Walk>(
    walk: &W,
    barrier: impl Fn(&Path) -> Option<Reason>,
    home: Option<&OsStr>,
) -> Result<PathBuf, Unknown> {
    let home = home
        .filter(|h| !h.is_empty())
        .map(Path::new)
        .ok_or(Unknown::Unset)?;

    if !home.is_absolute() {
        return Err(Unknown::Relative);
    }

    let failed = |at: &Path| {
        let at = at.to_path_buf();
        move |e| Unknown::Failed(at, e)
    };

    let allowed = |at: &Path| match barrier(at) {
        Some(why) => Err(Unknown::Stopped(at.to_path_buf(), why)),
        None => Ok(()),
    };

    let top = Path::new("/");
    allowed(top)?;
    let root = walk.root().map_err(failed(top))?;

    // Components still to look up, the next one last.
    let mut todo = parts(home);
    let mut done: Vec<(PathBuf, W::Dir)> = Vec::new();
    let mut links = 0;

    while let Some(part) = todo.pop() {
        if part == ".." {
            done.pop();
            continue;
        }

        let (here, dir) = done.last().map_or((top, &root), |(p, d)| (p, d));
        let at = here.join(&part);
        allowed(&at)?;

        match walk.step(dir, &at).map_err(failed(&at))? {
            Step::Dir(dir) => done.push((at, dir)),
            Step::Other => return Err(Unknown::NotDirectory(at)),
            Step::Link(target) => {
                links += 1;

                if links > MAX_LINKS {
                    return Err(Unknown::TooManyLinks);
                }

                if target.is_absolute() {
                    done.clear();
                }

                todo.extend(parts(&target));
            }
        }
    }

    Ok(done.pop().map_or(top.to_path_buf(), |(path, _)| path))
}

/// Names and `..`, last one first. A leading `/` is left to the caller.
fn parts(path: &Path) -> Vec<OsString> {
    path.components()
        .rev()
        .filter(|c| matches!(c, Component::Normal(_) | Component::ParentDir))
        .map(|c| c.as_os_str().to_owned())
        .collect()
}
