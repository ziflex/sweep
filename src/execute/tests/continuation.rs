//! The reviewed order is dir/a, dir/b, dir, z. Marking the two children
//! directly makes them independent, even though their parent is shared.

use super::*;
use Status::{Denied, Failed, FailedUncertain, Kept, Removed, Skipped, Unattempted, Uncertain};

const DIR: NodeId = NodeId(1);
const Z: NodeId = NodeId(2);
const A: NodeId = NodeId(3);
const B: NodeId = NodeId(4);

fn denied(errno: i32) -> Attempt {
    Attempt {
        call: Err(errno),
        observed: Observation::VerifiedRemains,
        uncertainty: None,
    }
}

fn independent() -> Request {
    let scan = tree(Kind::File, State::Scanned, false);
    let selected = Selection::capture(&scan, 1, &[A, B, Z].into());
    Request::prepare(scan, selected, Protection::Darwin, &CancelToken::new()).unwrap()
}

fn script(req: Request, fake: &mut Fake) -> Report {
    let selected = req.selected.clone();
    let mut end = None;
    let r = run(
        AuthorizedRequest::fixture(req),
        &selected,
        fake,
        &CancelToken::new(),
        |p| {
            if p.phase == Phase::Finished {
                assert!(end.replace(p.counts).is_none());
            }
        },
    );
    assert_eq!(end, Some(r.counts()));
    r
}

fn verify(r: &Report, states: &[Status], fake: &Fake, calls: &[NodeId]) {
    assert_eq!(
        r.entries().map(|(_, o)| o.status()).collect::<Vec<_>>(),
        states
    );
    assert_eq!(
        fake.trace
            .iter()
            .filter_map(|v| match v {
                Visit::Remove(id) => Some(*id),
                _ => None,
            })
            .collect::<Vec<_>>(),
        calls
    );
    assert_eq!(r.attempts().len(), calls.len());
}

#[test]
fn only_verified_permission_denials_continue() {
    for errno in [libc::EACCES, libc::EPERM] {
        let mut fake = Fake::default();
        fake.scripted.insert(A, denied(errno));
        let r = script(ready(), &mut fake);
        assert_eq!(r.stopped, None);
        verify(&r, &[Denied, Skipped, Kept, Removed], &fake, &[A, Z]);
        assert_eq!(
            r.counts(),
            Counts {
                removed: 1,
                failed: 1,
                skipped: 1,
                kept: 1,
                ..Counts::default()
            }
        );
        assert!(r.partial());
        assert_eq!(r.outcome(1), Outcome::Skipped { denied: A });
        assert_eq!(r.outcome(2), Outcome::Kept { survivor: A });
        assert!(!fake.trace.contains(&Visit::Verify(B)));
        assert!(fake.trace.contains(&Visit::Keep(DIR)));

        // A failed call plus an ambiguous observation is one reviewed
        // entry, even though both counter columns describe it.
        for observed in [
            Observation::Absent,
            Observation::Changed,
            Observation::Unknown,
            Observation::Remains,
            Observation::VerifiedRemains,
        ] {
            let uncertainty = (observed == Observation::VerifiedRemains).then_some(Error::Changed);
            let attempt = Attempt {
                call: Err(errno),
                observed,
                uncertainty,
            };
            let mut fake = Fake::default();
            fake.scripted.insert(A, attempt);
            let r = script(ready(), &mut fake);
            assert_eq!(r.stopped, Some((Some(A), Error::Io(errno).into())));
            verify(
                &r,
                &[FailedUncertain, Unattempted, Unattempted, Unattempted],
                &fake,
                &[A],
            );
            assert_eq!(
                r.counts(),
                Counts {
                    failed: 1,
                    uncertain: 1,
                    unattempted: 3,
                    ..Counts::default()
                }
            );
            assert_eq!(r.attempts(), [attempt]);
        }
    }

    for errno in [
        libc::ENOENT,
        libc::ENOTEMPTY,
        libc::EIO,
        libc::EROFS,
        libc::EBUSY,
        libc::EINTR,
    ] {
        let mut fake = Fake::default();
        fake.scripted.insert(A, denied(errno));
        let r = script(ready(), &mut fake);
        assert_eq!(r.stopped, Some((Some(A), Error::Io(errno).into())));
        verify(
            &r,
            &[Failed, Unattempted, Unattempted, Unattempted],
            &fake,
            &[A],
        );
    }
}

