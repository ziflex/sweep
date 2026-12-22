//! Process termination signals and the explorer's resize notification.

use crossbeam_channel::{Receiver, bounded};
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM, SIGWINCH};
use signal_hook::iterator::{Handle, Signals};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// Remember SIGWINCH even if crossterm delivers a key before its resize
/// event and the terminal has already returned to its original size.
#[derive(Debug)]
#[must_use = "keep the resize watch alive for the terminal session"]
pub(crate) struct ResizeWatch(signal_hook::SigId);

impl ResizeWatch {
    pub(crate) fn new(pending: Arc<AtomicBool>) -> std::io::Result<Self> {
        signal_hook::flag::register(SIGWINCH, pending).map(Self)
    }
}

impl Drop for ResizeWatch {
    fn drop(&mut self) {
        signal_hook::low_level::unregister(self.0);
    }
}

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

    // Never install a process-wide handler in the parallel test runner.
    fn in_child(test: &str) -> bool {
        const CHILD: &str = "SWEEP_SIGNALS_CHILD";

        if std::env::var_os(CHILD).is_some() {
            return true;
        }

        let module = module_path!().trim_start_matches("sweep::");
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("{module}::{test}")])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{output:?}"
        );
        false
    }

    #[test]
    fn resize_watch_only_marks_the_current_session() {
        use std::sync::atomic::Ordering;

        if !in_child("resize_watch_only_marks_the_current_session") {
            return;
        }

        let first = Arc::new(AtomicBool::new(false));
        let watch = ResizeWatch::new(first.clone()).unwrap();
        signal_hook::low_level::raise(SIGWINCH).unwrap();
        assert!(first.swap(false, Ordering::SeqCst));
        drop(watch);

        let second = Arc::new(AtomicBool::new(false));
        let _watch = ResizeWatch::new(second.clone()).unwrap();
        signal_hook::low_level::raise(SIGWINCH).unwrap();
        assert!(second.load(Ordering::SeqCst));
        assert!(!first.load(Ordering::SeqCst));
    }

    #[test]
    fn one_worker_drains_distinct_pending_signals_and_stops() {
        if !in_child("one_worker_drains_distinct_pending_signals_and_stops") {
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
