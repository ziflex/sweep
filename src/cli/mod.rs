//! Command-line interface: wires clap commands to the scanner, the target
//! registry and the report layer. It contains no business logic of its own:
//! commands scan, build a report view model and render it, so a future TUI
//! can reuse the same pieces.
//!
//! Everything the commands need from the outside world is injected through
//! [`Deps`], so the whole CLI runs in-process against the in-memory
//! filesystem in tests.

mod probes;
mod progress;
mod routes;

pub use probes::Probes;

use routes::{command, gate};

use crate::platform::{ErrClass, FsError, Platform, Provider, Volume};
use crate::report::{self, Meta, Options, RootLabel, SortKey, TextOptions};
use crate::scanner::{self, CancelToken, Engine, Exclude, ScanError, ScanOptions};
use crate::storage::{RootStatus, ScanResult};
use crate::targets::{self, Presence};
use clap::parser::ValueSource;
use clap::{Args, FromArgMatches, Parser, Subcommand};
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

/// Exit codes.
pub const EXIT_OK: i32 = 0;
pub const EXIT_ERROR: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_INTERRUPTED: i32 = 130;

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub use crate::platform::signals::Listener as SignalListener;

/// Register once at process startup. Only the listener thread touches
/// `repeated`. Keyboard Ctrl+C in raw mode stays in the input loop.
/// Hold the returned listener until exit: dropping it leaves SIGINT,
/// SIGTERM and SIGHUP ignored ([`SignalListener`]).
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub fn install_signals(
    cancel: CancelToken,
    slot: Arc<crate::tui::TuiSlot>,
) -> std::io::Result<SignalListener> {
    let mut repeated = false;
    crate::platform::signals::listen(move || {
        // Decide before waking the UI so this signal cannot force the
        // report wait that its own cancellation just started.
        let action = slot.on_signal(repeated);
        repeated = true;
        cancel.cancel();
        if let crate::tui::terminal::Signal::Exit(forced) = action {
            report_before_exit(forced);
            std::process::exit(EXIT_INTERRUPTED);
        }
    })
}

/// The interrupted thread may own stderr, or its reader may have stopped.
/// Only a forced exit starts this one writer. Never join it on the way out.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn report_before_exit(forced: crate::tui::terminal::Forced) {
    if forced.summary.is_none() && forced.diagnostics.is_empty() {
        return;
    }

    let (done, finished) = crossbeam_channel::bounded::<()>(0);
    let writer = std::thread::Builder::new()
        .name("sweep-exit-report".into())
        .spawn(move || {
            let mut err = std::io::stderr().lock();
            write_forced_exit(&forced, &mut err);
            let _ = err.flush();
            drop(done);
        });

    if writer.is_ok() {
        let _ = finished.recv_timeout(crate::tui::terminal::RESTORE_WAIT);
    }
}

/// Writes what only a forced exit can still report: the Sweep summary no
/// session will deliver, then the internal errors recorded while the
/// session ran. A terminal that could not be restored is one of them.
fn write_forced_exit(forced: &crate::tui::terminal::Forced, err: &mut dyn Write) {
    if let Some(summary) = &forced.summary {
        let _ = writeln!(err, "{summary}");
    }

    write_recovered(&forced.diagnostics, err);
}

/// One line per internal error a session recorded and survived.
fn write_recovered(diagnostics: &[String], err: &mut dyn Write) {
    for m in diagnostics {
        let _ = writeln!(err, "sweep: recovered internal error: {m}");
    }
}

/// Build description.
#[derive(Debug, Clone, Default)]
pub struct Version {
    pub version: String,
    pub commit: String,
    pub date: String,
    pub rustc: String,
}

/// Creates the filesystem provider; receives the hidden
/// `--metadata-backend` value, if given.
pub type ProviderFactory<'a, P> = dyn Fn(Option<&str>) -> Result<P, ProviderError> + 'a;

/// Why the provider could not be created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    /// The `--metadata-backend` value is not accepted (exit 2).
    Usage(String),
    /// The kernel lacks an interface the provider requires (exit 1).
    Unavailable(String),
}

/// Environment lookup (shared with target discovery on the worker pool).
pub type GetEnv = Arc<dyn Fn(&str) -> Option<std::ffi::OsString> + Send + Sync>;
/// Configuration file reader (see [`targets::ReadConfig`]).
pub type ReadFile = Arc<targets::ReadConfig<'static>>;
/// Tool query runner, used only with `--probe`.
pub type Probe = Arc<targets::DiscoveryProbe>;
/// Volume of a path (`statfs`); shared because the explorer looks volumes
/// up on the worker pool.
pub type VolumeOf = Arc<dyn Fn(&Path) -> Result<Volume, FsError> + Send + Sync>;

/// The injectable environment of the CLI.
///
/// The functions used by target discovery are shared (`Arc`) because
/// discovery runs as a cancellable task on the engine's worker pool.
pub struct Deps<'a, P: Provider> {
    /// The conventions this run follows: routes, help, registry, notes.
    pub platform: Platform,
    pub provider: &'a ProviderFactory<'a, P>,
    pub stdout: &'a mut dyn Write,
    pub stderr: &'a mut dyn Write,
    pub getenv: GetEnv,
    pub read_file: ReadFile,
    pub home: crate::Home,
    pub version: Version,
    /// The wall clock. Read when a report is built, so `generated_at`
    /// never precedes the scan it describes, and once when the explorer
    /// starts.
    pub now: &'a dyn Fn() -> SystemTime,
    /// Tool queries, used only with `--probe`.
    pub probe: Probe,
    /// Draw the progress line (stderr is an interactive terminal).
    pub progress: bool,
    pub cancel: CancelToken,
    pub volume_of: VolumeOf,
    pub important_capacity: Option<crate::platform::ImportantCapacity>,
    pub volumes: &'a dyn Fn() -> Result<Vec<Volume>, FsError>,
    /// stdin and stdout are an interactive terminal (`TERM` is not `dumb`):
    /// bare `sweep` opens the explorer, and `sweep explore` can run.
    pub interactive: bool,
    /// Holds the explorer's terminal session while it runs, so that a
    /// forced exit on a second signal can restore the terminal first.
    pub tui: Arc<crate::tui::TuiSlot>,
    /// A duplicate of the descriptor of the terminal the explorer draws on
    /// (standard output); used only by `explore`. Restoration writes go
    /// there, never to a possibly redirected standard error.
    pub terminal_fd: &'a dyn Fn() -> std::io::Result<std::os::fd::OwnedFd>,
}

impl<P: Provider> std::fmt::Debug for Deps<'_, P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Deps")
            .field("platform", &self.platform)
            .field("home", &self.home)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

const WORKER_HELP: &str =
    "Maximum concurrent directory reads, up to 256 (0 = automatic, available CPUs clamped to 1–8)";

const NO_THEME_HELP: &str = "Use your terminal’s colors instead of Sweep’s theme.";

const HOME_HELP: &str = "Use your home directory instead of the default targets (same as naming ~)";

const LONG_ABOUT: &str =
    "sweep measures where storage goes on macOS. Reports are read-only. Only an explicitly confirmed interactive Sweep permanently deletes selected entries.

On an interactive terminal, sweep opens the explorer on the default targets
(caches, logs, package managers, Xcode, AI tool data, ...). Midnight is the
default theme. When output is redirected, or with report options such as
--json or --depth, it prints the report instead (same as 'sweep scan').
'sweep --home' covers your whole home directory instead of the default targets.
'sweep explore PATH...' explores directories you name; 'sweep scan PATH...'
reports on them.";

