//! Portable preparation controls. An explicit file root keeps T and every
//! ancestor above it in root_parents, nearest first.
use super::*;
use crate::platform::user_temp::account;
use crate::storage::{RootRecord, RootStatus};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

fn evidence() -> DarwinTemp {
    let account = account(501, std::array::from_fn(|i| i as u8), 501).unwrap();
    let chain = (1..=account.path().ancestors().count())
        .map(|i| AllocId {
            ino: i as u64,
            ..TOP
        })
        .collect();
    DarwinTemp {
        account,
        var_link: TOP,
        volume: [1, 2],
        chain,
    }
}

fn direct(
    change: impl FnOnce(&mut ScanBuilder, &mut [RootRecord], &mut DarwinTemp),
) -> Arc<ScanResult> {
    files(["item", "other"], change)
}

fn files(
    names: [&str; 2],
    change: impl FnOnce(&mut ScanBuilder, &mut [RootRecord], &mut DarwinTemp),
) -> Arc<ScanResult> {
    let mut temp = evidence();
    let mut b = ScanBuilder::new();
    let mut records = Vec::new();

    for (index, name) in names.into_iter().enumerate() {
        let path = temp.account.path().join(name);
        let file = Meta {
            dev: 1,
            ino: 20 + index as u64,
            btime: 1,
            nlink: 1,
            kind: Kind::File,
            mode: 0o600,
            ..Meta::default()
        };
        let id = b
            .add_tree(path.as_os_str().as_bytes(), &file, State::Scanned)
            .unwrap();
        b.root_parents
            .insert(id, temp.chain.iter().rev().copied().collect());
        records.push(RootRecord {
            requested: path.clone(),
            path: Some(path),
            status: RootStatus::Scanned,
            node: Some(id),
            issue: None,
        });
    }

    change(&mut b, &mut records, &mut temp);
    let mut result = b.finish(records, ScanInfo::default());
    result.darwin_temp = Some(Arc::new(temp));
    Arc::new(result)
}

fn prepare(scan: Arc<ScanResult>) -> Preparation {
    let selected = Selection::capture(&scan, 1, &[scan.trees()[0]].into());
    Request::prepare_with(
        scan,
        selected,
        Protection::Darwin,
        &CancelToken::new(),
        |_| {},
    )
    .unwrap()
}

fn refused(scan: Arc<ScanResult>) {
    let Preparation::Blocked(b) = prepare(scan) else {
        panic!("inconsistent evidence reached confirmation")
    };
    assert!(b.remaining.is_empty());
    assert_eq!(b.groups[0].findings[0].error, Error::UnverifiedTemp);
}

#[test]
fn relative_requests_start_at_the_scan_directory_even_without_evidence() {
    let cwd = evidence().account.path().to_owned();
    let exact = Arc::into_inner(direct(|_, _, _| {}))
        .unwrap()
        .with_request_spellings(cwd.clone(), vec!["./item".into(), "other".into()]);
    assert!(matches!(prepare(Arc::new(exact)), Preparation::Ready(_)));

    let relative = Path::new("..")
        .join(cwd.strip_prefix("/private").unwrap())
        .join("link/resolved");

    for (base, route) in [
        (cwd.clone(), PathBuf::from("link/resolved")),
        (PathBuf::from("/private/tmp"), relative),
    ] {
        for available in [false, true] {
            let redirected = files(["/private/tmp/resolved", "other"], |b, _, t| {
                b.root_parents
                    .insert(NodeId(0), [TOP, t.chain[1], t.chain[0]].into());
            });
            let mut scan = Arc::into_inner(redirected)
                .unwrap()
                .with_request_spellings(base.clone(), vec![route.clone(), cwd.join("other")]);

            if !available {
                scan.darwin_temp = None;
            }

            refused(Arc::new(scan));
        }
    }
}

#[test]
fn separate_file_roots_must_agree_on_a_parent_below_temp() {
    for changed in [false, true] {
        let scan = files(["work/item", "work/other"], |b, _, _| {
            for (id, parents) in &mut b.root_parents {
                let mut shared = TOP;

                if changed && *id == NodeId(1) {
                    shared.btime += 1;
                }

                *parents = std::iter::once(shared)
                    .chain(parents.iter().copied())
                    .collect();
            }
        });
        if changed {
            refused(scan);
        } else {
            assert!(matches!(prepare(scan), Preparation::Ready(_)));
        }
    }
}

