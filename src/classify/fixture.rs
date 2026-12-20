//! In-memory scan-result fixtures shared by the classification and policy
//! tests. Built with `ScanBuilder`: no filesystem access, no processes.

#![allow(dead_code)]

use super::*;
use crate::platform::{Kind as FsKind, Meta};
use crate::storage::{ChildSpec, NodeId, ScanBuilder, ScanInfo, ScanResult, State};
use std::collections::BTreeMap;

pub(crate) const HOME: &[u8] = b"/Users/u";

#[derive(Default)]
pub(crate) struct Tn {
    pub(crate) kind: Option<FsKind>,
    pub(crate) alloc: u64,
    pub(crate) ino: Option<u64>,
    pub(crate) nlink: Option<u32>,
    pub(crate) btime: Option<i64>,
    pub(crate) state: Option<State>,
    /// The entry's metadata could not be read (`lstat` failed): only the
    /// kind reported by the directory listing is known.
    pub(crate) nometa: bool,
    /// Device of the entry and (unless they set their own) its
    /// descendants; the parent's when `None` (1 at a tree root).
    pub(crate) dev: Option<u64>,
    /// The kernel reported the directory as a mount point.
    pub(crate) mount_point: bool,
    pub(crate) kids: BTreeMap<Vec<u8>, Tn>,
}

/// Fixture builder: paths relative to the single tree root.
pub(crate) struct Fx {
    pub(crate) root: Vec<u8>,
    pub(crate) top: Tn,
    next_ino: u64,
}

impl Fx {
    pub(crate) fn new(root: &[u8]) -> Fx {
        Fx {
            root: root.to_vec(),
            top: Tn {
                kind: Some(FsKind::Dir),
                ..Tn::default()
            },
            next_ino: 10,
        }
    }

    pub(crate) fn at(&mut self, rel: &[u8]) -> &mut Tn {
        let mut cur = &mut self.top;
        for c in rel.split(|b| *b == b'/').filter(|c| !c.is_empty()) {
            cur = cur.kids.entry(c.to_vec()).or_insert_with(|| Tn {
                kind: Some(FsKind::Dir),
                alloc: 64,
                ..Tn::default()
            });
        }
        cur
    }

    pub(crate) fn ino(&mut self) -> u64 {
        self.next_ino += 1;
        self.next_ino
    }

    pub(crate) fn dir(&mut self, rel: &[u8]) -> &mut Self {
        self.at(rel);
        self
    }

    pub(crate) fn file(&mut self, rel: &[u8], alloc: u64) -> &mut Self {
        let ino = self.ino();
        let n = self.at(rel);
        n.kind = Some(FsKind::File);
        n.alloc = alloc;
        n.ino = Some(ino);
        self
    }

    /// Several names of one allocation identity.
    pub(crate) fn link(&mut self, rel: &[u8], ino: u64, alloc: u64) -> &mut Self {
        let n = self.at(rel);
        n.kind = Some(FsKind::File);
        n.alloc = alloc;
        n.ino = Some(ino);
        self
    }

    pub(crate) fn symlink(&mut self, rel: &[u8]) -> &mut Self {
        let ino = self.ino();
        let n = self.at(rel);
        n.kind = Some(FsKind::Symlink);
        n.alloc = 0;
        n.ino = Some(ino);
        self
    }

    pub(crate) fn state(&mut self, rel: &[u8], s: State) -> &mut Self {
        self.at(rel).state = Some(s);
        self
    }

    /// A file whose metadata could not be read (unreadable, kind from the
    /// listing only).
    pub(crate) fn nometa(&mut self, rel: &[u8], kind: FsKind) -> &mut Self {
        let n = self.at(rel);
        n.kind = Some(kind);
        n.alloc = 0;
        n.nometa = true;
        n.state = Some(State::Unreadable);
        self
    }

    /// `rel` starts another filesystem: device `dev` for it and its
    /// descendants, and the kernel's mount flag `flag` (a mount of the same
    /// device keeps the device; not every report carries the flag).
    pub(crate) fn mount(&mut self, rel: &[u8], dev: u64, flag: bool) -> &mut Self {
        let n = self.at(rel);
        n.dev = Some(dev);
        n.mount_point = flag;
        self
    }