#[derive(Debug, Parser)]
#[command(
    name = "sweep",
    about = "Storage analysis and interactive cleanup for developer machines",
    long_about = LONG_ABOUT,
    after_help = "Examples:
  sweep
  sweep --home
  sweep --no-theme
  sweep --json",
    disable_version_flag = true,
    args_conflicts_with_subcommands = true
)]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
    #[arg(long, help = NO_THEME_HELP)]
    no_theme: bool,
    #[command(flatten)]
    scan: ScanArgs,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Explore default targets or the given directories interactively
    #[command(after_help = "Examples:
  sweep explore
  sweep explore --home
  sweep explore --home --newer-than 1w
  sweep explore ~/Downloads --age-source tree --newer-than 7d --min-size 100MiB
  sweep explore ~/Developer
  sweep explore --no-theme ~/Developer
  sweep explore ~/Developer ~/.codex ~/.claude
  sweep explore ~ --workers 8 --exclude node_modules

Keys: arrows/hjkl navigate, Enter opens, Space selects, m switches the measure.
O changes scan scope, / filters names, f sets filters, F searches, s sorts,
I focuses Details, ? shows all keys, q quits. W reviews marked entries
for permanent deletion with explicit confirmation. Requires an interactive terminal.")]
    Explore {
        #[command(flatten)]
        args: ExploreArgs,
        #[arg(conflicts_with = "home")]
        paths: Vec<PathBuf>,
    },
    /// Scan default targets or the given directories
    #[command(after_help = "Examples:
  sweep scan
  sweep scan --home
  sweep scan ~/Developer ~/.cache
  sweep scan ~/Library/Caches --depth 3 --top 30
  sweep scan --min-size 100MB --json
  sweep scan ~/Downloads --sort tree-modified --depth 1
  sweep scan ~/Downloads --older-than 7d --newer-than 30d --depth 2 --json")]
    Scan {
        #[command(flatten)]
        args: ScanArgs,
        #[arg(conflicts_with = "home")]
        paths: Vec<PathBuf>,
    },
    /// Find the largest files (default: your home directory)
    #[command(after_help = "Examples:
  sweep files ~/Downloads --older-than 30d --min-size 100MiB --top 20
  sweep files ~/Developer --top 20 --sort logical")]
    #[command(mut_arg("probe", |arg| arg.help("Accepted for compatibility only. This flag has no effect on files and runs no tools.")))]
    Files {
        #[command(flatten)]
        age: AgeArgs,
        /// Only files with at least this allocated size
        #[arg(long, default_value = "100MB")]
        min_size: String,
        /// Maximum files listed (0 = unlimited)
        #[arg(long, default_value_t = 50, allow_negative_numbers = true)]
        top: i64,
        #[command(flatten)]
        common: Traversal,
        paths: Vec<PathBuf>,
    },
    /// Recognize development artifacts, tool data and caches, with evidence
    #[command(
        long_about = "Scan directories (default: your home directory), then classify what was found:
which tool or ecosystem an entry belongs to, what role it plays and how sure that is.
Labels come from registered locations, documented layouts, project markers
(Cargo.toml, package.json, ...) and naming conventions, always with the evidence;
classification uses scanned metadata. Discovery can read configuration files
and --probe allows external tool queries.

Sizes are exact for what was scanned. Each entry's own bytes are counted in exactly one group,
so the groups plus the unclassified storage add up to the scan total.
A label says what something is, never whether it may be deleted.",
        after_help = "Examples:
  sweep artifacts ~/Developer
  sweep artifacts ~ --ecosystem rust,node --min-size 500MB
  sweep artifacts ~/Developer --group-by kind --json
  sweep artifacts ~ --unclassified --min-size 1GB

Ecosystems: codex, claude, rust, go, node, jvm, python, cpp, apple, homebrew,
testing, ide, git, macos, personal, cloud, generic. Kinds: build, cache,
dependency, toolchain, log, session, history, config, credentials, memory,
plugin, temp, output, workspace, state, app-data, backup, mail, messages,
cloud, documents, project, source, repository, platform, home."
    )]
    Artifacts {
        /// Only these ecosystems (comma-separated or repeated)
        #[arg(long, value_delimiter = ',')]
        ecosystem: Vec<String>,
        /// Only these artifact kinds (comma-separated or repeated)
        #[arg(long, value_delimiter = ',')]
        kind: Vec<String>,
        /// Hide artifacts with allocated size below this (e.g. 100MB); unreadable ones stay
        #[arg(long)]
        min_size: Option<String>,
        /// Show where storage that no rule describes sits, instead of the artifacts
        #[arg(long)]
        unclassified: bool,
        /// Partition of the summary: ecosystem, kind, location or confidence
        #[arg(long, default_value = "ecosystem")]
        group_by: String,
        /// Maximum rows listed (0 = unlimited)
        #[arg(long, default_value_t = 20, allow_negative_numbers = true)]
        top: i64,
        #[command(flatten)]
        common: Traversal,
        paths: Vec<PathBuf>,
    },
    /// Assess potential whole-artifact cleanup units (read-only)
    #[command(
        after_help = "With no paths, scans your home directory. Only recognized Cargo build output
can be a potential cleanup unit. Diagnostic counts cover the full plan.
Detailed rows prioritize potential units, then blocked and excluded profile units.
Review still requires live qualification."
    )]
    Plan {
        /// Hide small measured rows (incomplete and competing views stay visible)
        #[arg(long)]
        min_size: Option<String>,
        /// Maximum rows listed (0 = unlimited)
        #[arg(long, default_value_t = 20, allow_negative_numbers = true)]
        top: i64,
        #[command(flatten)]
        input: ScanInput,
        #[arg(value_name = "PATH")]
        paths: Vec<PathBuf>,
    },
    /// List the recognized scan targets and whether they exist
    Targets {
        /// Machine-readable JSON on stdout
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        probe: ProbeArgs,
    },
    /// Report volume capacity and free space
    #[command(
        long_about = "Report free space, capacity and usage for the volume containing each path.
Without arguments: the volume holding your home directory plus external local volumes.

Free now is the filesystem reading. macOS may also count space it can free automatically, such as cached data.
An estimate for important writes already includes Free now. JSON v1 keeps the filesystem reading in available_bytes."
    )]
    Disk {
        /// Machine-readable JSON on stdout
        #[arg(long)]
        json: bool,
        paths: Vec<PathBuf>,
    },
    /// Print version information
    Version,
}

#[derive(Debug, Args)]
struct AgeArgs {
    /// Modification time strictly before scan start minus AGE (e.g. 12h, 30d, 2w)
    #[arg(long, value_name = "AGE")]
    older_than: Option<String>,
    /// Strictly after scan start minus AGE. Use whole positive hours, 24h days or 7d weeks.
    /// With both bounds, --older-than must be shorter than --newer-than.
    #[arg(long, value_name = "AGE")]
    newer_than: Option<String>,
}

impl AgeArgs {
    fn parse(&self) -> Result<report::AgeFilter, Fail> {
        report::AgeFilter::parse(self.older_than.as_deref(), self.newer_than.as_deref())
            .map_err(|error| usage(format!("--older-than / --newer-than: {error}")))
    }
}

#[derive(Debug, Args)]
struct TreeAgeArgs {
    #[command(flatten)]
    bounds: AgeArgs,
    /// Use the entry's own modification time or the latest observed in its tree.
    /// A partial tree can prove recent activity but cannot prove an older age.
    #[arg(long, default_value = "entry", value_parser = ["entry", "tree"])]
    age_source: String,
}

