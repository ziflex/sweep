//! Linux metadata calls for the shared configuration walk
//! (`targets::walk`, docs/targets.md *Configuration read contract*).
//!
//! * Prefixes: `openat2(O_PATH | O_CLOEXEC, RESOLVE_NO_SYMLINKS)` (the
//!   provider's `open_path`), so no component of a bound directory is a
//!   link. Without `O_DIRECTORY` or an open intent the open never mounts an
//!   untriggered automount point, and it needs only search permission on
//!   the ancestors. The descriptor serves only as the base of the calls
//!   below. Before anything is looked up in it, a prefix on autofs
//!   (`fstatfs`) or carrying `STATX_ATTR_AUTOMOUNT` is refused as
//!   `Incomplete`: a lookup inside it could mount a filesystem (the
//!   provider's rule for directories, architecture.md).
//! * Entries: `statx(AT_SYMLINK_NOFOLLOW | AT_NO_AUTOMOUNT)` relative to the
//!   verified parent; open descriptors with `AT_EMPTY_PATH`.
//! * Links: `readlinkat` relative to the verified parent.
//! * The leaf: `openat2(O_RDONLY | O_NONBLOCK | O_NOCTTY | O_NOFOLLOW |
//!   O_CLOEXEC, RESOLVE_NO_SYMLINKS)` relative to the verified parent, then
//!   the bounded reader, which requires the descriptor to keep the stamp.
//!
//! Every stamp needs the birth time. A filesystem that does not report
//! `STATX_BTIME` makes the observation `Incomplete`: discovery falls back
//! with error evidence and never binds with a weaker identity. A reported
//! birth time of exactly the epoch is a birth time: the returned mask tells
//! it apart from a missing one (`statx::Record::epoch_birth`), as on images
//! built with zeroed inode times.

use super::statx;
use crate::platform::{Kind, Meta};
use crate::targets::{
    CONFIG_LIMIT, ConfigError as Error, ConfigRead,
    file::{Stage, read_checked},
    walk::{self, Namespace},
};
use rustix::fd::{AsFd, OwnedFd};
use rustix::fs::{AtFlags, CWD, Mode, OFlags, ResolveFlags};
use rustix::io::Errno;
use std::ffi::OsStr;
use std::path::Path;

/// `PATH_MAX` on Linux, including the terminating NUL.
const PATH_LIMIT: usize = 4096;

/// The `statx` record of `name` relative to `dir` (an empty `name`
/// examines `dir` itself), never following a final link or triggering an
/// automount; `None` when it does not exist.
fn record(dir: impl AsFd, name: &OsStr) -> Result<Option<statx::Record>, Error> {
    let result = if name.is_empty() {
        rustix::fs::statx(
            dir,
            c"",
            AtFlags::EMPTY_PATH | AtFlags::NO_AUTOMOUNT,
            statx::REQUEST,
        )
    } else {
        rustix::fs::statx(
            dir,
            name,
            AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT,
            statx::REQUEST,
        )
    };
    match result {
        Ok(x) => Ok(Some(statx::Record::from(&x))),
        Err(Errno::NOENT) => Ok(None),
        Err(e) => Err(walk::error(e)),
    }
}

/// A record's metadata under the `statx` metadata contract. The walk's
/// stamp accepts a zero birth time only with this record's own evidence
/// that the kernel reported it.
fn meta(r: &statx::Record) -> Result<Meta, Error> {
    statx::meta_of(r)
        .map(|(meta, _)| meta)
        .map_err(|_| Error::Incomplete)
}

/// The metadata of `name` relative to `dir`, as [`record`].
fn examine(dir: impl AsFd, name: &OsStr) -> Result<Option<Meta>, Error> {
    record(dir, name)?.as_ref().map(meta).transpose()
}

/// Decides whether an opened prefix may be bound through, from its record
/// and whether it lies on autofs. An automount comes first: looking a name
/// up inside an automount or referral point, or anywhere on autofs, could
/// mount a filesystem, so the observation is incomplete rather than a
/// binding or an absence. A non-directory is a failed binding, as
/// `ENOTDIR` from an `O_DIRECTORY` open was.
fn admit_prefix(rec: &statx::Record, autofs: bool) -> Result<Meta, Error> {
    if autofs || rec.automount_trigger() {
        return Err(Error::Incomplete);
    }
    let meta = meta(rec)?;
    if meta.kind != Kind::Dir {
        return Err(Error::Binding);
    }
    Ok(meta)
}

/// Linux's metadata calls for the configuration walk.
pub(crate) struct Native<const SCANNED: bool>;

impl<const SCANNED: bool> Namespace for Native<SCANNED> {
    type Dir = OwnedFd;
    const PATH_LIMIT: usize = PATH_LIMIT;

    fn open_dir(&self, path: &Path) -> Result<OwnedFd, Errno> {
        super::open_path(CWD, path)
    }