    pub(crate) fn build(&mut self) -> ScanResult {
        build_trees(&mut [self], Vec::new())
    }

    /// Like [`Fx::build`], but children are added depth-first (a directory's
    /// subtree before its next sibling's children), so node ids differ from
    /// the breadth-first layout while names, kinds and paths are the same.
    pub(crate) fn build_depth_first(&mut self) -> ScanResult {
        let mut b = ScanBuilder::new();
        let mut ino = 1_000_000;
        let meta = |t: &Tn, ino: &mut u64, dev: u64| {
            *ino += 1;
            Meta {
                kind: t.kind.unwrap_or(FsKind::Dir),
                dev: t.dev.unwrap_or(dev),
                ino: t.ino.unwrap_or(*ino),
                nlink: t.nlink.unwrap_or(if t.ino.is_some() { 2 } else { 1 }),
                size: t.alloc,
                allocated: t.alloc,
                btime: t.btime.unwrap_or(7),
                mount_point: t.mount_point,
                ..Meta::default()
            }
        };
        fn rec(
            b: &mut ScanBuilder,
            id: NodeId,
            t: &Tn,
            dev: u64,
            ino: &mut u64,
            meta: &dyn Fn(&Tn, &mut u64, u64) -> Meta,
        ) {
            if t.kids.is_empty() {
                return;
            }
            let dev = t.dev.unwrap_or(dev);
            let metas: Vec<Meta> = t.kids.values().map(|k| meta(k, ino, dev)).collect();
            let first = b
                .add_children(
                    id,
                    t.kids.iter().zip(&metas).map(|((n, k), m)| ChildSpec {
                        name: n,
                        meta: (!k.nometa).then_some(m),
                        kind: m.kind,
                        state: k.state.unwrap_or(State::Scanned),
                    }),
                )
                .unwrap();
            for (j, k) in t.kids.values().enumerate().rev() {
                rec(b, NodeId::from_index(first.index() + j), k, dev, ino, meta);
            }
        }
        let root = b
            .add_tree(
                &self.root,
                &meta(&self.top, &mut ino, 1),
                self.top.state.unwrap_or(State::Scanned),
            )
            .unwrap();
        rec(&mut b, root, &self.top, 1, &mut ino, &meta);
        b.finish(Vec::new(), ScanInfo::default())
    }

    /// Adds this tree to `b`; inode numbers continue from `ino`.
    pub(crate) fn add_to(&self, b: &mut ScanBuilder, ino: &mut u64) -> NodeId {
        let meta = |t: &Tn, ino: &mut u64, dev: u64| {
            *ino += 1;
            Meta {
                kind: t.kind.unwrap_or(FsKind::Dir),
                dev: t.dev.unwrap_or(dev),
                ino: t.ino.unwrap_or(*ino),
                nlink: t.nlink.unwrap_or(if t.ino.is_some() { 2 } else { 1 }),
                size: t.alloc,
                allocated: t.alloc,
                btime: t.btime.unwrap_or(7),
                mount_point: t.mount_point,
                ..Meta::default()
            }
        };
        let root = b
            .add_tree(
                &self.root,
                &meta(&self.top, ino, 1),
                self.top.state.unwrap_or(State::Scanned),
            )
            .unwrap();
        let mut queue: Vec<(NodeId, &Tn, u64)> = vec![(root, &self.top, 1)];
        let mut i = 0;
        while i < queue.len() {
            let (id, t, dev) = queue[i];
            i += 1;
            if t.kids.is_empty() {
                continue;
            }
            let dev = t.dev.unwrap_or(dev);
            let metas: Vec<Meta> = t.kids.values().map(|k| meta(k, ino, dev)).collect();
            let first = b
                .add_children(
                    id,
                    t.kids.iter().zip(&metas).map(|((n, k), m)| ChildSpec {
                        name: n,
                        meta: (!k.nometa).then_some(m),
                        kind: m.kind,
                        state: k.state.unwrap_or(State::Scanned),
                    }),
                )
                .unwrap();
            for (j, k) in t.kids.values().enumerate() {
                queue.push((NodeId::from_index(first.index() + j), k, dev));
            }
        }
        root
    }
}

