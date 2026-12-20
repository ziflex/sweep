//! Read-only libproc inventory. The kernel may deny or race every query.
use crate::qualify::{Coverage, Index, ProcessObserver, ResourceUse, process::Use};
use crate::storage::AllocId;
use std::ffi::c_void;
use std::mem::MaybeUninit;

#[derive(Debug, Default)]
pub struct Processes;

// Public layouts from sys/proc_info.h absent from the pinned libc bindings.
#[repr(C)]
struct VnodeFd {
    open_flags: u32,
    status: u32,
    offset: i64,
    kind: i32,
    guard: u32,
    vnode: libc::vnode_info,
}
#[repr(C)]
struct Region {
    protection: u32,
    max_protection: u32,
    inheritance: u32,
    flags: u32,
    offset: u64,
    behavior: u32,
    wired: u32,
    tag: u32,
    resident: u32,
    private_shared: u32,
    swapped: u32,
    dirtied: u32,
    refs: u32,
    shadow: u32,
    share_mode: u32,
    private_resident: u32,
    shared_resident: u32,
    object: u32,
    depth: u32,
    address: u64,
    size: u64,
}
#[repr(C)]
struct RegionPath {
    region: Region,
    vnode: libc::vnode_info_path,
}

// SDK layout receipts for macOS arm64; libc supplies the nested vnode structures.
const _: () = assert!(
    size_of::<VnodeFd>() == 176 && size_of::<Region>() == 96 && size_of::<RegionPath>() == 1272
);
// Only called with integer-only SDK output records of the matching flavor.
fn record<T>(call: impl FnOnce(*mut c_void, i32) -> i32) -> Result<T, i32> {
    let mut out = MaybeUninit::<T>::zeroed();
    let size = i32::try_from(size_of::<T>()).map_err(|_| libc::EOVERFLOW)?;
    let n = call(out.as_mut_ptr().cast(), size);
    if n != size {
        return Err(if n <= 0 { errno() } else { libc::EIO });
    }
    // SAFETY: the private callers select a matching C integer-only record.
    // The buffer was zero-filled and the kernel returned its full size.
    Ok(unsafe { out.assume_init() })
}
fn errno() -> i32 {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}
fn info<T>(pid: i32, flavor: i32, arg: u64) -> Result<T, i32> {
    record(|p, n| {
        // SAFETY: record supplies n bytes of aligned writable storage, borrowed only during this call.
        unsafe { libc::proc_pidinfo(pid, flavor, arg, p, n) }
    })
}
fn start(pid: i32) -> Result<(u64, u64), i32> {
    let b: libc::proc_bsdinfo = info(pid, libc::PROC_PIDTBSDINFO, 0)?;
    if b.pbi_pid != pid as u32 || b.pbi_start_tvsec == 0 {
        return Err(libc::ESRCH);
    }
    Ok((b.pbi_start_tvsec, b.pbi_start_tvusec))
}
fn pids() -> Result<(Vec<i32>, bool), i32> {
    // proc_listpids returns bytes. Use a final bounded buffer and expose saturation.
    let mut ids = vec![0i32; 32768];
    let bytes = size_of_val(ids.as_slice()) as i32;
    // SAFETY: ids is initialized and writable for bytes, and libproc retains no pointer.
    let n = unsafe { libc::proc_listpids(1, 0, ids.as_mut_ptr().cast(), bytes) };
    if n <= 0 || n > bytes || n % 4 != 0 {
        return Err(if n <= 0 { errno() } else { libc::EIO });
    }
    ids.truncate(n as usize / 4);
    ids.retain(|p| *p > 0);
    ids.sort_unstable();
    ids.dedup();
    Ok((ids, n == bytes))
}
fn note(c: &mut Coverage, e: i32) {
    match e {
        libc::EACCES | libc::EPERM => c.denied += 1,
        libc::ESRCH | libc::EBADF | libc::ENOENT => c.lost += 1,
        _ => c.incomplete += 1,
    }
}
fn id(st: &libc::vinfo_stat) -> AllocId {
    AllocId {
        dev: u64::from(st.vst_dev),
        ino: st.vst_ino,
        btime: st
            .vst_birthtime
            .saturating_mul(1_000_000_000)
            .saturating_add(st.vst_birthtimensec),
    }
}

