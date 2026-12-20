//! Parsers for the Linux procfs records the live process observer reads
//! (proc_pid_stat(5), proc_pid_fdinfo(5), proc_pid_maps(5), proc_locks(5)).
//!
//! Pure and OS-free, like [`super::mountinfo`], so they are unit-tested on
//! synthetic records on every platform, including under Miri;
//! `platform::linux::processes` reads the files. Parsing is strict: a
//! record without the documented shape is rejected (`None`), never
//! completed with a guess. A rejected record lowers process coverage; it
//! never stands for "no use".
//!
//! Only the fields the observer needs are kept. In particular the command
//! name of `stat` (which may contain spaces and parentheses) is skipped
//! without being copied.

/// The process start time (field 22, clock ticks after boot) of a
/// `/proc/<pid>/stat` record. Fields are counted after the **last** `)`,
/// which ends the command name whatever it contains.
pub fn start_time(stat: &[u8]) -> Option<u64> {
    let close = stat.iter().rposition(|&b| b == b')')?;
    // `pid (comm)`: the record must open the name before closing it.
    if !stat[..close].contains(&b'(') {
        return None;
    }
    let rest = stat[close + 1..].strip_prefix(b" ")?;
    let rest = rest.strip_suffix(b"\n").unwrap_or(rest);
    let fields: Vec<&[u8]> = rest.split(|&b| b == b' ').collect();
    // `rest` starts at field 3 (state): field 22 is index 19. The kernel
    // prints 52 fields; fewer than 22 is a truncated record.
    if fields.len() < 20 || fields.iter().any(|f| f.is_empty()) {
        return None;
    }
    decimal(fields[19])
}

/// The fields of `/proc/<pid>/fdinfo/<fd>` that identify the descriptor's
/// object and its access mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FdInfo {
    /// `flags:` (octal): the open flags, including the access mode.
    pub flags: u32,
    /// `mnt_id:` (Linux 3.15 and later).
    pub mnt_id: Option<u64>,
    /// `ino:` (Linux 5.14 and later).
    pub ino: Option<u64>,
}

/// The access mode bits of `flags` (`O_ACCMODE`).
pub const ACCMODE: u32 = 0o3;

/// Parses an fdinfo record. `pos:` and `flags:` are required; a known key
/// that repeats or does not parse rejects the record. Other lines (event,
/// inotify or lock details) are ignored.
pub fn fdinfo(text: &[u8]) -> Option<FdInfo> {
    let body = text.strip_suffix(b"\n")?;
    let mut pos = None;
    let mut flags = None;
    let mut mnt_id = None;
    let mut ino = None;
    for line in body.split(|&b| b == b'\n') {
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            continue;
        };
        let (key, value) = (&line[..colon], trim(&line[colon + 1..]));
        let slot = match key {
            b"pos" => &mut pos,
            b"flags" => {
                if flags.replace(octal(value)?).is_some() {
                    return None;
                }
                continue;
            }
            b"mnt_id" => &mut mnt_id,
            b"ino" => &mut ino,
            _ => continue,
        };
        if slot.replace(decimal(value)?).is_some() {
            return None;
        }
    }
    pos?;
    Some(FdInfo {
        flags: flags?,
        mnt_id,
        ino,
    })
}

/// One file-backed line of `/proc/<pid>/maps`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mapping {
    pub read: bool,
    pub write: bool,
    pub shared: bool,
    pub major: u32,
    pub minor: u32,
    pub ino: u64,
}