impl TreeAgeArgs {
    fn parse(&self) -> Result<report::AgeFilter, Fail> {
        let source = if self.age_source == "tree" {
            report::AgeSource::Tree
        } else {
            report::AgeSource::Entry
        };

        Ok(self.bounds.parse()?.with_source(source))
    }
}

#[derive(Debug, Args)]
struct ScanArgs {
    #[command(flatten)]
    age: TreeAgeArgs,
    #[arg(long, help = HOME_HELP)]
    home: bool,
    /// Levels of subdirectories to show under each location (default 1 for paths and --home, 0 for default targets)
    #[arg(long, allow_negative_numbers = true)]
    depth: Option<i64>,
    /// Hide entries with allocated size below this (e.g. 100MB, 1.5GiB)
    #[arg(long)]
    min_size: Option<String>,
    /// Maximum entries shown per directory (0 = unlimited)
    #[arg(long, default_value_t = 20, allow_negative_numbers = true)]
    top: i64,
    #[command(flatten)]
    common: Traversal,
}

#[derive(Debug, Args)]
struct Traversal {
    /// Sort by allocated or logical size
    #[arg(long, default_value = "allocated")]
    sort: String,
    #[command(flatten)]
    input: ScanInput,
    #[command(flatten)]
    probe: ProbeArgs,
    /// Print timing and memory figures to stderr
    #[arg(long, hide = true)]
    timings: bool,
}

#[derive(Debug, Args)]
struct ScanInput {
    /// Machine-readable JSON on stdout (schema: docs/json-output.md)
    #[arg(long)]
    json: bool,
    /// Exclude entries matching a glob (repeatable); patterns containing '/' match the full path
    #[arg(long)]
    exclude: Vec<String>,
    /// Descend into other filesystems
    #[arg(long)]
    cross_devices: bool,
    /// Not available: symbolic links are never followed (deferred)
    #[arg(long, hide = true)]
    follow_symlinks: bool,
    #[arg(long, help = WORKER_HELP, default_value_t = 0, allow_negative_numbers = true)]
    workers: i64,
    /// Disable the progress line on stderr
    #[arg(long)]
    no_progress: bool,
    /// Metadata backend: fstatat or bulk (getattrlistbulk)
    #[arg(long, hide = true)]
    metadata_backend: Option<String>,
}

#[derive(Debug, Args)]
struct ExploreArgs {
    #[command(flatten)]
    age: TreeAgeArgs,
    #[arg(long, help = HOME_HELP)]
    home: bool,
    #[arg(long, help = NO_THEME_HELP)]
    no_theme: bool,
    /// Initial order: allocated or logical size, or tree-modified (newest first, allocated size)
    #[arg(long, default_value = "allocated")]
    sort: String,
    /// Initially hide entries smaller than this (e.g. 100MB); f changes it
    #[arg(long)]
    min_size: Option<String>,
    /// Exclude entries matching a glob (repeatable); patterns containing '/' match the full path
    #[arg(long)]
    exclude: Vec<String>,
    /// Descend into other filesystems
    #[arg(long)]
    cross_devices: bool,
    /// Not available: symbolic links are never followed (deferred)
    #[arg(long, hide = true)]
    follow_symlinks: bool,
    #[arg(long, help = WORKER_HELP, default_value_t = 0, allow_negative_numbers = true)]
    workers: i64,
    #[command(flatten)]
    probe: ProbeArgs,
    /// Metadata backend: fstatat or bulk (getattrlistbulk)
    #[arg(long, hide = true)]
    metadata_backend: Option<String>,
}

/// What `scan` and `explore` cover. Home is its own case so that it can
/// never be mistaken for the empty path list that selects the defaults.
#[derive(Clone, Copy)]
enum Selection<'x> {
    Defaults,
    Home,
    Paths(&'x [PathBuf]),
}

impl<'x> Selection<'x> {
    /// The parser has already refused `--home` together with paths.
    fn new(home: bool, paths: &'x [PathBuf]) -> Self {
        if home {
            Self::Home
        } else if paths.is_empty() {
            Self::Defaults
        } else {
            Self::Paths(paths)
        }
    }

    fn is_default(self) -> bool {
        matches!(self, Self::Defaults)
    }
}

/// Explorer settings shared by `sweep explore` and bare `sweep`.
struct Launch<'x> {
    age: &'x TreeAgeArgs,
    no_theme: bool,
    sort: &'x str,
    min_size: Option<&'x str>,
    exclude: &'x [String],
    cross_devices: bool,
    follow_symlinks: bool,
    workers: i64,
    probe: bool,
    metadata_backend: Option<&'x str>,
}

#[derive(Debug, Args)]
struct ProbeArgs {
    /// Ask go/npm/brew for their locations (runs those tools; off by default)
    #[arg(long)]
    probe: bool,
    /// Accepted for compatibility; probing is off by default
    #[arg(long, hide = true)]
    no_probe: bool,
}

impl ProbeArgs {
    fn enabled(&self) -> bool {
        self.probe && !self.no_probe
    }
}

/// Why a command stopped before it had an outcome.
enum Fail {
    /// Usage error: message, exit 2.
    Usage(String),
    /// Error with a message and an exit code.
    Exit(i32, String),
}

impl From<crate::home::Unavailable> for Fail {
    fn from(error: crate::home::Unavailable) -> Self {
        Fail::Exit(EXIT_ERROR, error.to_string())
    }
}

impl From<ProviderError> for Fail {
    fn from(e: ProviderError) -> Fail {
        match e {
            ProviderError::Usage(m) => Fail::Usage(m),
            ProviderError::Unavailable(m) => Fail::Exit(EXIT_ERROR, m),
        }
    }
}

// A scan can produce output and still be interrupted or have a missing
// root. Keep its status independent of when the writer reports an error.
struct Outcome {
    code: i32,
    write: io::Result<()>,
}

impl Outcome {
    fn output(write: io::Result<()>) -> Self {
        Self {
            code: EXIT_OK,
            write,
        }
    }

    fn status(code: i32) -> Self {
        Self {
            code,
            write: Ok(()),
        }
    }

    fn complete(self, stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
        // Always flush. A failed write may leave buffered bytes, so a
        // second error here must not repeat or replace the first one.
        let flush = stdout.flush();

        for (action, result) in [("write", self.write), ("flush", flush)] {
            if let Err(error) = result
                && error.kind() != io::ErrorKind::BrokenPipe
            {
                let _ = writeln!(stderr, "sweep: failed to {action} stdout: {error}");
                return if self.code == EXIT_OK {
                    EXIT_ERROR
                } else {
                    self.code
                };
            }
        }

        self.code
    }
}

type Res = Result<Outcome, Fail>;

fn usage(msg: impl Into<String>) -> Fail {
    Fail::Usage(msg.into())
}

/// Run the CLI without the program name, flush stdout and return the exit status.
pub fn run<P: Provider>(d: &mut Deps<'_, P>, args: &[OsString]) -> i32 {
    run_with_shutdown(d, args, || {})
}

/// Drain the binary's probes after the command has settled its status
/// (shutdown cancels the shared token) and before a possibly blocking flush.
pub fn run_with_shutdown<P: Provider>(
    d: &mut Deps<'_, P>,
    args: &[OsString],
    shutdown: impl FnOnce(),
) -> i32 {
    let outcome = execute(d, args);
    shutdown();
    outcome.complete(d.stdout, d.stderr)
}

