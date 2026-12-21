//! Linux mount paths are evidence for protection only. Never substitute a
//! projected path for the reviewed name or follow it to discover children.
use super::{Error, Protection, check};
use crate::platform::mountinfo::Mount;
use crate::scanner::CancelToken;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

fn path(raw: &[u8]) -> &Path {
    Path::new(OsStr::from_bytes(raw))
}

fn canonical(raw: &[u8]) -> bool {
    raw == b"/"
        || (raw.starts_with(b"/")
            && !raw.contains(&0)
            && raw[1..].split(|b| *b == b'/').all(super::component))
}

pub(crate) struct MountPaths {
    root: u64,
    mounts: HashMap<u64, Mount>,
    // At a given path the parent ID determines which layer is visible.
    attachments: HashMap<PathBuf, HashMap<u64, u64>>,
    devices: HashMap<(u32, u32), Vec<u64>>,
    #[cfg(test)]
    pub(crate) fixture_protection: Option<PathBuf>,
}

impl MountPaths {
    pub(crate) fn new(table: Vec<Mount>, cancel: &CancelToken) -> Result<Self, Error> {
        // The strict parser has already rejected duplicate mount IDs.
        let mounts: HashMap<_, _> = table.into_iter().map(|m| (m.id, m)).collect();
        let mut root = None;
        let mut children = HashMap::<u64, Vec<u64>>::new();
        let mut attachments = HashMap::<PathBuf, HashMap<u64, u64>>::new();
        let mut devices = HashMap::<_, Vec<_>>::new();
        for m in mounts.values() {
            check(cancel)?;
            if !canonical(&m.mount_point) {
                return Err(Error::MountMapping);
            }
            if m.parent == m.id || !mounts.contains_key(&m.parent) {
                if m.mount_point != b"/" || root.replace(m.id).is_some() {
                    return Err(Error::MountMapping);
                }
            } else {
                let parent = mounts.get(&m.parent).ok_or(Error::MountMapping)?;
                let point = path(&m.mount_point);
                if !point.starts_with(path(&parent.mount_point))
                    || attachments
                        .entry(point.to_owned())
                        .or_default()
                        .insert(m.parent, m.id)
                        .is_some()
                {
                    return Err(Error::MountMapping);
                }
                children.entry(m.parent).or_default().push(m.id);
            }
            devices.entry((m.major, m.minor)).or_default().push(m.id);
        }
        // Every non-root record has exactly one parent. Unreachable
        // records form a cycle, not evidence that the layer is hidden.
        let root = root.ok_or(Error::MountMapping)?;
        let mut pending = vec![root];
        while let Some(id) = pending.pop() {
            check(cancel)?;
            if let Some(siblings) = children.remove(&id) {
                pending.extend(siblings);
            }
        }
        if !children.is_empty() {
            return Err(Error::MountMapping);
        }
        Ok(Self {
            root,
            mounts,
            attachments,
            devices,
            #[cfg(test)]
            fixture_protection: None,
        })
    }

    pub(crate) fn record(&self, id: u64) -> Option<&Mount> {
        self.mounts.get(&id)
    }

    // Walk from the process root, taking every stacked mount before
    // descending. A nested mount below a hidden layer is itself hidden.
    fn visible(&self, p: &Path) -> Result<u64, Error> {
        let mut current = self.root;
        let mut prefix = PathBuf::new();
        for component in p.components() {
            prefix.push(component);
            if let Some(stack) = self.attachments.get(&prefix) {
                let mut left = stack.len();
                while let Some(&top) = stack.get(&current) {
                    left = left.checked_sub(1).ok_or(Error::MountMapping)?;
                    current = top;
                }
            }
        }
        Ok(current)
    }

    /// Map the exact name through each visible view of this filesystem.
    /// A subtree bind alone cannot establish its original namespace path.
    pub(crate) fn verify(
        &self,
        id: u64,
        entry: &Path,
        home_paths: &[PathBuf],
        cancel: &CancelToken,
    ) -> Result<(), Error> {
        let selected = self.record(id).ok_or(Error::MountMapping)?;
        let relative = entry
            .strip_prefix(path(&selected.mount_point))
            .map_err(|_| Error::MountMapping)?;
        if !canonical(&selected.root) || self.visible(entry)? != id {
            return Err(Error::MountMapping);
        }
        let internal = path(&selected.root).join(relative);
        let mut anchored = false;
        let mut protected = false;
        let views = self
            .devices
            .get(&(selected.major, selected.minor))
            .ok_or(Error::MountMapping)?;
        for &view in views {
            check(cancel)?;
            let m = self.record(view).ok_or(Error::MountMapping)?;
            if m.fs_type != selected.fs_type {
                return Err(Error::MountMapping);
            }
            // A removed directory or file cannot contain the linked entry.
            if unlinked(&m.root) {
                continue;
            }
            if !canonical(&m.root) {
                return Err(Error::MountMapping);
            }
            let Ok(suffix) = internal.strip_prefix(path(&m.root)) else {
                continue;
            };
            let candidate = path(&m.mount_point).join(suffix);
            if self.visible(&candidate)? != view {
                continue;
            }
            protected |= Protection::Linux.protected(&candidate)
                || home_paths.iter().any(|h| h.starts_with(&candidate));
            #[cfg(test)]
            if self
                .fixture_protection
                .as_ref()
                .is_some_and(|p| candidate.starts_with(p))
            {
                protected = true;
            }
            anchored |= m.root == b"/";
        }
        if protected {
            return Err(Error::ProtectedAlias);
        }
        if !anchored {
            return Err(Error::MountMapping);
        }
        Ok(())
    }

