//! Prove the inspection uses only loaded evidence, including across UX.6.
use super::*;
use KeyCode::{Down, End, Enter, Esc};

#[test]
fn every_diagnostic_and_filtered_jump_use_zero_provider_reads() {
    let fs = diagnostic_fixture::mixed();
    let mut cfg = config();
    cfg.request.scope = Scope::Paths(diagnostic_fixture::ROOTS.iter().map(Into::into).collect());
    let mut t = Harness::new(Engine::new(fs.clone(), 2), cfg, env(), 80, 24);
    assert!(t.settle());
    t.chars("2/keep");
    t.key(Enter);
    t.chars(" ");
    assert!(t.settle());
    let before = t.render();
    let generation = t.app().generation;
    let reads = fs.stats.reads.load(Ordering::SeqCst);
    let original = t.app().selection.set.clone();
    assert!(reads > 0);
    assert_eq!(original, [node(&t, "/r/keep")].into());
    t.chars("e");
    assert!(t.settle());
    let index = t.app().diagnostics.index.clone().unwrap();
    assert_eq!(index.records.len(), 280);
    for (w, h) in [(40, 10), (80, 24)] {
        t.resize(w, h);
        themes::frames(&mut t, &format!("diagnostics-{w}x{h}"));
    }
    t.key(Enter);
    themes::frames(&mut t, "diagnostic-issues");
    for i in 0..280 {
        t.chars("i");
        assert!(t.render().contains(&format!("Issue {} / 280", i + 1)));
        t.key(Esc);
        t.key(Down);
    }
    themes::frames(&mut t, "diagnostic-issues-end");
    t.key(Esc);
    t.chars("f");
    let root = t
        .app()
        .data
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .position(|r| r.root == 1)
        .unwrap();
    for _ in 0..=root {
        t.key(Down);
    }
    t.key(Enter);
    t.key(Down);
    t.key(Enter);
    t.key(End);
    t.chars("i");
    themes::frames(&mut t, "diagnostic-detail");
    t.key(Enter);
    assert_eq!(t.app().highlighted(), Some(node(&t, "/r/group/267.dat")));
    assert!(t.render().contains("unknown"));
    for _ in 0..4 {
        t.key(Esc);
    }
    assert_eq!(t.render(), before);
    assert_eq!(t.app().selection.set, original);
    assert_eq!(t.app().generation, generation);
    assert!(Arc::ptr_eq(
        &index,
        t.app().diagnostics.index.as_ref().unwrap()
    ));
    let after = fs.stats.reads.load(Ordering::SeqCst);
    assert_eq!(reads, after);
    println!(
        "280 details, filter, jump and return · MemFs reads {reads} → {after} · generation {generation} · 1 mark retained"
    );
}