fn resources(
    pid: i32,
    stop: &dyn Fn() -> bool,
    c: &mut Coverage,
    mut emit: impl FnMut(AllocId, Use),
) {
    match info::<libc::proc_vnodepathinfo>(pid, libc::PROC_PIDVNODEPATHINFO, 0) {
        Ok(v) => emit(id(&v.pvi_cdir.vip_vi.vi_stat), Use::WorkingDirectory),
        Err(e) => note(c, e),
    }
    if stop() {
        return;
    }
    let mut fds = vec![
        libc::proc_fdinfo {
            proc_fd: 0,
            proc_fdtype: 0
        };
        4096
    ];
    let bytes = size_of_val(fds.as_slice()) as i32;
    // SAFETY: the flavor returns an array of proc_fdinfo and the buffer holds bytes writable bytes.
    let n = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDLISTFDS,
            0,
            fds.as_mut_ptr().cast(),
            bytes,
        )
    };
    if n <= 0 {
        note(c, errno())
    } else if n > bytes || !(n as usize).is_multiple_of(size_of::<libc::proc_fdinfo>()) {
        c.incomplete += 1
    } else {
        if n == bytes {
            c.incomplete += 1
        }
        for fd in &fds[..n as usize / size_of::<libc::proc_fdinfo>()] {
            if stop() {
                return;
            }
            if fd.proc_fdtype != libc::PROX_FDTYPE_VNODE as u32 {
                continue;
            }
            let result = record::<VnodeFd>(|out, size| {
                // SAFETY: flavor 1 returns vnode_fdinfo and record provides its full aligned buffer.
                unsafe { libc::proc_pidfdinfo(pid, fd.proc_fd, 1, out, size) }
            });
            match result {
                Ok(r) => {
                    let usage = if r.open_flags & 2 != 0 {
                        Use::WritableDescriptor
                    } else if r.open_flags & 1 != 0 {
                        Use::ReadDescriptor
                    } else {
                        Use::Unknown
                    };
                    emit(id(&r.vnode.vi_stat), usage)
                }
                Err(e) => note(c, e),
            }
        }
    }
    let mut address = 0;
    for _ in 0..8192 {
        if stop() {
            return;
        }
        let r = match info::<RegionPath>(pid, 8, address) {
            Ok(r) => r,
            Err(e) => {
                if e != libc::EINVAL || address == 0 {
                    note(c, e)
                }
                return;
            }
        };
        let Some(next) = r
            .region
            .address
            .checked_add(r.region.size)
            .filter(|&next| next > address && r.region.size != 0)
        else {
            c.incomplete += 1;
            return;
        };
        address = next;
        if r.vnode.vip_vi.vi_stat.vst_ino == 0 {
            continue;
        }
        let usage = if r.region.protection & 2 == 0 {
            Use::ReadMapping
        } else if r.region.flags & 2 != 0 && matches!(r.region.share_mode, 4 | 5 | 7) {
            Use::SharedWritableMapping
        } else if r.region.share_mode == 1 {
            Use::CopyOnWriteMapping
        } else {
            Use::WritableMappingUnresolved
        };
        emit(id(&r.vnode.vip_vi.vi_stat), usage);
    }
    c.incomplete += 1
}

fn inventory(
    ids: &[i32],
    index: &Index,
    stop: &dyn Fn() -> bool,
    found: &mut dyn FnMut(usize, ResourceUse),
) -> Coverage {
    inventory_with(ids, index, stop, found, start, |pid, c, emit| {
        resources(pid, stop, c, emit)
    })
}