    fn stat_dir(&self, dir: &OwnedFd) -> Result<Meta, Error> {
        let fs = rustix::fs::fstatfs(dir).map_err(walk::error)?;
        let rec = record(dir, OsStr::new(""))?.ok_or(Error::Binding)?;
        admit_prefix(&rec, super::is_autofs(&fs))
    }

    fn stat_at(&self, dir: &OwnedFd, name: &OsStr) -> Result<Option<Meta>, Error> {
        if name.is_empty() {
            return Err(Error::Binding);
        }
        examine(dir, name)
    }

    fn check_mount(&self, dir: &OwnedFd, name: &OsStr, expected: Option<u64>) -> Result<(), Error> {
        let rec = record(dir, name)?.ok_or(Error::Changed)?;
        let (_, mount) = statx::meta_of(&rec).map_err(|_| Error::Incomplete)?;

        if rec.automount_trigger() || Some(mount) != expected {
            return Err(Error::Changed);
        }

        Ok(())
    }

    fn read_link(&self, dir: &OwnedFd, name: &OsStr) -> Result<Vec<u8>, Errno> {
        let mut bytes = vec![0u8; PATH_LIMIT];
        let n = rustix::fs::readlinkat_raw(dir, name, &mut bytes[..])?;
        bytes.truncate(n);
        Ok(bytes)
    }

    fn read_file(
        &self,
        parent: OwnedFd,
        name: &OsStr,
        expected: &Meta,
        hook: &mut dyn FnMut(Stage),
        stop: &dyn Fn() -> bool,
    ) -> Result<String, Error> {
        // Recheck immediately before opening; the open itself refuses a link,
        // and the descriptor is verified again before and after the read.
        let current = self.stat_at(&parent, name)?.ok_or(Error::Changed)?;
        if current.kind != Kind::File || walk::stamp(current)? != *expected {
            return Err(Error::Changed);
        }
        walk::check(stop)?;
        let fd = rustix::fs::openat2(
            &parent,
            name,
            OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )
        .map_err(walk::error)?;

        // A scanned leaf must still be on the verified parent's mount.
        // Check the opened descriptor before reading even a single byte.
        if SCANNED {
            let rec = record(&parent, OsStr::new(""))?.ok_or(Error::Changed)?;
            let (_, mount) = statx::meta_of(&rec).map_err(|_| Error::Incomplete)?;
            self.check_mount(&fd, OsStr::new(""), Some(mount))?;
        }

        drop(parent);
        let st = rustix::fs::fstat(&fd).map_err(walk::error)?;
        read_checked(fd, &st, CONFIG_LIMIT, hook, stop, &|file, _| {
            matches!(examine(file, OsStr::new("")), Ok(Some(m))
                if m.kind == Kind::File && walk::stamp(m) == Ok(*expected))
        })
    }
}

/// The bound observation of one configuration file for live qualification
/// (`live`): an explicitly relative path cannot be bound independently
/// and is never taken against the working directory.
pub(crate) fn observe(path: &Path, stop: &dyn Fn() -> bool) -> Result<ConfigRead, Error> {
    walk::observe(&Native::<false>, path, stop, &mut |_| {})
}