/// Builds several trees (in the given order) into one result, with the
/// given requested-root records.
pub(crate) fn build_trees(
    fxs: &mut [&mut Fx],
    roots: Vec<crate::storage::RootRecord>,
) -> ScanResult {
    let mut b = ScanBuilder::new();
    for (i, fx) in fxs.iter().enumerate() {
        let mut ino = 1_000_000 + 100_000 * i as u64;
        fx.add_to(&mut b, &mut ino);
    }
    b.finish(roots, ScanInfo::default())
}

/// [`build_trees`] with requested roots `(resolved path, status, entry
/// path)`: the scanner matched each root to the entry at `entry path` (by
/// identity), which may be spelled differently (an alias).
pub(crate) fn build_with_roots(
    fxs: &mut [&mut Fx],
    roots: &[(&str, crate::storage::RootStatus, &str)],
) -> ScanResult {
    // Node ids depend only on the build order, so a first build tells where
    // the entries are.
    let probe = build_trees(fxs, Vec::new());
    let recs = roots
        .iter()
        .map(|(p, st, at)| crate::storage::RootRecord {
            requested: std::path::PathBuf::from(p),
            path: Some(std::path::PathBuf::from(p)),
            status: *st,
            node: find_node(&probe, at.as_bytes()),
            issue: None,
        })
        .collect();
    build_trees(fxs, recs)
}

pub(crate) fn locations() -> Locations {
    let p = |s: &str| format!("/Users/u/{s}").into_bytes();
    Locations {
        platform: Some(crate::platform::Platform::Darwin),
        home: HOME.to_vec(),
        targets: [
            ("ai.claude.home", p(".claude")),
            ("ai.codex.home", p(".codex")),
            ("rust.cargo", p(".cargo")),
            ("rust.rustup", p(".rustup")),
            ("pkg.npm", p(".npm")),
            ("macos.caches.user", p("Library/Caches")),
            (
                "apple.xcode.derived-data",
                p("Library/Developer/Xcode/DerivedData"),
            ),
        ]
        .into_iter()
        .map(|(id, path)| (id, path, crate::targets::Source::Default))
        .collect(),
    }
}

pub(crate) const LINUX_HOME: &[u8] = b"/home/u";

/// A Linux context: XDG directories at their defaults, `/tmp`, `/var/tmp`,
/// Cargo, and `user-dirs.dirs` naming `Docs` (documents) and `Bilder`
/// (pictures); the other personal folders are unresolved.
pub(crate) fn linux_locations() -> Locations {
    use crate::targets::Source::{Config, Default};
    let p = |s: &str| format!("/home/u/{s}").into_bytes();
    Locations {
        platform: Some(crate::platform::Platform::Linux),
        home: LINUX_HOME.to_vec(),
        targets: vec![
            ("unix.config", p(".config"), Default),
            ("unix.data", p(".local/share"), Default),
            ("unix.state", p(".local/state"), Default),
            ("unix.cache", p(".cache"), Default),
            ("rust.cargo", p(".cargo"), Default),
            ("ai.claude.home", p(".claude"), Default),
            ("tmp.tmp", b"/tmp".to_vec(), Default),
            ("linux.var-tmp", b"/var/tmp".to_vec(), Default),
            ("xdg.desktop", Vec::new(), Config),
            ("xdg.documents", p("Docs"), Config),
            ("xdg.pictures", p("Bilder"), Config),
        ],
    }
}

pub(crate) fn run(res: &ScanResult) -> Classification {
    classify(res, &locations(), 1, &|| false).unwrap()
}

pub(crate) fn node(res: &ScanResult, path: &str) -> NodeId {
    find_node(res, path.as_bytes()).unwrap_or_else(|| panic!("no such entry: {path}"))
}

/// `(rule id, confidence, direct)` of the primary label.
pub(crate) fn primary(
    res: &ScanResult,
    c: &Classification,
    path: &str,
) -> Option<(&'static str, Confidence, bool)> {
    c.primary(res, node(res, path))
        .unwrap()
        .map(|e| (e.rule().id, e.confidence, e.is_direct()))
}

pub(crate) fn ids(res: &ScanResult, c: &Classification, path: &str) -> Vec<&'static str> {
    let e = c.effective(res, node(res, path)).unwrap();
    e.primary
        .iter()
        .chain(e.also.iter())
        .map(|e| e.rule().id)
        .collect()
}

pub(crate) fn cancel_never() -> bool {
    false
}
