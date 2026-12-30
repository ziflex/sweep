//! Scanner integration for the explorer: one driver thread per session runs
//! scan *generations* on the session's long-lived [`Engine`].
//!
//! A generation is: target discovery (on the engine's
//! pool via [`Engine::run_blocking`]) → [`Engine::spawn_scan`] (the scanner's
//! own [`crate::scanner::ScanHandle`]) → optional application comparison
//! (driver, bounded record I/O on the pool) → basic volume lookups (pool again)
//! → optional estimates (one serial reader off the scanner pool). Every
//! event carries its generation number; the application ignores events of a
//! generation it has replaced, so a late result can never overwrite a newer
//! one. Generations run one after another (no overlapping scans): starting a
//! new one cancels the previous one, whose traversal stops promptly and whose
//! finalization (bounded CPU, not interruptible by contract) completes on
//! the scanner's thread, never on the UI thread.
//!
//! Channels: commands bounded(8); lifecycle events bounded(16); progress
//! bounded(1) latest-wins (a slow UI sees the newest snapshot, never a
//! backlog).

use super::applications::Index;
pub use crate::applications::{Locations, Reader as ApplicationReader};
use crate::capacity::Estimates;
use crate::classify::RegistryContext;
use crate::platform::{ErrClass, FsError, ImportantCapacity, Kind, Platform, Provider, Volume};
use crate::report::RootLabel;
use crate::scanner::{CancelToken, Engine, Exclude, Progress, ScanError, ScanOptions};
use crate::storage::{DarwinTemp, ScanResult, State};
use crate::targets;
use crossbeam_channel::{Receiver, Sender, TrySendError, bounded, never, select, select_biased};
use std::os::unix::ffi::OsStrExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Environment lookup, configuration reader and probe for target discovery.
pub type GetEnv = Arc<dyn Fn(&str) -> Option<std::ffi::OsString> + Send + Sync>;
pub type ReadFile = Arc<targets::ReadConfig<'static>>;
pub type Probe = Arc<targets::DiscoveryProbe>;
/// `statfs` of the volume holding a path.
pub type VolumeOf = Arc<dyn Fn(&Path) -> Result<Volume, FsError> + Send + Sync>;

/// Installed privately with the Darwin session. A public driver or custom
/// provider has no account reader.
pub(super) type ReadTemp = Arc<dyn Fn(&CancelToken) -> Option<DarwinTemp> + Send + Sync>;

#[derive(Default)]
struct Readers {
    temp: Option<ReadTemp>,
    applications: Option<ApplicationReader>,
}

/// What to scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// The target registry's default locations.
    Defaults,
    /// The session's absolute Home path. The scan determines its kind.
    Home(PathBuf),
    /// Explicit paths (already `~`-expanded).
    Paths(Vec<PathBuf>),
    /// Explicitly confirmed application sources, files and optional cache home.
    Applications(Locations),
}

/// Scan parameters of one generation.
#[derive(Debug, Clone)]
pub struct ScanRequest {
    pub scope: Scope,
    pub exclude: Exclude,
    /// Exclusion patterns as given (for display).
    pub exclude_raw: Vec<String>,
    pub cross_devices: bool,
    /// Run tool probes during discovery (`--probe`).
    pub probe: bool,
}

/// Outside-world functions the driver needs (shared with pool tasks).
#[derive(Clone)]
pub struct DriverEnv {
    /// Selects the target registry for discovery.
    pub platform: Platform,
    pub home: crate::Home,
    pub getenv: GetEnv,
    pub read_file: ReadFile,
    pub probe: Probe,
    pub volume_of: VolumeOf,
    pub important_capacity: Option<ImportantCapacity>,
}

impl std::fmt::Debug for DriverEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DriverEnv")
            .field("platform", &self.platform)
            .field("home", &self.home)
            .finish_non_exhaustive()
    }
}