fn inventory_with(
    ids: &[i32],
    index: &Index,
    stop: &dyn Fn() -> bool,
    found: &mut dyn FnMut(usize, ResourceUse),
    mut identity_of: impl FnMut(i32) -> Result<(u64, u64), i32>,
    mut inspect: impl FnMut(i32, &mut Coverage, &mut dyn FnMut(AllocId, Use)),
) -> Coverage {
    let mut c = Coverage {
        listed: ids.len(),
        ..Default::default()
    };
    let by_inode: std::collections::HashMap<_, Vec<_>> = index.keys().fold(
        Default::default(),
        |mut map: std::collections::HashMap<_, Vec<_>>, key| {
            map.entry((key.dev, key.ino))
                .or_default()
                .extend_from_slice(&index[key]);
            map
        },
    );
    for &pid in ids {
        if stop() {
            c.incomplete += 1;
            break;
        }
        let identity = match identity_of(pid) {
            Ok(s) => s,
            Err(e) => {
                note(&mut c, e);
                continue;
            }
        };
        let mut hits = std::collections::BTreeSet::new();
        inspect(pid, &mut c, &mut |key, usage| {
            let (owners, usage) = if key.weak() {
                (by_inode.get(&(key.dev, key.ino)), Use::WeakAssociation)
            } else if let Some(owners) = index.get(&key) {
                (Some(owners), usage)
            } else {
                (
                    index.get(&AllocId { btime: 0, ..key }),
                    Use::WeakAssociation,
                )
            };
            if let Some(owners) = owners {
                for &owner in owners {
                    let hit = (
                        owner,
                        ResourceUse {
                            pid,
                            start: identity,
                            object: key,
                            usage,
                        },
                    );
                    hits.insert(hit);
                }
            }
        });
        if stop() {
            c.incomplete += 1;
            break;
        }
        if identity_of(pid) != Ok(identity) {
            c.lost += 1;
            continue;
        }
        c.identified += 1;
        for (owner, hit) in hits {
            found(owner, hit)
        }
    }
    c
}
impl ProcessObserver for Processes {
    fn observe(
        &self,
        index: &Index,
        stop: &dyn Fn() -> bool,
        found: &mut dyn FnMut(usize, ResourceUse),
    ) -> Coverage {
        if index.is_empty() || stop() {
            return Coverage {
                unavailable: true,
                ..Default::default()
            };
        }
        let Ok((ids, full)) = pids() else {
            return Coverage {
                unavailable: true,
                ..Default::default()
            };
        };
        let mut c = inventory(&ids, index, stop, found);
        if full || stop() || !pids().is_ok_and(|(now, full)| !full && now == ids) {
            c.incomplete += 1
        }
        c
    }
}

