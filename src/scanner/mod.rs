//! Metadata-only, concurrent filesystem scanner.
//!
//! Ownership model (details in docs/architecture.md):
//!
//! * An [`Engine`] owns a **fixed** pool of worker threads. Workers own only
//!   the job they are executing: an open directory (closed on drop) and a
//!   [`Listing`](crate::platform::Listing) they build. They never see the tree.
//! * The thread that calls [`Engine::scan`] is the **coordinator**. It alone
//!   owns the [`ScanBuilder`](crate::storage::ScanBuilder): it inserts each
//!   listing it receives and, in the same step, admits the subdirectories it
//!   found. Publication and admission cannot race because they are one
//!   single-threaded operation.
//! * Every directory is inserted as `not_scanned` and becomes `scanned` only
//!   when its listing is committed, so unfinished work can never be reported
//!   as complete — whatever the moment of cancellation.
//! * Results travel over a channel that belongs to one scan. When the scan
//!   returns, the receiving end is dropped; a worker that finishes later (for
//!   example after a read blocked in the kernel) fails to send and its listing
//!   is discarded. Late results cannot reach any result, by construction.

mod coordinator;
pub mod exclude;
mod pool;

pub use exclude::{Exclude, PatternError};
pub use pool::Engine;

use crossbeam_channel::{Receiver, Sender, bounded};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Default concurrency: `clamp(available CPUs, 1, 8)`.
///
/// The Go prototype used `clamp(2 × CPUs, 1, 16)`. On APFS every
/// implementation measured (Go, both Rust backends) is fastest at 8 workers
/// on a 12-core M2 Max and slower beyond it (kernel contention); see the
/// scaling table in docs/performance.md. `--workers` overrides it, which helps
/// when many reads block on slow network or cloud mounts.
pub fn default_workers() -> usize {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    cpus.clamp(1, 8)
}

/// The most threads one engine starts. `--workers` above it is a usage
/// error and [`Engine::new`] clamps to it.
///
/// Every worker is a thread that lives as long as the engine and may hold
/// one open directory. An unbounded count asks the system for stacks and
/// descriptors it cannot give, and the process aborts instead of reporting
/// an error. 256 is far above the measured optimum (8) and above what
/// helps on slow mounts, and it stays inside ordinary thread and
/// descriptor limits.
pub const MAX_WORKERS: usize = 256;

/// Entries read between cancellation checks inside one directory.
pub const BATCH: usize = 256;

/// A directory read pending at least this long is reported as stalled.
pub const STALL_THRESHOLD: Duration = Duration::from_secs(3);

/// Options for one scan. Concurrency belongs to the [`Engine`].
#[derive(Debug, Clone)]
pub struct ScanOptions {
    /// Requested roots, in order. Overlapping roots are traversed once.
    pub roots: Vec<PathBuf>,
    /// Exclusions; explicit roots are never excluded.
    pub exclude: Exclude,
    /// Descend into other filesystems.
    pub cross_devices: bool,
    /// How often the progress callback runs (default 200 ms).
    pub progress_interval: Duration,
    /// How long a read may be pending before it is reported as stalled.
    pub stall_threshold: Duration,
}

impl ScanOptions {
    pub fn new(roots: Vec<PathBuf>) -> ScanOptions {
        ScanOptions {
            roots,
            exclude: Exclude::default(),
            cross_devices: false,
            progress_interval: Duration::from_millis(200),
            stall_threshold: STALL_THRESHOLD,
        }
    }
}

/// Why a scan could not run at all. Failures on individual paths are never
/// errors: they are recorded in the result.
#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("no roots to scan")]
    NoRoots,
    /// A previewed scan resolved a different location. No traversal began.
    #[error("scan locations changed during resolution")]
    LocationsChanged(Vec<PathBuf>),
    #[error(transparent)]
    Capacity(#[from] crate::storage::CapacityError),
    #[error("worker pool is shut down")]
    PoolClosed,
    /// A cancellable operation other than a scan ([`Engine::run_blocking`],
    /// [`Engine::resolve`]) was cancelled before it produced a result.
    #[error("interrupted")]
    Interrupted,
    /// A background task panicked.
    #[error("internal error in a background task")]
    TaskFailed,
}

/// Cooperative cancellation for one scan. Cheap to clone; `cancel` is
/// idempotent and wakes the coordinator immediately.
#[derive(Debug, Clone)]
pub struct CancelToken {
    inner: Arc<CancelInner>,
}

