//! Best-effort estimates for the distinct mounts already found by statfs.
//! One serial reader per command/session. A stuck system service must neither
//! take the scanner's last worker nor cause replacement threads on rescan.

use crate::platform::{ImportantCapacity, Volume};
use crate::scanner::CancelToken;
use crossbeam_channel::{Sender, after, bounded, select_biased};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

const BUDGET: Duration = Duration::from_millis(500);

impl Volume {
    fn can_estimate(&self) -> bool {
        self.local && !self.read_only && self.fs_type == "apfs" && self.available < self.total
    }

    /// Some environments return numeric zero even with ample free space.
    /// Keep statfs (including a genuine zero) in every case.
    pub(crate) fn checked_important(&self, bytes: Option<u64>) -> Option<u64> {
        bytes.filter(|&n| self.can_estimate() && n > self.available && n <= self.total)
    }
}

type Job = (Volume, Sender<Option<u64>>);

#[derive(Default)]
pub(crate) struct Estimates {
    jobs: Option<Sender<Job>>,
}

fn start(read: ImportantCapacity) -> Option<Sender<Job>> {
    // Rendezvous only. A cancelled generation leaves no queued lookups.
    let (tx, rx) = bounded::<Job>(0);
    std::thread::Builder::new()
        .name("sweep-capacity".into())
        .spawn(move || {
            while let Ok((volume, reply)) = rx.recv() {
                let value = catch_unwind(AssertUnwindSafe(|| read(&volume))).unwrap_or_default();
                let _ = reply.send(value);
            }
        })
        .ok()?;
    Some(tx)
}

impl Estimates {
    /// A single deadline covers the whole batch, including dispatch. Each
    /// reply belongs to one request, so a late result cannot cross a refresh.
    pub(crate) fn fill(
        &mut self,
        volumes: &mut [Volume],
        read: &ImportantCapacity,
        stop: &CancelToken,
    ) -> bool {
        let expired = after(BUDGET);
        let mut changed = false;
        for v in volumes {
            if !v.can_estimate() {
                continue;
            }
            if self.jobs.is_none() {
                self.jobs = start(read.clone());
            }
            let Some(jobs) = &self.jobs else { break };
            let (reply, rx) = bounded(1);
            select_biased! {
                recv(stop.waiter()) -> _ => break,
                recv(expired) -> _ => break,
                send(jobs, (v.clone(), reply)) -> sent => if sent.is_err() { break },
            }
            let result = select_biased! {
                recv(stop.waiter()) -> _ => break,
                recv(expired) -> _ => break,
                recv(rx) -> value => value.ok().flatten(),
            };
            v.important = v.checked_important(result);
            changed |= v.important.is_some();
        }
        changed
    }
}