/// Sample only the supervised PTY child. A short or saturated result is
/// missing evidence, never a zero or a descriptor upper bound.
#[cfg(all(test, target_arch = "aarch64"))]
pub(crate) fn child_usage(pid: u32) -> Result<(u64, usize, i32), i32> {
    let pid = i32::try_from(pid).map_err(|_| libc::EOVERFLOW)?;
    let info: libc::proc_taskinfo = info(pid, libc::PROC_PIDTASKINFO, 0)?;
    let mut fds = [libc::proc_fdinfo {
        proc_fd: 0,
        proc_fdtype: 0,
    }; 512];
    let bytes = size_of_val(&fds) as i32;
    // SAFETY: The kernel writes at most bytes to this live, aligned proc_fdinfo array.
    let n = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDLISTFDS,
            0,
            fds.as_mut_ptr().cast(),
            bytes,
        )
    };
    if n <= 0 {
        return Err(errno());
    }
    if n >= bytes || !(n as usize).is_multiple_of(size_of::<libc::proc_fdinfo>()) {
        return Err(libc::EOVERFLOW);
    }
    Ok((
        info.pti_resident_size,
        n as usize / size_of::<libc::proc_fdinfo>(),
        info.pti_threadnum,
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::disallowed_methods)] // Isolated fixture files only.
    use super::*;
    use std::{
        fs,
        io::{BufRead, Read, Write},
        os::fd::AsRawFd,
        path::Path,
        process::{Command, Stdio},
    };
    const FIXTURE: &str = "SWEEP_QUALIFY_CHILD";
    #[test]
    fn pid_reuse_denial_exit_and_large_inventory() {
        let key = AllocId {
            dev: 1,
            ino: 2,
            btime: 3,
        };
        let index = Index::from([(key, vec![0])]);
        let pids: Vec<_> = (1..=10000).collect();
        let mut previous = 0;
        let mut hits = 0;
        let time = std::time::Instant::now();
        let c = inventory_with(
            &pids,
            &index,
            &|| false,
            &mut |_, _| hits += 1,
            |pid| {
                if pid % 4 == 0 {
                    return Err(libc::EPERM);
                }
                let second = previous == pid;
                previous = pid;
                if second && pid % 4 == 1 {
                    return Err(libc::ESRCH);
                }
                Ok((1, u64::from(second && pid % 4 == 2)))
            },
            |_, _, emit| emit(key, Use::WritableDescriptor),
        );
        assert_eq!(
            (c.identified, c.denied, c.lost, hits),
            (2500, 2500, 5000, 2500)
        );
        println!("synthetic 10000 process records: {:?}", time.elapsed());
    }

    #[test]
    fn child_resources() {
        let Some(dir) = std::env::var_os(FIXTURE) else {
            return;
        };
        let d = Path::new(&dir);
        let cwd = std::env::var_os("SWEEP_RESOURCE_CWD");
        std::env::set_current_dir(cwd.as_deref().map(Path::new).unwrap_or(d)).unwrap();
        let _read = fs::File::open(d.join("read")).unwrap();
        let write = fs::OpenOptions::new()
            .write(true)
            .open(d.join("write"))
            .unwrap();
        if cwd.is_none() {
            let mut lock = libc::flock {
                l_start: 0,
                l_len: 0,
                l_pid: 0,
                l_type: libc::F_WRLCK,
                l_whence: libc::SEEK_SET as i16,
            };
            // SAFETY: this test child sets a record lock on its own isolated fixture descriptor.
            let rc = unsafe { libc::fcntl(write.as_raw_fd(), libc::F_SETLK, &raw mut lock) };
            assert_eq!(rc, 0);
        }
        let mut maps = Vec::new();
        for (name, flags, prot) in [
            ("private", libc::MAP_PRIVATE, 3),
            ("shared", libc::MAP_SHARED, 3),
            ("mapping", libc::MAP_PRIVATE, 1),
        ] {
            let file = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(d.join(name))
                .unwrap();
            // SAFETY: a private fixture has at least one page, a valid fd and checked mmap result.
            let ptr =
                unsafe { libc::mmap(std::ptr::null_mut(), 4096, prot, flags, file.as_raw_fd(), 0) };
            assert_ne!(ptr, libc::MAP_FAILED);
            // SAFETY: the successful mapping remains readable until munmap below.
            std::hint::black_box(unsafe { std::ptr::read_volatile(ptr.cast::<u8>()) });
            maps.push(ptr);
        }
        println!("fixture-ready");
        std::io::stdout().flush().unwrap();
        let mut byte = [0];
        let _ = std::io::stdin().read(&mut byte);
        for ptr in maps {
            // SAFETY: release exactly the range returned by mmap in this child.
            assert_eq!(unsafe { libc::munmap(ptr, 4096) }, 0);
        }
    }

    #[test]
    fn child_vnodes_descriptors_cwd_and_closed_fd_mappings() {
        let tmp = tempfile::tempdir().unwrap();
        let names = [".", "read", "write", "private", "shared", "mapping"];
        let mut index = Index::new();
        for (i, name) in names.iter().enumerate() {
            let p = tmp.path().join(name);
            if i > 0 {
                fs::write(&p, [0u8; 4096]).unwrap();
            }
            let reviewed = if *name == "write" {
                let alias = tmp.path().join("reviewed-alias");
                fs::hard_link(&p, &alias).unwrap();
                alias
            } else {
                p
            };
            let m = crate::platform::darwin::lstat(&reviewed).unwrap();
            index.insert(
                AllocId {
                    dev: m.dev,
                    ino: m.ino,
                    btime: m.btime,
                },
                vec![i],
            );
        }
        let mut child = ready_child(tmp.path(), None);
        let pid = child.id() as i32;
        assert!(pids().unwrap().0.contains(&pid));
        fs::rename(tmp.path().join("write"), tmp.path().join("renamed")).unwrap();
        let mut hits = Vec::new();
        let time = std::time::Instant::now();
        let coverage = inventory(&[pid], &index, &|| false, &mut |i, r| {
            hits.push((i, r.usage))
        });
        let inspection_time = time.elapsed();
        let reader = fs::File::open(tmp.path().join("reviewed-alias")).unwrap();
        let polls = std::cell::Cell::new(0);
        let interrupted = inventory(
            &[pid],
            &index,
            &|| {
                polls.set(polls.get() + 1);
                polls.get() > 3
            },
            &mut |_, _| panic!("published interrupted process"),
        );
        assert!(interrupted.partial());

        let mut query = libc::flock {
            l_start: 0,
            l_len: 0,
            l_pid: 0,
            l_type: libc::F_RDLCK,
            l_whence: libc::SEEK_SET as i16,
        };
        // SAFETY: F_GETLK only retrieves a conflicting POSIX record lock into query.
        let rc = unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_GETLK, &raw mut query) };
        assert_eq!(rc, 0);
        assert_eq!((query.l_type, query.l_pid), (libc::F_WRLCK, pid));
        let mut second = false;
        let lost = inventory_with(
            &[pid],
            &index,
            &|| false,
            &mut |_, _| panic!("published exited process"),
            |p| {
                if second {
                    drop(child.stdin.take());
                    assert!(child.wait().unwrap().success());
                }
                second = true;
                start(p)
            },
            |p, c, emit| resources(p, &|| false, c, emit),
        );
        assert!(child.wait().unwrap().success());
        assert_eq!(lost.lost, 1);
        println!(
            "fixture {:?} · {:?} · {:?}",
            inspection_time, coverage, hits
        );
        assert!(start(pid).is_err());
        assert_eq!(coverage.identified, 1);
        for (i, usage) in [
            Use::WorkingDirectory,
            Use::ReadDescriptor,
            Use::WritableDescriptor,
            Use::CopyOnWriteMapping,
            Use::WritableMappingUnresolved,
            Use::ReadMapping,
        ]
        .into_iter()
        .enumerate()
        {
            let observed = hits.contains(&(i, usage))
                || (i == 4 && hits.contains(&(i, Use::SharedWritableMapping)))
                || (i == 3 && hits.contains(&(i, Use::WritableMappingUnresolved)));
            assert!(observed, "missing {usage:?} · {hits:?}");
        }
    }
    fn ready_child(path: &Path, cwd: Option<&Path>) -> std::process::Child {
        let mut command = Command::new(std::env::current_exe().unwrap());
        if let Some(cwd) = cwd {
            command.env("SWEEP_RESOURCE_CWD", cwd);
        }
        let mut child = command
            .args([
                "--exact",
                "platform::darwin::processes::tests::child_resources",
                "--nocapture",
            ])
            .env(FIXTURE, path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        while !line.contains("fixture-ready") {
            line.clear();
            assert_ne!(output.read_line(&mut line).unwrap(), 0);
        }
        child.stdout = Some(output.into_inner());
        child
    }

    const WORKFLOW: &str = "SWEEP_NATIVE_WORKFLOW";
    const CASES: [&str; 6] = ["cwd", "read", "write", "private", "shared", "mapping"];

    // Run in a separate process so no test changes the environment of another
    // resolver. The production registry and live observer each resolve it.
    #[test]
    fn q7a_native_workflow() {
        use crate::{
            classify::{RegistryContext, classify_registry},
            plan::{Plan, QualificationState as Q, Requirement, Status},
            platform::darwin::{Backend, Darwin, live::Live},
            policy::Precondition as P,
            qualify::{FileObserver, Outcome, Progress, Reason, Report, Request, Unit},
            scanner::{CancelToken, Engine, ScanOptions},
            targets,
            tui::live::native,
        };
        use std::{
            cell::{Cell, RefCell},
            os::unix::fs::PermissionsExt,
            sync::Arc,
        };
        let Some(home) = std::env::var_os(WORKFLOW) else {
            // The default Darwin temp directory falls inside a registered
            // system storage location and would change the candidate policy.
            let tmp = tempfile::tempdir_in("/private/tmp").unwrap();
            let home = fs::canonicalize(tmp.path()).unwrap();
            let status = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "platform::darwin::processes::tests::q7a_native_workflow",
                    "--nocapture",
                ])
                .env_clear()
                .env(WORKFLOW, &home)
                .env("HOME", &home)
                .env("GOENV", "off")
                .env("HOMEBREW_CACHE", home.join("brew-cache"))
                .current_dir(&home)
                .status()
                .unwrap();
            assert!(status.success());
            return;
        };
        let home = Path::new(&home);
        let projects = home.join("projects");
        let resources = home.join("resources");
        fs::create_dir(&resources).unwrap();
        for name in CASES {
            let project = projects.join(name);
            let target = project.join("target");
            fs::create_dir_all(target.join("debug")).unwrap();
            fs::write(
                project.join("Cargo.toml"),
                b"[package]\nname = \"fixture\"\nversion = \"0.0.1\"\n",
            )
            .unwrap();
            fs::write(target.join("CACHEDIR.TAG"), b"fixture").unwrap();
            fs::write(target.join("debug/out"), [0u8; 4096]).unwrap();
            if name != "cwd" {
                // The held name is outside every reviewed unit.
                fs::hard_link(target.join("debug/out"), resources.join(name)).unwrap();
            }
        }
        fs::write(
            home.join(".npmrc"),
            b"cache=~/cache\nstore-dir=/fixture/pnpm\n",
        )
        .unwrap();
        let resolved = targets::resolve_observed(
            crate::platform::Platform::Darwin,
            home.to_owned(),
            &|k| std::env::var_os(k),
            &crate::platform::darwin::config::discover,
            None,
            &|| false,
        );
        let locations = Arc::new(RegistryContext::from(&resolved));
        assert!(!locations.locations.targets.is_empty());
        assert_eq!(
            Live.live_registry(&|| false).unwrap().locations,
            locations.locations
        );
        let roots = CASES.iter().map(|name| projects.join(name)).collect();
        let scan = Arc::new(
            Engine::new(Darwin::new(Backend::Bulk), 2)
                .scan(&ScanOptions::new(roots), &CancelToken::new(), None)
                .unwrap(),
        );
        assert_eq!(scan.trees().len(), CASES.len());
        let labels = classify_registry(&scan, locations.clone(), 0, &|| false).unwrap();
        let plan = Arc::new(Plan::build_shared(scan, &labels, &|| false).unwrap());
        let mut selection = plan.selection();
        for candidate in plan
            .candidates()
            .iter()
            .filter(|c| c.status() == Status::Potential)
        {
            selection.select(&plan, candidate.id()).unwrap();
        }
        let before = selection.totals(&plan, &|| false).unwrap();
        let request = Request::new(&plan, &selection, 1).unwrap();
        let inspect = |name: &str, stop: &dyn Fn() -> bool, progress: &dyn Fn(Progress)| {
            let report = native(&request, stop, progress).unwrap();
            assert_eq!(report.binding(), request.binding());
            assert_eq!(report.units().len(), CASES.len());
            assert_eq!(selection.totals(&plan, &|| false).unwrap(), before);
            assert!(
                selection
                    .ids(&plan)
                    .unwrap()
                    .eq(report.units().iter().map(|u| &u.id))
            );
            let associations = report
                .units()
                .iter()
                .map(|u| u.uses.len() + u.omitted_uses)
                .sum::<usize>();
            println!(
                "{name} {:?} associations={associations} filesystem={:?} replay={:?} inventory={:?} total={:?}",
                report.coverage(),
                report.filesystem_time(),
                report.policy_time(),
                report.process_time(),
                report.elapsed()
            );
            report
        };
        fn state(unit: &Unit, req: Requirement) -> Q {
            unit.checks
                .iter()
                .find(|c| c.requirement == req)
                .unwrap()
                .state
        }
        let unit = |report: &Report, name: &str| {
            report
                .units()
                .iter()
                .position(|u| u.path == projects.join(name).join("target"))
                .unwrap()
        };
        let descriptors = || fs::read_dir("/dev/fd").unwrap().count();
        let initial = descriptors();
        let quiet = inspect("stable", &|| false, &|_| {});
        assert_eq!(descriptors(), initial);
        assert!(quiet.coverage().listed > 0 && quiet.coverage().identified > 0);
        for u in quiet.units() {
            assert_eq!(
                u.root_context.status,
                crate::qualify::RootContextStatus::Equivalent
            );
            assert_eq!(u.root_context.separate, CASES.len() - 1);
            for requirement in [
                Requirement::Policy(P::IdentityRevalidated),
                Requirement::Policy(P::ObservationComplete),
                Requirement::Policy(P::NoProtectedDescendants),
                Requirement::FilesystemBoundaryAbsent,
            ] {
                assert_eq!(
                    state(u, requirement),
                    Q::Satisfied,
                    "{requirement:?} {:?}",
                    u.findings
                );
            }
            assert!(!u.needs_new_plan);
            assert_eq!(
                state(u, Requirement::Policy(P::AppStopped)),
                Q::Indeterminate
            );
            let writer = u.uses.iter().any(|r| r.usage.writer());
            assert_eq!(
                state(u, Requirement::NoActiveWriter),
                if writer {
                    Q::Unsatisfied
                } else {
                    Q::Indeterminate
                }
            );
            assert_eq!(
                u.outcome,
                if u.uses.iter().any(|r| r.usage.known_use()) {
                    Outcome::Blocked
                } else {
                    Outcome::Insufficient
                }
            );
        }

        let mut child = ready_child(&resources, Some(&projects.join("cwd/target/debug")));
        let pid = child.id() as i32;
        let active = inspect("active", &|| false, &|_| {});
        for (name, expected) in CASES.into_iter().zip([
            Use::WorkingDirectory,
            Use::ReadDescriptor,
            Use::WritableDescriptor,
            Use::CopyOnWriteMapping,
            Use::WritableMappingUnresolved,
            Use::ReadMapping,
        ]) {
            let u = &active.units()[unit(&active, name)];
            let hit = u
                .uses
                .iter()
                .find(|r| r.pid == pid)
                .expect("missing controlled resource");
            println!("fixture {name} {:?}", hit.usage);
            assert!(
                hit.usage == expected
                    || (name == "private" && hit.usage == Use::WritableMappingUnresolved)
                    || (name == "shared"
                        && matches!(
                            hit.usage,
                            Use::SharedWritableMapping | Use::CopyOnWriteMapping
                        ))
            );
            assert_eq!(u.outcome, Outcome::Blocked);
            assert!(!u.needs_new_plan);
            assert_eq!(
                state(u, Requirement::Policy(P::AppStopped)),
                Q::Indeterminate
            );
            assert_eq!(
                state(u, Requirement::NoActiveWriter),
                if u.uses.iter().any(|r| r.usage.writer()) {
                    Q::Unsatisfied
                } else {
                    Q::Indeterminate
                }
            );
        }
        // Processes polls once before taking the list. Its next poll is in
        // inventory_with, before the first identity lookup for that frozen list.
        let processing = Cell::new(false);
        let calls = Cell::new(0);
        let child = RefCell::new(&mut child);
        let lost = inspect(
            "child exit",
            &|| {
                if processing.get() {
                    calls.set(calls.get() + 1);
                    if calls.get() == 2 {
                        let mut c = child.borrow_mut();
                        drop(c.stdin.take());
                        assert!(c.wait().unwrap().success());
                        drop(c.stdout.take());
                    }
                }
                false
            },
            &|p| processing.set(matches!(p, Progress::Processes)),
        );
        assert!(calls.get() >= 2 && lost.coverage().lost > 0 && lost.coverage().partial());
        assert!(
            lost.units()
                .iter()
                .all(|u| u.uses.iter().all(|r| r.pid != pid))
        );
        assert_eq!(descriptors(), initial);
        let polls = Cell::new(0);
        let cancelled = inspect(
            "cancel",
            &|| {
                if processing.get() {
                    polls.set(polls.get() + 1);
                }
                polls.get() >= 8
            },
            &|p| {
                if matches!(p, Progress::Processes) {
                    processing.set(true);
                }
            },
        );
        assert!(cancelled.coverage().partial());
        assert!(
            cancelled
                .units()
                .iter()
                .all(|u| u.outcome == Outcome::Cancelled)
        );

        fs::remove_file(projects.join("read/Cargo.toml")).unwrap();
        fs::write(projects.join("write/target/debug/new"), b"new").unwrap();
        fs::write(projects.join("private/target/debug/out"), b"changed").unwrap();
        fs::remove_file(projects.join("mapping/target/debug/out")).unwrap();
        fs::write(projects.join("mapping/target/debug/out"), b"changed").unwrap();
        let denied = projects.join("shared/target/debug");
        let mode = fs::metadata(&denied).unwrap().permissions();
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
        let drift = inspect("drift", &|| false, &|_| {});
        fs::set_permissions(&denied, mode).unwrap();
        for (name, reason) in [
            ("read", Reason::Missing),
            ("read", Reason::PolicyChanged),
            ("write", Reason::Added),
            ("private", Reason::MetadataChanged),
            ("mapping", Reason::Replaced),
        ] {
            let u = &drift.units()[unit(&drift, name)];
            assert_eq!(u.outcome, Outcome::Blocked);
            assert!(
                u.needs_new_plan && u.findings.iter().any(|f| f.reason == reason),
                "{name} {:?}",
                u.findings
            );
        }
        let restricted = &drift.units()[unit(&drift, "shared")];
        if rustix::process::geteuid().is_root() {
            println!("directory denial unavailable as root");
        } else {
            assert!(
                restricted
                    .findings
                    .iter()
                    .any(|f| matches!(f.reason, Reason::Unreadable(libc::EACCES | libc::EPERM)))
            );
        }
        fs::write(
            home.join(".npmrc"),
            b"cache=~/cache\nstore-dir=/fixture/pnpm\ncolor=true\n",
        )
        .unwrap();
        assert_eq!(
            Live.live_registry(&|| false).unwrap().locations,
            locations.locations
        );
        println!("descriptors before={initial} after={}", descriptors());
        assert_eq!(descriptors(), initial);
    }
}
