//! Process termination signals. Crossterm owns SIGWINCH separately.

use crossbeam_channel::{Receiver, bounded};
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::{Handle, Signals};
use std::time::Duration;

/// Routes SIGINT, SIGTERM and SIGHUP to one listener thread while alive.
/// signal-hook never restores a previous action, so after drop these
/// signals are ignored until the process exits. Hold it until exit.
#[derive(Debug)]
#[must_use = "dropping the listener leaves SIGINT, SIGTERM and SIGHUP ignored"]
pub struct Listener {
    handle: Handle,
    stopped: Receiver<()>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.handle.close();
        // A forced exit can wake the UI before the listener has printed
        // the summary it claimed. Give it time to finish, never join it.
        let _ = self.stopped.recv_timeout(Duration::from_secs(1));
    }
}

pub(crate) fn listen(mut notify: impl FnMut() + Send + 'static) -> std::io::Result<Listener> {
    // Register the whole set before spawning. On either startup error,
    // dropping the iterator and its handle unregisters the callbacks. The
    // signals are then ignored, so the caller must exit.
    let mut signals = Signals::new([SIGINT, SIGTERM, SIGHUP])?;
    let handle = signals.handle();
    let (done, stopped) = bounded(0);
    std::thread::Builder::new()
        .name("sweep-signals".into())
        .spawn(move || {
            // Equal pending signals can coalesce. Distinct numbers in one
            // batch each count, irrespective of their iteration order.
            for _ in &mut signals {
                notify();
            }
            drop(done);
        })?;
    Ok(Listener { handle, stopped })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_worker_drains_distinct_pending_signals_and_stops() {
        // A process-wide registration must never intercept a signal to the
        // parallel test runner.
        const CHILD: &str = "SWEEP_SIGNALS_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    concat!(
                        module_path!(),
                        "::one_worker_drains_distinct_pending_signals_and_stops"
                    )
                    .trim_start_matches("sweep::"),
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{output:?}"
            );
            return;
        }

        let wait = Duration::from_secs(5);
        let (tx, rx) = bounded(3);
        let (release, gate) = bounded::<()>(0);
        let listener = listen(move || {
            tx.send(std::thread::current().id()).unwrap();
            let _ = gate.recv_timeout(wait);
        })
        .unwrap();
        signal_hook::low_level::raise(SIGINT).unwrap();
        let worker = rx.recv_timeout(wait).unwrap();
        assert_ne!(worker, std::thread::current().id());
        // Hold the callback while two distinct numbers become pending.
        signal_hook::low_level::raise(SIGTERM).unwrap();
        signal_hook::low_level::raise(SIGHUP).unwrap();
        drop(release);
        for _ in 0..2 {
            assert_eq!(rx.recv_timeout(wait).unwrap(), worker);
        }
        drop(listener);
        assert_eq!(
            rx.recv_timeout(wait),
            Err(crossbeam_channel::RecvTimeoutError::Disconnected)
        );
    }
}