#[test]
fn independent_roots_and_denied_directory_calls_are_isolated() {
    for all in [false, true] {
        let mut fake = Fake::default();
        fake.scripted.insert(A, denied(libc::EPERM));

        if all {
            fake.scripted.insert(B, denied(libc::EACCES));
            fake.scripted.insert(Z, denied(libc::EPERM));
        }

        let r = script(independent(), &mut fake);
        let later = if all { Denied } else { Removed };
        verify(&r, &[Denied, later, later], &fake, &[A, B, Z]);
        assert_eq!(r.stopped, None);
        assert_eq!(r.counts().failed, if all { 3 } else { 1 });
        assert_eq!(r.partial(), !all);
    }

    let mut fake = Fake::default();
    fake.scripted.insert(DIR, denied(libc::EACCES));
    let r = script(ready(), &mut fake);
    verify(
        &r,
        &[Removed, Removed, Denied, Removed],
        &fake,
        &[A, B, DIR, Z],
    );
    assert_eq!(r.stopped, None);
}

#[test]
fn inspection_and_later_drift_still_stop_the_batch() {
    for error in [
        Error::Io(libc::EACCES),
        Error::Io(libc::EPERM),
        Error::Changed,
        Error::Unexpected,
        Error::MountChanged,
        Error::Boundary,
        Error::Protected,
        Error::ProtectedAlias,
        Error::UnverifiedEpoch,
        Error::Incomplete,
    ] {
        let mut fake = Fake {
            reject_check: Some((DIR, BindingCheck::Enter, error)),
            ..Fake::default()
        };
        let r = script(ready(), &mut fake);
        assert_eq!(r.stopped, Some((Some(DIR), error.into())));
        verify(&r, &[Unattempted; 4], &fake, &[]);

        let mut fake = Fake {
            reject_check: Some((DIR, BindingCheck::Verify, error)),
            ..Fake::default()
        };
        fake.scripted.insert(A, denied(libc::EACCES));
        let r = script(ready(), &mut fake);
        assert_eq!(r.stopped, Some((Some(DIR), error.into())));
        verify(
            &r,
            &[Denied, Skipped, Unattempted, Unattempted],
            &fake,
            &[A],
        );

        let mut fake = Fake {
            reject: Some((B, error.into())),
            ..Fake::default()
        };
        fake.scripted.insert(A, denied(libc::EPERM));
        let r = script(independent(), &mut fake);
        assert_eq!(r.stopped, Some((Some(B), error.into())));
        verify(&r, &[Denied, Unattempted, Unattempted], &fake, &[A]);
    }
}

#[test]
fn cancellation_and_uncertainty_after_a_denial_prevent_further_dispatch() {
    let req = ready();
    let current = req.selected.clone();
    let mut fake = Fake::default();
    fake.scripted.insert(A, denied(libc::EACCES));
    let token = CancelToken::new();
    let r = run(
        AuthorizedRequest::fixture(req),
        &current,
        &mut fake,
        &token,
        |p| {
            if p.phase == Phase::Removing && p.counts.failed == 1 {
                assert_eq!(p.current, Some(B));
                token.cancel();
            }
        },
    );
    assert_eq!(r.stopped, Some((Some(B), Error::Cancelled.into())));
    verify(
        &r,
        &[Denied, Unattempted, Unattempted, Unattempted],
        &fake,
        &[A],
    );

    for call in [Ok(()), Err(libc::EPERM)] {
        let mut fake = Fake::default();
        fake.scripted.insert(A, denied(libc::EACCES));
        fake.scripted.insert(
            B,
            Attempt {
                call,
                observed: Observation::Unknown,
                uncertainty: Some(Error::MountChanged),
            },
        );
        let r = script(independent(), &mut fake);

        let state = if call.is_ok() {
            Uncertain
        } else {
            FailedUncertain
        };

        verify(&r, &[Denied, state, Unattempted], &fake, &[A, B]);
        assert_eq!(r.stopped.unwrap().0, Some(B));
        assert_eq!(r.counts().uncertain, 1);
        assert_eq!(r.counts().failed, 1 + usize::from(call.is_err()));
    }

    let mut fake = Fake {
        panic_on: Some(B),
        ..Fake::default()
    };
    fake.scripted.insert(A, denied(libc::EACCES));
    let r = script(independent(), &mut fake);
    assert_eq!(r.stopped, Some((Some(B), Error::Internal.into())));
    assert_eq!(r.outcome(0).status(), Denied);
    assert_eq!(r.outcome(1), Outcome::Interrupted);
    assert_eq!(r.unattempted(), [Z]);
    assert_eq!(fake.calls, 2);
    assert_eq!(
        r.counts(),
        Counts {
            failed: 1,
            uncertain: 1,
            unattempted: 1,
            ..Counts::default()
        }
    );
}

