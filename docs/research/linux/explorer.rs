//! Compiled as a child of the assessed tests/tui.rs by run.py.
//! No native providers, terminal sessions, tools or live inspections.
use super::*;
use crossbeam_channel::{bounded, never};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Instant;
use sweep::classify::{GroupBy, RegistryContext};
use sweep::targets::ConfigRead;
use sweep::tui::Next;
use sweep::tui::query;

const DIRECT: bool = option_env!("SWEEP_STUDY_DIRECT").is_some();

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Calls {
    snapshots: usize,
    env: usize,
    config: usize,
    probes: usize,
    volumes: usize,
}

struct Trial {
    name: &'static str,
    fs: Arc<MemFs>,
    h: Harness,
    calls: Arc<Mutex<Calls>>,
    before: usize,
    settled: (Calls, usize),
    direct: bool,
}

fn capacity(mount: &str) -> Volume {
    Volume {
        mount_point: mount.into(),
        total: 500_000_000_000,
        available: 200_000_000_000,
        ..Default::default()
    }
}

impl Trial {
    fn new(name: &'static str, fs: Arc<MemFs>, roots: &[&str]) -> Self {
        let mut cfg = config(roots);
        let defaults = roots.is_empty();
        if defaults {
            cfg.request.scope = Scope::Defaults;
            cfg.request.probe = true; // Sensitivity control only. All probes are closures.
        }
        let calls = Arc::new(Mutex::new(Calls::default()));
        let (e, c, p, v) = (calls.clone(), calls.clone(), calls.clone(), calls.clone());
        let (enter, entered) = bounded(1);
        let (release, gate) = bounded(1);
        let direct = DIRECT && !defaults;
        let gated = name == "browse" && !direct;
        let env = DriverEnv {
            home: cfg.home.clone(),
            getenv: Arc::new(move |key| {
                let mut n = e.lock().unwrap();
                // Inputs::capture reads GOPATH exactly once per resolver pass.
                n.snapshots += usize::from(key == "GOPATH");
                n.env += 1;
                (key == "CARGO_HOME").then(|| "/r/tools".into())
            }),
            read_file: Arc::new(move |path, _| {
                c.lock().unwrap().config += 1;
                Ok(if path.ends_with(".npmrc") {
                    ConfigRead::present("cache=/synthetic/npm\n".into())
                } else {
                    ConfigRead::absent()
                })
            }),
            probe: Arc::new(move |_, _| {
                p.lock().unwrap().probes += 1;
                None
            }),
            volume_of: Arc::new(move |_| {
                v.lock().unwrap().volumes += 1;
                if gated {
                    enter.try_send(()).unwrap();
                    gate.recv_timeout(WAIT).unwrap();
                }
                Ok(capacity("/fixture"))
            }),
        };
        let mut h = Harness::new(Engine::new(fs.clone(), 2), cfg, env, 140, 36);
        if gated {
            entered.recv_timeout(WAIT).unwrap();
            assert!(h.pump_until(WAIT, |a| a.phase == Phase::Browsing));
            assert!(h.app().data.as_ref().unwrap().volumes.is_none());
            h.chars("1");
            assert!(h.render().contains("Volumes: looking up"));
            release.try_send(()).unwrap();
            eprintln!("normal Finished browsable while volume callback blocked");
        }
        let mut trial = Self {
            name,
            h,
            fs,
            calls,
            before: 0,
            settled: Default::default(),
            direct,
        };
        trial.loaded();
        trial
    }

    fn snapshot(&self) -> (Calls, usize) {
        (
            *self.calls.lock().unwrap(),
            self.fs.stats.opens.load(SeqCst),
        )
    }

    fn record(&mut self, trees: usize) {
        self.settled = self.snapshot();
        let (n, opens) = self.settled;
        let g = self.h.app().generation;
        let probes = if self.h.app().request.probe { 3 } else { 0 };
        let expected = if self.direct {
            Calls::default()
        } else {
            Calls {
                snapshots: 1,
                env: 26,
                config: 4,
                probes,
                volumes: trees,
            }
        };
        assert_eq!(n, expected, "{} g{g}", self.name);
        eprintln!(
            "calls {} g{g} discovery={} env={} config={} probes={} volume={} opens={}",
            self.name,
            n.snapshots,
            n.env,
            n.config,
            n.probes,
            n.volumes,
            opens - self.before
        );
    }

