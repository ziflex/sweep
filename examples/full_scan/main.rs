//! Prototype for a full local scan (study SCOPE.2, issue #59). The `sweep`
//! command has no such option. See docs/research/full-scan/README.md.
//!
//! Without options it prints which filesystems it would scan and why it
//! leaves the others out, and reads no directory. It is read-only, mounts
//! nothing, starts no program and needs no elevated access.
//!
//! ```text
//! cargo run --release --example full_scan -- [--scan | --rescan | --print0] [--workers N]
//!   --scan      scan the planned roots and report each one
//!   --rescan    then scan again while the first result is still held
//!   --print0    print only the planned roots, each followed by a NUL byte
//! ```

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod home;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod native;
// Both systems' rules, so that tests can check either on any host. A build
// for one system leaves the other's unused.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[allow(dead_code)]
mod scope;

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn main() -> std::process::ExitCode {
    prototype::main()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn main() -> std::process::ExitCode {
    eprintln!("full_scan: only macOS and Linux are supported");
    std::process::ExitCode::from(2)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod prototype {
    use crate::native::{self, Planned};
    use crate::scope::{Plan, Reason};
    use std::io::{self, Write};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::process::ExitCode;
    use sweep::platform::Provider;
    use sweep::report::{format_bytes, format_ucount, safe};
    use sweep::scanner::{self, CancelToken, Engine, ScanOptions};
    use sweep::storage::{RootStatus, ScanResult};

    #[cfg(target_os = "macos")]
    const ACCESS: &str = "macOS may ask for access to protected folders and other apps' data.";
    #[cfg(target_os = "linux")]
    const ACCESS: &str = "Linux shows no access prompts.";

    /// Unexplained boundaries to list by path. Snapshots can be numerous.
    const SHOWN: usize = 10;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mode {
        Preview,
        Print0,
        Scan { again: bool },
    }

    enum Failure {
        Usage,
        Failed(String),
    }

    impl From<io::Error> for Failure {
        fn from(e: io::Error) -> Self {
            Failure::Failed(e.to_string())
        }
    }

    pub fn main() -> ExitCode {
        match run() {
            Ok(code) => code,
            Err(Failure::Usage) => {
                eprintln!("usage: full_scan [--scan | --rescan | --print0] [--workers N]");
                ExitCode::from(2)
            }
            Err(Failure::Failed(message)) => {
                eprintln!("full_scan: {message}");
                ExitCode::from(1)
            }
        }
    }

    fn run() -> Result<ExitCode, Failure> {
        let (mode, workers) = arguments()?;
        let home = std::env::var_os("HOME");
        let planned = native::plan(home.as_deref()).map_err(Failure::Failed)?;
        let plan = &planned.plan;
        let mut out = io::stdout().lock();

        if mode == Mode::Print0 {
            // Only paths go to standard output.
            warnings(&mut io::stderr().lock(), &planned)?;

            for path in plan.paths() {
                out.write_all(path.as_os_str().as_bytes())?;
                out.write_all(b"\0")?;
            }

            return Ok(ExitCode::SUCCESS);
        }

        preview(&mut out, &planned)?;
        out.flush()?;

        let Mode::Scan { again } = mode else {
            return Ok(ExitCode::SUCCESS);
        };

        if plan.roots.is_empty() {
            return Err(Failure::Failed("no filesystem qualifies".into()));
        }

        let cancel = CancelToken::new();
        let _signals = sweep::cli::install_signals(cancel.clone(), sweep::tui::TuiSlot::new())?;
        let engine = Engine::new(provider()?, workers);
        let first = scan(&engine, plan, &cancel)?;
        results(&mut out, plan, &first)?;

        if again && !first.info().interrupted {
            let second = scan(&engine, plan, &cancel)?;
            writeln!(out, "\nRescan with the first result still held")?;
            timing(&mut out, &second)?;
        }

        // The plan describes the mounts at its start. Compare them once more:
        // the path of an unmounted volume names the directory below it.
        let later = native::plan(home.as_deref()).map_err(Failure::Failed)?.plan;

        for root in plan.lost_in(&later) {
            writeln!(
                out,
                "  changed during the scan, do not rely on its figures: {}",
                shown(&root.path)
            )?;
        }

        Ok(if first.info().interrupted {
            ExitCode::from(130)
        } else {
            ExitCode::SUCCESS
        })
    }

    fn arguments() -> Result<(Mode, usize), Failure> {
        let mut mode = Mode::Preview;
        let mut workers = scanner::default_workers();
        let mut args = std::env::args().skip(1);

        while let Some(arg) = args.next() {
            let chosen = match arg.as_str() {
                "--scan" => Mode::Scan { again: false },
                "--rescan" => Mode::Scan { again: true },
                "--print0" => Mode::Print0,
                "--workers" => {
                    workers = args
                        .next()
                        .and_then(|n| n.parse().ok())
                        .filter(|n| (1..=scanner::MAX_WORKERS).contains(n))
                        .ok_or(Failure::Usage)?;
                    continue;
                }
                _ => return Err(Failure::Usage),
            };

            if mode != Mode::Preview {
                return Err(Failure::Usage);
            }

            mode = chosen;
        }

        Ok((mode, workers))
    }

    #[cfg(target_os = "macos")]
    fn provider() -> Result<impl Provider, Failure> {
        Ok(sweep::platform::darwin::Darwin::default())
    }

    #[cfg(target_os = "linux")]
    fn provider() -> Result<impl Provider, Failure> {
        sweep::platform::linux::Linux::new().map_err(|e| Failure::Failed(e.to_string()))
    }

    fn scan<P: Provider>(
        engine: &Engine<P>,
        plan: &Plan,
        cancel: &CancelToken,
    ) -> Result<ScanResult, Failure> {
        engine
            .scan(&ScanOptions::new(plan.paths()), cancel, None)
            .map_err(|e| Failure::Failed(e.to_string()))
    }

    fn preview(out: &mut impl Write, planned: &Planned) -> io::Result<()> {
        let plan = &planned.plan;
        writeln!(out, "Full local scan (prototype, read-only)\n\nScans")?;

        for r in &plan.roots {
            writeln!(
                out,
                "  {}  {}, {}",
                shown(&r.path),
                r.fs_type,
                safe(r.device.as_bytes())
            )?;
        }

        warnings(out, planned)?;
        writeln!(out, "\nLeaves out")?;
        let mut idle = 0;

        for s in &plan.skipped {
            if s.reason == Reason::Virtual {
                idle += 1;
                continue;
            }

            let hint = if s.reason.can_be_named() {
                ". Name its path to scan it"
            } else {
                ""
            };

            writeln!(
                out,
                "  {}  {}, {}{hint}",
                shown(&s.path),
                s.fs_type,
                s.reason
            )?;
        }

        writeln!(out, "  {idle} mounts that hold no disk storage")?;
        writeln!(
            out,
            "\n{ACCESS} Folders your account cannot read count as gaps."
        )
    }

    /// What keeps this plan from standing for the whole machine.
    fn warnings(out: &mut impl Write, planned: &Planned) -> io::Result<()> {
        let plan = &planned.plan;

        if !plan.covers_root() {
            writeln!(
                out,
                "  The root filesystem is NOT included. This is not a full scan."
            )?;
        }

        if let Err(why) = &planned.home {
            writeln!(
                out,
                "  The home filesystem is not known: {why}. It gets no exception from the rules."
            )?;
        } else if let Some(home) = plan.home.as_deref().filter(|_| plan.leaves_out_home()) {
            writeln!(
                out,
                "  The home filesystem at {} is NOT included.",
                shown(home)
            )?;
        }

        match plan.unseen() {
            0 => Ok(()),
            n => writeln!(
                out,
                "  Mounts that could not be examined: {n}. What they hold is not known."
            ),
        }
    }

    fn results(out: &mut impl Write, plan: &Plan, result: &ScanResult) -> io::Result<()> {
        writeln!(out, "\nFound")?;

        for (root, record) in plan.roots.iter().zip(result.roots()) {
            let Some(node) = record.node.filter(|_| record.status == RootStatus::Scanned) else {
                // Not its own tree: gone, unreadable, or no longer a mount.
                writeln!(out, "  {}  {}", shown(&root.path), record.status.as_str())?;
                continue;
            };
            let s = result.node(node).stats();
            let bound = if s.complete() { "" } else { "at least " };
            writeln!(
                out,
                "  {}  {bound}{}, {} entries, {} unreadable, {} skipped",
                shown(&root.path),
                format_bytes(s.unique),
                format_ucount(s.entries()),
                format_ucount(s.unreadable),
                format_ucount(s.skipped)
            )?;
        }

        let missed = plan.unexplained(result);

        for path in missed.iter().take(SHOWN) {
            writeln!(
                out,
                "  {}  not measured, a separate filesystem without a mount of its own",
                shown(path)
            )?;
        }

        if missed.len() > SHOWN {
            writeln!(out, "  and {} more like it", missed.len() - SHOWN)?;
        }

        let t = result.totals();
        writeln!(
            out,
            "  Total unique {}, {} entries, {}",
            format_bytes(t.unique),
            format_ucount(t.entries()),
            if result.info().interrupted {
                "interrupted"
            } else if result.complete() && missed.is_empty() && plan.unseen() == 0 {
                "complete for these roots"
            } else {
                "with gaps"
            }
        )?;
        timing(out, result)
    }

    fn timing(out: &mut impl Write, result: &ScanResult) -> io::Result<()> {
        write!(
            out,
            "  {:.3} s with {} workers, result {}",
            result.info().duration.as_secs_f64(),
            result.info().workers,
            format_bytes(result.memory_usage().total() as u64)
        )?;

        match peak_memory() {
            Some(bytes) => writeln!(out, ", peak memory {}", format_bytes(bytes)),
            None => writeln!(out),
        }
    }

    /// The process's largest resident size so far. macOS has no equivalent
    /// file: measure the process from outside with `/usr/bin/time -l`.
    fn peak_memory() -> Option<u64> {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let line = status.lines().find_map(|l| l.strip_prefix("VmHWM:"))?;
        let kib: u64 = line.trim().strip_suffix(" kB")?.parse().ok()?;
        kib.checked_mul(1024)
    }

    fn shown(path: &Path) -> String {
        safe(path.as_os_str().as_bytes())
    }
}
