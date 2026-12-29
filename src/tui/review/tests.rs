use super::*;
use crate::classify::fixture::{Fx, HOME, run};
use crate::tui::query;
fn fixture() -> (Arc<crate::storage::ScanResult>, PlanHandle) {
    let mut f = Fx::new(HOME);
    for p in ["a", "b"] {
        f.file(format!("{p}/Cargo.toml").as_bytes(), 1)
            .file(format!("{p}/target/CACHEDIR.TAG").as_bytes(), 0);
    }
    for p in [
        b"a/target/CACHEDIR.TAG".as_slice(),
        b"b/target/CACHEDIR.TAG".as_slice(),
    ] {
        f.at(p).nlink = Some(1);
    }
    f.file(b"a/target/unknown", 10);
    f.at(b"a/target/unknown").nlink = Some(2);
    let scan = Arc::new(f.build());
    let cls = run(&scan);
    let p = Plan::build_shared(scan.clone(), &cls, &|| false).unwrap();
    (scan, PlanHandle(Arc::new(p)))
}
#[test]
fn unknown_bound_and_measured_zero_remain_distinct() {
    let (_, p) = fixture();
    let a =
        p.0.candidates()
            .iter()
            .find(|c| c.path.ends_with("a/target"))
            .unwrap();
    let b =
        p.0.candidates()
            .iter()
            .find(|c| c.path.ends_with("b/target"))
            .unwrap();
    assert_eq!(
        a.estimate
            .unwrap()
            .observed_file_allocation_upper_bound_bytes,
        None
    );
    assert_eq!(
        b.estimate
            .unwrap()
            .observed_file_allocation_upper_bound_bytes,
        Some(0)
    );
    assert!(super::super::views::review::estimate(a.estimate).contains("unknown"));
    assert_eq!(
        super::super::views::review::estimate(b.estimate),
        "up to 0 B"
    );
}
#[test]
fn list_filters_are_presentation_only_and_follow_cli_order() {
    let (scan, p) = fixture();
    let mut selection = p.0.selection();
    selection
        .extend(&p.0, p.0.candidates().iter().map(|c| c.id()))
        .unwrap();
    let before = selection.totals(&p.0, &|| false).unwrap();
    let request = RowsRequest {
        plan: p.clone(),
        selection: selection.clone(),
        revision: 4,
        spec: ListSpec {
            category: Category::All,
            min_size: u64::MAX,
            ..Default::default()
        },
    };
    let q = Query {
        projection: Default::default(),
        id: 1,
        generation: 1,
        result: scan,
        spec: Spec::ReviewRows(request),
    };
    let Output::ReviewRows(rows) = query::execute(&q, &|| false).unwrap() else {
        panic!()
    };
    assert_eq!(rows.revision, 4);
    assert_eq!(selection.totals(&p.0, &|| false).unwrap(), before);
    assert_eq!(rows.hidden_selected, selection.len() - rows.rows.len());
}
#[test]
fn cancelled_review_queries_publish_nothing_and_foreign_scan_is_rejected() {
    let (scan, p) = fixture();
    let (other, _) = fixture();
    let spec = Spec::ReviewAccounting(AccountingRequest {
        plan: p.clone(),
        selection: p.0.selection(),
        revision: 1,
    });
    let q = Query {
        projection: Default::default(),
        id: 1,
        generation: 1,
        result: scan,
        spec: spec.clone(),
    };
    assert!(query::execute(&q, &|| true).is_none());
    let q = Query { result: other, ..q };
    assert!(matches!(
        query::execute(&q, &|| false),
        Some(Output::Failed(_))
    ));
}