    fn loaded(&mut self) {
        assert!(self.h.settle());
        let a = self.h.app();
        let d = a.data.as_ref().unwrap();
        assert_eq!(d.generation, a.generation);
        assert_eq!(d.labels.is_empty(), !d.default_targets());
        assert_eq!(
            d.locations.as_ref() == &RegistryContext::default(),
            self.direct
        );
        assert!(a.analysis().is_some());
        let r = res(&self.h);
        if let Scope::Paths(paths) = &a.request.scope {
            assert!(r.roots().iter().map(|root| &root.requested).eq(paths));
        }
        assert!(!r.trees().is_empty());
        self.record(r.trees().len());
        assert!(self.settled.1 > self.before);
        let st = r.totals();
        let issues: Vec<_> = r
            .issues_in_order()
            .into_iter()
            .map(|(id, i)| (r.node(id).path(), i.op, i.class()))
            .collect();
        eprintln!(
            "same {} g{} logical/allocated/unique={}/{}/{} issues={issues:?}",
            self.name,
            self.h.app().generation,
            st.logical,
            st.allocated,
            st.unique
        );
        self.overview();
    }

    fn overview(&mut self) {
        self.h.chars("1");
        let frame = self.h.render();
        let d = self.h.app().data.as_ref().unwrap();
        let volumes = d.volumes.as_ref().unwrap();
        assert!(!frame.contains("looking up") && !frame.contains("/stale"));
        if self.direct {
            assert!(
                volumes.is_empty()
                    && frame.contains("Volumes: unavailable")
                    && !frame.contains("capacity"),
                "{frame}"
            );
        } else {
            assert_eq!(volumes, &[capacity("/fixture")]);
            assert!(
                frame.contains("/fixture") && frame.contains("capacity"),
                "{frame}"
            );
        }
        self.h.chars("2");
    }

    fn rescan(&mut self, key: &str) {
        assert_eq!(self.snapshot(), self.settled, "browsing performed I/O");
        self.before = self.settled.1;
        *self.calls.lock().unwrap() = Calls::default();
        self.h.chars(key);
        assert!(matches!(self.h.app().mode, Mode::Confirm(_)));
        self.h.chars("y");
    }

    fn quit(mut self) {
        if !self.h.app().phase.scanning() {
            assert!(self.h.settle());
        }
        assert_eq!(self.snapshot(), self.settled, "browsing performed I/O");
        let threads = exits(&self.h);
        self.h.chars("q");
        assert_eq!(self.h.app().exit, Some(0));
        self.h.rt.shutdown();
        self.h.rt.shutdown();
        assert!(threads.iter().all(ended));
        assert!(self.h.rt.closed());
        assert_eq!(self.snapshot(), self.settled, "late calls at shutdown");
        assert_eq!(self.fs.stats.open_now.load(SeqCst), 0);
    }
}

fn highlight(h: &mut Harness, path: &str) {
    let id = node(h, path);
    h.rt.app.goto(id);
    assert_eq!(highlighted_path(h), path);
}

fn mark(h: &mut Harness, path: &str) {
    highlight(h, path);
    h.chars(" ");
    assert!(h.settle());
}