#[derive(Debug)]
struct CancelInner {
    flag: AtomicBool,
    wake_tx: Mutex<Option<Sender<()>>>,
    wake_rx: Receiver<()>,
}

impl Default for CancelToken {
    fn default() -> Self {
        CancelToken::new()
    }
}

impl CancelToken {
    pub fn new() -> CancelToken {
        let (tx, rx) = bounded(0);
        CancelToken {
            inner: Arc::new(CancelInner {
                flag: AtomicBool::new(false),
                wake_tx: Mutex::new(Some(tx)),
                wake_rx: rx,
            }),
        }
    }

    /// Requests cancellation.
    pub fn cancel(&self) {
        self.inner.flag.store(true, Ordering::SeqCst);
        // Dropping the only sender disconnects the channel, which wakes every
        // `select!` waiting on it.
        self.inner
            .wake_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.flag.load(Ordering::SeqCst)
    }

    pub(crate) fn waiter(&self) -> &Receiver<()> {
        &self.inner.wake_rx
    }
}

/// A read that has been pending for a long time. On macOS this typically
/// means a privacy prompt or a slow network / cloud mount.
///
/// "Pending" counts from dispatch, so a job queued behind a blocked worker can
/// also appear; the longest-waiting entry (listed first) is the blocked read.
/// A requested root the pool accepted and has not resolved is pending as
/// well. So is the next job while the pool refuses it, counted from the
/// first refusal: every thread and queue slot is then taken, possibly by
/// reads of a cancelled scan that the kernel still holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stall {
    pub path: PathBuf,
    pub waiting: Duration,
}

/// Lifecycle phase of one scan, in order. Target discovery (CLI) precedes
/// [`Phase::Resolving`] and report generation follows [`Phase::Complete`];
/// see docs/architecture.md, *Scan lifecycle*.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Phase {
    /// Requested roots are being resolved.
    #[default]
    Resolving,
    /// Directories are being read.
    Traversing,
    /// Traversal ended (completed or cancelled); the immutable result is
    /// being built. Bounded CPU work that is not interrupted: cancellation
    /// arriving now does not change the result.
    Finalizing,
    /// The result exists. Always the last snapshot of a scan.
    Complete,
}

/// A snapshot of scan activity, independent of any UI.
#[derive(Debug, Clone, Default)]
pub struct Progress {
    /// Where the scan is in its lifecycle.
    pub phase: Phase,
    /// Entries discovered.
    pub entries: u64,
    /// Directories whose listing was committed.
    pub dirs_read: u64,
    /// Failures recorded so far.
    pub errors: u64,
    /// Allocated bytes seen so far (not hard-link aware).
    pub allocated: u64,
    /// Directory reads dispatched and not yet returned.
    pub in_flight: usize,
    /// Directories discovered and waiting to be read.
    pub queued: usize,
    /// Most recently dispatched directory.
    pub current: Option<PathBuf>,
    /// Long-pending reads, longest first.
    pub stalled: Vec<Stall>,
    pub elapsed: Duration,
    /// Last snapshot of the scan: set only together with
    /// [`Phase::Complete`], after the result has been finalized.
    pub done: bool,
}

/// A scan running on a background thread (for interactive front ends).
#[derive(Debug)]
pub struct ScanHandle {
    cancel: CancelToken,
    progress: Receiver<Progress>,
    join: std::thread::JoinHandle<Result<crate::storage::ScanResult, ScanError>>,
}

impl ScanHandle {
    /// Requests cancellation; [`ScanHandle::join`] then returns promptly
    /// with a partial result.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// Progress snapshots, latest-wins: the channel holds at most one
    /// snapshot, and a newer one replaces an unread older one, so a slow
    /// reader misses intermediate snapshots but always sees the current
    /// state. The last snapshot is the `done` one ([`Phase::Complete`],
    /// sent after finalization); after it the channel is disconnected.
    pub fn progress(&self) -> &Receiver<Progress> {
        &self.progress
    }

    pub fn is_finished(&self) -> bool {
        self.join.is_finished()
    }

    /// Waits for the result.
    pub fn join(self) -> Result<crate::storage::ScanResult, ScanError> {
        self.join.join().unwrap_or(Err(ScanError::PoolClosed))
    }
}
