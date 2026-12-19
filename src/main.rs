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
    use sweep::cli::{self, Deps};
    use sweep::platform::darwin::{self, Backend, Darwin};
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
    let probes = cli::Probes::new(cancel.clone());
    let mut d = Deps {
        provider: &factory,
        stdout: &mut out,
        stderr: &mut err,
        getenv: std::sync::Arc::new(|key| std::env::var_os(key)),
        read_file: std::sync::Arc::new(darwin::config::discover),
        home,
        version: version(),
        now: std::time::SystemTime::now(),
        probe: probes.runner(),
        progress,
        cancel,
        volume_of: Arc::new(darwin::volume_of),
        important_capacity: Some(Arc::new(darwin::important_capacity)),
        volumes: &darwin::volumes,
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