    /// Before any effect, check a selected root through the mount its
    /// parent had at scan time. A root that is itself a mount point is
    /// left to the live boundary checks.
    pub(crate) fn verify_root(
        &self,
        parent_mount: u64,
        parent: &Path,
        entry: &Path,
        home_paths: &[PathBuf],
        cancel: &CancelToken,
    ) -> Result<(), Error> {
        check(cancel)?;
        if self.visible(parent)? != parent_mount {
            return Err(Error::MountChanged);
        }
        if self.visible(entry)? != parent_mount {
            return Ok(());
        }
        self.verify(parent_mount, entry, home_paths, cancel)
    }
}

/// `dentry_path` appends `//deleted` to an unlinked root. No canonical
/// path contains an empty component, so the suffix is unambiguous.
fn unlinked(raw: &[u8]) -> bool {
    raw.strip_suffix(b"//deleted").is_some_and(canonical)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::mountinfo::parse;

    // Every result must be independent of the order of the records.
    fn verify(table: &[u8], id: u64, entry: &[u8], expected: Result<(), Error>) {
        let cancel = CancelToken::new();
        let mut records = parse(table).unwrap();
        for _ in 0..2 {
            let result = MountPaths::new(records.clone(), &cancel).and_then(|paths| {
                paths.verify(id, path(entry), &["/people/owner".into()], &cancel)
            });
            assert_eq!(result, expected, "{entry:?}");
            records.reverse();
        }
    }

    #[test]
    fn complete_paths_and_home_rules_apply_through_binds() {
        let table = b"1 0 8:1 / / rw - ext4 dev rw\n\
            2 1 8:1 / /view rw - ext4 dev rw\n\
            3 2 8:1 /etc /view/nested rw - ext4 dev rw\n\
            4 1 8:1 /etc/sub /alias rw - ext4 dev rw\n";
        for name in [
            "/view/var/tmp",
            "/view/usr/local",
            "/view/var/lib",
            "/view/home",
            "/view/people",
            "/view/people/owner",
            "/view/usr/bin/x",
        ] {
            verify(table, 2, name.as_bytes(), Err(Error::ProtectedAlias));
        }
        for name in [
            "/view/var/tmp/x",
            "/view/usr/local/x",
            "/view/people/owner/x",
            "/view/etc2/x",
            "/view/home/x",
        ] {
            verify(table, 2, name.as_bytes(), Ok(()));
        }
        verify(table, 3, b"/view/nested/x", Err(Error::ProtectedAlias));
        verify(table, 4, b"/alias/x", Err(Error::ProtectedAlias));
    }

    #[test]
    fn aliases_depend_on_visible_layers_and_raw_components() {
        let table = b"1 0 8:1 / / rw - ext4 dev rw\n\
            2 1 8:1 /work\\040\xff /alias rw - ext4 dev rw\n\
            3 1 8:1 /work\\040\xff/child /etc/shared ro - ext4 dev rw\n\
            4 1 8:2 / /media/other rw - ext4 other rw\n\
            5 1 8:2 /etc /cache rw - ext4 other rw\n";
        verify(table, 2, b"/alias/child/a", Err(Error::ProtectedAlias));
        verify(table, 2, b"/alias/child2/a", Ok(()));
        verify(table, 1, b"/work \xff/child/a", Err(Error::ProtectedAlias));
        verify(table, 4, b"/media/other/etc/cache", Ok(()));
        verify(table, 5, b"/cache/x", Ok(()));
        // The former /etc/shared is hidden below the new /etc, including
        // when the latter is stacked with yet another mount.
        let stacked = [
            table.as_slice(),
            b"6 1 8:3 / /etc rw - ext4 dev rw\n\
            7 6 8:4 / /etc rw - ext4 dev rw\n",
        ]
        .concat();
        verify(&stacked, 2, b"/alias/child/a", Ok(()));
        verify(&stacked, 3, b"/etc/shared/a", Err(Error::MountMapping));
        verify(&stacked, 6, b"/etc/a", Err(Error::MountMapping));
        verify(&stacked, 7, b"/etc/a", Err(Error::ProtectedAlias));
    }

    #[test]
    fn unresolved_conflicting_and_hidden_views_fail_closed() {
        let table = b"1 0 8:1 / / rw - ext4 dev rw\n\
            2 1 8:1 /work /alias rw - ext4 dev rw\n\
            3 1 8:2 / /work rw - ext4 dev rw\n\
            4 1 8:3 /subtree /lone rw - ext4 dev rw\n";
        for (id, name) in [(2, "/alias/x"), (2, "/other/x"), (4, "/lone/x"), (5, "/x")] {
            verify(table, id, name.as_bytes(), Err(Error::MountMapping));
        }
        for extra in [
            "5 6 8:1 / /loop rw - ext4 dev rw\n6 5 8:1 / /loop rw - ext4 dev rw\n",
            "5 2 8:1 / /elsewhere rw - ext4 dev rw\n",
            "5 1 8:1 /.. /bad rw - ext4 dev rw\n",
            "5 1 8:1 /..//deleted /bad rw - ext4 dev rw\n",
            "5 1 8:1 / /alias rw - ext4 dev rw\n",
            "5 9 8:1 / /missing rw - ext4 dev rw\n",
            "5 1 8:1 / /bad rw - tmpfs dev rw\n",
            "5 1 8:1 / /bad//path rw - ext4 dev rw\n",
        ] {
            verify(
                &[table.as_slice(), extra.as_bytes()].concat(),
                1,
                b"/x",
                Err(Error::MountMapping),
            );
        }
    }

    #[test]
    fn deleted_bind_sources_add_no_location() {
        let table = b"1 0 8:1 / / rw - ext4 dev rw\n\
            2 1 8:1 /gone//deleted /stale rw - ext4 dev rw\n\
            3 1 8:1 /etc/old//deleted /stale-etc ro - ext4 dev rw\n";
        verify(table, 1, b"/work/x", Ok(()));
        verify(table, 1, b"/etc/x", Err(Error::ProtectedAlias));
        // Nothing can be selected below a removed source.
        verify(table, 2, b"/stale/x", Err(Error::MountMapping));
    }

    // Every root is judged through its parent's mount at scan time.
    fn root(table: &[u8], mount: u64, entry: &[u8], expected: Result<(), Error>) {
        let cancel = CancelToken::new();
        let mut records = parse(table).unwrap();
        let entry = path(entry);
        for _ in 0..2 {
            let result = MountPaths::new(records.clone(), &cancel).and_then(|paths| {
                paths.verify_root(
                    mount,
                    entry.parent().unwrap(),
                    entry,
                    &["/people/owner".into()],
                    &cancel,
                )
            });
            assert_eq!(result, expected, "{entry:?}");
            records.reverse();
        }
    }

    #[test]
    fn roots_use_their_scanned_parent_mount() {
        let table = b"1 0 8:1 / / rw - ext4 dev rw\n\
            2 1 8:1 / /mnt/r rw - ext4 dev rw\n\
            3 1 8:2 / /data rw - ext4 other rw\n\
            4 3 8:1 /srv /data/mounted rw - ext4 dev rw\n";
        // Containers and protected trees refuse their aliases up front.
        for name in [
            "/mnt/r/tmp",
            "/mnt/r/usr/local",
            "/mnt/r/etc/x",
            "/mnt/r/people",
        ] {
            root(table, 2, name.as_bytes(), Err(Error::ProtectedAlias));
        }
        root(table, 2, b"/mnt/r/work/x", Ok(()));
        root(table, 3, b"/data/x", Ok(()));
        // The parent now shows another mount, or its mount is gone.
        root(table, 1, b"/mnt/r/x", Err(Error::MountChanged));
        root(table, 9, b"/work/x", Err(Error::MountChanged));
        // A mount point is left to the live boundary checks.
        root(table, 3, b"/data/mounted", Ok(()));
        root(table, 1, b"/mnt/r", Ok(()));
        // An unresolved mapping is refused before any effect as well.
        let unresolved = b"1 0 8:1 / / rw - ext4 dev rw\n\
            2 1 8:3 /subtree /lone rw - ext4 dev rw\n";
        root(unresolved, 2, b"/lone/x", Err(Error::MountMapping));
    }

    #[test]
    fn cancelled_index_and_projection_stop() {
        let table = parse(b"1 0 8:1 / / rw - ext4 dev rw\n").unwrap();
        let cancel = CancelToken::new();
        let paths = MountPaths::new(table.clone(), &cancel).unwrap();
        cancel.cancel();
        assert_eq!(
            paths.verify(1, Path::new("/x"), &[], &cancel),
            Err(Error::Cancelled)
        );
        assert!(matches!(
            MountPaths::new(table, &cancel),
            Err(Error::Cancelled)
        ));
    }
}