fn execute<P: Provider>(d: &mut Deps<'_, P>, args: &[OsString]) -> Outcome {
    let argv = std::iter::once(OsString::from("sweep")).chain(args.iter().cloned());
    let parsed = command(d.platform)
        .try_get_matches_from(argv)
        .and_then(|m| Cli::from_arg_matches(&m).map(|c| (c, m)));
    let (cli, matches) = match parsed {
        Ok(c) => c,
        Err(e) => {
            let code = e.exit_code();
            let text = e.render().to_string();

            if code == 0 {
                return Outcome::output(write!(d.stdout, "{text}"));
            }

            let _ = write!(d.stderr, "{text}");
            return Outcome::status(EXIT_USAGE);
        }
    };

    match gate(d.platform, &cli).and_then(|()| dispatch(d, cli, &matches)) {
        Ok(outcome) => outcome,
        Err(Fail::Usage(m)) => {
            let _ = writeln!(d.stderr, "sweep: {m}\nRun 'sweep --help' for usage.");
            Outcome::status(EXIT_USAGE)
        }
        Err(Fail::Exit(code, m)) => {
            let _ = writeln!(d.stderr, "sweep: {m}");
            Outcome::status(code)
        }
    }
}

fn dispatch<P: Provider>(d: &mut Deps<'_, P>, cli: Cli, matches: &clap::ArgMatches) -> Res {
    match cli.cmd {
        None if d.interactive && !report_requested(&cli.scan, matches) => {
            let a = &cli.scan;
            run_explore(
                d,
                &Launch {
                    age: &a.age,
                    no_theme: cli.no_theme,
                    sort: &a.common.sort,
                    min_size: a.min_size.as_deref(),
                    exclude: &a.common.input.exclude,
                    cross_devices: a.common.input.cross_devices,
                    follow_symlinks: a.common.input.follow_symlinks,
                    workers: a.common.input.workers,
                    probe: a.common.probe.enabled(),
                    metadata_backend: a.common.input.metadata_backend.as_deref(),
                },
                Selection::new(a.home, &[]),
            )
        }
        None => run_scan(d, &cli.scan, Selection::new(cli.scan.home, &[])),
        Some(Cmd::Explore { args, paths }) => run_explore(
            d,
            &Launch {
                age: &args.age,
                no_theme: args.no_theme,
                sort: &args.sort,
                min_size: args.min_size.as_deref(),
                exclude: &args.exclude,
                cross_devices: args.cross_devices,
                follow_symlinks: args.follow_symlinks,
                workers: args.workers,
                probe: args.probe.enabled(),
                metadata_backend: args.metadata_backend.as_deref(),
            },
            Selection::new(args.home, &paths),
        ),
        Some(Cmd::Scan { args, paths }) => run_scan(d, &args, Selection::new(args.home, &paths)),
        Some(Cmd::Files {
            age,
            min_size,
            top,
            common,
            paths,
        }) => run_files(d, &min_size, top, &common, &paths, age.parse()?),
        Some(Cmd::Artifacts {
            ecosystem,
            kind,
            min_size,
            unclassified,
            group_by,
            top,
            common,
            paths,
        }) => run_artifacts(
            d,
            &ArtifactArgs {
                ecosystem: &ecosystem,
                kind: &kind,
                min_size: min_size.as_deref(),
                unclassified,
                group_by: &group_by,
                top,
            },
            &common,
            &paths,
        ),
        Some(Cmd::Plan {
            min_size,
            top,
            input,
            paths,
        }) => run_plan(d, &input, &paths, min_size.as_deref(), top),
        Some(Cmd::Targets { json, probe }) => run_targets(d, json, &probe),
        Some(Cmd::Disk { json, paths }) => run_disk(d, json, &paths),
        Some(Cmd::Version) => Ok(Outcome::output(run_version(d))),
    }
}

impl<P: Provider> Deps<'_, P> {
    /// Resolve the whole request before the first provider or terminal call.
    /// The default targets still need a home, but their roots are only known
    /// after discovery, so they resolve to an empty vector here.
    fn roots(&self, selection: Selection<'_>) -> Result<Vec<PathBuf>, Fail> {
        match selection {
            Selection::Defaults => {
                self.home.require()?;
                Ok(Vec::new())
            }
            Selection::Home => Ok(vec![self.home.require()?.to_owned()]),
            Selection::Paths(paths) => paths
                .iter()
                .map(|p| self.home.expand(p).map_err(Fail::from))
                .collect(),
        }
    }

    fn roots_or_home(&self, paths: &[PathBuf]) -> Result<Vec<PathBuf>, Fail> {
        self.roots(Selection::new(paths.is_empty(), paths))
    }

    fn version_string(&self) -> String {
        if self.version.version.is_empty() {
            "dev".into()
        } else {
            self.version.version.clone()
        }
    }

    fn meta(&self) -> Meta {
        Meta::new(self.version_string(), (self.now)())
    }

    fn text_options(&self) -> TextOptions {
        TextOptions {
            home: self.home.path().map(Path::to_owned),
        }
    }

    /// Target discovery (environment, configuration files and, with
    /// `--probe`, tool queries) as a task on the engine's pool, so that a
    /// configuration read or probe that blocks cannot prevent cancellation.
    fn resolve_targets(
        &self,
        engine: &Engine<P>,
        probe: bool,
    ) -> Result<targets::Resolution, Fail> {
        let platform = self.platform;
        let home = self.home.clone();
        let getenv = self.getenv.clone();
        let read_file = self.read_file.clone();
        let probe_fn = probe.then(|| self.probe.clone());
        let cancel = self.cancel.clone();
        engine
            .run_blocking(&self.cancel, move || {
                targets::resolve_discovery(
                    platform,
                    home,
                    &*getenv,
                    &*read_file,
                    probe_fn.as_deref(),
                    &|| cancel.is_cancelled(),
                )
            })
            .map_err(|e| match e {
                ScanError::Interrupted => Fail::Exit(
                    EXIT_INTERRUPTED,
                    "interrupted during target discovery".into(),
                ),
                e => Fail::Exit(EXIT_ERROR, e.to_string()),
            })
    }

    /// One diagnostic naming the targets whose settings discovery could not
    /// read. Their paths are fallbacks, so the command still succeeds, but
    /// it must not look as if those settings had been honoured.
    fn note_discovery_gaps(&mut self, resolved: &targets::Resolution) {
        self.write_fallbacks(&resolved.evidence.fallbacks);
    }

    fn write_fallbacks(&mut self, gaps: &[targets::TargetGap]) {
        const LISTED: usize = 5;
        let ids: Vec<String> = gaps
            .iter()
            .map(|gap| format!("{}: {}", gap.id, gap.reason.as_str()))
            .collect();

        if ids.is_empty() {
            return;
        }

        let mut names = ids[..ids.len().min(LISTED)].join(", ");

        if ids.len() > LISTED {
            names.push_str(&format!(" and {} more", ids.len() - LISTED));
        }

        // A failed diagnostic write cannot change what the command found.
        let _ = writeln!(
            self.stderr,
            "sweep: could not read the settings of {} ({names}): their paths are fallbacks.",
            if ids.len() == 1 {
                "1 target".to_owned()
            } else {
                format!("{} targets", ids.len())
            },
        );
    }

    fn emit<T: serde::Serialize>(
        &mut self,
        v: &T,
        json: bool,
        text: impl FnOnce(&T, &mut dyn Write, &TextOptions) -> io::Result<()>,
    ) -> io::Result<()> {
        let opts = self.text_options();

        if json {
            report::write_json(&mut *self.stdout, v)
        } else {
            text(v, &mut *self.stdout, &opts)
        }
    }
}

