//! The configuration path walker shared by the Darwin and Linux readers
//! (docs/targets.md, *Configuration read contract*).
//!
//! The walk binds every component of an absolute path through verified
//! directory descriptors, follows supported symbolic links by reading their
//! destinations (never by letting the kernel follow them), and opens the
//! final regular file relative to its verified parent. Each platform supplies
//! only the metadata calls through [`Namespace`]; the walk, its bounds and
//! the meaning of every outcome are decided here, once, without system calls,
//! so they are testable on any host and under Miri.
//!
//! Resolve a link's destination before its suffix so a missing destination
//! cannot masquerade as a missing configuration file.

use super::{CONFIG_LIMIT, ConfigError as Error, ConfigRead, file::Stage};
use crate::platform::{Kind, Meta};
use rustix::io::Errno;
use std::{
    collections::VecDeque,
    ffi::{OsStr, OsString},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

/// Components examined in one walk, link destinations included.
pub(crate) const MAX_STEPS: usize = 512;
/// Symbolic links followed in one walk.
pub(crate) const MAX_LINKS: usize = 32;

/// The metadata calls one platform provides to the walk.
pub(crate) trait Namespace {
    /// A reference to an opened directory: the base of metadata calls, link
    /// reads and the leaf open, never read itself (a read-only descriptor
    /// on macOS, an `O_PATH` descriptor on Linux).
    type Dir;
    /// Exclusive bound, in bytes, on a path and on a link destination
    /// (`PATH_MAX`).
    const PATH_LIMIT: usize;
    /// Opens a reference to the absolute directory `path`, refusing a
    /// symbolic link in any component. On Linux the open never mounts an
    /// untriggered automount point.
    fn open_dir(&self, path: &Path) -> Result<Self::Dir, Errno>;
    /// Metadata of an open directory, checked before anything is looked up
    /// in it. `Incomplete` when the platform cannot report a field the stamp
    /// needs, or (Linux) when the directory is an automount point or on
    /// autofs, where a lookup could mount a filesystem.
    fn stat_dir(&self, dir: &Self::Dir) -> Result<Meta, Error>;
    /// Metadata of `name` in `dir` without following a final link;
    /// `Ok(None)` when it does not exist.
    fn stat_at(&self, dir: &Self::Dir, name: &OsStr) -> Result<Option<Meta>, Error>;
    /// Application records also bind to scan-time mount IDs on platforms
    /// that provide them. An empty name refers to the descriptor itself.
    fn check_mount(
        &self,
        _dir: &Self::Dir,
        _name: &OsStr,
        _expected: Option<u64>,
    ) -> Result<(), Error> {
        Ok(())
    }

    /// The destination of the link `name` in `dir`, at most
    /// [`Namespace::PATH_LIMIT`] bytes (a destination of that length may be
    /// truncated and is refused by the walk).
    fn read_link(&self, dir: &Self::Dir, name: &OsStr) -> Result<Vec<u8>, Errno>;
    /// Reads the regular file `name` in `dir` with the bounded reader: the
    /// platform rechecks that `name` still has the stamp `expected`, opens it
    /// relative to `dir` (read-only, nonblocking, no controlling terminal,
    /// never following a link) and requires the open descriptor to keep
    /// `expected` throughout the read.
    fn read_file(
        &self,
        dir: Self::Dir,
        name: &OsStr,
        expected: &Meta,
        hook: &mut dyn FnMut(Stage),
        stop: &dyn Fn() -> bool,
    ) -> Result<String, Error>;
}

/// The error a failed metadata call stands for.
pub(crate) fn error(e: Errno) -> Error {
    match e {
        Errno::ACCESS | Errno::PERM => Error::Inaccessible,
        Errno::NOENT | Errno::NOTDIR | Errno::LOOP => Error::Binding,
        _ => Error::Io(e.raw_os_error()),
    }
}

pub(crate) fn check(stop: &dyn Fn() -> bool) -> Result<(), Error> {
    if stop() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

/// The comparable part of an entry's metadata. An entry without a birth
/// time, inode number, change or modification time cannot be bound
/// strongly: the observation is incomplete, never weaker.
///
/// A zero birth time is missing unless the platform observed the epoch
/// explicitly ([`Meta::epoch_birth`]: Linux `statx` with `STATX_BTIME` in
/// the returned mask). The flag takes part in every comparison of stamps.
pub(crate) fn stamp(mut m: Meta) -> Result<Meta, Error> {
    let birth_missing = m.btime == 0 && !m.epoch_birth;

    if birth_missing || m.ino == 0 || m.ctime == 0 || m.mtime == 0 {
        return Err(Error::Incomplete);
    }
    m.atime = 0;
    if m.kind == Kind::Dir {
        // Sibling activity (especially in a shared temporary directory) is
        // unrelated to a verified component binding. Keep identity and mode.
        m.size = 0;
        m.allocated = 0;
        m.mtime = 0;
        m.ctime = 0;
        m.nlink = 0;
    }
    Ok(m)
}

/// The verified components of one walk and the links it followed.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Binding {
    pub chain: Vec<Meta>,
    pub links: Vec<(PathBuf, OsString)>,
}

/// The final regular file, still to be opened relative to its parent.
pub(crate) struct Leaf<D> {
    pub parent: D,
    pub name: OsString,
    pub stamp: Meta,
}

fn components(path: &Path, limit: usize) -> Result<VecDeque<OsString>, Error> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.is_empty() || bytes.len() >= limit || bytes.contains(&0) {
        return Err(Error::Binding);
    }
    let mut parts: VecDeque<_> = bytes
        .split(|&b| b == b'/')
        .filter(|s| !s.is_empty())
        .map(|s| OsStr::from_bytes(s).to_owned())
        .collect();
    if bytes.ends_with(b"/") {
        parts.push_back(".".into());
    }
    Ok(parts)
}

