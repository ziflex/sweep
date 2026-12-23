//! Safe, bounded reads of tool configuration files.
//!
//! Configuration paths can come from the environment (`GOENV`,
//! `npm_config_userconfig`, `XDG_CONFIG_HOME`), so they may name anything:
//! a FIFO with no writer (an `open` that blocks forever), a socket, a device
//! (opening one can have side effects), a directory, or a huge file. The
//! policy:
//!
//! The compatibility entry point checks the path before and after the read.
//! Darwin and Linux discovery (and Darwin qualification) additionally verify
//! each path binding through the shared walker (`targets::walk`), including
//! supported configuration links, and pass the prechecked descriptor to the
//! same bounded reader. Descriptor checks prevent reading a substituted
//! object. They cannot undo side effects of an open racing a device substitution.
//! See docs/targets.md for the scope of that guarantee.

use rustix::fs::{FileType, Mode, OFlags};
use std::io::Read;
use std::path::Path;

/// Largest configuration file read.
pub const CONFIG_LIMIT: u64 = 1 << 20;

/// Why a configuration file was not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("not a regular file")]
    NotRegular,
    #[error("larger than the size limit")]
    TooLarge,
    #[error("configuration changed during observation")]
    Changed,
    #[error("not valid UTF-8")]
    InvalidUtf8,
    #[error("unresolved configuration binding")]
    Binding,
    #[error("dangling configuration link")]
    Dangling,
    #[error("configuration observation incomplete")]
    Incomplete,
    #[error("configuration inaccessible")]
    Inaccessible,
    #[error("unsupported location setting")]
    Unsupported,
    #[error("unresolved environment setting")]
    Environment,
    #[error("observation cancelled")]
    Cancelled,
    #[error("I/O error {0}")]
    Io(i32),
}

impl ConfigError {
    /// A stable name for reports (`discovery_gap` in `sweep targets`). The
    /// errno of an I/O failure is not part of it.
    pub fn as_str(&self) -> &'static str {
        match self {
            ConfigError::NotRegular => "not_regular",
            ConfigError::TooLarge => "too_large",
            ConfigError::Changed => "changed",
            ConfigError::InvalidUtf8 => "invalid_utf8",
            ConfigError::Binding => "binding",
            ConfigError::Dangling => "dangling",
            ConfigError::Incomplete => "incomplete",
            ConfigError::Inaccessible => "inaccessible",
            ConfigError::Unsupported => "unsupported",
            ConfigError::Environment => "environment",
            ConfigError::Cancelled => "cancelled",
            ConfigError::Io(_) => "io",
        }
    }
}

/// Points at which tests can interfere with a read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    /// After the path was examined, before it is opened.
    Examined,
    /// After the descriptor was verified, before its contents are read.
    Verified,
    Read,
}

/// Reads a configuration file under the policy in the module documentation.
pub fn read_config(path: &Path, limit: u64) -> Result<String, ConfigError> {
    read_config_with(path, limit, &mut |_| {})
}

pub(crate) fn read_config_with(
    path: &Path,
    limit: u64,
    hook: &mut dyn FnMut(Stage),
) -> Result<String, ConfigError> {
    let io = |e: rustix::io::Errno| ConfigError::Io(e.raw_os_error());
    let st = rustix::fs::stat(path).map_err(io)?;
    if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
        return Err(ConfigError::NotRegular);
    }
    if st.st_size < 0 || st.st_size as u64 > limit {
        return Err(ConfigError::TooLarge);
    }
    hook(Stage::Examined);
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let fd = rustix::fs::open(path, flags, Mode::empty()).map_err(io)?;
    let text = read_checked(fd, &st, limit, hook, &|| false, &|_, _| true)?;
    let after = rustix::fs::stat(path).map_err(io)?;
    if !same(&st, &after) {
        return Err(ConfigError::Changed);
    }
    Ok(text)
}