#[test]
fn independent_directory_and_every_observed_prefix_must_agree() {
    let scan = direct(|_, _, _| {});
    let Preparation::Ready(req) = prepare(scan.clone()) else {
        panic!("complete chains refused")
    };
    assert!(Arc::ptr_eq(
        req.darwin_temp.as_ref().unwrap(),
        scan.darwin_temp.as_ref().unwrap()
    ));
    assert_eq!(req.order(), &[scan.trees()[0]]);
    let replacement = direct(|_, _, _| {});
    let stale = Request::prepare(
        replacement,
        req.selected,
        Protection::Darwin,
        &CancelToken::new(),
    );
    assert_eq!(stale.unwrap_err(), Error::Stale);

    refused(direct(|b, _, _| {
        b.root_parents.remove(&NodeId(0));
    }));
    refused(direct(|b, _, _| {
        b.root_parents.insert(NodeId(0), [TOP].into());
    }));
    refused(direct(|_, _, t| t.chain[1].btime = 0));
    refused(direct(|_, _, t| t.var_link.btime = 0));
    // A lexical absence cannot erase another view of the same entry.
    refused(direct(|_, roots, _| {
        roots[1].status = RootStatus::Missing;
        roots[1].node = None;
    }));

    // Neither a parent traversal nor an alias for a listed entry proves
    // a disjoint absence.
    for (base, suffix) in [
        ("/", "work/../missing"),
        ("/", "./other/"),
        ("/private/tmp/..", "other"),
    ] {
        refused(direct(|_, roots, t| {
            let relative = t.account.path().strip_prefix("/private").unwrap();
            let path = Path::new(base).join(relative).join(suffix);
            roots[1].requested = path.clone();
            roots[1].path = Some(path);
            roots[1].status = RootStatus::Missing;
            roots[1].node = None;
        }));
    }

    refused(direct(|_, _, t| {
        t.account = account(502, [9; 16], 502).unwrap()
    }));

    for i in 0..evidence().chain.len() {
        // Even the unmarked tree can disprove the first observation.
        refused(direct(|b, _, _| {
            b.root_parents.get_mut(&NodeId(1)).unwrap()[i].btime += 1;
        }));
    }

    // Conflicting coverage also trips the existing whole-request veto.
    let conflict = direct(|_, roots, _| {
        roots[1].node = roots[0].node;
        roots[1].status = RootStatus::Covered;
    });
    let cancel = CancelToken::new();
    let review = protection::Review::new(Protection::Darwin, &conflict, &cancel).unwrap();
    assert!(review.temp.is_none());
    let selected = Selection::capture(&conflict, 1, &[conflict.trees()[0]].into());
    let overlap = Request::prepare(conflict, selected, Protection::Darwin, &cancel);
    assert_eq!(overlap.unwrap_err(), Error::Overlap);
}

#[test]
fn strict_native_descendants_only_and_no_linux_exception() {
    let temp = evidence();
    let path = temp.account.path();

    for invalid in [
        path.to_owned(),
        path.with_file_name("T-old").join("file"),
        path.with_file_name("t").join("file"),
        path.join("../C/file"),
        path.join("a/./b"),
        path.join("a//b"),
        path.join("a\0b"),
    ] {
        assert!(
            Protection::Darwin
                .check_path(&invalid, Some(&temp))
                .is_err()
        );
    }

    let valid = path.join(OsStr::from_bytes(b".\xff"));
    assert_eq!(Protection::Darwin.check_path(&valid, Some(&temp)), Ok(true));
    assert_eq!(
        Protection::Darwin.check_path(&valid, None),
        Err(Error::UnverifiedTemp)
    );
    assert_eq!(Protection::Linux.check_path(&valid, Some(&temp)), Ok(false));
    assert_eq!(Protection::Linux.check_path(&valid, None), Ok(false));

    let unresolved = Path::new("/var/folders/xx/user/T/item");

    for protection in [Protection::Darwin, Protection::Linux] {
        assert_eq!(
            protection.check_path(unresolved, Some(&temp)),
            Err(Error::Protected)
        );
    }
}
