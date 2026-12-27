//! Prototype for a full local scan (study SCOPE.2, issue #59). The `sweep`
//! command has no such option. See docs/research/full-scan/README.md.
//!
//! Without options it prints which filesystems it would scan and why it
//! leaves the others out, and reads no directory. It is read-only, mounts
//! nothing, starts no program and needs no elevated access.
//!
//! ```text
//! cargo run --release --example full_scan -- [--scan | --rescan | --print0] [--evidence] [--workers N]
//!   --scan      scan the planned roots and report each one
//!   --rescan    then scan again while the first result is still held
//!   --print0    print only the planned roots, each followed by a NUL byte
//!   --evidence  print exact figures as JSON for this study's measurements
//! ```
//!
//! Exit codes: 0 when every pass read the planned roots, 1 when a root
//! changed, could not be confirmed or anything else failed, 2 for a usage
//! error and 130 when either pass was interrupted.

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod evidence;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod home;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod native;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod pass;
// Both systems' rules, so that tests can check either on any host. A build
// for one system leaves the other's unused.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[allow(dead_code)]
mod names;
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[allow(dead_code)]
mod plan;
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[allow(dead_code)]
mod scope;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod text;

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
    use crate::evidence;
    use crate::native;
    use crate::pass::{self, Outcome};
    use crate::text;
    use std::io::{self, Write};
    use std::process::ExitCode;
    use sweep::platform::Provider;
    use sweep::scanner::{self, CancelToken, Engine, ScanError};

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mode {
        Preview,
        Print0,
        Scan { again: bool },
    }

    struct Options {
        mode: Mode,
        evidence: bool,
        workers: usize,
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

    impl From<ScanError> for Failure {
        fn from(e: ScanError) -> Self {
            Failure::Failed(e.to_string())
        }
    }

    pub fn main() -> ExitCode {
        match run() {
            Ok(code) => code,
            Err(Failure::Usage) => {
                eprintln!(
                    "usage: full_scan [--scan | --rescan | --print0] [--evidence] [--workers N]"
                );
                ExitCode::from(2)
            }
            Err(Failure::Failed(message)) => {
                eprintln!("full_scan: {message}");
                ExitCode::from(1)
            }
        }
    }

    fn run() -> Result<ExitCode, Failure> {
        let options = arguments()?;
        let home = std::env::var_os("HOME");
        let planned = native::plan(home.as_deref()).map_err(Failure::Failed)?;
        let plan = &planned.plan;
        let mut out = io::stdout().lock();

        if options.mode == Mode::Print0 {
            text::print0(&mut out, &mut io::stderr().lock(), &planned)?;
            return Ok(ExitCode::SUCCESS);
        }

        if !options.evidence {
            text::preview(&mut out, &planned)?;
            out.flush()?;
        }

        let Mode::Scan { again } = options.mode else {
            if options.evidence {
                writeln!(out, "{}", evidence::document(&planned, &[]))?;
            }

            return Ok(ExitCode::SUCCESS);
        };

        if plan.roots.is_empty() {
            return Err(Failure::Failed("no filesystem qualifies".into()));
        }

        let cancel = CancelToken::new();
        let _signals = sweep::cli::install_signals(cancel.clone(), sweep::tui::TuiSlot::new())?;
        let engine = Engine::new(provider()?, options.workers);

        // Mounts that cannot be read again confirm no root.
        let replan = || {
            native::plan(home.as_deref())
                .map(|p| p.plan)
                .unwrap_or_default()
        };

        let mut shown = 0;
        let passes = pass::run(&engine, plan, replan, &cancel, again, |pass| {
            shown += 1;

            if options.evidence {
                Ok(())
            } else {
                text::results(&mut out, plan, pass, shown).map_err(Failure::from)
            }
        })?;

        if options.evidence {
            writeln!(out, "{}", evidence::document(&planned, &passes))?;
        }

        let outcome = Outcome::of(&passes);

        match outcome {
            Outcome::AsPlanned => {}
            Outcome::Changed => {
                eprintln!(
                    "full_scan: a planned filesystem changed or could not be confirmed. No total."
                );
            }
            Outcome::Interrupted => {
                eprintln!("full_scan: interrupted in pass {}", passes.len());
            }
        }

        Ok(ExitCode::from(outcome.exit_code()))
    }

    fn arguments() -> Result<Options, Failure> {
        let mut options = Options {
            mode: Mode::Preview,
            evidence: false,
            workers: scanner::default_workers(),
        };
        let mut args = std::env::args().skip(1);

        while let Some(arg) = args.next() {
            let chosen = match arg.as_str() {
                "--scan" => Mode::Scan { again: false },
                "--rescan" => Mode::Scan { again: true },
                "--print0" => Mode::Print0,
                "--evidence" => {
                    options.evidence = true;
                    continue;
                }
                "--workers" => {
                    options.workers = args
                        .next()
                        .and_then(|n| n.parse().ok())
                        .filter(|n| (1..=scanner::MAX_WORKERS).contains(n))
                        .ok_or(Failure::Usage)?;
                    continue;
                }
                _ => return Err(Failure::Usage),
            };

            if options.mode != Mode::Preview {
                return Err(Failure::Usage);
            }

            options.mode = chosen;
        }

        if options.evidence && options.mode == Mode::Print0 {
            return Err(Failure::Usage);
        }

        Ok(options)
    }

    #[cfg(target_os = "macos")]
    fn provider() -> Result<impl Provider, Failure> {
        Ok(sweep::platform::darwin::Darwin::default())
    }

    #[cfg(target_os = "linux")]
    fn provider() -> Result<impl Provider, Failure> {
        sweep::platform::linux::Linux::new().map_err(|e| Failure::Failed(e.to_string()))
    }
}