/// Starts generation `generation`. `cancel` stops discovery and traversal
/// (Ctrl+C: the partial result is still delivered); `abort` additionally
/// stops follow-up work (volume lookups) because the generation is
/// superseded or the session is ending.
#[derive(Debug, Clone)]
pub struct Start {
    pub generation: u64,
    pub request: Arc<ScanRequest>,
    /// Only a chooser switch binds discovery to a preview. An empty
    /// preview requests resolution without traversal.
    pub confirmed_defaults: Option<Arc<[PathBuf]>>,
    pub cancel: CancelToken,
    pub abort: CancelToken,
}

/// Lifecycle events, tagged with their generation.
#[derive(Debug, Clone)]
pub enum DriverEvent {
    /// Fresh discovery differed from the preview. No traversal started.
    Revised {
        generation: u64,
        roots: Arc<[PathBuf]>,
    },
    RevisedApplications {
        generation: u64,
        locations: Locations,
    },
    /// Discovery finished; `roots` locations will be scanned.
    Discovered { generation: u64, roots: usize },
    /// The immutable result exists (complete or partial).
    Finished {
        generation: u64,
        result: Arc<ScanResult>,
        /// Parallel to `result.roots()` for default targets; empty otherwise.
        labels: Arc<Vec<RootLabel>>,
        /// Registered locations resolved for this generation (classification
        /// input); empty when discovery failed for an explicit scan.
        locations: Arc<RegistryContext>,
    },
    /// All rows and the scan they belong to arrive in one message.
    Applications {
        generation: u64,
        result: Arc<ScanResult>,
        locations: Arc<RegistryContext>,
        index: Arc<Index>,
    },
    /// No result: discovery was interrupted or the scan could not run.
    Failed {
        generation: u64,
        message: String,
        interrupted: bool,
    },
    /// Volumes holding the scanned trees (distinct mount points).
    Volumes {
        generation: u64,
        volumes: Vec<Volume>,
    },
}

impl DriverEvent {
    pub fn generation(&self) -> u64 {
        match self {
            DriverEvent::Revised { generation, .. }
            | DriverEvent::RevisedApplications { generation, .. }
            | DriverEvent::Applications { generation, .. }
            | DriverEvent::Discovered { generation, .. }
            | DriverEvent::Finished { generation, .. }
            | DriverEvent::Failed { generation, .. }
            | DriverEvent::Volumes { generation, .. } => *generation,
        }
    }
}

/// A progress snapshot of one generation.
#[derive(Debug, Clone)]
pub struct ProgressEvent {
    pub generation: u64,
    pub progress: Progress,
}

/// Handle to the driver thread. [`Driver::close`] (also run on drop)
/// releases the command sender and the event receivers: the thread ends as
/// soon as its current generation (which the owner aborts first) returns or
/// tries to report, without anybody waiting for it.
#[derive(Debug)]
pub struct Driver {
    cmds: Option<Sender<(Start, Readers)>>,
    env: DriverEnv,
    pub(super) applications: Option<ApplicationReader>,
    events: Receiver<DriverEvent>,
    progress: Receiver<ProgressEvent>,
    exited: Receiver<()>,
}

impl Driver {
    pub fn spawn<P: Provider>(engine: Arc<Engine<P>>, env: DriverEnv) -> std::io::Result<Driver> {
        let (cmds, cmd_rx) = bounded::<(Start, Readers)>(8);
        let preview = env.clone();
        let (etx, events) = bounded::<DriverEvent>(16);
        let (ptx, progress) = bounded::<ProgressEvent>(1);
        let (alive, exited) = bounded::<()>(0);
        let stale = progress.clone();
        std::thread::Builder::new()
            .name("sweep-driver".into())
            .spawn(move || {
                let _alive = alive; // dropped when the thread ends
                let out = Out {
                    events: etx,
                    progress: ptx,
                    stale,
                };
                let mut estimates = Estimates::default();
                while let Ok((s, readers)) = cmd_rx.recv() {
                    if s.abort.is_cancelled() {
                        continue; // superseded before it began
                    }
                    // A bug in a generation must not take the session's
                    // scanner down silently: it becomes that generation's
                    // failure and the driver serves the next one.
                    let ran = catch_unwind(AssertUnwindSafe(|| {
                        generation(&engine, &env, &s, &out, &mut estimates, readers)
                    }))
                    .unwrap_or_else(|p| {
                        out.send(DriverEvent::Failed {
                            generation: s.generation,
                            message: format!(
                                "internal error in the scan driver: {}",
                                super::panic_text(&*p)
                            ),
                            interrupted: false,
                        })
                    });
                    if !ran {
                        return; // the UI is gone
                    }
                }
            })?;
        Ok(Driver {
            cmds: Some(cmds),
            env: preview,
            applications: None,
            events,
            progress,
            exited,
        })
    }