#[test]
fn projection_hides_removed_issue_and_replacement_dismisses_open_details() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/keep", 500, 500)
        .mkdir_all("/r/problem")
        .fail_open("/r/problem", libc::EPERM)
        .symlink("/links/old", "/r/keep");
    let mut cfg = config();
    cfg.request.scope = Scope::Paths(vec!["/r".into(), "/links/old".into()]);
    let Case { mut t, calls, .. } = configured_case(fs.clone(), Behavior::Remove, false, cfg);
    t.chars(" ");
    t.key(Down);
    t.chars(" e");
    assert!(t.settle());
    let removed = node(&t, "/links/old");
    assert_eq!(t.app().selection.set, [removed].into());
    let old = t.app().diagnostics.index.clone().unwrap();
    assert_eq!(old.all.warnings, 1);
    let old_generation = t.app().generation;
    t.key(Esc);
    let mut gate = blocked(&mut t, &fs);
    assert!(t.render().contains("1 confirmed removed"));
    t.key(Enter);
    assert!(t.app().diagnostics.index.is_none());
    assert!(t.app().data.as_ref().unwrap().projection.hidden(removed));
    let keep = mark(&mut t, "/r/keep");
    t.key(KeyCode::Home);
    assert_eq!(t.app().highlighted(), Some(keep));
    t.resize(40, 10);
    t.chars("e");
    let pending = t.app().diagnostics.pending.unwrap();
    let answer = |id| {
        Msg::Answer(query::Answer {
            generation: old_generation,
            id,
            output: query::Output::Diagnostics(old.clone()),
        })
    };
    t.send(answer(pending - 1));
    assert_eq!(t.app().diagnostics.pending, Some(pending));
    assert!(t.pump_until(WAIT, |a| a.diagnostics.pending.is_none()));
    let summary = t.render();
    assert!(
        summary.contains("Prior scan")
            && summary.contains("Refreshing")
            && summary.contains("x stop"),
        "{summary}"
    );
    themes::frames(&mut t, "diagnostics-refresh");
    let index = t.app().diagnostics.index.as_ref().unwrap();
    assert_eq!(index.all.warnings, 0);
    assert_eq!(index.records.len(), 1);
    t.chars("f");
    assert!(!t.render().contains("/links/old"));
    t.key(Esc);
    t.key(Enter);
    t.chars("iW ");
    assert_eq!(t.app().mode, Mode::Diagnostics);
    assert_eq!(t.app().sweep.page, Page::Closed);
    assert_eq!(t.app().selection.set, [keep].into());
    t.resize(80, 24);
    let frame = t.render();
    assert!(
        frame.contains("Prior scan") && frame.contains("Path · /r/problem"),
        "{frame}"
    );
    assert!(!frame.contains("W Sweep"));
    themes::frames(&mut t, "diagnostics-refresh-detail");
    fs.replace_file("/r/problem", 123);
    gate.release();
    assert!(t.settle());
    assert_eq!(t.app().mode, Mode::Normal);
    assert!(t.app().diagnostics.index.is_none());
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(t.app().selection.set, [node(&t, "/r/keep")].into());
    assert_eq!(t.app().highlighted(), Some(node(&t, "/r/keep")));
    t.send(answer(pending));
    assert!(t.app().diagnostics.index.is_none());
    t.resize(40, 10);
    themes::frames(&mut t, "diagnostics-replaced");
    t.chars("e");
    assert!(t.settle());
    let fresh = t.app().diagnostics.index.as_ref().unwrap();
    assert_ne!(fresh.scan, old.scan);
    assert_eq!(
        (fresh.all.unreadable, fresh.all.roots, fresh.all.warnings),
        (0, 1, 0)
    );
    assert_eq!(fresh.records[0].path, b"/links/old");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn stop_retry_and_replacement_preserve_refresh_guards_in_diagnostics() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/gone", 800, 800)
        .file("/r/keep", 20, 20)
        .mkdir_all("/r/bad")
        .fail_open("/r/bad", libc::EACCES);
    let Case { mut t, calls, .. } = fixture_case(fs.clone(), Behavior::Remove, false);
    let mut gate = blocked(&mut t, &fs);
    t.resize(40, 10);
    t.render();
    t.key(Esc);
    let keep = mark(&mut t, "/r/keep");
    t.chars("e");
    assert!(t.pump_until(WAIT, |a| a.diagnostics.pending.is_none()));
    t.chars("f");
    t.key(Down);
    t.key(Enter);
    assert_eq!(t.app().diagnostics.root, Some(0));
    t.key(Enter);
    let original = t.app().diagnostics.index.clone().unwrap();
    assert!(t.render().contains("Prior scan"));
    t.chars("x");
    assert_eq!(t.app().report_state(), ReportState::Stopping);
    let generation = t.app().generation;
    let queued = Instant::now();
    gate.release();
    assert!(t.pump_until(WAIT, |a| a.report_state() == ReportState::Retry));
    t.chars("r");
    assert_eq!(t.app().generation, generation);
    let stopped = t.render();
    assert!(
        stopped.contains("Refresh incomplete")
            && stopped.contains("r retry")
            && stopped.contains("Prior scan"),
        "{stopped}"
    );
    themes::frames(&mut t, "diagnostics-retry");
    for width in [80, 40] {
        t.resize(width, 10);
        for key in [Esc, Enter] {
            t.key(key);
            let screen = t.render();
            let status = screen.lines().nth(8).unwrap();
            assert!(status.contains("/r") && status.contains("1 / "), "{screen}");
            assert!(screen.contains("Refresh incomplete") && screen.contains("r retry"));
        }
    }
    let key = |c| Msg::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    assert!(!t.app().accept_sweep_input(queued, &key('r')));
    t.key(Enter);
    let visit = t.render();
    assert!(!visit.contains("20 B") && !visit.contains("W Sweep"));
    t.key(Esc);
    assert_eq!(t.app().mode, Mode::Diagnostics);
    let mut retry = fs.gate_resolve("/r");
    let queued = Instant::now();
    t.chars("r");
    retry.entered.recv_timeout(WAIT).unwrap();
    assert_eq!(t.app().generation, generation + 1);
    let screen = t.render();
    assert!(
        screen.contains("Refreshing") && screen.contains("Prior scan") && !screen.contains("Est."),
        "{screen}"
    );
    assert!(!t.app().accept_sweep_input(queued, &key('x')));
    assert!(Arc::ptr_eq(
        &original,
        t.app().diagnostics.index.as_ref().unwrap()
    ));
    t.chars("W ");
    assert_eq!(t.app().selection.set, [keep].into());
    assert_eq!(t.app().sweep.page, Page::Closed);
    retry.release();
    assert!(t.settle());
    assert_eq!(t.app().mode, Mode::Normal);
    assert!(!t.app().provisional() && t.app().diagnostics.index.is_none());
    assert_eq!(t.app().selection.set, [node(&t, "/r/keep")].into());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn sparse_and_dense_navigation_reuse_the_finished_index() {
    // Keep each directory small. The experiment measures Diagnostics,
    // independent of sorting a single giant Explorer directory.
    for (entries, stride) in [(100_000, 50_000), (50_000, 1)] {
        let fs = Arc::new(MemFs::new());
        for i in 1..=entries {
            let path = format!("/r/{:04}/{i:06}.dat", i / 100);
            fs.file(&path, 1, 1);
            if i % stride == 0 {
                fs.fail_lstat(&path, libc::EIO);
            }
        }
        let mut t = Harness::new(Engine::new(fs.clone(), 2), config(), env(), 80, 24);
        assert!(t.settle());
        let reads = fs.stats.reads.load(Ordering::SeqCst);
        let start = Instant::now();
        t.chars("e");
        assert!(t.settle());
        let prepared = start.elapsed();
        let index = t.app().diagnostics.index.clone().unwrap();
        let count = entries / stride;
        assert_eq!(index.records.len(), count);
        assert_eq!(index.all.unreadable, count);
        t.key(Enter);
        let start = Instant::now();
        for _ in 0..25 {
            for key in [KeyCode::Home, KeyCode::PageDown, KeyCode::PageUp, End] {
                t.key(key);
                t.render_buffer();
                assert!(t.app().diagnostics.pending.is_none());
            }
        }
        let paging = start.elapsed();
        let last = t.render();
        assert!(last.contains(&format!("{count} / {count}")), "{last}");
        assert!(last.contains(&format!("{entries:06}.dat")), "{last}");
        t.key(Esc);
        t.key(Esc);
        t.chars("e");
        assert!(Arc::ptr_eq(
            &index,
            t.app().diagnostics.index.as_ref().unwrap()
        ));
        assert_eq!(fs.stats.reads.load(Ordering::SeqCst), reads);
        println!(
            "{entries} files · {count} issues · open {prepared:?} · 100 moves + frames {paging:?}"
        );
    }
}

