//! Darwin metadata calls for the configuration walker and the stricter
//! scan-bound application reader. Only the resolver follows configuration
//! links. Ordinary traversal never reads file contents.
use super::meta_from_stat;
use crate::{
    platform::{Kind, Meta},
    targets::{
        CONFIG_LIMIT, ConfigError as Error, ConfigRead,
        file::{Stage, read_checked},
        walk::{self, Namespace},
    },
};
use rustix::{
    fd::OwnedFd,
    fs::{self, AtFlags, Mode, OFlags},
    io::Errno,
};
use std::{ffi::OsStr, path::Path};

/// Darwin's metadata calls for the configuration walk.
pub(crate) struct Native;

impl Namespace for Native {
    type Dir = OwnedFd;
    const PATH_LIMIT: usize = libc::MAXPATHLEN as usize;

    fn open_dir(&self, path: &Path) -> Result<OwnedFd, Errno> {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW_ANY | OFlags::CLOEXEC;
        fs::open(path, flags, Mode::empty())
    }

    fn stat_dir(&self, dir: &OwnedFd) -> Result<Meta, Error> {
        fs::fstat(dir)
            .map(|st| meta_from_stat(&st))
            .map_err(walk::error)
    }

    fn stat_at(&self, dir: &OwnedFd, name: &OsStr) -> Result<Option<Meta>, Error> {
        match fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => Ok(Some(meta_from_stat(&st))),
            Err(Errno::NOENT) => Ok(None),
            Err(e) => Err(walk::error(e)),
        }
    }

    fn read_link(&self, dir: &OwnedFd, name: &OsStr) -> Result<Vec<u8>, Errno> {
        let mut bytes = vec![0u8; Self::PATH_LIMIT];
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
        // Recheck immediately before openat. Darwin has no atomic regular-only
        // open. NOFOLLOW prevents redirection to a device through a swapped link.
        let current = fs::statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW).map_err(walk::error)?;
        let meta = meta_from_stat(&current);
        if meta.kind != Kind::File || walk::stamp(meta)? != *expected {
            return Err(Error::Changed);
        }
        walk::check(stop)?;
        let flags =
            OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = fs::openat(&parent, name, flags, Mode::empty()).map_err(walk::error)?;
        drop(parent);
        read_checked(fd, &current, CONFIG_LIMIT, hook, stop, &|_, st| {
            walk::stamp(meta_from_stat(st)) == Ok(*expected)
        })
    }
}

#[cfg(test)]
fn bind(path: &Path, stop: &dyn Fn() -> bool) -> Result<walk::Bound<OwnedFd>, Error> {
    walk::bind(&Native, path, stop)
}

#[cfg(test)]
fn observe_with(
    path: &Path,
    stop: &dyn Fn() -> bool,
    hook: &mut dyn FnMut(Stage),
) -> Result<ConfigRead, Error> {
    walk::observe(&Native, path, stop, hook)
}

pub(crate) fn observe(path: &Path, stop: &dyn Fn() -> bool) -> Result<ConfigRead, Error> {
    walk::observe(&Native, path, stop, &mut |_| {})
}