    /// Queues a generation. Never blocks; `false` if the queue is full or
    /// the driver has stopped or been closed.
    pub fn start(&self, s: Start) -> bool {
        self.start_with(s, None)
    }

    pub(super) fn start_with(&self, s: Start, read_temp: Option<ReadTemp>) -> bool {
        let readers = Readers {
            temp: read_temp,
            applications: self.applications.clone(),
        };
        self.cmds
            .as_ref()
            .is_some_and(|c| c.try_send((s, readers)).is_ok())
    }

    pub(super) fn application_locations(&self) -> Locations {
        Locations::suggested(self.env.platform, self.env.home.path(), &*self.env.getenv)
    }

    pub(super) fn include_caches(&self, mut locations: Locations) -> Locations {
        locations.include_caches(self.env.home.path(), &*self.env.getenv);
        locations
    }

    /// Disconnects once the driver thread has ended.
    pub fn exited(&self) -> &Receiver<()> {
        &self.exited
    }

    /// Ends the driver thread while this handle keeps its receivers (tests
    /// of a driver that stops unexpectedly).
    #[doc(hidden)]
    pub fn stop_accepting(&mut self) {
        self.cmds = None;
    }

    /// Releases this handle's channel ends. Idempotent; never waits.
    pub fn close(&mut self) {
        self.cmds = None;
        self.events = never();
        self.progress = never();
    }

    pub fn events(&self) -> &Receiver<DriverEvent> {
        &self.events
    }

    pub fn progress(&self) -> &Receiver<ProgressEvent> {
        &self.progress
    }
}

struct Out {
    events: Sender<DriverEvent>,
    progress: Sender<ProgressEvent>,
    /// A receiver of `progress`, used to drop an unread snapshot so the
    /// newest one replaces it.
    stale: Receiver<ProgressEvent>,
}

impl Drop for Driver {
    fn drop(&mut self) {
        self.close();
    }
}

impl Out {
    fn send(&self, e: DriverEvent) -> bool {
        self.events.send(e).is_ok()
    }

    fn progress(&self, mut e: ProgressEvent) {
        loop {
            match self.progress.try_send(e) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => return,
                Err(TrySendError::Full(back)) => {
                    let _ = self.stale.try_recv();
                    e = back;
                }
            }
        }
    }
}