fn same(a: &rustix::fs::Stat, b: &rustix::fs::Stat) -> bool {
    a.st_dev == b.st_dev
        && a.st_ino == b.st_ino
        && a.st_mode == b.st_mode
        && a.st_nlink == b.st_nlink
        && a.st_size == b.st_size
        && a.st_mtime == b.st_mtime
        && a.st_mtime_nsec == b.st_mtime_nsec
        && a.st_ctime == b.st_ctime
        && a.st_ctime_nsec == b.st_ctime_nsec
}

/// Both the compatibility entry point and descriptor-relative native reads
/// enforce the same content limits. The platform can require stronger
/// identity: `strong` receives the open descriptor and its current `fstat`
/// (Linux reads the birth time with `statx` on the descriptor).
pub(crate) fn read_checked(
    fd: rustix::fd::OwnedFd,
    st: &rustix::fs::Stat,
    limit: u64,
    hook: &mut dyn FnMut(Stage),
    stop: &dyn Fn() -> bool,
    strong: &dyn Fn(&std::fs::File, &rustix::fs::Stat) -> bool,
) -> Result<String, ConfigError> {
    let verify = |file: &std::fs::File| {
        if stop() {
            return Err(ConfigError::Cancelled);
        }
        let now = rustix::fs::fstat(file).map_err(|e| ConfigError::Io(e.raw_os_error()))?;
        if FileType::from_raw_mode(now.st_mode) != FileType::RegularFile {
            return Err(ConfigError::NotRegular);
        }
        if now.st_size < 0 || now.st_size as u64 > limit {
            return Err(ConfigError::TooLarge);
        }
        if !same(st, &now) || !strong(file, &now) {
            return Err(ConfigError::Changed);
        }
        Ok(())
    };
    let mut file = std::fs::File::from(fd);
    verify(&file)?;
    hook(Stage::Verified);
    let len = usize::try_from(st.st_size).map_err(|_| ConfigError::TooLarge)?;
    // A single sentinel byte detects growth without doubling capacity.
    let mut bytes = vec![0u8; len.checked_add(1).ok_or(ConfigError::TooLarge)?];
    let mut used = 0;
    while used <= len {
        if stop() {
            return Err(ConfigError::Cancelled);
        }
        let end = (used + 65536).min(bytes.len());
        let n = file
            .read(&mut bytes[used..end])
            .map_err(|e| ConfigError::Io(e.raw_os_error().unwrap_or(0)))?;
        if n == 0 {
            break;
        }
        used += n;
    }
    hook(Stage::Read);
    verify(&file)?;
    if used as u64 > limit {
        return Err(ConfigError::TooLarge);
    }
    if used != len {
        return Err(ConfigError::Changed);
    }
    bytes.truncate(used);
    String::from_utf8(bytes).map_err(|_| ConfigError::InvalidUtf8)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::disallowed_methods)] // fixtures in temporary directories
    use super::*;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    fn dir() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().to_path_buf();
        (d, p)
    }

    fn write(p: &Path, b: &[u8]) {
        std::fs::write(p, b).unwrap();
    }

    fn mkfifo(p: &Path) {
        let ok = std::process::Command::new("mkfifo")
            .arg(p)
            .status()
            .is_ok_and(|s| s.success());
        assert!(ok, "mkfifo");
    }

    /// Runs `f` with a deadline: a blocking open must not hang the suite.
    fn within<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(Duration::from_secs(5))
            .expect("read blocked")
    }

    #[test]
    fn small_empty_and_exact_limit() {
        let (_d, p) = dir();
        write(&p.join("ok"), b"GOPATH=/x\n");
        assert_eq!(read_config(&p.join("ok"), 64).unwrap(), "GOPATH=/x\n");
        write(&p.join("empty"), b"");
        assert_eq!(read_config(&p.join("empty"), 64).unwrap(), "");
        write(&p.join("exact"), &[b'a'; 64]);
        assert_eq!(read_config(&p.join("exact"), 64).unwrap().len(), 64);
    }

    /// Regression (review 1R.a): oversized files were truncated and parsed.
    #[test]
    fn over_the_limit_is_rejected_not_truncated() {
        let (_d, p) = dir();
        write(&p.join("big"), &[b'a'; 65]);
        assert_eq!(read_config(&p.join("big"), 64), Err(ConfigError::TooLarge));
        assert_eq!(
            super::super::system_read_file(&p.join("big")).map(|s| s.len()),
            Some(65)
        );
        write(&p.join("huge"), &vec![b'a'; CONFIG_LIMIT as usize + 1]);
        assert_eq!(super::super::system_read_file(&p.join("huge")), None);
    }

    #[test]
    fn growing_while_read_is_rejected() {
        let (_d, p) = dir();
        let f = p.join("grow");
        write(&f, &[b'a'; 60]);
        let r = read_config_with(&f, 64, &mut |st| {
            if st == Stage::Verified {
                use std::io::Write;
                let mut h = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
                h.write_all(&[b'b'; 10]).unwrap();
            }
        });
        assert_eq!(r, Err(ConfigError::TooLarge));
    }

    /// Regression (review 1R.a): a FIFO with no writer blocked forever in
    /// `open`. It is now rejected without being opened.
    #[test]
    fn fifo_without_writer_does_not_block() {
        let (_d, p) = dir();
        let fifo = p.join("fifo");
        mkfifo(&fifo);
        let t = Instant::now();
        let f2 = fifo.clone();
        assert_eq!(
            within(move || read_config(&f2, 64)),
            Err(ConfigError::NotRegular)
        );
        assert!(t.elapsed() < Duration::from_secs(1));
        // A symbolic link to a FIFO too.
        symlink(&fifo, p.join("link")).unwrap();
        let l = p.join("link");
        assert_eq!(
            within(move || read_config(&l, 64)),
            Err(ConfigError::NotRegular)
        );
    }

    #[test]
    fn sockets_devices_and_directories_are_rejected() {
        let (_d, p) = dir();
        let sock = p.join("s");
        let _l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        assert_eq!(read_config(&sock, 64), Err(ConfigError::NotRegular));
        assert_eq!(
            read_config(Path::new("/dev/null"), 64),
            Err(ConfigError::NotRegular)
        );
        assert_eq!(read_config(&p, 64), Err(ConfigError::NotRegular));
        assert!(matches!(
            read_config(&p.join("missing"), 64),
            Err(ConfigError::Io(_))
        ));
    }

    /// Symbolic links to regular files are supported (dotfile managers).
    #[test]
    fn symlink_to_regular_file_is_followed() {
        let (_d, p) = dir();
        write(&p.join("real"), b"cache=/c\n");
        symlink(p.join("real"), p.join(".npmrc")).unwrap();
        assert_eq!(read_config(&p.join(".npmrc"), 64).unwrap(), "cache=/c\n");
    }

    /// A path replaced between examination and open is detected on the
    /// descriptor: by type (FIFO) or by identity (another regular file).
    #[test]
    fn concurrent_replacement_is_detected() {
        let (_d, p) = dir();
        let f = p.join("cfg");
        write(&f, b"x=1\n");
        let r = read_config_with(&f, 64, &mut |st| {
            if st == Stage::Examined {
                // Keep the original alive so its inode cannot be reused.
                std::fs::rename(&f, f.with_extension("old")).unwrap();
                write(&f, b"x=2\n");
            }
        });
        assert_eq!(r, Err(ConfigError::Changed));

        let g = p.join("cfg2");
        write(&g, b"x=1\n");
        let g2 = g.clone();
        let r = within(move || {
            read_config_with(&g2, 64, &mut |st| {
                if st == Stage::Examined {
                    std::fs::remove_file(&g2).unwrap();
                    mkfifo(&g2);
                }
            })
        });
        assert_eq!(r, Err(ConfigError::NotRegular));
    }

    #[test]
    fn invalid_utf8_is_ignored_as_a_whole() {
        let (_d, p) = dir();
        write(&p.join("bad"), b"cache=/c\n\xff\xfe\n");
        assert_eq!(
            read_config(&p.join("bad"), 64),
            Err(ConfigError::InvalidUtf8)
        );
    }
}