/// Bare `sweep` prints the report instead of opening the explorer when an
/// option that only makes sense for the report was given.
fn report_requested(a: &ScanArgs, m: &clap::ArgMatches) -> bool {
    a.common.input.json
        || a.depth.is_some()
        || a.common.input.no_progress
        || a.common.timings
        || m.value_source("top") == Some(ValueSource::CommandLine)
}

/// Message for `sweep explore` without a capable terminal.
pub const EXPLORE_NEEDS_TERMINAL: &str = "'explore' needs an interactive terminal (stdin and stdout must be a TTY and TERM must not be dumb); use 'sweep scan' for a report or 'sweep scan --json' for machine-readable output";

fn explorer_theme(getenv: &GetEnv, no_theme: bool) -> crate::tui::Theme {
    use crate::tui::Theme;
    if getenv("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        return Theme::Mono;
    }
    if no_theme {
        return Theme::Terminal;
    }
    match getenv("SWEEP_THEME").unwrap_or_default().to_str() {
        Some("" | "midnight") => Theme::Midnight,
        Some("paper") => Theme::Paper,
        Some("mono") => Theme::Mono,
        _ => Theme::Terminal,
    }
}

fn run_explore<P: Provider>(d: &mut Deps<'_, P>, l: &Launch<'_>, selection: Selection<'_>) -> Res {
    use crate::tui::Scope;
    use crate::tui::state::{Measure, Sort};

    if l.follow_symlinks {
        return Err(usage(
            "--follow-symlinks is not available in this release: symbolic links are never followed",
        ));
    }

    let age = l.age.parse()?;
    let workers = worker_count(l.workers)?;

    let (measure, sort) = match l.sort.parse::<SortKey>().map_err(Fail::Usage)? {
        SortKey::Allocated => (Measure::Allocated, Sort::default()),
        SortKey::Logical => (Measure::Logical, Sort::default()),
        SortKey::TreeModified => (
            Measure::Allocated,
            Sort {
                key: crate::tui::state::SortKey::TreeModified,
                desc: true,
            },
        ),
    };

    let min_size = match l.min_size {
        Some(s) => report::parse_size(s).map_err(Fail::Usage)?,
        None => 0,
    };
    let exclude = compile_exclude(d, l.exclude)?;

    let scope = match selection {
        Selection::Defaults => {
            d.home.require()?;
            Scope::Defaults
        }
        Selection::Home => Scope::Home(d.home.require()?.to_owned()),
        Selection::Paths(_) => Scope::Paths(d.roots(selection)?),
    };

    if !d.interactive {
        return Err(Fail::Exit(EXIT_ERROR, EXPLORE_NEEDS_TERMINAL.into()));
    }
    let provider = (d.provider)(l.metadata_backend).map_err(Fail::from)?;
    let engine = Engine::new(provider, workers);

    let cfg = crate::tui::Config {
        request: crate::tui::ScanRequest {
            scope,
            exclude,
            exclude_raw: l.exclude.to_vec(),
            cross_devices: l.cross_devices,
            probe: l.probe,
        },
        measure,
        sort,
        min_size,
        home: d.home.clone(),
        age,
        theme: explorer_theme(&d.getenv, l.no_theme),
        platform: d.platform,
    };
    let env = crate::tui::DriverEnv {
        platform: d.platform,
        home: d.home.clone(),
        getenv: d.getenv.clone(),
        read_file: d.read_file.clone(),
        probe: d.probe.clone(),
        volume_of: d.volume_of.clone(),
        important_capacity: d.important_capacity.clone(),
    };
    let tty = (d.terminal_fd)()
        .map_err(|e| Fail::Exit(EXIT_ERROR, format!("cannot use the terminal: {e}")))?;
    let session = Arc::new(crate::tui::Session::new(tty));
    let outcome = crate::tui::run(
        engine,
        cfg,
        env,
        &mut *d.stdout,
        session,
        d.tui.clone(),
        &d.cancel,
    );
    // The terminal is restored: background failures recorded during the
    // session can be reported now.
    if let Some(summary) = &outcome.sweep_summary {
        let _ = writeln!(d.stderr, "{summary}");
        let _ = d.stderr.flush();
        d.tui.sweep_delivered();
    }

    d.write_fallbacks(&outcome.fallbacks);
    write_recovered(&outcome.diagnostics, d.stderr);
    match outcome.result {
        Ok(code) => Ok(Outcome::status(code)),
        Err(e) => Err(Fail::Exit(EXIT_ERROR, e.to_string())),
    }
}

/// Validated traversal flags.
struct Plan {
    sort: SortKey,
    workers: usize,
    exclude_raw: Vec<String>,
    exclude: Exclude,
}

/// The pool size `--workers` asks for. Zero selects the default. A value
/// the engine would not honour is refused here instead of being clamped
/// silently.
fn worker_count(requested: i64) -> Result<usize, Fail> {
    match usize::try_from(requested) {
        Err(_) if requested < 0 => Err(usage("--workers must not be negative")),
        Ok(0) => Ok(scanner::default_workers()),
        Ok(n) if n <= scanner::MAX_WORKERS => Ok(n),
        _ => Err(usage(format!(
            "--workers must not exceed {}",
            scanner::MAX_WORKERS
        ))),
    }
}

fn size_sort(sort: &str) -> Result<SortKey, Fail> {
    match sort.parse() {
        Ok(key @ (SortKey::Allocated | SortKey::Logical)) => Ok(key),
        _ => Err(usage(format!(
            "invalid --sort {} (use allocated or logical)",
            report::units::quote(sort.as_bytes())
        ))),
    }
}

fn validate(t: &ScanInput, sort: SortKey, top: i64) -> Result<Plan, Fail> {
    if t.follow_symlinks {
        return Err(usage(
            "--follow-symlinks is not available in this release: symbolic links are never followed",
        ));
    }

    let workers = worker_count(t.workers)?;

    if top < 0 {
        return Err(usage("--top must not be negative"));
    }

    Ok(Plan {
        sort,
        workers,
        exclude_raw: t.exclude.clone(),
        exclude: Exclude::default(),
    })
}

