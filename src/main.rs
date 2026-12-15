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

#[cfg(target_os = "macos")]
fn run() -> i32 {
    use std::io::{IsTerminal, Write};
    use std::os::fd::AsFd;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use sweep::cli::{self, Deps};
    use sweep::platform::darwin::{self, Backend, Darwin};
    use sweep::scanner::CancelToken;
    use sweep::targets;

    // First Ctrl+C (or SIGTERM/SIGHUP) cancels the scan, which returns
    // promptly with a partial report; a second one terminates immediately,
    // even if a read is stuck in the kernel (for example on a hung network
    // mount). In the explorer the terminal is in raw mode, so Ctrl+C arrives
    // as a key, not a signal; signals sent by other processes end the
    // explorer (first) or force an exit after emergency restoration
    // (second). After the explorer ends, shutdown waits at most
    // `tui::sweep::SHUTDOWN_WAIT` for a dispatched Sweep to report; any
    // signal during that wait forces the exit too. A forced exit prints the
    // Sweep summary nobody else will print: the outcome of a native call
    // still in progress is reported as unknown, never as cancelled.
    // `ctrlc` runs this handler on its own thread, not in signal context, so
    // restoring (a short lock, a write to the terminal descriptor, termios)
    // is allowed here. A restoration already claimed by the explorer is
    // waited for, not mistaken for a finished one; the wait is bounded
    // (`tui::terminal::RESTORE_WAIT`).
    let cancel = CancelToken::new();
    let token = cancel.clone();
    let probe_cancel = cancel.clone();
    let hits = AtomicUsize::new(0);
    let tui = sweep::tui::TuiSlot::new();
    let slot = tui.clone();
    let _ = ctrlc::set_handler(move || {
        token.cancel();
        let repeated = hits.fetch_add(1, Ordering::SeqCst) > 0;
        if let sweep::tui::terminal::Signal::Exit(summary) = slot.on_signal(repeated) {
            if let Some(summary) = summary {
                let mut err = std::io::stderr();
                let _ = writeln!(err, "{summary}");
                let _ = err.flush();
            }
            std::process::exit(cli::EXIT_INTERRUPTED);
        }
    });

    let factory = |backend: Option<&str>| -> Result<Darwin, String> {
        match backend {
            None => Ok(Darwin::default()),
            Some(b) => b.parse::<Backend>().map(Darwin::new),
        }
    };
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
    let mut d = Deps {
        provider: &factory,
        stdout: &mut out,
        stderr: &mut err,
        getenv: std::sync::Arc::new(|key| std::env::var_os(key)),
        read_file: std::sync::Arc::new(darwin::config::discover),
        home,
        version: version(),
        now: std::time::SystemTime::now(),
        probe: std::sync::Arc::new(move |name: &str, args: &[&str]| {
            targets::exec_probe_cancellable(name, args, targets::PROBE_TIMEOUT, &|| {
                probe_cancel.is_cancelled()
            })
        }),
        progress,
        cancel,
        volume_of: Arc::new(darwin::volume_of),
        volumes: &darwin::volumes,
        interactive,
        tui,
        terminal_fd: &|| std::io::stdout().as_fd().try_clone_to_owned(),
    };
    let code = cli::run(&mut d, &args);
    drop(d);
    let _ = out.flush();
    code
}

#[cfg(not(target_os = "macos"))]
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
    eprintln!("sweep: this platform is not supported yet; sweep currently runs on macOS only");
    1
}
