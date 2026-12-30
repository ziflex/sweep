use super::*;

const ORDER: [&str; 7] = [
    "/r/out/a/channel",
    "/r/out/a/log",
    "/r/out/a",
    "/r/out/b/input.c",
    "/r/out/b",
    "/r/out/fifo",
    "/r/out",
];
const WARNING: &str = "Removing pipe names can disrupt jobs.";

fn output() -> Arc<MemFs> {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/sentinel", 1, 1)
        .file(ORDER[1], 8, 512)
        .fifo(ORDER[0])
        .mkdir_all(ORDER[4])
        .fifo(ORDER[3])
        .file(ORDER[5], 9, 512);

    fs
}

#[test]
fn confirmed_order_cancel_refresh_and_replay() {
    for marks in [&[6][..], &[0], &[6, 0]] {
        let fs = output();
        let sentinel = fs.id("/r/sentinel");
        let (mut t, log) = setup(fs.clone(), Behavior::Remove);
        let generation = t.app().generation;
        let order = ORDER.map(|p| node(&t, p));
        let single = marks == [0];
        let expected = if single { &order[..1] } else { &order[..] };

        for &i in marks {
            mark(&mut t, ORDER[i]);
        }

        let reads = fs.stats.reads.load(Ordering::SeqCst);
        t.resize(100, 24);

        for cancel in [true, false] {
            let review = prepare(&mut t, "W", Page::Confirm);

            let counts = if single {
                "1 entry · 1 root · 1 named pipe"
            } else {
                "7 entries · 1 root · 2 named pipes"
            };

            assert!(review.contains(counts), "{review}");
            assert!(review.contains("[ Cancel ]    Delete"));
            assert_eq!(review.matches(WARNING).count(), 1);
            assert!(review.contains("named pipe  /r/out/a/channel"));
            assert_eq!(review.contains("named pipe  /r/out/b/input.c"), !single);
            assert!(!review.contains("named pipe  /r/out/fifo"));
            assert_eq!(fs.stats.reads.load(Ordering::SeqCst), reads);
            assert_eq!(log.factories.load(Ordering::SeqCst), 0);
            assert!(log.attempts.lock().unwrap().is_empty());

            if !cancel {
                break;
            }

            if marks == [6] {
                capture("pipes", &review);
                t.resize(40, 10);
                capture("pipes-40x10", &t.render());
                t.key(KeyCode::End);
                let end = t.render();
                assert!(end.contains(WARNING) && end.contains("/r/out"), "{end}");
                t.resize(100, 24);
                t.render();
            }

            t.key(KeyCode::Enter);
            assert_eq!(t.app().sweep.page, Page::Closed);
            assert_eq!(t.app().generation, generation);
        }

        accept(&mut t);
        finished(&mut t);
        assert_eq!(log.factories.load(Ordering::SeqCst), 1);
        assert_eq!(*log.attempts.lock().unwrap(), expected);
        assert_eq!(t.app().generation, generation + 1);
        assert_eq!(fs.stats.pipe_opens.load(Ordering::SeqCst), 0);
        assert_eq!(fs.id("/r/sentinel"), sentinel);
        assert!(t.app().selection.set.is_empty());
        let result = t.app().result().unwrap();

        for (i, p) in ORDER.iter().enumerate() {
            assert_eq!(
                locate::find(result, p.as_bytes()).is_some(),
                single && i != 0
            );
        }

        let report = t.render();
        assert!(report.contains(&format!("{} confirmed removed", expected.len())));
        t.key(KeyCode::Esc);
        t.chars("V");
        assert_eq!(report.split("\n\n").next(), t.render().split("\n\n").next());
        assert_eq!(t.app().generation, generation + 1);
        assert_eq!(*log.attempts.lock().unwrap(), expected);
    }
}