#[test]
fn competing_views_keep_their_measurements_in_review_and_cannot_be_selected() {
    use crate::classify::{
        Analysis,
        fixture::{build_trees, locations},
    };
    use crate::scanner::Exclude;
    use crate::tui::{Config, ScanRequest, Scope, driver::DriverEvent};
    use std::time::Instant;
    let mut left = Fx::new(b"/a");
    let mut right = Fx::new(b"/b");
    for (f, n) in [(&mut left, 10), (&mut right, 100)] {
        f.file(b"p/Cargo.toml", 1)
            .file(b"p/target/CACHEDIR.TAG", 0)
            .file(b"p/target/object", n);
        f.at(b"p/target").ino = Some(70);
        f.at(b"p/target/CACHEDIR.TAG").nlink = Some(1);
        f.at(b"p/target/object").nlink = Some(1);
    }
    let scan = Arc::new(build_trees(&mut [&mut left, &mut right], Vec::new()));
    let analysis = Arc::new(Analysis::compute(&scan, &locations(), 1, &|| false).unwrap());
    let plan = PlanHandle(Arc::new(
        Plan::build_shared(scan.clone(), &analysis.classification, &|| false).unwrap(),
    ));
    let cfg = Config {
        request: ScanRequest {
            scope: Scope::Paths(vec!["/a".into(), "/b".into()]),
            exclude: Exclude::default(),
            exclude_raw: vec![],
            cross_devices: false,
            probe: false,
        },
        measure: Measure::Allocated,
        min_size: 0,
        home: "/home/u".into(),
        age: Default::default(),
        sort: Default::default(),
        theme: crate::tui::Theme::Mono,
        platform: crate::platform::Platform::Darwin,
    };
    let mut app = App::new(cfg, Instant::now());
    app.start();
    app.take_effects();
    app.update(
        super::super::app::Msg::Driver(DriverEvent::Finished {
            generation: 1,
            result: scan.clone(),
            labels: Arc::new(vec![]),
            locations: Arc::new(locations().into()),
        }),
        Instant::now(),
    );
    app.take_effects();
    app.view = View::Review;
    app.review.preparation = Preparation::Preparing(Some(77));
    app.review_answer(77, &Output::Prepared(plan.clone()));
    app.take_effects();
    app.review.spec.category = Category::All;
    let q = Query {
        projection: Default::default(),
        id: 78,
        generation: 1,
        result: scan,
        spec: Spec::ReviewRows(RowsRequest {
            plan: plan.clone(),
            selection: plan.0.selection(),
            revision: app.review.revision,
            spec: app.review.spec.clone(),
        }),
    };
    app.review.rows = RowState::Refreshing {
        request: 78,
        cached: None,
    };
    app.review.inspect = true;
    app.review_answer(78, &query::execute(&q, &|| false).unwrap());
    app.sync_review_details();
    let first = app.review.detail_cache.join("\n");
    assert!(first.contains("authority unestablished"));
    assert!(first.contains("No consolidated"));
    assert!(first.contains("Observation 1/2"));
    assert!(first.contains("Estimated file allocation for this unit alone: unavailable"));
    let measured = app
        .review
        .candidate()
        .unwrap()
        .observations()
        .map(|o| o.measured.allocated)
        .collect::<Vec<_>>();
    assert_ne!(measured[0], measured[1]);
    app.review.observation = 1;
    app.sync_review_details();
    assert!(
        app.review
            .detail_cache
            .join("\n")
            .contains("Observation 2/2")
    );
    app.review_select(KeyCode::Char(' '));
    assert_eq!(app.review.selected(), 0);
}
#[test]
fn review_diagnostics_and_cli_summary_use_the_same_candidate_observation_counts() {
    let (scan, p) = fixture();
    let selection = p.0.selection();
    let report = crate::report::build_plan(
        &p.0,
        &selection,
        crate::report::PlanOptions {
            top: 0,
            min_size: 0,
        },
        &crate::report::Meta::new("test", std::time::SystemTime::UNIX_EPOCH),
        &|| false,
    )
    .unwrap();
    let json = serde_json::to_value(report).unwrap();
    assert_eq!(
        json["diagnostic_summaries"].as_array().unwrap().len(),
        p.0.diagnostic_summaries().len()
    );
    let q = Query {
        projection: Default::default(),
        id: 1,
        generation: 1,
        result: scan,
        spec: Spec::ReviewRows(RowsRequest {
            plan: p.clone(),
            selection,
            revision: 0,
            spec: ListSpec {
                category: Category::All,
                ..Default::default()
            },
        }),
    };
    let Output::ReviewRows(rows) = query::execute(&q, &|| false).unwrap() else {
        panic!()
    };
    let mut expected = p.0.candidates().iter().collect::<Vec<_>>();
    expected.sort_by(crate::report::plan::presentation_order);
    assert_eq!(
        rows.rows,
        expected.iter().map(|c| c.id().clone()).collect::<Vec<_>>()
    );
}