/// A binding and its leaf; no leaf means the original path's final
/// component is absent.
pub(crate) type Bound<D> = (Binding, Option<Leaf<D>>);

/// Binds `path` component by component.
pub(crate) fn bind<N: Namespace>(
    ns: &N,
    path: &Path,
    stop: &dyn Fn() -> bool,
) -> Result<Bound<N::Dir>, Error> {
    if !path.is_absolute() {
        return Err(Error::Binding);
    }
    let mut pending = components(path, N::PATH_LIMIT)?;
    let mut prefix = PathBuf::from("/");
    let mut binding = Binding::default();
    let mut expected = None;
    // Number of components still belonging to a link destination (including
    // any nested destination). Only a missing original suffix proves absence.
    let mut destination = 0usize;
    for _ in 0..MAX_STEPS {
        check(stop)?;
        let parent = ns.open_dir(&prefix).map_err(error)?;
        check(stop)?;
        let actual = stamp(ns.stat_dir(&parent)?)?;
        if expected.is_some_and(|m| m != actual) {
            return Err(Error::Changed);
        }
        binding.chain.push(actual);
        let name = pending.pop_front().ok_or(Error::NotRegular)?;
        let in_link = destination > 0;
        destination = destination.saturating_sub(1);
        check(stop)?;
        let meta = match ns.stat_at(&parent, &name)? {
            Some(meta) => meta,
            None if in_link => return Err(Error::Dangling),
            None => return Ok((binding, None)),
        };
        let kind = meta.kind;
        if matches!(kind, Kind::Other | Kind::Unknown) || (kind == Kind::Dir && pending.is_empty())
        {
            return Err(Error::NotRegular);
        }
        let m = stamp(meta)?;
        match kind {
            Kind::Dir => {
                expected = Some(m);
                if name == ".." {
                    prefix.pop();
                } else if name != "." {
                    prefix.push(name);
                }
            }
            Kind::Symlink => {
                if binding.links.len() >= MAX_LINKS {
                    return Err(Error::Binding);
                }
                check(stop)?;
                let target = ns.read_link(&parent, &name).map_err(error)?;
                if target.len() >= N::PATH_LIMIT {
                    return Err(Error::Binding);
                }
                let target = Path::new(OsStr::from_bytes(&target));
                check(stop)?;
                let again = ns.stat_at(&parent, &name)?.ok_or(Error::Binding)?;
                if stamp(again)? != m {
                    return Err(Error::Changed);
                }
                binding.chain.push(m);
                binding
                    .links
                    .push((prefix.join(&name), target.as_os_str().to_owned()));
                let mut parts = components(target, N::PATH_LIMIT)?;
                if target.is_absolute() {
                    prefix = PathBuf::from("/");
                    expected = None;
                } else {
                    expected = Some(actual);
                }
                destination += parts.len();
                if parts.len() + pending.len() > MAX_STEPS {
                    return Err(Error::Binding);
                }
                parts.append(&mut pending);
                pending = parts;
            }
            Kind::File if pending.is_empty() => {
                if meta.size > CONFIG_LIMIT {
                    return Err(Error::TooLarge);
                }
                binding.chain.push(m);
                return Ok((
                    binding,
                    Some(Leaf {
                        parent,
                        name,
                        stamp: m,
                    }),
                ));
            }
            _ => return Err(Error::NotRegular),
        }
    }
    Err(Error::Binding)
}

/// Binds `path`, reads the file it names (if any) and binds it again: any
/// difference between the two bindings, or a file that appeared or
/// disappeared, is a change.
pub(crate) fn observe<N: Namespace>(
    ns: &N,
    path: &Path,
    stop: &dyn Fn() -> bool,
    hook: &mut dyn FnMut(Stage),
) -> Result<ConfigRead, Error> {
    let (before, leaf) = bind(ns, path, stop)?;
    hook(Stage::Examined);
    check(stop)?;
    let text = match leaf {
        Some(Leaf {
            parent,
            name,
            stamp,
        }) => Some(ns.read_file(parent, &name, &stamp, hook, stop)?),
        None => None,
    };
    let (after, leaf) = bind(ns, path, stop)?;
    check(stop)?;
    if before != after || leaf.is_some() != text.is_some() {
        return Err(Error::Changed);
    }
    Ok(ConfigRead {
        text,
        links: before.links,
    })
}

/// [`observe`], preserving discovery of explicit relative configuration
/// paths against the working directory. Such inputs cannot be independently
/// bound for qualification.
pub(crate) fn discover<N: Namespace>(
    ns: &N,
    path: &Path,
    stop: &dyn Fn() -> bool,
    cwd: &dyn Fn() -> Option<PathBuf>,
) -> Result<ConfigRead, Error> {
    if path.is_absolute() {
        observe(ns, path, stop, &mut |_| {})
    } else {
        check(stop)?;
        let cwd = cwd().ok_or(Error::Binding)?;
        observe(ns, &cwd.join(path), stop, &mut |_| {})
    }
}

#[cfg(test)]
mod tests;