#[test]
fn progress_panic_preserves_the_receipt() {
    for stop_early in [false, true] {
        let req = independent();
        let current = req.selected.clone();
        let mut fake = Fake::default();
        fake.scripted.insert(A, denied(libc::EACCES));
        let r = run(
            AuthorizedRequest::fixture(req),
            &current,
            &mut fake,
            &CancelToken::new(),
            |p| {
                if p.phase == Phase::Finished || (stop_early && p.current == Some(B)) {
                    panic!("progress consumer lost");
                }
            },
        );
        let stop = stop_early.then_some(B);
        assert_eq!(r.stopped, Some((stop, Error::Internal.into())));
        if stop_early {
            verify(&r, &[Denied, Unattempted, Unattempted], &fake, &[A]);
        } else {
            verify(&r, &[Denied, Removed, Removed], &fake, &[A, B, Z]);
        }
    }
}

#[test]
fn only_verified_folder_changes_skip_the_reviewed_subtree() {
    let change = Error::VerifiedDirectoryChange;
    let mut fake = Fake {
        reject_check: Some((DIR, BindingCheck::Enter, change)),
        ..Fake::default()
    };
    let r = script(ready(), &mut fake);
    verify(&r, &[Skipped, Skipped, Skipped, Removed], &fake, &[Z]);
    assert!(r.partial());
    assert_eq!(r.stopped, None);
    assert_eq!(
        fake.trace,
        [
            Visit::Begin,
            Visit::Enter(DIR),
            Visit::Verify(Z),
            Visit::Remove(Z)
        ]
    );

    for i in 0..3 {
        assert_eq!(r.outcome(i), Outcome::SkippedChange { folder: DIR });
    }

    // No other context can turn this into a continuation.
    let enclosing = InspectionFailure {
        source: CheckSource::Enclosing(Some(DIR)),
        error: change,
    };

    for (id, failure) in [(A, change.into()), (DIR, enclosing)] {
        let mut fake = Fake {
            reject: Some((id, failure)),
            ..Fake::default()
        };
        fake.scripted.insert(
            B,
            Attempt {
                call: Ok(()),
                observed: Observation::Absent,
                uncertainty: None,
            },
        );
        let r = script(ready(), &mut fake);
        assert_eq!(r.stopped, Some((Some(id), failure)));
        assert_eq!(r.outcome(3), Outcome::Unattempted);
        assert!(!fake.trace.contains(&Visit::Verify(Z)));
    }

    let mut fake = Fake {
        reject_check: Some((DIR, BindingCheck::Verify, change)),
        ..Fake::default()
    };
    fake.scripted.insert(A, denied(libc::EPERM));
    let r = script(ready(), &mut fake);
    assert_eq!(r.stopped, Some((Some(DIR), change.into())));
    verify(
        &r,
        &[Denied, Skipped, Unattempted, Unattempted],
        &fake,
        &[A],
    );
}

#[test]
fn skipped_folder_preserves_cancellation_and_subsequent_stops() {
    let token = CancelToken::new();
    let req = ready();
    let selected = req.selected.clone();
    let mut fake = Fake {
        reject_check: Some((DIR, BindingCheck::Enter, Error::VerifiedDirectoryChange)),
        ..Fake::default()
    };
    let r = run(
        AuthorizedRequest::fixture(req),
        &selected,
        &mut fake,
        &token,
        |p| {
            if p.phase == Phase::Removing && p.counts.skipped == 1 {
                token.cancel();
            }
        },
    );
    assert_eq!(r.stopped, Some((Some(B), Error::Cancelled.into())));
    verify(
        &r,
        &[Skipped, Unattempted, Unattempted, Unattempted],
        &fake,
        &[],
    );

    let mut fake = Fake {
        reject_check: Some((DIR, BindingCheck::Enter, Error::VerifiedDirectoryChange)),
        reject: Some((Z, Error::Changed.into())),
        ..Fake::default()
    };
    let r = script(ready(), &mut fake);
    assert_eq!(r.stopped, Some((Some(Z), Error::Changed.into())));
    verify(&r, &[Skipped, Skipped, Skipped, Unattempted], &fake, &[]);
}
