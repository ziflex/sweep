//! `sweep` binary: signal wiring, real dependencies, exit status. All logic
//! lives in the library (`sweep::cli`).

use std::process::ExitCode;

fn main() -> ExitCode {
    ExitCode::from(u8::try_from(run()).unwrap_or(1))
}

fn version() -> sweep::cli::Version {
    sweep::cli::Version {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        commit: env!("SWEEP_BUILD_COMMIT").to_owned(),
        date: env!("SWEEP_BUILD_DATE").to_owned(),
        rustc: env!("SWEEP_BUILD_RUSTC").to_owned(),
    }
}

/// What differs between the supported platforms; everything else is the
/// same wiring.
#[cfg(any(target_os = "macos", target_os = "linux"))]
struct Native<'a, P: sweep::platform::Provider> {
    platform: sweep::platform::Platform,
    provider: &'a sweep::cli::ProviderFactory<'a, P>,
    read_file: sweep::cli::ReadFile,
    volume_of: sweep::cli::VolumeOf,
    important_capacity: Option<sweep::platform::ImportantCapacity>,
    volumes: &'a dyn Fn() -> Result<Vec<sweep::platform::Volume>, sweep::platform::FsError>,
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run() -> i32 {
    use std::io::Write;
    use sweep::cli;
    use sweep::scanner::CancelToken;

    let cancel = CancelToken::new();
    let tui = sweep::tui::TuiSlot::new();
    // Fail before creating workers or touching the terminal. Keep the
    // listener alive through terminal restoration and any pending report.
    let _signals = match cli::install_signals(cancel.clone(), tui.clone()) {
        Ok(listener) => listener,
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "sweep: cannot monitor signals: {error}");
            return cli::EXIT_ERROR;
        }
    };
    native(cancel, tui)
}

#[cfg(target_os = "macos")]
fn native(cancel: sweep::scanner::CancelToken, tui: std::sync::Arc<sweep::tui::TuiSlot>) -> i32 {
    use std::sync::Arc;
    use sweep::cli::ProviderError;
    use sweep::platform::darwin::{self, Backend, Darwin};

    let factory = |backend: Option<&str>| -> Result<Darwin, ProviderError> {
        match backend {
            None => Ok(Darwin::default()),
            Some(b) => b
                .parse::<Backend>()
                .map(Darwin::new)
                .map_err(ProviderError::Usage),
        }
    };
    serve(
        Native {
            platform: sweep::platform::Platform::Darwin,
            provider: &factory,
            read_file: Arc::new(darwin::config::discover),
            volume_of: Arc::new(darwin::volume_of),
            important_capacity: Some(Arc::new(darwin::important_capacity)),
            volumes: &darwin::volumes,
        },
        cancel,
        tui,
    )
}

#[cfg(target_os = "linux")]
fn native(cancel: sweep::scanner::CancelToken, tui: std::sync::Arc<sweep::tui::TuiSlot>) -> i32 {
    use std::sync::Arc;
    use sweep::cli::ProviderError;
    use sweep::platform::linux::Linux;
    use sweep::platform::{FsError, SysOp};
    use sweep::targets::ConfigError;

    // The route gate refuses `--metadata-backend` before a provider is
    // created; the kernel probe runs only for a route that scans.
    let factory = |backend: Option<&str>| -> Result<Linux, ProviderError> {
        match backend {
            None => Linux::new().map_err(|e| ProviderError::Unavailable(e.to_string())),
            Some(_) => Err(ProviderError::Usage(
                "--metadata-backend is not available on Linux".into(),
            )),
        }
    };
    // Discovery, `disk` and the explorer are not wired on Linux yet; the
    // route gate refuses every command that would reach these.
    serve(
        Native {
            platform: sweep::platform::Platform::Linux,
            provider: &factory,
            read_file: Arc::new(|_, _| Err(ConfigError::Incomplete)),
            volume_of: Arc::new(|_| Err(FsError::os(SysOp::Internal, libc::ENOSYS))),
            important_capacity: None,
            volumes: &|| Ok(Vec::new()),
        },
        cancel,
        tui,
    )
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn serve<P: sweep::platform::Provider>(
    n: Native<'_, P>,
    cancel: sweep::scanner::CancelToken,
    tui: std::sync::Arc<sweep::tui::TuiSlot>,
) -> i32 {
    use std::io::{IsTerminal, Write};
    use std::os::fd::AsFd;
    use std::path::PathBuf;
    use sweep::cli::{self, Deps};

    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    let mut err = std::io::stderr();
    let capable = std::env::var_os("TERM").is_none_or(|t| t != "dumb");
    let progress = capable && err.is_terminal();
    let interactive = capable && std::io::stdin().is_terminal() && stdout.is_terminal();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let probes = cli::Probes::new(cancel.clone());
    let mut d = Deps {
        platform: n.platform,
        provider: n.provider,
        stdout: &mut out,
        stderr: &mut err,
        getenv: std::sync::Arc::new(|key| std::env::var_os(key)),
        read_file: n.read_file,
        home,
        version: version(),
        now: std::time::SystemTime::now(),
        probe: probes.runner(),
        progress,
        cancel,
        volume_of: n.volume_of,
        important_capacity: n.important_capacity,
        volumes: n.volumes,
        interactive,
        tui,
        terminal_fd: &|| std::io::stdout().as_fd().try_clone_to_owned(),
    };
    let code = cli::run(&mut d, &args);
    drop(d);
    probes.shutdown();
    let _ = out.flush();
    code
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("version") {
        let v = version();
        println!(
            "sweep {} {} {}/{}",
            v.version,
            v.rustc,
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        return 0;
    }
    eprintln!("sweep: this platform is not supported yet; sweep runs on macOS and Linux");
    1
}
