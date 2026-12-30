//! Read the existing account directory. Neither confstr nor dirhelper is a
//! read-only query. See docs/execution.md for the supported Darwin layout.
use super::{
    CancelToken, Error, OwnedFd, attributes, check, directory, io, meta_from_stat, mount_status,
    object, ordinary_uid, verify_path, volume,
};
use crate::platform::{Kind, user_temp};
use crate::storage::{AllocId, DarwinTemp};
use rustix::fs::{self, AtFlags, Mode, OFlags};
use std::path::{Path, PathBuf};

#[cfg(not(test))]
pub(crate) fn darwin_temp(cancel: &CancelToken) -> Option<DarwinTemp> {
    // A process-specific dirhelper suffix is outside the supported layout.
    if cancel.is_cancelled() || std::env::var_os("DIRHELPER_USER_DIR_SUFFIX").is_some() {
        return None;
    }

    let uid = ordinary_uid().ok()?;
    let account = lookup_account(uid)?;
    observe(Path::new("/"), 0, account, cancel).ok()
}

fn lookup_account(uid: u32) -> Option<user_temp::Account> {
    unsafe extern "C" {
        fn mbr_uid_to_uuid(uid: libc::uid_t, uuid: *mut u8) -> libc::c_int;
        fn getpwuuid_r(
            uuid: *mut u8,
            record: *mut libc::passwd,
            buffer: *mut libc::c_char,
            size: usize,
            result: *mut *mut libc::passwd,
        ) -> libc::c_int;
    }

    let mut uuid = [0; 16];

    // SAFETY: uuid_t decays to a pointer to 16 writable bytes in membership.h.
    if unsafe { mbr_uid_to_uuid(uid, uuid.as_mut_ptr()) } != 0 {
        return None;
    }

    let mut lookup = uuid;
    let mut record = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut buf = vec![0u8; 65536];
    let mut result = std::ptr::null_mut();
    // SAFETY: pwd.h takes a 16-byte UUID and caller-owned record, buffer
    // and result pointer. All remain live until we finish reading pw_uid.
    let rc = unsafe {
        getpwuuid_r(
            lookup.as_mut_ptr(),
            record.as_mut_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut result,
        )
    };

    if rc != 0 || result != record.as_mut_ptr() || lookup != uuid {
        return None;
    }

    // SAFETY: the successful lookup initialized the record at this address.
    let record_uid = unsafe { (*result).pw_uid };
    user_temp::account(uid, uuid, record_uid)
}

/// Read exactly the system link itself. Never traverse it or try another
/// spelling. One extra byte distinguishes truncation from an exact target.
fn var_link(root: &OwnedFd, owner: u32) -> Result<AllocId, Error> {
    let before = fs::statat(root, c"var", AtFlags::SYMLINK_NOFOLLOW).map_err(io)?;
    let meta = meta_from_stat(&before);
    let mut bytes = [0u8; b"private/var".len() + 1];
    let n = rustix::fs::readlinkat_raw(root, c"var", &mut bytes[..]).map_err(io)?;
    attributes::named(root, c"var", None).map_err(|_| Error::UnverifiedTemp)?;
    let after = fs::statat(root, c"var", AtFlags::SYMLINK_NOFOLLOW).map_err(io)?;

    if meta.kind != Kind::Symlink
        || before.st_uid != owner
        || after.st_uid != owner
        || meta.btime == 0
        || &bytes[..n] != b"private/var"
        || object(meta) != object(meta_from_stat(&after))
    {
        return Err(Error::UnverifiedTemp);
    }

    Ok(object(meta))
}

/// The account name is already determined. Observe each prefix on a
/// no-follow descriptor, holding at most two at a time. The sealed root
/// can be read-only. From /private onwards require one writable APFS volume.
fn observe(
    system: &Path,
    system_owner: u32,
    account: user_temp::Account,
    cancel: &CancelToken,
) -> Result<DarwinTemp, Error> {
    check(cancel)?;
    let path = account.path();
    let user = path.parent().ok_or(Error::UnverifiedTemp)?;
    let mut prefix = PathBuf::from("/");
    let mut fd = directory(&prefix)?;
    let mut chain = Vec::new();
    let mut alias = None;
    let mut data = None;

    for name in path.iter() {
        check(cancel)?;

        if name != "/" {
            prefix.push(name);
            fd = fs::openat(
                &fd,
                name,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(io)?;
        }

        let st = fs::fstat(&fd).map_err(io)?;
        let meta = meta_from_stat(&st);
        verify_path(&fd, &prefix)?;

        if meta.kind != Kind::Dir || meta.dev == 0 || meta.ino == 0 || meta.btime == 0 {
            return Err(Error::UnverifiedTemp);
        }

        if prefix.starts_with(system) {
            let owner = if prefix.starts_with(user) {
                account.uid()
            } else {
                system_owner
            };

            if st.st_uid != owner || meta.mode & 0o022 != 0 {
                return Err(Error::UnverifiedTemp);
            }

            if prefix == system {
                alias = Some(var_link(&fd, system_owner)?);
            } else {
                let current = volume(&fd)?;

                if data.is_some_and(|v| v != current) || mount_status(&fd) != Some(false) {
                    return Err(Error::Boundary);
                }

                data = Some(current);
            }
        }

        chain.push(object(meta));
    }

    check(cancel)?;
    Ok(DarwinTemp {
        account,
        var_link: alias.ok_or(Error::UnverifiedTemp)?,
        volume: data.ok_or(Error::Boundary)?,
        chain: chain.into(),
    })
}

#[cfg(test)]
pub(crate) fn fixture_temp(system: &Path, uid: u32, cancel: &CancelToken) -> Option<DarwinTemp> {
    let account = user_temp::account(uid, std::array::from_fn(|i| i as u8), uid)?;
    observe(
        system,
        ordinary_uid().ok()?,
        account.in_fixture(system),
        cancel,
    )
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_account_cannot_establish_a_directory() {
        assert!(lookup_account(u32::MAX).is_none());
    }
}