fn run_scan<P: Provider>(d: &mut Deps<'_, P>, a: &ScanArgs, selection: Selection<'_>) -> Res {
    let age = a.age.parse()?;
    let sort = a.common.sort.parse().map_err(Fail::Usage)?;
    let mut plan = validate(&a.common.input, sort, a.top)?;

    let min_size = match &a.min_size {
        Some(s) => report::parse_size(s).map_err(Fail::Usage)?,
        None => 0,
    };

    let explicit = !selection.is_default();

    let depth = match a.depth {
        Some(n) if n >= 0 => n as usize,
        _ if explicit => 1,
        _ => 0,
    };
    plan.exclude = compile_exclude(d, &a.common.input.exclude)?;
    let mut roots = d.roots(selection)?;
    let provider = (d.provider)(a.common.input.metadata_backend.as_deref()).map_err(Fail::from)?;
    let engine = Engine::new(provider, plan.workers);

    let mut labels = Vec::new();

    if !explicit {
        // Every default target is a root: whether it exists is decided by
        // root resolution inside the (cancellable) scan, not by a separate
        // synchronous check. Missing ones are reported as not present.
        let resolved = d.resolve_targets(&engine, a.common.probe.enabled())?;
        d.note_discovery_gaps(&resolved);

        for t in resolved.targets {
            roots.push(t.path.clone());
            labels.push(RootLabel {
                id: t.id.into(),
                name: t.name.into(),
                category: t.category.as_str().into(),
                notes: t.notes.into(),
            });
        }
    }
    let res = scan(d, &engine, roots, &plan, &a.common.input)?;
    if !explicit
        && !res.info().interrupted
        && res.roots().iter().all(|r| r.status == RootStatus::Missing)
    {
        return Err(Fail::Exit(
            EXIT_ERROR,
            "nothing to scan: none of the default targets exist".into(),
        ));
    }
    let mut meta = d.meta();
    meta.params = report::ScanParams {
        cross_devices: a.common.input.cross_devices,
        exclude: plan.exclude_raw.clone(),
        workers: plan.workers,
    };
    meta.labels = labels;
    meta.default_targets = !explicit;
    let opts = Options {
        age,
        depth,
        top: a.top as usize,
        min_size,
        sort: plan.sort,
    };
    let t0 = Instant::now();
    let rep = report::build_scan(&res, opts, &meta);
    let write = d.emit(&rep, a.common.input.json, |r, w, o| {
        report::write_scan_text(r, w, o)
    });

    if a.common.timings {
        print_timings(d, &res, t0.elapsed());
    }

    let scope = if explicit {
        ReportScope::Explicit
    } else {
        ReportScope::DefaultTargets
    };
    let code = finish(d, &res, a.common.input.json, scope);
    Ok(Outcome { code, write })
}

fn compile_exclude<P: Provider>(d: &Deps<'_, P>, raw: &[String]) -> Result<Exclude, Fail> {
    // Check all pattern syntax before reporting a missing home.
    let compiled = Exclude::with_home(raw, d.home.path()).map_err(|e| {
        usage(format!(
            "invalid --exclude pattern {:?}: {}",
            e.pattern, e.reason
        ))
    })?;

    if d.home.path().is_none()
        && raw
            .iter()
            .any(|p| crate::home::suffix(p.as_bytes()).is_some())
    {
        d.home.require()?;
    }

    Ok(compiled)
}

/// Runs the scan. Cancellation (first Ctrl+C) returns a finalized partial
/// result; a cancellation that arrives once traversal is over does not
/// change the result (see docs/architecture.md, *Scan lifecycle*).
fn scan<P: Provider>(
    d: &mut Deps<'_, P>,
    engine: &Engine<P>,
    roots: Vec<PathBuf>,
    plan: &Plan,
    t: &ScanInput,
) -> Result<ScanResult, Fail> {
    let mut opts = ScanOptions::new(roots);
    opts.exclude = plan.exclude.clone();
    opts.cross_devices = t.cross_devices;
    let cancel = d.cancel.clone();
    let res = if d.progress && !t.no_progress {
        let width = progress::terminal_width(&|k| (d.getenv)(k).and_then(|v| v.into_string().ok()));
        let mut p = progress::Printer::new(&mut *d.stderr, d.home.path(), width, d.platform);
        let mut cb = |s: &scanner::Progress| p.update(s);
        let r = engine.scan(&opts, &cancel, Some(&mut cb));
        p.clear();
        r
    } else {
        engine.scan(&opts, &cancel, None)
    };
    res.map_err(|e| Fail::Exit(EXIT_ERROR, e.to_string()))
}

enum ReportScope<'a> {
    DefaultTargets,
    Explicit,
    Plan(&'a report::PlanReport),
}

/// Prints stderr diagnostics (never on stdout, so JSON stays clean) and maps
/// the outcome to an exit status.
fn finish<P: Provider>(
    d: &mut Deps<'_, P>,
    res: &ScanResult,
    json: bool,
    scope: ReportScope<'_>,
) -> i32 {
    if res.info().interrupted {
        let _ = writeln!(d.stderr, "sweep: interrupted: results are partial");
        return EXIT_INTERRUPTED;
    }

    let default_targets = matches!(scope, ReportScope::DefaultTargets);
    let complete = match scope {
        ReportScope::Plan(plan) => plan.complete(),
        _ => res.complete_with(default_targets),
    };

    if json && !complete {
        // Only planning treats skips as lost coverage. A warning-only issue
        // (e.g. a symlink root) need not explain the incompleteness.
        let fields = if matches!(scope, ReportScope::Plan(_)) && res.totals().skipped > 0 {
            if res.complete() {
                "scan_totals.skipped"
            } else {
                "scan_totals.skipped and issues"
            }
        } else {
            "issues"
        };
        let _ = writeln!(
            d.stderr,
            "sweep: scan incomplete (see {fields} in the JSON output)"
        );
    }

    if !default_targets {
        let missing: Vec<String> = res
            .roots()
            .iter()
            .filter(|r| r.status == RootStatus::Missing)
            .map(|r| report::safe(r.requested.as_os_str().as_bytes()))
            .collect();

        if !missing.is_empty() {
            let _ = writeln!(
                d.stderr,
                "sweep: no such file or directory: {}",
                missing.join(", ")
            );
            return EXIT_ERROR;
        }
    }

    EXIT_OK
}

fn print_timings<P: Provider>(
    d: &mut Deps<'_, P>,
    res: &ScanResult,
    report_time: std::time::Duration,
) {
    let info = res.info();
    let mem = res.memory_usage();
    let n = res.len().max(1);
    let _ = writeln!(
        d.stderr,
        "timings: scan {:?} (finalize {:?}), report {:?}; {} entries; result heap {} B ({:.1} B/entry: nodes {}, names {}, dir stats {}, issues {}, other {}); workers {}",
        info.duration,
        info.finalize,
        report_time,
        res.len(),
        mem.total(),
        mem.total() as f64 / n as f64,
        mem.nodes,
        mem.names,
        mem.dir_stats,
        mem.issues,
        mem.other,
        info.workers
    );
}

fn run_files<P: Provider>(
    d: &mut Deps<'_, P>,
    min_size: &str,
    top: i64,
    t: &Traversal,
    paths: &[PathBuf],
    age: report::AgeFilter,
) -> Res {
    let mut plan = validate(&t.input, size_sort(&t.sort)?, top)?;
    let min = report::parse_size(min_size).map_err(Fail::Usage)?;
    plan.exclude = compile_exclude(d, &t.input.exclude)?;
    let roots = d.roots_or_home(paths)?;
    let provider = (d.provider)(t.input.metadata_backend.as_deref()).map_err(Fail::from)?;
    let engine = Engine::new(provider, plan.workers);
    let res = scan(d, &engine, roots, &plan, &t.input)?;
    let mut meta = d.meta();
    meta.params = report::ScanParams {
        cross_devices: t.input.cross_devices,
        exclude: plan.exclude_raw.clone(),
        workers: plan.workers,
    };
    let t0 = Instant::now();
    let rep = report::build_files(
        &res,
        Options {
            age,
            depth: 0,
            top: top as usize,
            min_size: min,
            sort: plan.sort,
        },
        &meta,
    );
    let write = d.emit(&rep, t.input.json, |r, w, o| {
        report::write_files_text(r, w, o)
    });

    if t.timings {
        print_timings(d, &res, t0.elapsed());
    }

    let code = finish(d, &res, t.input.json, ReportScope::Explicit);
    Ok(Outcome { code, write })
}

struct ArtifactArgs<'x> {
    ecosystem: &'x [String],
    kind: &'x [String],
    min_size: Option<&'x str>,
    unclassified: bool,
    group_by: &'x str,
    top: i64,
}

