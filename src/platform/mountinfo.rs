//! Parser for the Linux mount table, `/proc/<pid>/mountinfo` (proc_pid_mountinfo(5)).
//!
//! Pure and OS-free, so it is unit-tested on synthetic tables on every
//! platform, including under Miri; `platform::linux::mounts` reads the
//! table. The parser is strict: a record that does not have the documented
//! shape, an escape other than `\ooo`, a repeated mount ID or a table that
//! does not end with a newline (a truncated read) fails the whole table
//! rather than being skipped, so a figure is never attributed to the wrong
//! mount.
//!
//! Every field is non-empty except the mount source (10): the kernel prints
//! the source a mount was created with, and that may be the empty string
//! (`mount -t tmpfs '' DIR` gives `... - tmpfs  rw`).
//!
//! The mount point (5) is always absolute. The root (4) is a path only for
//! filesystems without their own `show_path`: nsfs prints the namespace
//! instead (`net:[4026532376]`), as on every `ip netns`, Docker or snap
//! namespace file. A root that is not a path is kept as printed, so
//! comparisons with a path never match it.
//!
//! Record layout (space-separated; fields 4, 5 and 9 to 11 escape space, tab,
//! newline and backslash as `\040`, `\011`, `\012`, `\134`):
//!
//! ```text
//! 36 35 98:0 /mnt1 /mnt/parent rw,noatime master:1 - ext3 /dev/root rw,errors=continue
//! (1)(2)(3)   (4)   (5)         (6)        (7)     (8) (9)   (10)      (11)
//! ```
//!
//! (1) mount ID, (2) parent ID, (3) device `major:minor`, (4) root of the
//! mount within its filesystem, (5) mount point relative to the process
//! root, (6) per-mount options, (7) zero or more optional fields, (8) the
//! separator `-`, (9) filesystem type, (10) mount source, (11) superblock
//! options.

use std::collections::HashSet;

/// One mount, with every escaped field decoded to raw bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub id: u64,
    pub parent: u64,
    pub major: u32,
    pub minor: u32,
    /// Usually the mount's path within its filesystem. Some pseudo
    /// filesystems print a name that is not a path (see the module notes).
    pub root: Vec<u8>,
    pub mount_point: Vec<u8>,
    pub options: Vec<u8>,
    pub fs_type: Vec<u8>,
    pub source: Vec<u8>,
    pub super_options: Vec<u8>,
}

impl Mount {
    /// The per-mount options include `ro`.
    pub fn read_only(&self) -> bool {
        self.options.split(|b| *b == b',').any(|o| o == b"ro")
    }
}

/// Why a table was rejected (lines count from 1).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MountinfoError {
    #[error("the mount table is empty")]
    Empty,
    #[error("the mount table does not end with a newline")]
    Truncated,
    #[error("mount table line {0} is malformed")]
    Malformed(usize),
    #[error("mount table line {line} repeats mount ID {id}")]
    Duplicate { line: usize, id: u64 },
}