/// Reads one configuration file for target discovery: the bounded,
/// identity-verified read of the configuration read contract. Relative
/// paths (explicit environment settings) are taken against the working
/// directory.
pub fn discover(path: &Path, stop: &dyn Fn() -> bool) -> Result<ConfigRead, Error> {
    walk::discover(&Native::<false>, path, stop, &|| {
        std::env::current_dir().ok()
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::disallowed_methods)] // Disposable native fixtures only.
    use super::*;
    use std::{
        cell::Cell,
        fs,
        os::unix::fs::{PermissionsExt, symlink},
        os::unix::net::UnixListener,
    };

    fn observe_with(
        path: &Path,
        stop: &dyn Fn() -> bool,
        hook: &mut dyn FnMut(Stage),
    ) -> Result<ConfigRead, Error> {
        walk::observe(&Native::<false>, path, stop, hook)
    }

    fn observe(path: &Path) -> Result<ConfigRead, Error> {
        observe_with(path, &|| false, &mut |_| {})
    }

    /// A temporary directory whose filesystem reports birth times (ext4,
    /// the supported configuration), or `None` with a message.
    fn fixture() -> Option<tempfile::TempDir> {
        let d = tempfile::tempdir().unwrap();
        let probe = d.path().join("probe");
        fs::write(&probe, b"x").unwrap();
        match observe(&probe) {
            Err(Error::Incomplete) => {
                eprintln!("skipped: the temporary directory reports no birth time");
                None
            }
            r => {
                assert_eq!(r.unwrap().text.as_deref(), Some("x"));
                fs::remove_file(&probe).unwrap();
                Some(d)
            }
        }
    }

    #[test]
    fn binding_and_content_races() {
        let Some(d) = fixture() else { return };
        for case in [
            "replace", "shrink", "grow", "rewrite", "rebind", "redirect", "fifo", "late", "cancel",
        ] {
            let dir = d.path().join(case);
            fs::create_dir_all(dir.join("real")).unwrap();
            let real = dir.join("real/file");
            let link = dir.join("config");
            symlink("real/file", &link).unwrap();
            if case != "late" {
                fs::write(&real, b"cache=/a").unwrap();
            }
            let mut opened = false;
            let stop = Cell::new(false);
            let path = if case == "late" { &real } else { &link };
            let result = observe_with(path, &|| stop.get(), &mut |s| {
                opened |= s == Stage::Verified;
                match (case, s) {
                    ("replace", Stage::Examined) => {
                        fs::rename(&real, dir.join("old")).unwrap();
                        fs::write(&real, b"cache=/a").unwrap();
                    }
                    ("fifo", Stage::Examined) => {
                        fs::remove_file(&real).unwrap();
                        rustix::fs::mknodat(
                            CWD,
                            &real,
                            rustix::fs::FileType::Fifo,
                            Mode::from_raw_mode(0o644),
                            0,
                        )
                        .unwrap();
                    }
                    ("grow", Stage::Verified) => fs::write(&real, b"cache=/another").unwrap(),
                    ("shrink", Stage::Verified) => fs::write(&real, b"").unwrap(),
                    ("rewrite", Stage::Read) => {
                        fs::write(&real, b"cache=/b").unwrap();
                        // Make the timestamp change deterministic even on coarse clocks.
                        fs::File::options()
                            .write(true)
                            .open(&real)
                            .unwrap()
                            .set_modified(
                                std::time::UNIX_EPOCH + std::time::Duration::from_secs(10),
                            )
                            .unwrap();
                    }
                    ("rebind", Stage::Read) => {
                        fs::rename(dir.join("real"), dir.join("old")).unwrap();
                        fs::create_dir(dir.join("real")).unwrap();
                        fs::write(&real, b"cache=/a").unwrap();
                    }
                    ("redirect", Stage::Read) => {
                        fs::remove_file(&link).unwrap();
                        symlink(&real, &link).unwrap();
                    }
                    ("late", Stage::Examined) => fs::write(&real, b"cache=/a").unwrap(),
                    ("cancel", Stage::Verified) => stop.set(true),
                    _ => (),
                }
            });
            assert_eq!(
                result.unwrap_err(),
                if case == "cancel" {
                    Error::Cancelled
                } else {
                    Error::Changed
                },
                "{case}"
            );
            if matches!(case, "fifo" | "replace" | "late") {
                assert!(!opened, "{case}");
            }
        }
    }

    #[test]
    fn links_absence_and_rejections() {
        let Some(d) = fixture() else { return };
        let p = d.path();
        fs::create_dir_all(p.join("real/etc/homebrew")).unwrap();
        symlink("real/etc", p.join("etc")).unwrap();
        let brew = p.join("etc/homebrew/brew.env");
        assert!(observe(&brew).unwrap().text.is_none());
        assert!(observe(&p.join("missing/brew.env")).unwrap().text.is_none());
        fs::write(&brew, "HOMEBREW_CACHE=/fixture").unwrap();
        let r = observe(&brew).unwrap();
        assert_eq!(r.text.as_deref(), Some("HOMEBREW_CACHE=/fixture"));
        assert_eq!(r.links.len(), 1);
        assert_eq!(r.links[0].0, p.join("etc"));
        symlink("../etc/homebrew/brew.env", p.join("real/user")).unwrap();
        assert!(observe(&p.join("real/user")).unwrap().text.is_some());
        symlink("missing", p.join("dangling")).unwrap();
        for suffix in ["dangling", "dangling/file"] {
            assert_eq!(observe(&p.join(suffix)).unwrap_err(), Error::Dangling);
        }
        symlink("loop", p.join("loop")).unwrap();
        assert_eq!(observe(&p.join("loop")).unwrap_err(), Error::Binding);
        assert_eq!(observe(&p.join("real")).unwrap_err(), Error::NotRegular);
        let _socket = UnixListener::bind(p.join("socket")).unwrap();
        symlink("socket", p.join("linked-socket")).unwrap();
        assert_eq!(
            observe(&p.join("linked-socket")).unwrap_err(),
            Error::NotRegular
        );
        rustix::fs::mknodat(
            CWD,
            p.join("fifo"),
            rustix::fs::FileType::Fifo,
            Mode::from_raw_mode(0o644),
            0,
        )
        .unwrap();
        assert_eq!(observe(&p.join("fifo")).unwrap_err(), Error::NotRegular);
        symlink("/dev/null", p.join("device")).unwrap();
        assert!(observe(&p.join("device")).is_err());
        fs::write(&brew, [255u8]).unwrap();
        assert_eq!(observe(&brew).unwrap_err(), Error::InvalidUtf8);
        fs::write(&brew, vec![0; CONFIG_LIMIT as usize + 1]).unwrap();
        assert_eq!(observe(&brew).unwrap_err(), Error::TooLarge);
        if !rustix::process::geteuid().is_root() {
            let parent = p.join("real/etc/homebrew");
            let mode = fs::metadata(&parent).unwrap().permissions();
            fs::set_permissions(&parent, fs::Permissions::from_mode(0o000)).unwrap();
            let error = observe(&brew).unwrap_err();
            fs::set_permissions(&parent, mode).unwrap();
            assert_eq!(error, Error::Inaccessible);
        }
    }

    /// A prefix is bound through only when a lookup inside it cannot mount
    /// a filesystem, and only when it is a directory. An automount comes
    /// first, whatever the object is.
    #[test]
    fn automount_prefixes_are_never_bound_through() {
        use crate::platform::linux::statx::tests::record as complete;
        let dir = admit_prefix(&complete(Kind::Dir, 7), false).unwrap();
        assert_eq!((dir.kind, dir.ino), (Kind::Dir, 7));

        assert_eq!(
            admit_prefix(&complete(Kind::Dir, 7), true),
            Err(Error::Incomplete),
            "autofs"
        );
        let mut referral = complete(Kind::Dir, 7);
        referral.attributes = rustix::fs::StatxAttributes::AUTOMOUNT.bits();
        assert_eq!(admit_prefix(&referral, false), Err(Error::Incomplete));
        assert_eq!(
            admit_prefix(&complete(Kind::File, 7), true),
            Err(Error::Incomplete)
        );

        assert_eq!(
            admit_prefix(&complete(Kind::File, 7), false),
            Err(Error::Binding)
        );
        let mut partial = complete(Kind::Dir, 7);
        partial.mask &= !rustix::fs::StatxFlags::INO.bits();
        assert_eq!(admit_prefix(&partial, false), Err(Error::Incomplete));
    }

    /// The returned mask decides what a zero birth time means: reported, it
    /// is the epoch and the stamp binds; absent, the stamp stays incomplete.
    #[test]
    fn a_reported_epoch_birth_time_is_a_birth_time() {
        use crate::platform::linux::statx::{Time, tests::record as complete};
        use rustix::fs::StatxFlags;

        let mut reported = complete(Kind::Dir, 7);
        reported.btime = Time::default();
        let prefix = admit_prefix(&reported, false).unwrap();
        assert!(prefix.btime == 0 && prefix.epoch_birth);
        assert!(walk::stamp(prefix).is_ok());

        let mut file = complete(Kind::File, 8);
        file.btime = Time::default();
        let leaf = meta(&file).unwrap();
        assert!(walk::stamp(leaf).unwrap().epoch_birth);

        // No creation time at all, as on ext4 with 128-byte inodes.
        let mut missing = reported;
        missing.mask &= !StatxFlags::BTIME.bits();
        let prefix = admit_prefix(&missing, false).unwrap();
        assert!(prefix.btime == 0 && !prefix.epoch_birth);
        assert_eq!(walk::stamp(prefix), Err(Error::Incomplete));

        // A later creation time carries no epoch claim.
        let later = meta(&complete(Kind::File, 9)).unwrap();
        assert!(later.btime != 0 && !later.epoch_birth);
    }

    /// A prefix needs only search permission: its `O_PATH` open reads
    /// nothing, so a directory without read permission is bound through.
    #[test]
    fn search_only_prefixes_bind() {
        let Some(d) = fixture() else { return };
        if rustix::process::geteuid().is_root() {
            eprintln!("skipped: permissions do not restrict root");
            return;
        }
        let dir = d.path().join("search-only");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("conf"), b"cache=/a").unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o111)).unwrap();
        let r = observe(&dir.join("conf"));
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(r.unwrap().text.as_deref(), Some("cache=/a"));
    }

    /// A filesystem without birth times cannot bind: the observation is
    /// `Incomplete`, never a weaker identity.
    #[test]
    fn missing_birth_time_is_incomplete() {
        assert_eq!(
            observe(Path::new("/proc/version")).unwrap_err(),
            Error::Incomplete
        );
    }

    #[test]
    fn relative_paths_follow_the_working_directory() {
        let cwd = std::env::current_dir().unwrap();
        let r = discover(Path::new("Cargo.toml"), &|| false);
        let direct = discover(&cwd.join("Cargo.toml"), &|| false);
        match (r, direct) {
            (Ok(r), Ok(direct)) => assert_eq!(r.text, direct.text),
            (r, direct) => assert_eq!(r.unwrap_err(), direct.unwrap_err()),
        }
    }
}