fn browse() {
    let mut trial = Trial::new("browse", fixture(), &["/r"]);
    let h = &mut trial.h;
    let result = res(h);
    assert!(result.issues_in_order().is_empty());
    h.key(KeyCode::Enter);
    assert_eq!(h.app().explorer.dir, Some(node(h, "/r/cache")));
    h.key(KeyCode::Backspace);
    h.chars("sg");
    assert_eq!(highlighted_path(h), "/r/.hidden");
    h.chars("Sg");
    assert_eq!(highlighted_path(h), "/r/名前.txt");
    h.chars("mmmFDEEP");
    assert!(h.settle());
    assert_eq!(h.app().search.list.rows.as_ref().unwrap().rows.len(), 1);
    h.key(KeyCode::Enter);
    h.key(KeyCode::Enter);
    assert_eq!(highlighted_path(h), "/r/cache/nested/deep.log");
    h.chars("i");
    assert!(h.render().contains("Allocated"));
    h.chars("i3");
    assert!(h.settle());
    let big = "/r/apps/big.bin";
    let link = "/r/cache/hl";
    let files = &h.app().files.list.rows.as_ref().unwrap().rows;
    assert_eq!(
        *files,
        [node(h, big), node(h, link), node(h, "/r/cache/data")]
    );
    assert!(h.render().contains("(link)"));
    let alloc = result.node(node(h, big)).allocated();
    assert_eq!(result.node(node(h, big)).stats().unique, alloc);
    assert_eq!(result.node(node(h, link)).stats().unique, 0);
    mark(h, link);
    let local = h.app().selection.local.unwrap();
    assert_eq!((local.unique, local.shared_observed.bytes), (alloc, alloc));
    mark(h, big);
    assert_eq!(h.app().selection.local.unwrap().unique, alloc);
    mark(h, "/r/apps");
    let totals = h.app().selection.totals;
    let local = h.app().selection.local.unwrap();
    let apps = result.node(node(h, "/r/apps")).stats();
    assert_eq!((totals.selected, totals.nested), (3, 1));
    assert_eq!(totals.allocated, apps.allocated + alloc);
    assert_eq!(
        totals.logical,
        apps.logical + result.node(node(h, link)).logical()
    );
    assert_eq!(local.unique, apps.allocated);
    assert_eq!(local.shared_observed.bytes, 0);
    h.chars("4");
    assert!(h.render().contains("Unique within the selection"));
    assert!(Arc::ptr_eq(&res(h), &result));
    eprintln!(
        "same browse search=deep.log largest=big.bin,hl,data link scan={alloc}/0 alone={alloc} pair={alloc} marks=3 nested=1 logical/allocated/local={}/{}/{}",
        totals.logical, totals.allocated, local.unique
    );
    trial.quit();
}

fn label(h: &Harness, path: &str, expected: Option<(&str, &str)>) {
    let analysis = h.app().analysis().unwrap();
    let entry = analysis
        .classification
        .effective(&res(h), node(h, path))
        .unwrap()
        .primary;
    assert_eq!(
        entry.map(|e| (e.rule().id, e.confidence.as_str())),
        expected,
        "{path}"
    );
    if let Some(e) = entry {
        let via = detail(h, path, "Provenance");
        assert_eq!(e.provenance, sweep::classify::Provenance::Observed);
        assert_eq!(
            via.starts_with("matched this entry"),
            matches!(e.via, sweep::classify::Via::Direct)
        );
        eprintln!(
            "label {path} {} {} {} {via}",
            e.rule().id,
            e.confidence.as_str(),
            e.basis().as_str()
        );
    } else {
        assert!(detail(h, path, "Label").starts_with("none"));
        eprintln!("label {path} unclassified");
    }
}

