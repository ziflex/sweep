//! Safe, bounded reads of tool configuration files.
//!
//! Configuration paths can come from the environment (`GOENV`,
//! `npm_config_userconfig`, `XDG_CONFIG_HOME`), so they may name anything:
//! a FIFO with no writer (an `open` that blocks forever), a socket, a device
//! (opening one can have side effects), a directory, or a huge file. The
//! policy:
//!
//! 1. `stat` (following symbolic links: dotfile managers commonly link
//!    `~/.npmrc` and friends; the *target* must be a regular file). Anything
//!    else is rejected **without being opened**.
//! 2. `open(O_RDONLY | O_NONBLOCK | O_NOCTTY | O_CLOEXEC)`: if the path was
//!    replaced by a FIFO in between, the open still returns immediately.
//! 3. `fstat` on the descriptor: it must be a regular file with the identity
//!    seen in step 1, so a concurrent replacement cannot slip another file
//!    type or file past the check.
//! 4. Files larger than the limit are rejected (never parsed partially); at
//!    most `limit + 1` bytes are read, so a file growing during the read is
//!    rejected too, and memory stays bounded.
//! 5. The contents must be UTF-8; otherwise the file is ignored as a whole.
//!
//! Contents are only parsed (never sourced or executed) and never appear in
//! reports or diagnostics: failures are silent fallbacks to the next source.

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
    #[error("replaced while being opened")]
    Changed,
    #[error("not valid UTF-8")]
    InvalidUtf8,
    #[error("I/O error {0}")]
    Io(i32),
}

/// Points at which tests can interfere with a read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    /// After the path was examined, before it is opened.
    Examined,
    /// After the descriptor was verified, before its contents are read.
    Verified,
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
    let fst = rustix::fs::fstat(&fd).map_err(io)?;
    if FileType::from_raw_mode(fst.st_mode) != FileType::RegularFile {
        return Err(ConfigError::NotRegular);
    }
    if (fst.st_dev, fst.st_ino) != (st.st_dev, st.st_ino) {
        return Err(ConfigError::Changed);
    }
    if fst.st_size < 0 || fst.st_size as u64 > limit {
        return Err(ConfigError::TooLarge);
    }
    hook(Stage::Verified);
    let mut bytes = Vec::with_capacity(fst.st_size as usize);
    std::fs::File::from(fd)
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| ConfigError::Io(e.raw_os_error().unwrap_or(0)))?;
    if bytes.len() as u64 > limit {
        return Err(ConfigError::TooLarge); // grew while being read
    }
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