fn parse_names<T: Copy>(
    what: &str,
    raw: &[String],
    parse: impl Fn(&str) -> Option<T>,
    valid: impl Fn() -> String,
) -> Result<Vec<T>, Fail> {
    let mut out = Vec::new();
    for r in raw {
        let v = parse(r.trim().to_ascii_lowercase().as_str()).ok_or_else(|| {
            usage(format!(
                "unknown {what} {} (use one of: {})",
                report::units::quote(r.as_bytes()),
                valid()
            ))
        })?;
        out.push(v);
    }
    Ok(out)
}

fn run_artifacts<P: Provider>(
    d: &mut Deps<'_, P>,
    a: &ArtifactArgs<'_>,
    t: &Traversal,
    paths: &[PathBuf],
) -> Res {
    use crate::classify::{self, Ecosystem, GroupBy, RegistryContext, Selector, Summary};
    let mut plan = validate(&t.input, size_sort(&t.sort)?, a.top)?;

    let min_size = match a.min_size {
        Some(s) => report::parse_size(s).map_err(Fail::Usage)?,
        None => 0,
    };
    let selector = Selector {
        ecosystems: parse_names("ecosystem", a.ecosystem, Ecosystem::parse, Ecosystem::names)?,
        kinds: parse_names("kind", a.kind, classify::Kind::parse, classify::Kind::names)?,
    };
    let group_by = GroupBy::parse(a.group_by).ok_or_else(|| {
        usage(format!(
            "invalid --group-by {} (use ecosystem, kind, location or confidence)",
            report::units::quote(a.group_by.as_bytes())
        ))
    })?;
    plan.exclude = compile_exclude(d, &t.input.exclude)?;
    let roots = d.roots_or_home(paths)?;
    let provider = (d.provider)(t.input.metadata_backend.as_deref()).map_err(Fail::from)?;
    let engine = Engine::new(provider, plan.workers);
    // Registered locations are resolved on the pool (cancellable), also for
    // explicit paths: they decide which scanned directories are recognized
    // as a tool's home.
    let targets = d.resolve_targets(&engine, t.probe.enabled())?;
    d.note_discovery_gaps(&targets);
    let res = scan(d, &engine, roots, &plan, &t.input)?;
    let locs = Arc::new(RegistryContext::from(&targets));
    let cancel = d.cancel.clone();
    let stop = || cancel.is_cancelled();
    let t0 = Instant::now();
    let interrupted = || Fail::Exit(EXIT_INTERRUPTED, "interrupted during classification".into());
    let cls = classify::classify_registry(&res, locs, 0, &stop).ok_or_else(interrupted)?;
    let sum = Summary::compute(&res, &cls, &stop).map_err(|e| match e {
        classify::ComputeError::Cancelled => interrupted(),
        e => Fail::Exit(EXIT_ERROR, e.to_string()),
    })?;
    let mut meta = d.meta();
    meta.params = report::ScanParams {
        cross_devices: t.input.cross_devices,
        exclude: plan.exclude_raw.clone(),
        workers: plan.workers,
    };
    let opts = report::ArtifactOptions {
        top: a.top as usize,
        min_size,
        sort: plan.sort,
        group_by,
        selector,
        unclassified: a.unclassified,
    };
    let rep = report::build_artifacts(
        &res,
        &cls,
        &sum,
        &opts,
        &meta,
        u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX),
    )
    .map_err(|e| Fail::Exit(EXIT_ERROR, e.to_string()))?;
    let write = d.emit(&rep, t.input.json, |r, w, o| {
        report::write_artifacts_text(r, w, o)
    });

    if t.timings {
        print_timings(d, &res, t0.elapsed());
    }

    let code = finish(d, &res, t.input.json, ReportScope::Explicit);
    Ok(Outcome { code, write })
}

fn run_plan<P: Provider>(
    d: &mut Deps<'_, P>,
    input: &ScanInput,
    paths: &[PathBuf],
    min_size: Option<&str>,
    top: i64,
) -> Res {
    use crate::classify::{RegistryContext, classify_registry};
    use crate::plan::{Error, Plan};

    let mut traversal = validate(input, SortKey::Allocated, top)?;
    let min_size = min_size
        .map(report::parse_size)
        .transpose()
        .map_err(Fail::Usage)?
        .unwrap_or(0);
    traversal.exclude = compile_exclude(d, &input.exclude)?;
    let mut roots = d.roots_or_home(paths)?;
    let provider = (d.provider)(input.metadata_backend.as_deref()).map_err(Fail::from)?;
    // The scanner takes the first spelling of a duplicate root. Order only
    // this command's inputs so the representative is stable across permutations.
    roots.sort_by(|a, b| a.as_os_str().as_bytes().cmp(b.as_os_str().as_bytes()));
    let engine = Engine::new(provider, traversal.workers);
    let resolved = d.resolve_targets(&engine, false)?;
    d.note_discovery_gaps(&resolved);
    let res = scan(d, &engine, roots, &traversal, input)?;
    if res.info().interrupted {
        return Err(Fail::Exit(
            EXIT_INTERRUPTED,
            "interrupted during scanning".into(),
        ));
    }
    let cancel = d.cancel.clone();
    let stop = || cancel.is_cancelled();
    let interrupted = || Fail::Exit(EXIT_INTERRUPTED, "interrupted during planning".into());
    let plan_error = |e: Error| match e {
        Error::Cancelled | Error::InterruptedScan => interrupted(),
        other => Fail::Exit(EXIT_ERROR, other.to_string()),
    };
    let locs = Arc::new(RegistryContext::from(&resolved));
    let classification = classify_registry(&res, locs, 0, &stop).ok_or_else(interrupted)?;
    let plan = Plan::build(&res, &classification, &stop).map_err(plan_error)?;
    let opts = report::PlanOptions {
        top: top as usize,
        min_size,
    };
    let rep =
        report::build_plan(&plan, &plan.selection(), opts, &d.meta(), &stop).map_err(plan_error)?;
    if stop() {
        return Err(interrupted());
    }
    let write = d.emit(&rep, input.json, |r, w, o| report::write_plan_text(r, w, o));
    let code = finish(d, &res, input.json, ReportScope::Plan(&rep));
    Ok(Outcome { code, write })
}

fn run_targets<P: Provider>(d: &mut Deps<'_, P>, json: bool, probe: &ProbeArgs) -> Res {
    d.home.require()?;
    let provider = (d.provider)(None).map_err(Fail::from)?;
    let engine = Engine::new(provider, scanner::default_workers());
    let discovered = d.resolve_targets(&engine, probe.enabled())?;
    d.note_discovery_gaps(&discovered);
    let gaps = discovered.target_gaps();
    let ts = discovered.targets;
    // Presence is root resolution without traversal, on the pool, so a
    // hung mount cannot block cancellation.
    let paths: Vec<PathBuf> = ts.iter().map(|t| t.path.clone()).collect();
    let resolved = engine.resolve(&paths, &d.cancel).map_err(|e| match e {
        ScanError::Interrupted => Fail::Exit(EXIT_INTERRUPTED, "interrupted".into()),
        e => Fail::Exit(EXIT_ERROR, e.to_string()),
    })?;
    let status: Vec<Presence> = resolved
        .iter()
        .map(|r| match r {
            Ok(_) => Presence::Present,
            Err(e) if e.class == ErrClass::Vanished => Presence::Missing,
            Err(_) => Presence::Inaccessible,
        })
        .collect();
    let rep = report::build_targets(&ts, &status, &d.meta(), d.platform).with_discovery_gaps(&gaps);
    let write = d.emit(&rep, json, |r, w, o| report::write_targets_text(r, w, o));
    Ok(Outcome::output(write))
}