/// Preserve discovery of explicit relative configuration paths. Such inputs
/// cannot be independently bound for qualification.
pub fn discover(path: &Path, stop: &dyn Fn() -> bool) -> Result<ConfigRead, Error> {
    walk::discover(&Native, path, stop, &|| std::env::current_dir().ok())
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

    #[test]
    fn binding_and_content_races() {
        let d = tempfile::tempdir_in("/private/tmp").unwrap();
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
                        assert!(
                            std::process::Command::new("/usr/bin/mkfifo")
                                .arg(&real)
                                .status()
                                .unwrap()
                                .success()
                        );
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
                assert!(!opened);
            }
        }
    }

    #[test]
    fn links_absence_and_rejections() {
        let d = tempfile::tempdir_in("/private/tmp").unwrap();
        let p = d.path();
        fs::create_dir_all(p.join("private/etc/homebrew")).unwrap();
        symlink("private/etc", p.join("etc")).unwrap();
        let brew = p.join("etc/homebrew/brew.env");
        let read = |path: &Path| observe(path, &|| false);
        assert!(read(&brew).unwrap().text.is_none());
        fs::write(&brew, "HOMEBREW_CACHE=/fixture").unwrap();
        assert!(read(&brew).unwrap().text.is_some());
        symlink("../etc/homebrew/brew.env", p.join("private/user")).unwrap();
        assert!(read(&p.join("private/user")).unwrap().text.is_some());
        symlink("missing", p.join("dangling")).unwrap();
        for suffix in ["dangling", "dangling/file"] {
            assert_eq!(read(&p.join(suffix)).unwrap_err(), Error::Dangling);
        }
        symlink("loop", p.join("loop")).unwrap();
        assert_eq!(read(&p.join("loop")).unwrap_err(), Error::Binding);
        assert_eq!(read(&p.join("private")).unwrap_err(), Error::NotRegular);
        let _socket = UnixListener::bind(p.join("socket")).unwrap();
        symlink("socket", p.join("linked-socket")).unwrap();
        assert_eq!(
            read(&p.join("linked-socket")).unwrap_err(),
            Error::NotRegular
        );
        symlink("/dev/null", p.join("device")).unwrap();
        assert!(read(&p.join("device")).is_err());
        fs::write(&brew, [255u8]).unwrap();
        assert_eq!(read(&brew).unwrap_err(), Error::InvalidUtf8);
        fs::write(&brew, vec![0; CONFIG_LIMIT as usize + 1]).unwrap();
        assert_eq!(read(&brew).unwrap_err(), Error::TooLarge);
        if !rustix::process::geteuid().is_root() {
            let parent = p.join("private/etc/homebrew");
            let mode = fs::metadata(&parent).unwrap().permissions();
            fs::set_permissions(&parent, fs::Permissions::from_mode(0o000)).unwrap();
            let error = read(&brew).unwrap_err();
            fs::set_permissions(&parent, mode).unwrap();
            assert_eq!(error, Error::Inaccessible);
        }
        // Resolve the real Darwin alias using metadata only. Never open host brew.env.
        let (alias, _) = bind(Path::new("/etc/sweep-r1-absent-fixture"), &|| false).unwrap();
        assert_eq!(alias.links.first().unwrap().0, Path::new("/etc"));
    }

    #[test]
    fn system_brew_through_alias_with_user_override() {
        use crate::targets::{Source, resolve_observed};
        let d = tempfile::tempdir_in("/private/tmp").unwrap();
        let home = d.path();
        let xdg = home.join("xdg");
        fs::create_dir_all(xdg.join("homebrew")).unwrap();
        fs::create_dir_all(home.join("private/etc/homebrew")).unwrap();
        symlink("private/etc", home.join("etc")).unwrap();
        let system = home.join("etc/homebrew/brew.env");
        fs::write(&system, "HOMEBREW_CACHE=/system").unwrap();
        let user = xdg.join("homebrew/brew.env");
        for (expected, calls) in [("/system", 1), ("/user", 0)] {
            if expected == "/user" {
                fs::write(&user, "HOMEBREW_CACHE=/user").unwrap();
            }
            let system_reads = std::sync::atomic::AtomicUsize::new(0);
            let r = resolve_observed(
                crate::platform::Platform::Darwin,
                home.into(),
                &|k| (k == "XDG_CONFIG_HOME").then(|| xdg.clone().into_os_string()),
                &|p, stop| {
                    if p == Path::new("/etc/homebrew/brew.env") {
                        system_reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        return observe(&system, stop);
                    }
                    assert!(p.starts_with(home));
                    observe(p, stop)
                },
                None,
                &|| false,
            );
            let cache = r
                .targets()
                .iter()
                .find(|t| t.id == "pkg.homebrew.cache")
                .unwrap();
            assert_eq!(cache.source, Source::Config);
            assert_eq!(cache.path, Path::new(expected));
            assert_eq!(system_reads.into_inner(), calls);
            assert!(r.evidence.traces.iter().all(|t| t.gaps().next().is_none()));
        }
    }

    #[test]
    fn bounded_fixture_observations() {
        use crate::targets;
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        let d = tempfile::tempdir_in("/private/tmp").unwrap();
        let home = d.path();
        for (mode, n) in [
            ("absent", 0),
            ("small", 64),
            ("limit", CONFIG_LIMIT as usize),
            ("shadow", 64),
        ] {
            if n > 0 {
                fs::write(home.join(".npmrc"), vec![b'#'; n]).unwrap();
            }
            let calls = AtomicUsize::new(0);
            let bytes = AtomicUsize::new(0);
            let peak = AtomicUsize::new(0);
            let read = |p: &Path, stop: &dyn Fn() -> bool| {
                assert!(p.starts_with(home));
                calls.fetch_add(1, Relaxed);
                let v = observe(p, stop)?;
                if let Some(text) = &v.text {
                    bytes.fetch_add(text.len(), Relaxed);
                    peak.fetch_max(text.capacity(), Relaxed);
                }
                Ok(v)
            };
            let env = |k: &str| {
                (k == "HOMEBREW_CACHE"
                    || (mode == "shadow" && matches!(k, "PNPM_HOME" | "NPM_CONFIG_CACHE")))
                .then(|| "/fixture".into())
            };
            let _ = targets::resolve_observed(
                crate::platform::Platform::Darwin,
                home.into(),
                &env,
                &read,
                None,
                &|| false,
            );
            let total = if mode == "shadow" { 0 } else { n };
            assert_eq!(calls.load(Relaxed), if mode == "shadow" { 1 } else { 2 });
            assert_eq!(bytes.load(Relaxed), total);
            assert_eq!(peak.load(Relaxed), if total == 0 { 0 } else { total + 1 });
            println!(
                "{mode} calls={} bytes={} peak_content_capacity={}",
                calls.load(Relaxed),
                total,
                peak.load(Relaxed)
            );
        }
    }
}