fn classification() {
    let fs = dev();
    fs.file("/r/tools/registry/pkg/Cargo.toml", 10, 4096)
        .file("/r/tools/registry/pkg/target/CACHEDIR.TAG", 10, 4096)
        .file("/r/tools/registry/pkg/target/lib", 120000, 122880)
        .file("/r/tools/config.toml", 8, 4096)
        .file("/r/app/target/debug/large", 450000000, 450002944)
        .link("/r/app/target/debug/large", "/r/notes/link");
    let mut trial = Trial::new("labels", fs, &["/r"]);
    let h = &mut trial.h;
    label(h, "/r/app", Some(("project.rust", "inferred")));
    label(h, "/r/app/target", Some(("rust.target", "recognized")));
    label(h, "/r/web", Some(("project.node", "inferred")));
    label(
        h,
        "/r/web/node_modules",
        Some(("node.node-modules", "inferred")),
    );
    label(h, "/r/lone/target", None);
    label(
        h,
        "/r/tools",
        (!DIRECT).then_some(("rust.cargo-home", "recognized")),
    );
    label(
        h,
        "/r/tools/registry",
        (!DIRECT).then_some(("rust.registry", "recognized")),
    );
    let inside = "/r/tools/registry/pkg";
    let target = "/r/tools/registry/pkg/target";
    label(
        h,
        inside,
        Some(if DIRECT {
            ("project.rust", "inferred")
        } else {
            ("rust.registry", "inferred")
        }),
    );
    label(
        h,
        target,
        Some(if DIRECT {
            ("rust.target", "recognized")
        } else {
            ("rust.registry", "inferred")
        }),
    );
    for path in [inside, target] {
        assert_eq!(
            detail(h, path, "Provenance").starts_with("inherited from /r/tools/registry"),
            !DIRECT
        );
    }
    let r = res(h);
    let t = r.totals();
    let summary = &h.app().analysis().unwrap().summary;
    let u = summary.unclassified();
    for by in GroupBy::ALL {
        let mut sum = (0, 0, 0);
        for group in summary.groups(by) {
            let a = group.exclusive;
            sum.0 += a.logical;
            sum.1 += a.allocated;
            sum.2 += a.unique;
        }
        assert_eq!(
            (sum.0 + u.logical, sum.1 + u.allocated, sum.2 + u.unique),
            (t.logical, t.allocated, t.unique)
        );
        if by == GroupBy::Ecosystem {
            eprintln!(
                "groups logical/allocated/unique={}/{}/{} unclassified={}/{}/{} all groupings reconcile",
                sum.0, sum.1, sum.2, u.logical, u.allocated, u.unique
            );
        }
    }
    h.chars("6");
    assert!(h.render().contains("Storage by ecosystem"));
    h.chars("2");
    assert_eq!(highlighted_path(h), "/r/app");
    h.key(KeyCode::Enter);
    assert_eq!(highlighted_path(h), "/r/app/target");
    h.chars("i");
    assert!(h.render().contains("rust.target"));
    h.chars("i");
    mark(h, "/r/app/target");
    mark(h, "/r/web/node_modules");
    h.chars("4");
    assert!(h.render().contains("node_modules"));
    assert!(h.render().contains("/r/app/target"));
    eprintln!(
        "same compare target={} node_modules={} selected={}",
        r.node(node(h, "/r/app/target")).stats().allocated,
        r.node(node(h, "/r/web/node_modules")).stats().allocated,
        h.app().selection.totals.allocated
    );
    assert_eq!(h.app().selection.totals.allocated, 452_507_040);
    open_review(h);
    let plan = &h.app().review.plan.as_ref().unwrap().0;
    let candidate = plan
        .candidates()
        .iter()
        .find(|c| c.path == Path::new(target))
        .map(|c| c.status());
    assert_eq!(candidate, DIRECT.then_some(sweep::plan::Status::Potential));
    assert_eq!(plan.counts().potential, if DIRECT { 2 } else { 1 });
    eprintln!(
        "Review nested registry target={candidate:?} total potential={}",
        plan.counts().potential
    );
    h.chars("2");
    trial.quit();
}