/// Volumes listed beside the home directory's when `disk` has no paths:
/// macOS external volumes (`/Volumes`); on Linux local mounts at or below
/// `/media`, `/mnt` and `/run/media/$USER`.
fn listed_by_default(
    platform: Platform,
    mount_point: &Path,
    user: Option<&std::ffi::OsStr>,
) -> bool {
    let p = mount_point.as_os_str().as_bytes();
    match platform {
        Platform::Darwin => p.starts_with(b"/Volumes/"),
        Platform::Linux => {
            let under = |prefix: &[u8]| {
                p.strip_prefix(prefix)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/"))
            };
            let user = user
                .map(|u| u.as_bytes())
                .filter(|u| !u.is_empty() && !u.contains(&b'/') && *u != b"." && *u != b"..");
            under(b"/media")
                || under(b"/mnt")
                || user.is_some_and(|u| under(&[&b"/run/media/"[..], u].concat()))
        }
    }
}

fn run_disk<P: Provider>(d: &mut Deps<'_, P>, json: bool, paths: &[PathBuf]) -> Res {
    let mut vols: Vec<Volume> = Vec::new();
    fn add(vols: &mut Vec<Volume>, v: Volume) {
        if !vols.iter().any(|x| x.mount_point == v.mount_point) {
            vols.push(v);
        }
    }
    let roots = d.roots_or_home(paths)?;

    let external = if paths.is_empty() {
        let user = (d.getenv)("USER");
        // A failed listing must not pass for a complete report, unlike the
        // Go prototype, which silently omitted the external volumes.
        let listed = (d.volumes)().map_err(|e| {
            let source = match d.platform {
                // What `platform::linux::mounts` reads. The read-only
                // guard pins that open to its own constant, so it is not
                // shared from here.
                Platform::Linux => "/proc/self/mountinfo",
                Platform::Darwin => "mounted volumes",
            };
            Fail::Exit(EXIT_ERROR, format!("{source}: {}", e.reason()))
        })?;
        let mut ext: Vec<Volume> = listed
            .into_iter()
            .filter(|v| v.local && listed_by_default(d.platform, &v.mount_point, user.as_deref()))
            .collect();
        ext.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
        ext
    } else {
        Vec::new()
    };

    for p in &roots {
        match (d.volume_of)(p) {
            Ok(v) => add(&mut vols, v),
            Err(e) => {
                return Err(Fail::Exit(
                    EXIT_ERROR,
                    format!("{}: {}", report::safe(p.as_os_str().as_bytes()), e.reason()),
                ));
            }
        }
    }
    for v in external {
        // A filesystem mounted twice (a bind mount, another subvolume) is
        // the same space: Linux lists it once.
        let seen = d.platform == Platform::Linux
            && v.device.starts_with("/dev/")
            && vols.iter().any(|x| x.device == v.device);
        if !seen {
            add(&mut vols, v);
        }
    }
    if !json && let Some(read) = &d.important_capacity {
        crate::capacity::Estimates::default().fill(&mut vols, read, &d.cancel);
    }
    let rep = report::build_disk(&vols, &d.meta(), d.platform);
    let write = d.emit(&rep, json, |r, w, o| report::write_disk_text(r, w, o));
    Ok(Outcome::output(write))
}

fn run_version<P: Provider>(d: &mut Deps<'_, P>) -> io::Result<()> {
    let v = &d.version;
    let mut s = format!(
        "sweep {}",
        if v.version.is_empty() {
            "dev"
        } else {
            &v.version
        }
    );
    if !v.commit.is_empty() {
        let c: String = v.commit.chars().take(12).collect();
        s.push_str(&format!(" (commit {c}"));
        if !v.date.is_empty() {
            s.push_str(&format!(", {}", v.date));
        }
        s.push(')');
    }
    if !v.rustc.is_empty() {
        s.push_str(&format!(" {}", v.rustc));
    }
    s.push_str(&format!(
        " {}/{}",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    writeln!(d.stdout, "{s}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forced_exit_reports_the_summary_and_recorded_errors() {
        let mut out = Vec::new();
        let forced = crate::tui::terminal::Forced {
            summary: Some("Sweep: result unknown".into()),
            diagnostics: vec![
                "worker panicked".into(),
                "the terminal may not be fully restored (write failed); run `reset` if it misbehaves"
                    .into(),
            ],
        };
        write_forced_exit(&forced, &mut out);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "Sweep: result unknown\n\
             sweep: recovered internal error: worker panicked\n\
             sweep: recovered internal error: the terminal may not be fully restored \
             (write failed); run `reset` if it misbehaves\n"
        );

        // A quiet session leaves nothing to print.
        let mut out = Vec::new();
        write_forced_exit(&Default::default(), &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn interactive_theme_precedence() {
        use crate::tui::Theme::*;
        use std::os::unix::ffi::OsStringExt;
        for (raw, expected) in [
            (None, Midnight),
            (Some(OsString::new()), Midnight),
            (Some("terminal".into()), Terminal),
            (Some("midnight".into()), Midnight),
            (Some("paper".into()), Paper),
            (Some("mono".into()), Mono),
            (Some("Paper".into()), Terminal),
            (Some("unknown".into()), Terminal),
            (Some(OsString::from_vec(vec![0xff])), Terminal),
        ] {
            for no_color in [None, Some(""), Some("0"), Some("1")] {
                let theme = raw.clone();
                let getenv: GetEnv = Arc::new(move |key| match key {
                    "NO_COLOR" => no_color.map(Into::into),
                    "SWEEP_THEME" => theme.clone(),
                    _ => panic!("unexpected lookup {key}"),
                });
                let forced = no_color.is_some_and(|v| !v.is_empty());
                assert_eq!(
                    explorer_theme(&getenv, false),
                    if forced { Mono } else { expected },
                    "{raw:?} {no_color:?}"
                );
                assert_eq!(
                    explorer_theme(&getenv, true),
                    if forced { Mono } else { Terminal },
                    "--no-theme {raw:?} {no_color:?}"
                );
            }
        }
    }

    fn requested(args: &[&str]) -> bool {
        let argv = std::iter::once("sweep").chain(args.iter().copied());
        let m = command(Platform::Darwin)
            .try_get_matches_from(argv)
            .unwrap_or_else(|e| panic!("{args:?}: {e}"));
        let cli = Cli::from_arg_matches(&m).unwrap();
        assert!(cli.cmd.is_none());
        report_requested(&cli.scan, &m)
    }

    /// Bare `sweep` on a terminal opens the explorer unless an option that
    /// only makes sense for the printed report was given.
    #[test]
    fn report_only_options_select_the_report() {
        for args in [
            &[][..],
            &["--home"],
            &["--no-theme"],
            &["--older-than", "7d", "--newer-than", "30d"],
            &["--age-source", "tree"],
            &["--sort", "tree-modified"],
            &["--exclude", "x"],
            &["--workers", "2"],
            &["--probe"],
        ] {
            assert!(!requested(args), "{args:?} keeps the explorer");
        }
        for args in [
            &["--json"][..],
            &["--depth", "2"],
            &["--no-progress"],
            &["--timings"],
            &["--top", "10"],
        ] {
            assert!(requested(args), "{args:?} selects the report");
            let flagged = [&["--no-theme", "--home"][..], args].concat();
            assert!(requested(&flagged), "{flagged:?} selects the report");
        }
    }
}