/// Parses one line of `/proc/<pid>/maps` (without its newline). `Ok(None)`
/// for an anonymous mapping (inode 0).
#[allow(clippy::result_unit_err)]
pub fn maps_line(line: &[u8]) -> Result<Option<Mapping>, ()> {
    let mut fields = line.split(|&b| b == b' ').filter(|f| !f.is_empty());
    let (Some(range), Some(perms), Some(offset), Some(dev), Some(ino)) = (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    ) else {
        return Err(());
    };
    let (start, end) = split2(range, b'-').ok_or(())?;
    if hex(start).is_none() || hex(end).is_none() || hex(offset).is_none() {
        return Err(());
    }
    let &[r, w, x, s] = perms else {
        return Err(());
    };
    if !matches!(r, b'r' | b'-')
        || !matches!(w, b'w' | b'-')
        || !matches!(x, b'x' | b'-')
        || !matches!(s, b'p' | b's')
    {
        return Err(());
    }
    let (major, minor) = device(dev).ok_or(())?;
    let ino = decimal(ino).ok_or(())?;
    if ino == 0 {
        return Ok(None);
    }
    Ok(Some(Mapping {
        read: r == b'r',
        write: w == b'w',
        shared: s == b's',
        major,
        minor,
        ino,
    }))
}

/// One held lock of `/proc/locks`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lock {
    /// The holder as the kernel reports it: the opener for `flock`, `-1`
    /// for open file description locks. It may be stale.
    pub pid: i32,
    pub write: bool,
    pub major: u32,
    pub minor: u32,
    pub ino: u64,
}

/// Parses one line of `/proc/locks` (without its newline). `Ok(None)` for
/// a blocked waiter (`->`), which holds nothing.
#[allow(clippy::result_unit_err)]
pub fn locks_line(line: &[u8]) -> Result<Option<Lock>, ()> {
    let mut fields = line.split(|&b| b == b' ').filter(|f| !f.is_empty());
    let id = fields.next().ok_or(())?;
    if id.strip_suffix(b":").and_then(decimal).is_none() {
        return Err(());
    }
    let mut class = fields.next().ok_or(())?;
    let waiter = class == b"->";
    if waiter {
        class = fields.next().ok_or(())?;
    }
    if !matches!(
        class,
        b"FLOCK" | b"POSIX" | b"OFDLCK" | b"LEASE" | b"DELEG" | b"ACCESS" | b"UNKNOWN"
    ) {
        return Err(());
    }
    let _mode = fields.next().ok_or(())?;
    let access = fields.next().ok_or(())?;
    let pid = fields.next().ok_or(())?;
    let object = fields.next().ok_or(())?;
    let pid = match pid.strip_prefix(b"-") {
        Some(n) => decimal(n)
            .and_then(|n| i32::try_from(n).ok())
            .map(|n| -n)
            .ok_or(())?,
        None => decimal(pid).and_then(|n| i32::try_from(n).ok()).ok_or(())?,
    };
    let (dev, ino) = object
        .iter()
        .rposition(|&b| b == b':')
        .map_or(Err(()), |i| {
            Ok((&object[..i], decimal(&object[i + 1..]).ok_or(())?))
        })?;
    let (major, minor) = device(dev).ok_or(())?;
    if waiter {
        return Ok(None);
    }
    Ok(Some(Lock {
        pid,
        write: matches!(access, b"WRITE" | b"RW"),
        major,
        minor,
        ino,
    }))
}

/// Whether procfs super options (`hidepid=`) hide other users' processes
/// from this process: `invisible` (2) and `ptraceable` (4) do; `noaccess`
/// (1) leaves them listed and denies their records.
pub fn hides_processes(super_options: &[u8]) -> bool {
    super_options.split(|&b| b == b',').any(|o| {
        matches!(
            o,
            b"hidepid=2" | b"hidepid=invisible" | b"hidepid=4" | b"hidepid=ptraceable"
        )
    })
}

fn trim(s: &[u8]) -> &[u8] {
    let start = s
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(s.len());
    let end = s
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(start, |i| i + 1);
    &s[start..end.max(start)]
}

fn split2(s: &[u8], sep: u8) -> Option<(&[u8], &[u8])> {
    let i = s.iter().position(|&b| b == sep)?;
    Some((&s[..i], &s[i + 1..]))
}

/// `major:minor` in hexadecimal, as maps and locks print it.
fn device(s: &[u8]) -> Option<(u32, u32)> {
    let (major, minor) = split2(s, b':')?;
    let major = u32::try_from(hex(major)?).ok()?;
    let minor = u32::try_from(hex(minor)?).ok()?;
    Some((major, minor))
}

