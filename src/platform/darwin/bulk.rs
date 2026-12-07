//! `getattrlistbulk(2)` backend: one system call returns names and
//! attributes of many entries, instead of one `fstatat` per entry.
//!
//! The only `unsafe` here is the FFI call itself; parsing the returned buffer
//! is safe, bounds-checked code in [`crate::platform::attrbuf`].

use super::fstatat_name;
use crate::platform::attrbuf::{self, BulkEntry, REQ_COMMON, REQ_DIR, REQ_FILE};
use crate::platform::{ErrClass, FsError, Kind, Listing, Meta, SysOp};
use rustix::fd::{AsRawFd, OwnedFd};

/// Kernel fills at most this many bytes per call. 64 KiB holds a few hundred
/// entries; larger buffers did not reduce syscall time measurably.
const BUF_SIZE: usize = 64 * 1024;

/// An open directory read with `getattrlistbulk`.
#[derive(Debug)]
pub struct BulkDir {
    fd: OwnedFd,
    buf: Vec<u8>,
    /// Entries parsed from the last call but not yet handed out.
    pending: Vec<(Vec<u8>, Meta, u32)>,
    done: bool,
}

impl BulkDir {
    pub fn new(fd: OwnedFd) -> BulkDir {
        BulkDir {
            fd,
            buf: vec![0u8; BUF_SIZE],
            pending: Vec::new(),
            done: false,
        }
    }

    /// One `getattrlistbulk` call. Returns the number of entries (0 = end).
    fn fill(&mut self) -> Result<usize, FsError> {
        let mut al = libc::attrlist {
            bitmapcount: attrbuf::ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: REQ_COMMON,
            volattr: 0,
            dirattr: REQ_DIR,
            fileattr: REQ_FILE,
            forkattr: 0,
        };
        let fd = self.fd.as_raw_fd();
        let buf_ptr = self.buf.as_mut_ptr().cast::<libc::c_void>();
        let buf_len = self.buf.len();
        let al_ptr = (&raw mut al).cast::<libc::c_void>();
        // SAFETY: `fd` is a valid open directory descriptor owned by `self`
        // for the duration of the call; `al_ptr` points to a live, initialised
        // `attrlist` on our stack; `buf_ptr`/`buf_len` describe an initialised,
        // exclusively borrowed allocation of exactly `buf_len` bytes, which is
        // the most the kernel writes. No pointer is retained after the call.
        let n = unsafe { libc::getattrlistbulk(fd, al_ptr, buf_ptr, buf_len, 0) };
        if n < 0 {
            let errno = std::io::Error::last_os_error()
                .raw_os_error()
                .unwrap_or(libc::EIO);
            return Err(FsError::os(SysOp::Getattrlistbulk, errno));
        }
        Ok(n as usize)
    }

    pub fn read_batch(&mut self, out: &mut Listing, max: usize) -> Result<bool, FsError> {
        let mut n = 0;
        while n < max {
            if let Some((name, meta, errno)) = self.pending.pop() {
                if errno != 0 {
                    let e = FsError::os(SysOp::Lstat, errno as i32);
                    out.push(
                        &name,
                        Meta {
                            kind: meta.kind,
                            ..Meta::default()
                        },
                        Some(e),
                    );
                } else {
                    out.push(&name, meta, None);
                }
                n += 1;
                continue;
            }
            if self.done {
                return Ok(false);
            }
            let count = self.fill()?;
            if count == 0 {
                self.done = true;
                return Ok(false);
            }
            let mut parsed: Vec<BulkEntry<'_>> = Vec::with_capacity(count);
            attrbuf::parse(&self.buf, count, &mut parsed).map_err(|_| FsError {
                sys: SysOp::Getattrlistbulk,
                class: ErrClass::Other,
                errno: libc::EIO,
            })?;
            let mut batch: Vec<(Vec<u8>, Meta, u32)> = Vec::with_capacity(count);
            for e in parsed {
                if e.name == b"." || e.name == b".." {
                    continue;
                }
                let mut meta = e.meta;
                let mut errno = e.errno;
                if errno == 0 && meta.kind == Kind::Dir {
                    // Directories are re-examined with `fstatat`, because
                    // getattrlistbulk describes the directory *entry*, which
                    // differs from what opening it yields in two cases:
                    // - mount points: the kernel reports the covered
                    //   directory, not the root of the mounted filesystem;
                    // - firmlinks (`/usr/local`, `/Users`, … on the sealed
                    //   system volume): the kernel reports the firmlink
                    //   object, `fstatat` its target on the data volume.
                    // Identity verification on open compares against this
                    // metadata, so it must be the `fstatat` view. Costs one
                    // call per directory, not per file.
                    match fstatat_name(&self.fd, e.name) {
                        Ok(m) => {
                            meta = Meta {
                                mount_point: meta.mount_point,
                                ..m
                            }
                        }
                        Err(err) => errno = err.errno as u32,
                    }
                }
                batch.push((e.name.to_vec(), meta, errno));
            }
            batch.reverse(); // `pending` is popped from the back
            self.pending = batch;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use crate::platform::attrbuf as a;

    #[test]
    fn constants_match_the_sdk() {
        assert_eq!(a::ATTR_BIT_MAP_COUNT, libc::ATTR_BIT_MAP_COUNT);
        assert_eq!(a::ATTR_CMN_NAME, libc::ATTR_CMN_NAME);
        assert_eq!(a::ATTR_CMN_DEVID, libc::ATTR_CMN_DEVID);
        assert_eq!(a::ATTR_CMN_OBJTYPE, libc::ATTR_CMN_OBJTYPE);
        assert_eq!(a::ATTR_CMN_CRTIME, libc::ATTR_CMN_CRTIME);
        assert_eq!(a::ATTR_CMN_MODTIME, libc::ATTR_CMN_MODTIME);
        assert_eq!(a::ATTR_CMN_CHGTIME, libc::ATTR_CMN_CHGTIME);
        assert_eq!(a::ATTR_CMN_ACCTIME, libc::ATTR_CMN_ACCTIME);
        assert_eq!(a::ATTR_CMN_ACCESSMASK, libc::ATTR_CMN_ACCESSMASK);
        assert_eq!(a::ATTR_CMN_FILEID, libc::ATTR_CMN_FILEID);
        assert_eq!(a::ATTR_CMN_RETURNED_ATTRS, libc::ATTR_CMN_RETURNED_ATTRS);
        assert_eq!(a::ATTR_DIR_LINKCOUNT, libc::ATTR_DIR_LINKCOUNT);
        assert_eq!(a::ATTR_DIR_MOUNTSTATUS, libc::ATTR_DIR_MOUNTSTATUS);
        assert_eq!(a::ATTR_DIR_ALLOCSIZE, libc::ATTR_DIR_ALLOCSIZE);
        assert_eq!(a::ATTR_DIR_DATALENGTH, libc::ATTR_DIR_DATALENGTH);
        assert_eq!(a::ATTR_FILE_LINKCOUNT, libc::ATTR_FILE_LINKCOUNT);
        assert_eq!(a::ATTR_FILE_TOTALSIZE, libc::ATTR_FILE_TOTALSIZE);
        assert_eq!(a::ATTR_FILE_ALLOCSIZE, libc::ATTR_FILE_ALLOCSIZE);
        assert_eq!(a::ATTR_FILE_DATALENGTH, libc::ATTR_FILE_DATALENGTH);
        assert_eq!(a::DIR_MNTSTATUS_MNTPOINT, libc::DIR_MNTSTATUS_MNTPOINT);
    }
}