/// Parses a whole table.
pub fn parse(text: &[u8]) -> Result<Vec<Mount>, MountinfoError> {
    if text.is_empty() {
        return Err(MountinfoError::Empty);
    }
    let Some(body) = text.strip_suffix(b"\n") else {
        return Err(MountinfoError::Truncated);
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (i, line) in body.split(|b| *b == b'\n').enumerate() {
        let n = i + 1;
        let m = record(line).ok_or(MountinfoError::Malformed(n))?;
        if !seen.insert(m.id) {
            return Err(MountinfoError::Duplicate { line: n, id: m.id });
        }
        out.push(m);
    }
    Ok(out)
}

fn record(line: &[u8]) -> Option<Mount> {
    let fields: Vec<&[u8]> = line.split(|b| *b == b' ').collect();
    let sep = fields.iter().position(|f| *f == b"-")?;
    // Six mandatory fields before the optional ones, exactly three after.
    if sep < 6 || fields.len() != sep + 4 {
        return None;
    }
    let source = sep + 2;
    if fields
        .iter()
        .enumerate()
        .any(|(i, f)| f.is_empty() && i != source)
    {
        return None;
    }
    let (major, minor) = device(fields[2])?;
    let root = unescape(fields[3])?;
    let mount_point = unescape(fields[4])?;
    // The root is non-empty (checked above) but need not be a path.
    if !mount_point.starts_with(b"/") {
        return None;
    }
    Some(Mount {
        id: number(fields[0])?,
        parent: number(fields[1])?,
        major,
        minor,
        root,
        mount_point,
        options: unescape(fields[5])?,
        fs_type: unescape(fields[sep + 1])?,
        source: unescape(fields[source])?,
        super_options: unescape(fields[sep + 3])?,
    })
}

/// A decimal number without sign, leading `+` or surrounding space.
fn number<T: std::str::FromStr>(s: &[u8]) -> Option<T> {
    if s.is_empty() || !s.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(s).ok()?.parse().ok()
}

fn device(s: &[u8]) -> Option<(u32, u32)> {
    let colon = s.iter().position(|b| *b == b':')?;
    Some((number(&s[..colon])?, number(&s[colon + 1..])?))
}

/// Decodes `\ooo` (three octal digits, at most `\377`); any other use of a
/// backslash is malformed.
fn unescape(s: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] != b'\\' {
            out.push(s[i]);
            i += 1;
            continue;
        }
        let digits = s.get(i + 1..i + 4)?;
        if !digits.iter().all(|d| (b'0'..=b'7').contains(d)) {
            return None;
        }
        let v = digits.iter().fold(0u32, |a, d| a * 8 + u32::from(d - b'0'));
        out.push(u8::try_from(v).ok()?);
        i += 4;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &[u8] = b"22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw\n";

    #[test]
    fn records_and_optional_fields() {
        let t = b"22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw\n\
            30 22 0:26 / /proc rw,nosuid,nodev,noexec - proc proc rw\n\
            41 22 8:17 /data /mnt/d ro,relatime master:3 propagate_from:2 unbindable - xfs /dev/sdb1 rw,attr2\n\
            83 22 0:42 / /mnt/anon rw,relatime - tmpfs  rw\n";
        let m = parse(t).unwrap();
        assert_eq!(m.len(), 4);
        assert_eq!(
            m[0],
            Mount {
                id: 22,
                parent: 1,
                major: 8,
                minor: 2,
                root: b"/".to_vec(),
                mount_point: b"/".to_vec(),
                options: b"rw,relatime".to_vec(),
                fs_type: b"ext4".to_vec(),
                source: b"/dev/sda2".to_vec(),
                super_options: b"rw".to_vec(),
            }
        );
        assert_eq!(m[1].parent, 22);
        assert_eq!(m[1].fs_type, b"proc");
        assert!(!m[1].read_only());
        assert_eq!((m[2].major, m[2].minor), (8, 17));
        assert_eq!(m[2].root, b"/data");
        assert_eq!(m[2].mount_point, b"/mnt/d");
        assert!(m[2].read_only(), "per-mount options decide");
        assert_eq!(m[2].super_options, b"rw,attr2");
        // A mount created with an empty source: only that field is empty.
        assert_eq!(m[3].source, b"");
        assert_eq!(m[3].mount_point, b"/mnt/anon");
        assert_eq!(m[3].fs_type, b"tmpfs");
        assert_eq!(m[3].super_options, b"rw");
    }

    #[test]
    fn escapes_decode_to_raw_bytes() {
        let t = b"50 22 7:0 / /media/u/My\\040Disk\\011x\\012y\\134z rw - ext4 /dev/loop0 rw\n\
            51 22 0:40 /a\\377b /mnt/\\303\\251 rw - fuse.my\\040fs src\\040x rw\n";
        let m = parse(t).unwrap();
        assert_eq!(m[0].mount_point, b"/media/u/My Disk\tx\ny\\z");
        assert_eq!(m[1].root, b"/a\xffb");
        assert_eq!(m[1].mount_point, "/mnt/é".as_bytes());
        assert_eq!(m[1].fs_type, b"fuse.my fs");
        assert_eq!(m[1].source, b"src x");
    }

    #[test]
    fn stacked_and_bind_mounts_are_separate_records() {
        // Two mounts on one mount point (the later one hides the earlier)
        // and a bind mount of a subtree: the parser keeps every record;
        // visibility is decided by the mount ID the path reports.
        let t = b"22 1 8:2 / / rw - ext4 /dev/sda2 rw\n\
            60 22 0:50 / /mnt/stack rw - tmpfs lower rw\n\
            61 60 0:51 / /mnt/stack rw - tmpfs upper rw\n\
            62 22 8:2 /home/u/src /mnt/bind rw - ext4 /dev/sda2 rw\n";
        let m = parse(t).unwrap();
        assert_eq!(m.len(), 4);
        assert_eq!(m[1].mount_point, m[2].mount_point);
        assert_eq!(m[2].parent, 60);
        assert_eq!((m[3].major, m[3].minor), (m[0].major, m[0].minor));
        assert_eq!(m[3].root, b"/home/u/src");
    }

    #[test]
    fn namespace_files_keep_non_path_roots() {
        // `ip netns add` binds an nsfs inode on a file, and shared
        // propagation repeats it under another parent. Every record stays.
        let t = b"22 1 8:2 / / rw - ext4 /dev/sda2 rw\n\
            30 22 0:25 / /run rw,nosuid,nodev shared:5 - tmpfs tmpfs rw\n\
            40 30 0:25 /netns /run/netns rw shared:6 - tmpfs tmpfs rw\n\
            41 40 0:4 net:[4026532376] /run/netns/lab rw shared:7 - nsfs nsfs rw\n\
            42 30 0:4 net:[4026532376] /run/netns/lab rw shared:7 - nsfs nsfs rw\n\
            43 22 0:4 mnt:[4026532501] /run/snapd/ns/app.mnt rw - nsfs nsfs rw\n";
        let m = parse(t).unwrap();
        assert_eq!(m.len(), 6);
        assert_eq!(m[3].root, b"net:[4026532376]");
        assert_eq!(m[3].mount_point, b"/run/netns/lab");
        assert_eq!((m[3].major, m[3].minor), (0, 4));
        assert_eq!(m[3].fs_type, b"nsfs");
        assert_eq!(
            (m[4].mount_point.clone(), m[4].parent),
            (m[3].mount_point.clone(), 30)
        );
        assert_eq!(m[5].root, b"mnt:[4026532501]");
    }

    #[test]
    fn malformed_tables_are_rejected() {
        assert_eq!(parse(b""), Err(MountinfoError::Empty));
        let mut cut = ROOT.to_vec();
        cut.pop();
        assert_eq!(parse(&cut), Err(MountinfoError::Truncated));
        for (bad, line) in [
            (&b"22 1 8:2 / / rw ext4 /dev/sda2 rw\n"[..], 1),
            (b"22 1 8:2 / / - ext4 /dev/sda2 rw\n", 1),
            (b"22 1 8:2 / / rw - ext4 /dev/sda2\n", 1),
            (b"22 1 8:2 / / rw - ext4 /dev/sda2 rw extra\n", 1),
            (b"22 1 8-2 / / rw - ext4 /dev/sda2 rw\n", 1),
            (b"x 1 8:2 / / rw - ext4 /dev/sda2 rw\n", 1),
            (b"-1 1 8:2 / / rw - ext4 /dev/sda2 rw\n", 1),
            (b"22 1 8:2 / relative rw - ext4 /dev/sda2 rw\n", 1),
            (b"22 1 8:2 net:[1] net:[1] rw - nsfs nsfs rw\n", 1),
            (b"22 1 8:2 / /a\\4 rw - ext4 /dev/sda2 rw\n", 1),
            (b"22 1 8:2 / /a\\400 rw - ext4 /dev/sda2 rw\n", 1),
            (b"22 1 8:2 / /a\\x41 rw - ext4 /dev/sda2 rw\n", 1),
            (b"22 1 8:2 / /a\\ rw - ext4 /dev/sda2 rw\n", 1),
            (b"22  1 8:2 / / rw - ext4 /dev/sda2 rw\n", 1),
            // Only the source may be empty.
            (b"22 1 8:2 / / rw -  /dev/sda2 rw\n", 1),
            (b"22 1 8:2 / / rw - ext4 /dev/sda2 \n", 1),
            (b"22 1 8:2 / / rw - ext4 \n", 1),
            (b"22 1 8:2 / /  rw - ext4 /dev/sda2 rw\n", 1),
            (b"22 1 8:2 / / rw - ext4 /dev/sda2 rw\n\n", 2),
            (
                b"22 1 8:2 / / rw - ext4 /dev/sda2 rw\n23 22 8:3 / /b rw\n",
                2,
            ),
            (
                b"99999999999999999999999 1 8:2 / / rw - ext4 /dev/sda2 rw\n",
                1,
            ),
        ] {
            assert_eq!(
                parse(bad),
                Err(MountinfoError::Malformed(line)),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
        assert_eq!(
            parse(b"22 1 8:2 / / rw - ext4 /dev/sda2 rw\n22 1 8:3 / /b rw - ext4 /dev/sda3 rw\n"),
            Err(MountinfoError::Duplicate { line: 2, id: 22 })
        );
    }

    #[test]
    fn large_tables_parse_in_order() {
        let mut t = ROOT.to_vec();
        for i in 0..500u32 {
            t.extend_from_slice(
                format!("{} 22 0:{i} / /mnt/m{i} rw - tmpfs tmpfs rw\n", 100 + i).as_bytes(),
            );
        }
        let m = parse(&t).unwrap();
        assert_eq!(m.len(), 501);
        assert_eq!(m[500].mount_point, b"/mnt/m499");
        assert_eq!(m[500].id, 599);
    }
}