/// Runs one generation; `false` if the UI went away.
fn generation<P: Provider>(
    engine: &Arc<Engine<P>>,
    env: &DriverEnv,
    s: &Start,
    out: &Out,
    estimates: &mut Estimates,
    readers: Readers,
) -> bool {
    let read_temp = readers.temp;
    let g = s.generation;
    let failed = |message: String, interrupted: bool| DriverEvent::Failed {
        generation: g,
        message,
        interrupted,
    };

    if matches!(s.request.scope, Scope::Defaults)
        && let Err(error) = env.home.require()
    {
        return out.send(failed(error.to_string(), false));
    }

    if let Scope::Applications(selected) = &s.request.scope {
        if selected.platform != env.platform || !selected.can_scan() {
            return out.send(failed("Check application locations".into(), false));
        }

        if s.confirmed_defaults.is_some()
            && let Some(locations) = selected.revised(env.home.path(), &*env.getenv)
        {
            return out.send(DriverEvent::RevisedApplications {
                generation: g,
                locations,
            });
        }
    }

    // Registered locations are needed for classification whatever is
    // scanned, so discovery runs for explicit paths too (on the pool,
    // cancellable). It only decides the roots for the default targets: a
    // failure of the pool itself leaves an explicit scan without
    // locations instead of preventing it.
    let (defaults, labels, locations) = match discover(engine, env, s) {
        Ok(discovered) => discovered,
        Err(ScanError::Interrupted) => {
            return out.send(failed("interrupted during target discovery".into(), true));
        }
        Err(e) if s.request.scope == Scope::Defaults => {
            return out.send(failed(e.to_string(), false));
        }
        Err(_) => Discovered::default(),
    };

    let (roots, labels) = match &s.request.scope {
        Scope::Defaults => (defaults, labels),
        Scope::Home(home) => (vec![home.clone()], Vec::new()),
        Scope::Paths(paths) => (paths.clone(), Vec::new()),
        Scope::Applications(selected) => (selected.paths.to_vec(), Vec::new()),
    };

    if s.cancel.is_cancelled() {
        return out.send(failed("cancelled before the scan started".into(), true));
    }

    if let Some(preview) = &s.confirmed_defaults
        && !roots.is_empty()
        && !preview
            .iter()
            .map(|p| p.as_os_str())
            .eq(roots.iter().map(|p| p.as_os_str()))
    {
        return out.send(DriverEvent::Revised {
            generation: g,
            roots: roots.into(),
        });
    }

    if !out.send(DriverEvent::Discovered {
        generation: g,
        roots: roots.len(),
    }) {
        return false;
    }
    if roots.is_empty() {
        return out.send(failed(ScanError::NoRoots.to_string(), false));
    }
    let mut opts = ScanOptions::new(roots);
    opts.exclude = s.request.exclude.clone();
    opts.cross_devices = s.request.cross_devices;

    // Keep the route before the provider resolves enclosing links. One
    // working directory supplies both the scan and subsequent review.
    let relative = if read_temp.is_some() && opts.roots.iter().any(|p| p.is_relative()) {
        let Ok(Ok(base)) = engine.run_blocking(&s.cancel, std::env::current_dir) else {
            return out.send(failed(
                "Cannot resolve relative scan roots".into(),
                s.cancel.is_cancelled(),
            ));
        };
        let absolute = opts.roots.iter().map(|p| base.join(p)).collect();
        Some((base, std::mem::replace(&mut opts.roots, absolute)))
    } else {
        None
    };

    let handle = engine.spawn_with_preview(opts, matches!(s.request.scope, Scope::Applications(_)));
    let waiter = s.cancel.waiter().clone();
    let idle = never::<()>();
    let mut cancelled = false;
    loop {
        let w = if cancelled { &idle } else { &waiter };
        select! {
            recv(handle.progress()) -> p => match p {
                Ok(progress) => out.progress(ProgressEvent { generation: g, progress }),
                // Disconnected right after the `done` snapshot: the result exists.
                Err(_) => break,
            },
            recv(w) -> _ => {
                handle.cancel();
                cancelled = true;
            }
        }
    }

    let mut result = match handle.join() {
        Ok(r) => r,
        Err(ScanError::LocationsChanged(paths)) => {
            if let Scope::Applications(selected) = &s.request.scope
                && s.confirmed_defaults.is_some()
                && !s.cancel.is_cancelled()
            {
                return out.send(DriverEvent::RevisedApplications {
                    generation: g,
                    locations: selected.resolved(paths, env.home.path(), &*env.getenv),
                });
            }

            return out.send(failed(
                "Application locations changed".into(),
                s.cancel.is_cancelled(),
            ));
        }
        Err(e) => return out.send(failed(e.to_string(), false)),
    };

    if let Some((base, requested)) = relative {
        result = result.with_request_spellings(base, requested);
    }

    // One bounded observation before publication. A failed or abandoned
    // lookup leaves this scan protected. Never borrow from another scan.
    if let Some(read) = read_temp
        && !result.info().interrupted
        && result.trees().iter().any(|&id| {
            let path = result.node(id).path();
            let folders = crate::platform::user_temp::folders(&path);
            path.starts_with(folders) || folders.starts_with(&path)
        })
    {
        let cancel = s.cancel.clone();
        result.darwin_temp = engine
            .run_blocking(&s.cancel, move || read(&cancel))
            .ok()
            .flatten()
            .filter(|_| !s.cancel.is_cancelled())
            .map(Arc::new);
    }

    let result = Arc::new(result);
    // Disk lookups follow paths. A final link or a changed root may lead
    // elsewhere. An interrupted directory may still be an automount.
    let paths: Vec<PathBuf> = result
        .trees()
        .iter()
        .map(|&id| result.node(id))
        .filter(|n| {
            n.kind() != Kind::Symlink
                && n.state() != State::NotScanned
                && !n.issues().iter().any(|i| {
                    matches!(
                        i.class(),
                        ErrClass::AutomountNotTriggered | ErrClass::Changed
                    )
                })
        })
        .map(|n| n.path())
        .collect();

    let event = if let Scope::Applications(selected) = &s.request.scope {
        if s.cancel.is_cancelled() || result.info().interrupted {
            return out.send(failed("Application scan cancelled".into(), true));
        }

        if let Err(message) = selected.check_request(&result) {
            return out.send(failed(message.into(), false));
        }

        let desktops = (env.platform == Platform::Linux)
            .then(|| (env.getenv)("XDG_CURRENT_DESKTOP").unwrap_or_default());
        let index = application_index(
            engine,
            &result,
            selected.clone(),
            readers.applications,
            desktops,
            &s.cancel,
        );

        let index = match index {
            Ok(Some(index)) if !s.cancel.is_cancelled() => index,
            Err(e) => return out.send(failed(e.to_string(), s.cancel.is_cancelled())),
            _ => return out.send(failed("Application scan cancelled".into(), true)),
        };

        DriverEvent::Applications {
            generation: g,
            result,
            locations: Arc::new(locations),
            index: Arc::new(index),
        }
    } else {
        DriverEvent::Finished {
            generation: g,
            result,
            labels: Arc::new(labels),
            locations: Arc::new(locations),
        }
    };

    if !out.send(event) {
        return false;
    }
    let volume_of = env.volume_of.clone();
    let abort = s.abort.clone();
    let looked_up = engine.run_blocking(&s.abort, move || {
        let mut vols: Vec<Volume> = Vec::new();
        for p in &paths {
            // run_blocking can stop waiting while a lookup is in the
            // kernel. Release the pool slot when it returns.
            if abort.is_cancelled() {
                return None;
            }
            if let Ok(v) = volume_of(p)
                && !vols.iter().any(|x| x.mount_point == v.mount_point)
            {
                vols.push(v);
            }
        }
        vols.sort_by(|a, b| {
            a.mount_point
                .as_os_str()
                .as_bytes()
                .cmp(b.mount_point.as_os_str().as_bytes())
        });
        Some(vols)
    });
    let Ok(Some(mut volumes)) = looked_up else {
        return true;
    };
    let publish = |volumes| {
        // Completion and abort can both be ready, even on the last root.
        let event = DriverEvent::Volumes {
            generation: g,
            volumes,
        };
        select_biased! {
            recv(s.abort.waiter()) -> _ => true,
            send(out.events, event) -> sent => sent.is_ok(),
        }
    };
    let Some(read) = &env.important_capacity else {
        return publish(volumes);
    };
    // Publish the basic reading before waiting for any optional service.
    if !publish(volumes.clone()) {
        return false;
    }
    if !s.abort.is_cancelled() && estimates.fill(&mut volumes, read, &s.abort) {
        return publish(volumes);
    }
    true
}