#[test]
fn remaining_counts_only_reviewed_names_without_classification() {
    let fs = output();
    fs.other("/r/out/b/socket").fifo("/r/survivor");
    let (mut t, log) = setup(fs.clone(), Behavior::Remove);
    t.rt.app.data.as_mut().unwrap().analysis =
        crate::tui::app::AnalysisState::Failed("fixture".into());
    let root = mark(&mut t, ORDER[6]);
    let child = mark(&mut t, ORDER[0]);
    let pipe = mark(&mut t, "/r/survivor");
    let reads = fs.stats.reads.load(Ordering::SeqCst);

    for cancel in [true, false] {
        let blocked = prepare(&mut t, "W", Page::Blocked);
        assert!(blocked.contains("/r/out/b/socket") && !blocked.contains(WARNING));
        let reduced = prepare(&mut t, "s", Page::Confirm);
        assert!(
            reduced.contains("1 entry · 1 root · 1 named pipe"),
            "{reduced}"
        );
        assert!(reduced.contains("classification unavailable") && reduced.contains(WARNING));
        assert!(!reduced.contains("label warning"));
        assert!(reduced.contains("named pipe  /r/survivor") && reduced.contains("[ Cancel ]"));
        assert_eq!(fs.stats.reads.load(Ordering::SeqCst), reads);
        assert_eq!(log.factories.load(Ordering::SeqCst), 0);
        assert_eq!(t.app().selection.set, [pipe].into());

        if cancel {
            t.resize(40, 10);
            let narrow = t.render();
            assert!(
                narrow.contains("1 entry · 1 root · 1 named pipe"),
                "{narrow}"
            );
            assert!(narrow.contains(WARNING) && narrow.contains("[ Cancel ]    Delete"));
            t.key(KeyCode::End);
            assert!(t.render().contains(WARNING));
            t.key(KeyCode::Enter);
            t.resize(100, 24);
            assert_eq!(t.app().selection.set, [root, child, pipe].into());
        }
    }

    accept(&mut t);
    finished(&mut t);
    assert_eq!(*log.attempts.lock().unwrap(), [pipe]);

    for path in ORDER.into_iter().chain(["/r/out/b/socket", "/r/sentinel"]) {
        node(&t, path);
    }
}

#[test]
fn skipped_pipes_cannot_warn_for_an_ordinary_remaining_file() {
    let fs = output();
    fs.other("/r/out/socket");
    let (mut t, log) = setup(fs, Behavior::Remove);
    mark(&mut t, ORDER[6]);
    let file = mark(&mut t, "/r/sentinel");
    prepare(&mut t, "W", Page::Blocked);
    let reduced = prepare(&mut t, "s", Page::Confirm);
    assert!(reduced.contains("1 entry · 1 root"));
    assert!(!reduced.contains(WARNING));
    assert_eq!(t.app().sweep.preview.as_ref().unwrap().pipes, 0);
    assert_eq!(t.app().selection.set, [file].into());
    t.key(KeyCode::Enter);
    assert!(log.attempts.lock().unwrap().is_empty());
}

#[test]
fn surviving_pipe_link_keeps_its_type_during_refresh() {
    use crate::platform::Provider;

    let fs = output();
    fs.link(ORDER[0], "/r/peer");
    let (mut t, log) = setup(fs.clone(), Behavior::Remove);
    let removed = mark(&mut t, ORDER[0]);
    let peer = node(&t, "/r/peer");
    let mut gate = refresh::blocked(&mut t, &fs);
    let d = t.app().data.as_ref().unwrap();
    let n = d.result.node(peer);
    assert_eq!(n.special(), SpecialEvidence::Fifo);
    assert_eq!(n.link_group().unwrap().paths, 2);
    assert_eq!(d.projection.totals(&d.result).others, 2);
    assert!(d.projection.hidden(removed) && !d.projection.hidden(peer));
    assert!(d.projection.unique_pending());
    assert_eq!(*log.attempts.lock().unwrap(), [removed]);

    fs.set_nlink("/r/peer", 1);
    gate.release();
    finished(&mut t);
    let result = t.app().result().unwrap();
    let survivor = result.node(node(&t, "/r/peer"));
    assert_eq!(survivor.special(), SpecialEvidence::Fifo);
    assert!(survivor.link_group().is_none());
    assert_eq!(result.totals().others, 2);
    assert_eq!(fs.stats.pipe_opens.load(Ordering::SeqCst), 0);

    // Exercise the counter's rejection path on the in-memory provider.
    assert!(fs.open_dir("/r/peer".as_ref(), survivor.file_id()).is_err());
    assert_eq!(fs.stats.pipe_opens.load(Ordering::SeqCst), 1);
}
