//! The two legs use the same grant and the same release explorer. Only
//! after cancellation and clean exit on a reference twin can rm start.
use super::{Job, binary};
use serde_json::{Value, json};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
const RM: &str = "/usr/bin/rm";
#[cfg(target_os = "macos")]
const RM: &str = "/bin/rm";

pub fn parent() -> &'static Path {
    use rustix::process::{getegid, geteuid, getgid, getuid};
    assert!(!getuid().is_root());
    assert_eq!(getuid(), geteuid());
    assert_eq!(getgid(), getegid());

    #[cfg(target_os = "linux")]
    {
        let caps = rustix::thread::capabilities(None).unwrap();
        assert!(
            caps.effective.is_empty() && caps.permitted.is_empty() && caps.inheritable.is_empty()
        );
        assert_eq!(
            std::env::var("SWEEP_REMOVAL_FIXTURES").as_deref(),
            Ok("required")
        );
        assert!(super::landlock::abi().unwrap() >= 3);
        // /tmp can be tmpfs. Only this fixed lab parent is accepted.
        Path::new("/var/tmp")
    }

    #[cfg(target_os = "macos")]
    Path::new("/private/tmp")
}

pub fn check_volume(wd: &Path) {
    assert_eq!(fs::canonicalize(wd).unwrap(), wd);
    let v = rustix::fs::statfs(wd).unwrap();

    #[cfg(target_os = "linux")]
    {
        use sweep::platform::linux::{live, mounts};
        let volume = mounts::volume_of(wd).unwrap();
        assert!(volume.fs_type == "ext4" && !volume.read_only);
        assert_eq!(v.f_type, 0xef53);
        let flags = rustix::fs::ioctl_getflags(fs::File::open(wd).unwrap()).unwrap();
        assert!(live::name_confirmed(0xef53, Some(flags.bits())));
    }

    #[cfg(target_os = "macos")]
    {
        assert!(v.f_fstypename.map(|c| c as u8).starts_with(b"apfs\0"));
        assert_eq!(
            v.f_flags & (libc::MNT_LOCAL | libc::MNT_RDONLY) as u32,
            libc::MNT_LOCAL as u32
        );
    }
}

#[cfg(target_os = "macos")]
pub fn launcher(wd: &Path, tty: &Path, job: Job) -> Command {
    // Separate from the smoke profile. The only extra executable is a
    // literal system path on the independently prepared reference leg.
    const PROFILE: &str = r#"
(version 1)
(deny default)
(import "dyld-support.sb")
(allow process-fork)
(allow process-exec (literal (param "TEST") (param "SWEEP") (param "TOOL")))
(allow sysctl-read file-read-metadata file-map-executable)
(allow mach-lookup (global-name "com.apple.system.opendirectoryd.libinfo"))
(allow file-read* (subpath "/System/Library") (subpath "/usr/lib")
    (literal (param "TEST") (param "SWEEP") (param "TOOL") (param "ACCOUNT")
        "/" "/private" "/private/tmp" "/dev/null" "/dev/random" "/dev/urandom")
    (subpath "/dev/fd") (subpath (param "LAB")))
(allow file-read* file-write-data file-ioctl (literal (param "TTY")))
(allow file-write* (subpath (param "WRITABLE")))
"#;
    let mut cmd = Command::new("/usr/bin/sandbox-exec");
    let exe = std::env::current_exe().unwrap();
    let home = fs::canonicalize(std::env::home_dir().unwrap()).unwrap();
    let sweep = binary();

    for (name, path) in [
        ("LAB", wd.parent().unwrap()),
        ("WRITABLE", wd),
        ("TTY", tty),
        ("TEST", &exe),
        ("SWEEP", &sweep),
        ("ACCOUNT", &home),
        ("TOOL", if job.reference { Path::new(RM) } else { &sweep }),
    ] {
        cmd.arg("-D").arg(format!("{name}={}", path.display()));
    }

    cmd.args(["-p", PROFILE]).arg(exe);
    cmd
}

#[cfg(target_os = "linux")]
pub fn launcher(_: &Path, _: &Path, _: Job) -> Command {
    Command::new(std::env::current_exe().unwrap())
}

fn prove(wd: &Path) -> Option<u32> {
    let lab = wd.parent().unwrap();
    assert_eq!(lab.parent().unwrap(), parent());
    assert!(
        lab.file_name()
            .unwrap()
            .as_encoded_bytes()
            .starts_with(b"sweep-perf6a-")
    );
    assert_eq!(wd.file_name().unwrap(), "writable");
    check_volume(wd);

    #[cfg(target_os = "linux")]
    {
        use super::landlock;
        use std::os::unix::ffi::OsStrExt;
        let tty = rustix::termios::ttyname(std::io::stdout(), Vec::new()).unwrap();
        let tty = Path::new(std::ffi::OsStr::from_bytes(tty.to_bytes()));
        assert_eq!(tty.parent(), Some(Path::new("/dev/pts")));
        let abi = landlock::confine(&[wd], &[tty]).unwrap();
        landlock::prove(lab, &lab.join("outside"), wd).unwrap();
        Some(abi)
    }

    #[cfg(target_os = "macos")]
    {
        let denied = tempfile::tempfile_in(lab).unwrap_err();
        assert_eq!(denied.kind(), std::io::ErrorKind::PermissionDenied);
        let denied = fs::OpenOptions::new()
            .write(true)
            .open(lab.join("outside"))
            .unwrap_err();
        assert_eq!(denied.kind(), std::io::ErrorKind::PermissionDenied);
        drop(tempfile::tempfile_in(wd).unwrap());
        None
    }
}

