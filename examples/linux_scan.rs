//! Qualification harness for the Linux provider (LINUX.1a). It scans the
//! given paths with `Engine<Linux>` and prints the scan report (JSON v1) on
//! stdout. `docs/research/linux/qualify.py` drives this harness directly.
//! It exercises both engine boundary modes. The Linux product CLI currently
//! rejects `--cross-devices`.
//!
//! ```text
//! cargo run --release --example linux_scan -- [--workers N] [--cross-devices] PATH...
//! ```

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::ExitCode;
    use sweep::platform::linux::Linux;
    use sweep::report;
    use sweep::scanner::{CancelToken, Engine, ScanOptions};

    let mut workers = 8usize;
    let mut cross_devices = false;
    let mut roots = Vec::new();
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        if a == "--workers" {
            match args.next().and_then(|n| n.to_str()?.parse().ok()) {
                Some(n) if n > 0 => workers = n,
                _ => {
                    eprintln!("linux_scan: --workers needs a positive number");
                    return ExitCode::from(2);
                }
            }
        } else if a == "--cross-devices" {
            cross_devices = true;
        } else {
            roots.push(PathBuf::from(a));
        }
    }
    if roots.is_empty() {
        eprintln!("usage: linux_scan [--workers N] [--cross-devices] PATH...");
        return ExitCode::from(2);
    }
    let provider = match Linux::new() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("linux_scan: {e}");
            return ExitCode::from(1);
        }
    };
    let mut opts = ScanOptions::new(roots);
    opts.cross_devices = cross_devices;
    let now = std::time::SystemTime::now();
    let result = match Engine::new(provider, workers).scan(&opts, &CancelToken::new(), None) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("linux_scan: {e}");
            return ExitCode::from(1);
        }
    };
    let mut meta = report::Meta::new(env!("CARGO_PKG_VERSION"), now);
    meta.params = report::ScanParams {
        cross_devices,
        exclude: Vec::new(),
        workers,
    };
    let rep = report::build_scan(&result, report::Options::default(), &meta);
    let mut out = std::io::stdout().lock();

    if let Err(e) = report::write_json(&mut out, &rep).and_then(|()| out.flush()) {
        eprintln!("linux_scan: {e}");
        return ExitCode::from(1);
    }

    ExitCode::SUCCESS
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("linux_scan: the Linux provider exists only on Linux");
    std::process::ExitCode::from(2)
}
