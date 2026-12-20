//! Process lifetime of opt-in probes. Discovery reads can outlive CLI dispatch.

use super::Probe;
use crate::scanner::CancelToken;
use crate::targets;
use crossbeam_channel::{Receiver, Sender, bounded};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// One shared bound for every admitted supervisor at ordinary shutdown.
const DRAIN: Duration = Duration::from_secs(1);

/// Admits the binary's tool queries and drains them on ordinary exit.
#[derive(Debug)]
pub struct Probes {
    process: CancelToken,
    admission: Mutex<Option<Sender<()>>>,
    drained: Receiver<()>,
}

impl Probes {
    pub fn new(process: CancelToken) -> Arc<Self> {
        let (sender, drained) = bounded(0);
        Arc::new(Self {
            process,
            admission: Mutex::new(Some(sender)),
            drained,
        })
    }

    // Only supervisors get a sender. A callback retained by a blocked
    // pool task cannot keep admission open or extend the drain.
    fn admit(&self) -> Option<Sender<()>> {
        self.admission
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn runner(self: &Arc<Self>) -> Probe {
        let probes = self.clone();
        Arc::new(move |name, args, stopped| {
            let _active = probes.admit()?;
            targets::exec_probe_cancellable(name, args, targets::PROBE_TIMEOUT, &|| {
                stopped() || probes.process.is_cancelled()
            })
        })
    }

    fn close(&self) {
        // Serialize close against admission only. An already admitted
        // launch observes cancellation on either side of spawn.
        self.admission
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        self.process.cancel();
    }

    pub fn shutdown(&self) {
        self.close();
        let _ = self.drained.recv_timeout(DRAIN);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::TryRecvError;

    #[test]
    fn close_rejects_new_work_while_admitted_supervisors_drain() {
        let cancel = CancelToken::new();
        let probes = Probes::new(cancel.clone());
        let a = probes.admit().unwrap();
        let b = probes.admit().unwrap();
        probes.close();
        assert!(cancel.is_cancelled());
        assert!(probes.admit().is_none());
        drop(a);
        assert_eq!(probes.drained.try_recv(), Err(TryRecvError::Empty));
        drop(b);
        assert_eq!(probes.drained.try_recv(), Err(TryRecvError::Disconnected));
    }

    #[test]
    fn shutdown_ignores_a_callback_held_by_a_blocked_read() {
        let cancel = CancelToken::new();
        let probes = Probes::new(cancel.clone());
        let runner = probes.runner();
        let (entered, reading) = bounded(1);
        let (release, gate) = bounded(0);
        let limit = Duration::from_secs(5);
        let task = std::thread::spawn(move || {
            let stop = || cancel.is_cancelled();
            targets::resolve_observed(
                crate::platform::Platform::Darwin,
                "/fixture".into(),
                &|_| None,
                &|_, _| {
                    entered.send(()).unwrap();
                    gate.recv_timeout(limit).unwrap();
                    Ok(targets::ConfigRead::absent())
                },
                Some(&|_, args| runner("/fixture/unused", args, &stop)),
                &stop,
            );
            assert!(stop());
        });
        reading.recv_timeout(limit).unwrap();
        probes.shutdown();
        // Disconnection while the task still holds the runner distinguishes
        // a completed drain from merely reaching the timeout.
        assert_eq!(probes.drained.try_recv(), Err(TryRecvError::Disconnected));
        release.send_timeout((), limit).unwrap();
        task.join().unwrap();
    }
}
