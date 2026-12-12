//! Only the resolver can request these reads. Namespace inspection never
//! uses this path walker. Resolve a link's destination before its suffix so
//! a missing destination cannot masquerade as a missing configuration file.
use super::meta_from_stat;
use crate::{
    platform::{Kind, Meta},
    targets::{
        CONFIG_LIMIT, ConfigError as Error, ConfigRead,
        file::{Stage, read_checked},
    },
};
use rustix::{
    fd::OwnedFd,
    fs::{self, AtFlags, Mode, OFlags, Stat},
    io::Errno,
};
use std::{
    collections::VecDeque,
    ffi::{OsStr, OsString},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

fn error(e: Errno) -> Error {
    match e {
        Errno::ACCESS | Errno::PERM => Error::Inaccessible,
        Errno::NOENT | Errno::NOTDIR | Errno::LOOP => Error::Binding,
        _ => Error::Io(e.raw_os_error()),
    }
}
fn check(stop: &dyn Fn() -> bool) -> Result<(), Error> {
    if stop() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}
fn stamp(st: &Stat) -> Result<Meta, Error> {
    let mut m = meta_from_stat(st);
    if m.btime == 0 || m.ino == 0 || m.ctime == 0 || m.mtime == 0 {
        return Err(Error::Incomplete);
    }
    m.atime = 0;
    if m.kind == Kind::Dir {
        // Sibling activity (especially in /private/tmp) is unrelated to
        // a verified component binding. Keep identity and mode.
        m.size = 0;
        m.allocated = 0;
        m.mtime = 0;
        m.ctime = 0;
        m.nlink = 0;
    }
    Ok(m)
}
#[derive(Default, PartialEq)]
struct Binding {
    chain: Vec<Meta>,
    links: Vec<(PathBuf, OsString)>,
}
struct Leaf {
    parent: OwnedFd,
    name: OsString,
    stat: Stat,
}

const LIMIT: usize = libc::MAXPATHLEN as usize;
fn components(path: &Path) -> Result<VecDeque<OsString>, Error> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.is_empty() || bytes.len() >= LIMIT || bytes.contains(&0) {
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

fn bind(path: &Path, stop: &dyn Fn() -> bool) -> Result<(Binding, Option<Leaf>), Error> {
    if !path.is_absolute() {
        return Err(Error::Binding);
    }
    let mut pending = components(path)?;
    let mut prefix = PathBuf::from("/");
    let mut binding = Binding::default();
    let mut expected = None;
    // Number of components still belonging to a link destination (including
    // any nested destination). Only a missing original suffix proves absence.
    let mut destination = 0usize;
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW_ANY | OFlags::CLOEXEC;
    for _ in 0..512 {
        check(stop)?;
        let parent = fs::open(&prefix, flags, Mode::empty()).map_err(error)?;
        check(stop)?;
        let actual = stamp(&fs::fstat(&parent).map_err(error)?)?;
        if expected.is_some_and(|m| m != actual) {
            return Err(Error::Changed);
        }
        binding.chain.push(actual);
        let name = pending.pop_front().ok_or(Error::NotRegular)?;
        let in_link = destination > 0;
        destination = destination.saturating_sub(1);
        check(stop)?;
        let st = match fs::statat(&parent, &name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => st,
            Err(Errno::NOENT) if in_link => return Err(Error::Dangling),
            Err(Errno::NOENT) => return Ok((binding, None)),
            Err(e) => return Err(error(e)),
        };
        let kind = meta_from_stat(&st).kind;
        if kind == Kind::Other || (kind == Kind::Dir && pending.is_empty()) {
            return Err(Error::NotRegular);
        }
        let m = stamp(&st)?;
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
                if binding.links.len() >= 32 {
                    return Err(Error::Binding);
                }
                let mut bytes = [0u8; LIMIT];
                check(stop)?;
                let n =
                    rustix::fs::readlinkat_raw(&parent, &name, &mut bytes[..]).map_err(error)?;
                if n >= LIMIT {
                    return Err(Error::Binding);
                }
                let target = Path::new(OsStr::from_bytes(&bytes[..n]));
                check(stop)?;
                if stamp(&fs::statat(&parent, &name, AtFlags::SYMLINK_NOFOLLOW).map_err(error)?)?
                    != m
                {
                    return Err(Error::Changed);
                }
                binding.chain.push(m);
                binding
                    .links
                    .push((prefix.join(&name), target.as_os_str().to_owned()));
                let mut parts = components(target)?;
                if target.is_absolute() {
                    prefix = PathBuf::from("/");
                    expected = None;
                } else {
                    expected = Some(actual);
                }
                destination += parts.len();
                if parts.len() + pending.len() > 512 {
                    return Err(Error::Binding);
                }
                parts.append(&mut pending);
                pending = parts;
            }
            Kind::File if pending.is_empty() => {
                if st.st_size < 0 || st.st_size as u64 > CONFIG_LIMIT {
                    return Err(Error::TooLarge);
                }
                binding.chain.push(m);
                return Ok((
                    binding,
                    Some(Leaf {
                        parent,
                        name,
                        stat: st,
                    }),
                ));
            }
            _ => return Err(Error::NotRegular),
        }
    }
    Err(Error::Binding)
}

fn observe_with(
    path: &Path,
    stop: &dyn Fn() -> bool,
    hook: &mut dyn FnMut(Stage),
) -> Result<ConfigRead, Error> {
    let (before, leaf) = bind(path, stop)?;
    hook(Stage::Examined);
    check(stop)?;
    let text = if let Some(Leaf { parent, name, stat }) = leaf {
        let expected = stamp(&stat)?;
        // Recheck immediately before openat. Darwin has no atomic regular-only
        // open. NOFOLLOW prevents redirection to a device through a swapped link.
        let current = fs::statat(&parent, &name, AtFlags::SYMLINK_NOFOLLOW).map_err(error)?;
        if meta_from_stat(&current).kind != Kind::File || stamp(&current)? != expected {
            return Err(Error::Changed);
        }
        check(stop)?;
        let flags =
            OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = fs::openat(&parent, &name, flags, Mode::empty()).map_err(error)?;
        drop(parent);
        Some(read_checked(fd, &stat, CONFIG_LIMIT, hook, stop, &|st| {
            stamp(st) == Ok(expected)
        })?)
    } else {
        None
    };
    let (after, leaf) = bind(path, stop)?;
    check(stop)?;
    if before != after || leaf.is_some() != text.is_some() {
        return Err(Error::Changed);
    }
    Ok(ConfigRead {
        text,
        links: before.links,
    })
}

pub(crate) fn observe(path: &Path, stop: &dyn Fn() -> bool) -> Result<ConfigRead, Error> {
    observe_with(path, stop, &mut |_| {})
}

/// Preserve discovery of explicit relative configuration paths. Such inputs
/// cannot be independently bound for qualification.
pub fn discover(path: &Path, stop: &dyn Fn() -> bool) -> Result<ConfigRead, Error> {
    if path.is_absolute() {
        observe(path, stop)
    } else {
        check(stop)?;
        let cwd = std::env::current_dir().map_err(|_| Error::Binding)?;
        observe(&cwd.join(path), stop)
    }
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
            let _ = targets::resolve_observed(home.into(), &env, &read, None, &|| false);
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