fn incomplete() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/empty", 0, 0)
        .file("/r/denied", 4, 4096)
        .fail_lstat("/r/denied", libc::EACCES);
    let mut trial = Trial::new("missing", fs, &["/r"]);
    let h = &mut trial.h;
    let r = res(h);
    let bad = node(h, "/r/denied");
    let good = node(h, "/r/empty");
    assert!(r.node(good).has_meta() && !r.node(bad).has_meta());
    assert_eq!(r.node(bad).state(), sweep::storage::State::Unreadable);
    assert_eq!(r.node(bad).kind(), sweep::platform::Kind::File);
    assert_eq!(r.issues_in_order().len(), 1);
    assert_eq!(
        r.node(bad).issues()[0].class(),
        sweep::platform::ErrClass::Permission
    );
    h.chars("1");
    assert!(h.render().contains("INCOMPLETE") && !r.totals().complete());
    h.chars("2");
    assert!(h.render().contains("INCOMPLETE") && h.render().contains("≥ 0 B"));
    h.chars("Fdenied");
    assert!(h.settle());
    assert!(h.render().contains("≥ 0 B") && h.render().contains("denied"));
    h.key(KeyCode::Enter);
    h.chars("3");
    assert!(h.settle());
    assert!(h.app().files.list.rows.as_ref().unwrap().rows.is_empty());
    h.chars("t0");
    h.key(KeyCode::Enter);
    assert!(h.settle());
    let list = &h.app().files;
    assert_eq!(list.min_size, 0);
    let spec = query::FilesSpec {
        min_size: 0,
        measure: Measure::Allocated,
        sort: list.sort,
        text: String::new(),
    };
    let rows = query::largest_files(&r, &spec, &|| false).unwrap();
    assert_eq!(rows.rows, list.list.rows.as_ref().unwrap().rows);
    assert_eq!(rows.rows, [bad, good]);
    assert_eq!(rows.value, 0);
    let screen = h.render();
    let row = |p: &str| {
        screen
            .lines()
            .find(|l| l.contains(p))
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let denied = row("/r/denied");
    let empty = row("/r/empty");
    assert!(
        denied.contains('!')
            && denied.contains("≥ 0 B")
            && !empty.contains('!')
            && empty.contains("0 B"),
        "{screen}"
    );
    assert!(
        screen.contains("2 files · 0 B") && !screen.contains("INCOMPLETE"),
        "{screen}"
    );
    h.chars("i");
    assert!(
        h.render().contains("unavailable")
            && detail(h, "/r/denied", "Size").contains("metadata could not be read"),
        "{}",
        h.render()
    );
    h.key(KeyCode::Down);
    assert_eq!(h.app().highlighted(), Some(good));
    assert!(h.render().contains("Allocated"));
    assert_eq!(detail(h, "/r/empty", "Allocated"), "0 B");
    eprintln!(
        "same threshold=0 rows=2 value=0 INCOMPLETE=Overview+Explorer, absent in Largest Files | {denied} | {empty} | details: {} vs 0 B",
        detail(h, "/r/denied", "Size")
    );
    h.chars("i");
    mark(h, "/r/denied");
    h.chars("4");
    assert_eq!(h.app().selection.local.unwrap().no_identity, 1);
    assert!(h.render().contains("size unknown"), "{}", h.render());
    eprintln!(
        "same unavailable size: Explorer and Search ≥ 0 B, Selection without metadata (size unknown)"
    );
    trial.quit();
}
fn rescans() {
    use query::{AnalysisHandle, Answer, Output};
    use sweep::tui::app::AnalysisState;
    let fs = dev();
    let strong = "/r/app/target/debug/app";
    let weak = "/r/notes/readme.txt";
    let changed = "/r/app/src/main.rs";
    let outside = "/r/web/node_modules";
    let signature = "/r/app/target/CACHEDIR.TAG";
    fs.set_btime(weak, 0);
    let mut trial = Trial::new("rescan", fs.clone(), &["/r"]);
    let h = &mut trial.h;
    for path in [strong, weak, changed, outside] {
        mark(h, path);
    }
    let original = res(h);
    let old = h.app().analysis().unwrap().clone();
    label(h, "/r/app/target", Some(("rust.target", "recognized")));
    fs.modify(strong, 3000000);
    fs.replace_file(changed, 8192);
    fs.remove(signature);
    trial.rescan("r");
    let h = &mut trial.h;
    // Reuse the current query ID so generation, not an ID mismatch, rejects it.
    assert!(h.pump_until(WAIT, |a| a.data.as_ref().is_some_and(|d| d.generation == 2)));
    let AnalysisState::Pending(Some(id)) = h.app().data.as_ref().unwrap().analysis else {
        panic!("expected pending analysis")
    };
    h.send(Msg::Answer(Answer {
        id,
        generation: 1,
        output: Output::Classified(AnalysisHandle(old.clone())),
    }));
    assert!(h.app().analysis().is_none());
    trial.loaded();
    let h = &mut trial.h;
    assert_eq!(kept(h), [strong, outside]);
    let lost = dropped(h);
    assert_eq!(lost.len(), 2);
    assert!(lost.contains(&(changed.into(), Reason::Replaced)));
    assert!(lost.contains(&(weak.into(), Reason::Unverifiable)));
    assert!(!Arc::ptr_eq(&old, h.app().analysis().unwrap()));
    assert_eq!(res(h).node(node(h, strong)).allocated(), 3000000);
    label(h, "/r/app/target", Some(("rust.target", "inferred")));
    h.chars("4D");
    let frame = h.render();
    assert!(
        frame.contains(Reason::Replaced.label()) && frame.contains(Reason::Unverifiable.label()),
        "{frame}"
    );
    h.key(KeyCode::Esc);
    highlight(h, "/r/app");
    fs.file(signature, 10, 4096);
    trial.rescan("R");
    let h = &mut trial.h;
    // The old result must not even install transiently while a new scan is pending.
    let second = res(h);
    h.send(Msg::Driver(DriverEvent::Finished {
        generation: 1,
        result: original,
        labels: Default::default(),
        locations: Default::default(),
    }));
    assert!(Arc::ptr_eq(&second, &res(h)) && h.app().phase.scanning());
    trial.loaded();
    let h = &mut trial.h;
    assert_eq!(kept(h), [strong]);
    assert_eq!(dropped(h), [(outside.into(), Reason::OutsideScope)]);
    assert_eq!(h.app().request.scope, Scope::Paths(vec!["/r/app".into()]));
    label(h, "/r/app/target", Some(("rust.target", "recognized")));
    h.send(Msg::Driver(DriverEvent::Volumes {
        generation: 2,
        volumes: vec![capacity("/stale")],
    }));
    trial.overview();
    eprintln!(
        "same rescan strong modified kept, Replaced + Unverifiable, narrowed /r/app OutsideScope, stale analysis/result/volume rejected"
    );

    let before = res(&trial.h);
    let analysis = trial.h.app().analysis().unwrap().clone();
    let mut gate = fs.gate_resolve("/r/app");
    fs.remove(strong);
    trial.rescan("r");
    gate.entered.recv_timeout(WAIT).unwrap();
    let h = &mut trial.h;
    ctrl(h, 'c');
    assert!(h.pump_until(WAIT, |a| a.phase == Phase::Browsing));
    // settle() could succeed on the retained result alone. Drain the cancelled
    // generation's actual follow-up before sampling its callbacks.
    let deadline = Instant::now() + WAIT;
    loop {
        let remaining = deadline.checked_duration_since(Instant::now()).unwrap();
        let Next::Msg(m) = h.rt.next(&never(), &never(), Some(remaining)) else {
            panic!("missing completion")
        };
        let done = matches!(m, Msg::Driver(DriverEvent::Volumes { generation: 4, .. }));
        h.send(m);
        if done {
            break;
        }
    }
    gate.release();
    assert!(Arc::ptr_eq(&res(h), &before));
    assert!(Arc::ptr_eq(h.app().analysis().unwrap(), &analysis));
    assert_eq!(h.app().data.as_ref().unwrap().generation, 3);
    assert_eq!(kept(h), [strong]);
    assert_eq!(h.app().request.scope, Scope::Paths(vec!["/r/app".into()]));
    trial.record(0);
    trial.overview();
    trial.h.chars("4");
    assert!(trial.h.render().contains(strong));
    eprintln!(
        "same cancel g4 during resolution -> retained g3 scan, analysis, scope and marked path"
    );
    // A separate blocked replacement must not pin q or runtime teardown.
    let mut quit_gate = fs.gate_resolve("/r/app");
    trial.rescan("r");
    quit_gate.entered.recv_timeout(WAIT).unwrap();
    trial.record(0);
    trial.quit();
    quit_gate.release();
    eprintln!("same quit g5 during resolution -> both session threads exited before gate release");
}