pub fn run(job: Job) {
    eprintln!("STAGE grant");
    let wd = std::env::current_dir().unwrap();
    let abi = prove(&wd);
    eprintln!("STAGE fixture");
    job.shape.build(&wd);
    eprintln!("STAGE sweep");
    let mut sweep = Command::new(binary());
    sweep
        .args(["explore", "--workers", "2", "root"])
        .env_clear()
        .env("HOME", wd.join("home"))
        .env("TMPDIR", &wd)
        .env("TERM", "xterm-256color")
        .stdin(Stdio::from(rustix::io::dup(std::io::stdout()).unwrap()))
        .stderr(Stdio::from(rustix::io::dup(std::io::stdout()).unwrap()));

    let mut usage = measure(sweep, job.sample && !job.reference);

    if job.reference {
        // Only the owner of the PTY can release this barrier. No bytes
        // are interpreted as names or forwarded to the system utility.
        let mut go = [0];
        std::io::stdin().read_exact(&mut go).unwrap();
        assert_eq!(go, [1]);
        eprintln!("STAGE rm");
        assert!(fs::symlink_metadata(job.shape.first()).unwrap().is_file());
        let mut reference = Command::new(RM);
        reference
            .env_clear()
            .stdin(Stdio::null())
            .arg("-r")
            .args(job.shape.roots);
        usage = measure(reference, job.sample);

        #[cfg(target_os = "linux")]
        if job.shape.name == "links" {
            // Record the system tool version only inside the same grant.
            let version = Command::new(RM)
                .env_clear()
                .arg("--version")
                .output()
                .unwrap();
            assert!(version.status.success());
            let text = std::str::from_utf8(&version.stdout).unwrap();
            let line = text.lines().next().unwrap();
            assert!(line.starts_with("rm ") && line.len() < 100 && !line.contains('/'));
            usage["tool_version"] = json!(line);
        }
    }

    usage["landlock"] = json!(abi);
    writeln!(std::io::stderr(), "PERF6A {usage}").unwrap();
}

/// Block on just this PID. Reaping the cancelled warm-up separately keeps
/// its CPU and RSS out of the tool's accounting.
#[expect(
    clippy::zombie_processes,
    reason = "wait4 reaps this PID and collects its usage"
)]
fn measure(mut command: Command, sample: bool) -> Value {
    let (stop, rx) = std::sync::mpsc::channel::<()>();
    let start = Instant::now();
    let child = command.spawn().unwrap();
    let pid = i32::try_from(child.id()).unwrap();
    let mut status = 0;
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    let sampler = sample.then(|| std::thread::spawn(move || sample_fds(pid, rx)));

    loop {
        // SAFETY: this is our unreaped child. Both outputs point to live,
        // exclusive, correctly sized storage. No other thread waits on it.
        let waited = unsafe { libc::wait4(pid, &mut status, 0, usage.as_mut_ptr()) };

        if waited == pid {
            break;
        }

        assert_eq!(
            std::io::Error::last_os_error().kind(),
            std::io::ErrorKind::Interrupted
        );
    }

    let wall = start.elapsed();
    drop(stop);
    let fds = sampler.map(|thread| thread.join().unwrap());
    let exit = ExitStatus::from_raw(status);

    if !exit.success() {
        let code = exit.code().unwrap_or_else(|| -exit.signal().unwrap());
        eprintln!("EXIT {code}");
        panic!("child exit {status}");
    }

    // SAFETY: wait4 returned the requested PID and initialized the record.
    let usage = unsafe { usage.assume_init() };

    let micros = |v: libc::timeval| {
        u64::try_from(v.tv_sec).unwrap() * 1_000_000 + u64::try_from(v.tv_usec).unwrap()
    };

    let unit = if cfg!(target_os = "linux") { 1024 } else { 1 };

    json!({
        "user_us": micros(usage.ru_utime), "system_us": micros(usage.ru_stime),
        "rss_bytes": usage.ru_maxrss * unit, "invocation_ns": wall.as_nanos(), "fds": fds,
    })
}

fn sample_fds(pid: i32, rx: std::sync::mpsc::Receiver<()>) -> Value {
    let mut peak = 0;
    let mut samples = 0;

    loop {
        if let Some(count) = descriptors(pid) {
            peak = peak.max(count);
            samples += 1;
        }

        if rx.recv_timeout(Duration::from_millis(1))
            != Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        {
            break;
        }
    }

    json!({"samples": samples, "peak": peak})
}

#[cfg(target_os = "linux")]
fn descriptors(pid: i32) -> Option<usize> {
    let dir = std::path::PathBuf::from(format!("/proc/{pid}/fd"));
    let entries = fs::read_dir(dir)
        .ok()?
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    (!entries.is_empty()).then_some(entries.len())
}

#[cfg(target_os = "macos")]
fn descriptors(pid: i32) -> Option<usize> {
    let mut fds = [libc::proc_fdinfo {
        proc_fd: 0,
        proc_fdtype: 0,
    }; 512];
    let bytes = size_of_val(&fds) as i32;
    // SAFETY: proc_pidinfo writes at most bytes to this aligned live array.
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
        return None;
    }

    assert!(n < bytes && (n as usize).is_multiple_of(size_of::<libc::proc_fdinfo>()));
    Some(n as usize / size_of::<libc::proc_fdinfo>())
}