#[test]
fn foreign_and_failed_answers_cannot_publish_or_stall_diagnostics() {
    let fs = Arc::new(MemFs::new());
    fs.mkdir_all("/r/bad").fail_open("/r/bad", libc::EPERM);
    let mut t = Harness::new(Engine::new(fs, 1), config(), env(), 80, 24);
    assert!(t.settle());
    t.chars("e");
    let cancelled = t.app().diagnostics.pending.unwrap();
    t.key(Esc);
    assert!(t.app().diagnostics.pending.is_none());
    let foreign = ScanBuilder::new().finish(vec![], ScanInfo::default());
    let index =
        crate::tui::diagnostics::Index::build(&foreign, &[], &Default::default(), &|| false)
            .unwrap();
    let wrong = query::Output::Diagnostics(Arc::new(index));
    let failed = query::Output::Failed(query::QueryFailure {
        kind: query::QueryKind::Diagnostics,
        message: "stopped\u{1b}[2J".into(),
    });
    for (output, text) in [(wrong, "another scan"), (failed, "stopped\\x1b")] {
        t.chars("e");
        t.send(Msg::Answer(query::Answer {
            id: cancelled,
            generation: t.app().generation,
            output: output.clone(),
        }));
        assert!(t.app().diagnostics.error.is_none());
        t.send(Msg::Answer(query::Answer {
            id: t.app().diagnostics.pending.unwrap(),
            generation: t.app().generation,
            output,
        }));
        let screen = t.render();
        assert!(
            screen.contains(text) && !screen.contains('\u{1b}'),
            "{screen}"
        );
        t.key(Enter);
        assert_eq!(t.app().mode, Mode::Diagnostics);
        assert!(t.app().diagnostics.index.is_none());
        assert!(t.app().diagnostics.pending.is_none());
        t.key(Esc);
    }
    t.chars("e");
    assert!(t.settle());
    assert!(t.render().contains("1 unreadable entry"));
    t.key(Esc);
    t.rt.stop_queries_for_test();
    assert!(t.pump_until(WAIT, |a| a.queries_lost));
    t.chars("e");
    assert!(t.render().contains("1 unreadable entry"));
    t.key(Esc);
    t.chars("r");
    assert!(t.settle());
    t.chars("e");
    assert!(t.render().contains("Background queries stopped"));
    assert!(t.app().diagnostics.pending.is_none());
}