fn actions() {
    use sweep::tui::live::Inspect;
    let mut trial = Trial::new("actions", review_fixture(), &["/r"]);
    let h = &mut trial.h;
    let dispatched = Arc::new(AtomicUsize::new(0));
    let count = dispatched.clone();
    h.rt.set_inspector(Inspect(Arc::new(move |_, _, _| {
        count.fetch_add(1, SeqCst);
        Err("research stub".into())
    })));
    mark(h, "/r/a/target");
    let ordinary = kept(h);
    assert!(!footer_keys(h).contains("W Sweep"));
    h.chars("4");
    assert!(h.render().contains("Sweep unavailable"));
    h.chars("W");
    assert!(
        h.app()
            .message
            .as_deref()
            .unwrap()
            .contains("Sweep unavailable")
    );
    assert_eq!(h.app().view, View::Selection);
    h.resize(140, 100);
    h.chars("?");
    let help = h.render();
    for offer in ["7 / p", "L inspect", "permanent deletion", "APFS clones"] {
        assert!(help.contains(offer), "{offer} missing in {help}");
    }
    h.key(KeyCode::Esc);
    h.resize(140, 36);
    h.chars("6");
    assert!(h.render().contains("7 Review"));
    h.key(KeyCode::Tab);
    assert!(h.settle() && h.app().view == View::Review);
    h.chars("2p");
    assert!(h.settle() && h.app().view == View::Review);
    h.chars("2");
    open_review(h);
    assert!(h.render().contains("READ-ONLY"));
    let counts = h.app().review.plan.as_ref().unwrap().0.counts();
    assert_eq!((counts.potential, counts.blocked), (2, 1));
    h.chars("A");
    assert!(h.settle());
    assert_eq!(h.app().review.selected(), 2);
    h.chars("V");
    assert!(footer_keys(h).contains("L inspect"));
    assert_eq!(dispatched.load(SeqCst), 0);
    h.chars("L");
    assert!(h.pump_until(WAIT, |a| {
        a.review
            .live_status
            .as_deref()
            .is_some_and(|s| s.contains("research stub"))
    }));
    assert_eq!(dispatched.load(SeqCst), 1);
    assert_eq!(kept(h), ordinary);
    eprintln!(
        "same actions help=7/p,L,W footer=W absent W=unavailable Review=Tab,p,7 potential={} blocked={} ordinary=1 review=2 L hint -> stub=1 native=0",
        counts.potential, counts.blocked
    );
    h.chars("2");
    trial.quit();
}