fn radix(s: &[u8], radix: u32, digit: fn(&u8) -> bool) -> Option<u64> {
    if s.is_empty() || !s.iter().all(digit) {
        return None;
    }
    u64::from_str_radix(std::str::from_utf8(s).ok()?, radix).ok()
}

fn decimal(s: &[u8]) -> Option<u64> {
    radix(s, 10, u8::is_ascii_digit)
}

fn hex(s: &[u8]) -> Option<u64> {
    radix(s, 16, u8::is_ascii_hexdigit)
}

fn octal(s: &[u8]) -> Option<u32> {
    u32::try_from(radix(s, 8, |b| (b'0'..=b'7').contains(b))?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stat_with(comm: &[u8], fields_after: usize) -> Vec<u8> {
        let mut s = b"4242 (".to_vec();
        s.extend_from_slice(comm);
        s.extend_from_slice(b") S");
        // Fields 4..: field 22 holds 987654.
        for n in 4..=(3 + fields_after) {
            s.extend_from_slice(if n == 22 { b" 987654" } else { b" 0" });
        }
        s.push(b'\n');
        s
    }

    #[test]
    fn start_time_follows_the_last_parenthesis() {
        assert_eq!(start_time(&stat_with(b"cargo", 49)), Some(987_654));
        // A command name may contain spaces, parentheses and `) (`.
        for comm in [&b"a b"[..], b"x) (y", b"((", b"))", b") S 1 2 3", b""] {
            assert_eq!(start_time(&stat_with(comm, 49)), Some(987_654), "{comm:?}");
        }
        // Exactly field 22 and nothing after it is still a record.
        assert_eq!(start_time(&stat_with(b"c", 19)), Some(987_654));
    }

    #[test]
    fn malformed_stat_records_are_rejected() {
        assert_eq!(start_time(&stat_with(b"c", 18)), None, "truncated");
        assert_eq!(start_time(b""), None);
        assert_eq!(start_time(b"4242 cargo S 0\n"), None, "no name");
        assert_eq!(start_time(b"4242 c) S 0\n"), None, "no opening");
        let mut bad = stat_with(b"c", 49);
        let at = bad.windows(7).position(|w| w == b" 987654").unwrap();
        bad[at + 1] = b'x';
        assert_eq!(start_time(&bad), None, "non-decimal");
        let mut double = stat_with(b"c", 49);
        double.insert(10, b' ');
        assert_eq!(start_time(&double), None, "empty field");
    }

    #[test]
    fn fdinfo_keeps_mode_mount_and_inode() {
        let t = b"pos:\t0\nflags:\t0100002\nmnt_id:\t26\nino:\t1234\n";
        let i = fdinfo(t).unwrap();
        assert_eq!(
            i,
            FdInfo {
                flags: 0o100_002,
                mnt_id: Some(26),
                ino: Some(1234)
            }
        );
        assert_eq!(i.flags & ACCMODE, 2);
        // Older kernels print no inode; extra lines are details.
        let old =
            b"pos:\t5\nflags:\t02100000\nmnt_id:\t9\neventfd-count: 0\ninotify wd:1 ino:5 sdev:8\n";
        let i = fdinfo(old).unwrap();
        assert_eq!((i.flags & ACCMODE, i.mnt_id, i.ino), (0, Some(9), None));
    }

    #[test]
    fn malformed_fdinfo_is_rejected() {
        for bad in [
            &b""[..],
            b"pos:\t0\nflags:\t0100002",
            b"pos:\t0\n",
            b"flags:\t0100002\n",
            b"pos:\t0\nflags:\t0100008\n",
            b"pos:\t0\nflags:\t\n",
            b"pos:\t0\nflags:\t2\nflags:\t2\n",
            b"pos:\t0\nflags:\t2\nino:\t1\nino:\t2\n",
            b"pos:\t0\nflags:\t2\nmnt_id:\t-1\n",
            b"pos:\tx\nflags:\t2\n",
        ] {
            assert_eq!(fdinfo(bad), None, "{}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn maps_lines() {
        let shared = b"7f2a1c000000-7f2a1c001000 rw-s 00000000 fe:00 123456     /tmp/x (deleted)";
        assert_eq!(
            maps_line(shared),
            Ok(Some(Mapping {
                read: true,
                write: true,
                shared: true,
                major: 0xfe,
                minor: 0,
                ino: 123_456
            }))
        );
        let private = b"55d0c0000000-55d0c0021000 r-xp 00002000 103:02 77 /usr/bin/a b";
        let m = maps_line(private).unwrap().unwrap();
        assert_eq!(
            (m.write, m.shared, m.major, m.minor),
            (false, false, 0x103, 2)
        );
        assert_eq!(
            maps_line(b"7ffd0000-7ffd1000 rw-p 00000000 00:00 0                          [stack]"),
            Ok(None)
        );
        assert_eq!(
            maps_line(b"7ffd0000-7ffd1000 ---p 00000000 00:00 0"),
            Ok(None)
        );
    }

    #[test]
    fn malformed_maps_lines_are_rejected() {
        for bad in [
            &b""[..],
            b"7f-7f rw-s 0 fe:00",
            b"7f+7f rw-s 0 fe:00 1",
            b"7f-7g rw-s 0 fe:00 1",
            b"7f-7f rw-q 0 fe:00 1",
            b"7f-7f rw-sx 0 fe:00 1",
            b"7f-7f rw-s 0 fe00 1",
            b"7f-7f rw-s 0 fe:00 -1",
            b"7f-7f rw-s 0 fe:00 1x",
            b"7f-7f rw-s 0 fe:100000000 1",
        ] {
            assert_eq!(maps_line(bad), Err(()), "{}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn lock_lines() {
        assert_eq!(
            locks_line(b"1: FLOCK  ADVISORY  WRITE 4242 fe:00:5678 0 EOF"),
            Ok(Some(Lock {
                pid: 4242,
                write: true,
                major: 0xfe,
                minor: 0,
                ino: 5678
            }))
        );
        let posix = locks_line(b"2: POSIX  ADVISORY  READ 17 08:01:12 0 EOF")
            .unwrap()
            .unwrap();
        assert_eq!(
            (posix.pid, posix.write, posix.major, posix.minor),
            (17, false, 8, 1)
        );
        let ofd = locks_line(b"3: OFDLCK ADVISORY  WRITE -1 00:2e:9 0 EOF")
            .unwrap()
            .unwrap();
        assert_eq!(ofd.pid, -1);
        assert_eq!(
            locks_line(b"1: -> FLOCK  ADVISORY  WRITE 99 fe:00:5678 0 EOF"),
            Ok(None),
            "a waiter holds nothing"
        );
    }

    #[test]
    fn malformed_lock_lines_are_rejected() {
        for bad in [
            &b""[..],
            b"x: FLOCK ADVISORY WRITE 1 fe:00:1 0 EOF",
            b"1 FLOCK ADVISORY WRITE 1 fe:00:1 0 EOF",
            b"1: WHAT ADVISORY WRITE 1 fe:00:1 0 EOF",
            b"1: FLOCK ADVISORY WRITE x fe:00:1 0 EOF",
            b"1: FLOCK ADVISORY WRITE 1 fe:00 0 EOF",
            b"1: FLOCK ADVISORY WRITE 1 fe:00:x 0 EOF",
            b"1: FLOCK ADVISORY WRITE 1",
            b"1: FLOCK ADVISORY WRITE 99999999999 fe:00:1 0 EOF",
        ] {
            assert_eq!(locks_line(bad), Err(()), "{}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn hidden_process_options() {
        assert!(!hides_processes(b"rw"));
        assert!(!hides_processes(b"rw,hidepid=1"));
        assert!(!hides_processes(b"rw,hidepid=noaccess,subset=pid"));
        assert!(!hides_processes(b"rw,hidepid=22"));
        for o in [
            &b"rw,hidepid=2"[..],
            b"hidepid=invisible",
            b"rw,hidepid=4,gid=5",
            b"hidepid=ptraceable",
        ] {
            assert!(hides_processes(o), "{}", String::from_utf8_lossy(o));
        }
    }
}