fn application_index<P: Provider>(
    engine: &Engine<P>,
    result: &ScanResult,
    selected: Locations,
    reader: Option<ApplicationReader>,
    desktops: Option<std::ffi::OsString>,
    cancel: &CancelToken,
) -> Result<Option<Index>, ScanError> {
    let mut failure = None;

    // Only one owned, bounded request can be left behind on cancellation.
    // Keep the arena and partially assembled rows on the driver.
    let mut observe = |request| {
        let reader = reader.clone().ok_or(targets::ConfigError::Binding)?;
        let stop = cancel.clone();
        match engine.run_blocking(cancel, move || {
            reader.observe(request, &|| stop.is_cancelled())
        }) {
            Ok(result) => result,
            Err(error) => {
                failure = Some(error);
                Err(targets::ConfigError::Cancelled)
            }
        }
    };

    let index = Index::prepare(
        result,
        selected,
        &mut observe,
        desktops.as_deref().and_then(|s| s.to_str()),
        &|| cancel.is_cancelled(),
    );

    match failure {
        Some(error) => Err(error),
        None => Ok(index),
    }
}

type Discovered = (Vec<PathBuf>, Vec<RootLabel>, RegistryContext);

fn discover<P: Provider>(
    engine: &Engine<P>,
    env: &DriverEnv,
    s: &Start,
) -> Result<Discovered, ScanError> {
    let platform = env.platform;
    let home = env.home.clone();
    let getenv = env.getenv.clone();
    let read_file = env.read_file.clone();
    let probe = (s.request.probe && !matches!(s.request.scope, Scope::Applications(_)))
        .then(|| env.probe.clone());
    let cancel = s.cancel.clone();
    let resolved = engine.run_blocking(&s.cancel, move || {
        targets::resolve_discovery(
            platform,
            home,
            &*getenv,
            &*read_file,
            probe.as_deref(),
            &|| cancel.is_cancelled(),
        )
    })?;
    let locations = RegistryContext::from(&resolved);
    let ts = resolved.targets;
    let (roots, labels) = ts
        .into_iter()
        .map(|t| {
            (
                t.path,
                RootLabel {
                    id: t.id.into(),
                    name: t.name.into(),
                    category: t.category.as_str().into(),
                    notes: t.notes.into(),
                },
            )
        })
        .unzip();
    Ok((roots, labels, locations))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::MemFs;
    use std::time::Duration;

    #[test]
    fn a_cancelled_metadata_job_cannot_retain_the_scan() {
        let wait = Duration::from_secs(10);
        let text = "[Desktop Entry]\nType=Application\nName=Example\n";
        let fs = Arc::new(MemFs::new());
        fs.file("/apps/test.desktop", text.len() as u64, text.len() as u64);
        let mut locations = Locations::suggested(Platform::Linux, None, &|_| None);
        locations.clear();
        locations.add("/apps".into(), false).unwrap();

        let engine = Arc::new(Engine::new(fs.clone(), 3));
        let mut releases = Vec::new();

        for _ in 0..2 {
            let opts = ScanOptions::new(locations.paths.to_vec());
            let scan = Arc::new(engine.scan(&opts, &CancelToken::new(), None).unwrap());
            let weak = Arc::downgrade(&scan);
            let (entered, gate) = bounded(1);
            let (release, blocked) = bounded(1);
            releases.push(release);
            let reader = fs.application_reader(move |_, _| {
                entered.send(()).unwrap();
                blocked.recv_timeout(wait).unwrap();
                Ok(text.into())
            });
            let cancel = CancelToken::new();
            let stop = cancel.clone();
            let pool = engine.clone();
            let selected = locations.clone();
            let driver = std::thread::spawn(move || {
                application_index(&pool, &scan, selected, Some(reader), None, &stop)
            });
            gate.recv_timeout(wait).unwrap();
            cancel.cancel();
            assert!(matches!(
                driver.join().unwrap(),
                Err(ScanError::Interrupted)
            ));
            assert!(
                weak.upgrade().is_none(),
                "blocked metadata read retained the arena"
            );
        }

        for release in releases {
            release.send(()).unwrap();
        }
    }
}