// The proposed workflow, using only the retained views and ordinary key input.
fn project() {
    let fs = dev();
    let binary = "/r/app/target/debug/app";
    fs.modify(binary, 450_000_000);
    let mut dot = Trial::new("dot", fs.clone(), &["."]);
    let h = &mut dot.h;
    let r = res(h);
    assert_eq!(r.node(r.trees()[0]).path(), Path::new("/"));
    h.key(KeyCode::Enter);
    assert_eq!(highlighted_path(h), "/r/app");
    h.key(KeyCode::Enter);
    assert_eq!(highlighted_path(h), "/r/app/target");
    h.chars(" Fnode_modules");
    assert!(h.settle());
    h.key(KeyCode::Enter);
    assert_eq!(highlighted_path(h), "/r/web/node_modules");
    h.chars(" 4");
    assert!(h.settle());
    let marks = kept(h);
    assert_eq!(marks, ["/r/app/target", "/r/web/node_modules"]);
    let total = h.app().selection.totals.allocated;
    assert_eq!(total, 450_504_096);
    assert!(h.render().contains("/r/app/target"));
    fs.modify(binary, 50_000_000);
    dot.rescan("r");
    dot.loaded();
    dot.h.chars("4");
    assert_eq!(kept(&dot.h), marks);
    assert_eq!(dot.h.app().selection.totals.allocated, 50_504_096);
    assert!(dot.h.render().contains("/r/web/node_modules"));
    eprintln!(
        "same dot Enter, Enter, mark target, search and mark node_modules, Selection, rescan: marks=2 allocated={total}->50504096"
    );
    dot.quit();
}

#[test]
fn compare() {
    let fs = dev();
    fs.mkdir_all("/r/tools");
    Trial::new("defaults", fs, &[]).quit();
    project();
    Trial::new("two", fixture(), &["/r/apps", "/r/cache"]).quit();
    browse();
    classification();
    incomplete();
    rescans();
    actions();
    if DIRECT {
        eprintln!(
            "Explicit Overview: Volumes: unavailable after every load, stale reply and cancellation"
        );
    } else {
        eprintln!(
            "Explicit Overview: /fixture capacity after every load, stale reply and cancellation"
        );
    }
    eprintln!(
        "same all sessions: browsing delta=0, q=0, shutdown twice, driver/query exited, no late calls, no open directories"
    );
}
