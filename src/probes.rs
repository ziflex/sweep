//! Process lifetime of opt-in probes. Discovery reads can outlive CLI dispatch.

use crossbeam_channel::{Receiver, Sender, bounded};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use sweep::{cli, scanner::CancelToken, targets};

pub(super) struct Probes {
    process: CancelToken,
    admission: Mutex<Option<Sender<()>>>,
    drained: Receiver<()>,
}

impl Probes {
    pub(super) fn new(process: CancelToken) -> Arc<Self> {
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

    pub(super) fn runner(self: &Arc<Self>) -> cli::Probe {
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

    pub(super) fn shutdown(&self) {
        self.close();
        let _ = self.drained.recv_timeout(Duration::from_secs(1));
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
        let retained = probes.runner();
        probes.close();
        assert!(cancel.is_cancelled());
        assert!(probes.admit().is_none());
        drop(a);
        assert_eq!(probes.drained.try_recv(), Err(TryRecvError::Empty));
        drop(b);
        assert_eq!(probes.drained.try_recv(), Err(TryRecvError::Disconnected));
        drop(retained);
    }
}
