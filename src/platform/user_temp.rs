//! Darwin's per-account directory layout, independent of the environment.
//! Keep the conversion portable so the complete inputs can be checked under Miri.
use std::path::Path;
#[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
use std::path::PathBuf;

/// An account and its derived absolute directory name. A caller cannot
/// substitute an environment path for either component of the key.
#[derive(PartialEq, Eq)]
pub(crate) struct Account {
    uid: u32,
    path: Box<Path>,
}

impl Account {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    #[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
    pub(crate) fn uid(&self) -> u32 {
        self.uid
    }

    #[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
    pub(crate) fn in_fixture(mut self, system: &Path) -> Self {
        assert!(system.ends_with("temp.1-system"));
        self.path = system.join(self.path.strip_prefix("/").unwrap()).into();
        self
    }
}

/// The protected subtree, including a test-only equivalent in the
/// confined Darwin lab. A missing observation never removes this veto.
pub(crate) fn folders(_path: &Path) -> &Path {
    #[cfg(test)]
    if let Some(folders) = _path
        .ancestors()
        .find(|p| p.ends_with("temp.1-system/private/var/folders"))
    {
        return folders;
    }

    Path::new("/private/var/folders")
}

/// Apple's dirhelper encodes the UUID followed by the big-endian uid_t.
/// The membership service can synthesize an answer even for a missing user.
/// Require a real UUID and a matching reverse user database lookup.
#[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
pub(crate) fn account(uid: u32, uuid: [u8; 16], record_uid: u32) -> Option<Account> {
    const SYNTHETIC: [u8; 12] = [
        0xff, 0xff, 0xee, 0xee, 0xdd, 0xdd, 0xcc, 0xcc, 0xbb, 0xbb, 0xaa, 0xaa,
    ];
    const ALPHABET: &[u8; 32] = b"0123456789_bcdfghjklmnpqrstvwxyz";

    if matches!(uid, 0 | u32::MAX)
        || uid != record_uid
        || uuid == [0; 16]
        || uuid.starts_with(&SYNTHETIC)
    {
        return None;
    }

    // 160 bits give exactly 32 ASCII characters, without padding.
    let mut key = String::with_capacity(32);
    let mut bits = 0u16;
    let mut remaining = 0;

    for byte in uuid.into_iter().chain(uid.to_be_bytes()) {
        bits = (bits << 8) | u16::from(byte);
        remaining += 8;

        while remaining >= 5 {
            remaining -= 5;
            key.push(char::from(ALPHABET[usize::from((bits >> remaining) & 31)]));
        }
    }

    let (bucket, user) = key.split_at(2);
    let path = PathBuf::from("/private/var/folders")
        .join(bucket)
        .join(user)
        .join("T");
    Some(Account {
        uid,
        path: path.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uid_and_uuid_determine_both_components_without_fallback() {
        let uuid = std::array::from_fn(|i| i as u8);

        for (uid, key) in [
            (501, "0h40r40m30f209185hr38f1w0000gn"),
            (502, "0h40r40m30f209185hr38f1w0000gp"),
            (0x1234_5678, "0h40r40m30f209185hr38f1w938nlr"),
        ] {
            let observed = account(uid, uuid, uid).unwrap();
            assert_eq!(observed.uid(), uid);
            assert_eq!(
                observed.path(),
                PathBuf::from("/private/var/folders/00").join(key).join("T")
            );
        }

        let synthetic = 0xffffeeee_dddd_cccc_bbbb_aaaa000001f5_u128.to_be_bytes();
        assert!(account(501, synthetic, 501).is_none());
        assert!(account(501, [0; 16], 501).is_none());
        assert!(account(501, uuid, 502).is_none());
        assert!(account(0, uuid, 0).is_none());
        assert!(account(u32::MAX, uuid, u32::MAX).is_none());
    }
}
