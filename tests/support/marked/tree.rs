//! Frozen PERF.6a shapes. No path, size or file data comes from a caller
//! outside the harness. Counts include each selected directory itself.
use std::collections::HashSet;
use std::fs;
#[cfg(target_os = "linux")]
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
pub struct Shape {
    pub name: &'static str,
    pub roots: &'static [&'static str],
    pub files: usize,
    pub dirs: usize,
    pub remainder: usize,
}

impl Shape {
    pub fn named(name: &str) -> Self {
        let mut shape = Self {
            name: "wide",
            roots: &["root/batch"],
            files: 10_000,
            dirs: 1,
            remainder: 0,
        };

        match name {
            "mixed" => {
                shape.name = "mixed";
                shape.dirs = 134;
            }
            "wide" => {}
            "deep" => {
                shape.name = "deep";
                shape.dirs = 101;
            }
            "marks" => {
                shape.name = "marks";
                shape.roots = &["root/batch0", "root/batch1", "root/batch2", "root/batch3"];
                shape.dirs = 4;
            }
            "small" | "large" => {
                shape.name = if name == "small" { "small" } else { "large" };
                shape.files = 100;
                shape.remainder = if name == "small" { 10 } else { 20_000 };
            }
            // A separate untimed check including a link across the boundary.
            "links" => {
                shape.name = "links";
                shape.files = 11 + usize::from(cfg!(target_os = "linux"));
            }
            _ => panic!("unknown workload"),
        }

        shape
    }

    pub fn entries(self) -> usize {
        self.files + self.dirs
    }

    pub fn first(self) -> PathBuf {
        let root = Path::new(self.roots[0]);

        match self.name {
            "mixed" => root.join("Documents/.notes/0000/000008-note.txt"),
            "deep" => root.join("d/".repeat(100)).join("000000-dep.rlib"),
            "links" => root.join(".hidden"),
            _ => root.join("000000-dep.rlib"),
        }
    }

    fn layout(self) -> (&'static str, usize) {
        match self.name {
            "mixed" | "deep" => (self.name, self.files),
            "links" => ("wide", 8),
            _ => ("wide", self.files / self.roots.len()),
        }
    }

    fn names(self, tree: &Path) -> HashSet<PathBuf> {
        let (layout, files) = self.layout();
        let mut names: HashSet<_> = (0..files).map(|i| workload_file(tree, layout, i)).collect();

        if self.name == "links" {
            names.extend([".hidden", "alias", "partner"].map(|p| tree.join(p)));

            #[cfg(target_os = "linux")]
            names.insert(tree.join(std::ffi::OsStr::from_bytes(b"raw-\xff")));
        }

        assert_eq!(names.len(), self.files / self.roots.len());
        names
    }

    /// Only called inside a proven grant. Exclusive creation of the root
    /// precedes every target, even on a direct invocation of the child.
    pub fn build(self, wd: &Path) {
        fs::create_dir(wd.join("root")).unwrap();
        fs::write(wd.join("root/control"), b"survivor").unwrap();

        for i in 0..self.remainder {
            fs::write(wd.join(remainder(i)), b"s").unwrap();
        }

        let mut entries = 0;

        for target in self.roots {
            let tree = wd.join(target);

            let (layout, files) = self.layout();

            entries += workload(&tree, layout, files);

            if self.name == "links" {
                fs::write(tree.join(".hidden"), b"x").unwrap();
                fs::hard_link(wd.join("root/control"), tree.join("partner")).unwrap();
                symlink("../control", tree.join("alias")).unwrap();
                entries += 3;

                #[cfg(target_os = "linux")]
                {
                    fs::write(tree.join(std::ffi::OsStr::from_bytes(b"raw-\xff")), b"x").unwrap();
                    entries += 1;
                }
            }
        }

        assert_eq!(entries, self.entries());
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct Identity(u64, u64, u32);

impl Identity {
    pub fn read(path: &Path, contents: &[u8], links: u64) -> Self {
        let meta = fs::symlink_metadata(path).unwrap();
        assert!(meta.is_file());
        assert_eq!(meta.nlink(), links);
        assert_eq!(fs::read(path).unwrap(), contents);
        Self(meta.dev(), meta.ino(), meta.mode())
    }
}

pub struct Manifest {
    shape: Shape,
    control: Identity,
    remainder: Vec<Identity>,
    root: u64,
    home: u64,
}

impl Manifest {
    /// The independent PTY owner checks the actual names before marking.
    pub fn inspect(wd: &Path, shape: Shape) -> Self {
        let control = Identity::read(
            &wd.join("root/control"),
            b"survivor",
            if shape.name == "links" { 2 } else { 1 },
        );
        let remainder = (0..shape.remainder)
            .map(|i| Identity::read(&wd.join(remainder(i)), b"s", 1))
            .collect();
        let manifest = Self {
            shape,
            control,
            remainder,
            root: directory(&wd.join("root")),
            home: directory(&wd.join("home")),
        };
        manifest.check(wd, false);
        let mut counts = (0, 0);

        for target in shape.roots {
            let tree = wd.join(target);
            let mut names = shape.names(&tree);
            inspect_selected(&tree, &mut counts, &manifest.control, &mut names);
            assert!(names.is_empty());
        }

        assert_eq!(counts, (shape.files, shape.dirs));
        assert!(
            fs::symlink_metadata(wd.join(shape.first()))
                .unwrap()
                .is_file()
        );
        manifest
    }

    pub fn check(&self, wd: &Path, removed: bool) {
        self.survivors(wd, removed);
        self.targets(wd, removed);
    }

    pub fn survivors(&self, wd: &Path, removed: bool) {
        let root = wd.join("root");
        assert_eq!(directory(&root), self.root);
        assert_eq!(directory(&wd.join("home")), self.home);
        assert_eq!(listing_len(wd), 2);
        assert_eq!(listing_len(&wd.join("home")), 0);

        let links = if !removed && self.shape.name == "links" {
            2
        } else {
            1
        };

        assert_eq!(
            Identity::read(&root.join("control"), b"survivor", links),
            self.control
        );

        for (i, id) in self.remainder.iter().enumerate() {
            assert_eq!(&Identity::read(&wd.join(remainder(i)), b"s", 1), id);
        }
    }

    pub fn targets(&self, wd: &Path, removed: bool) {
        let root = wd.join("root");

        for target in self.shape.roots {
            let path = wd.join(target);

            if removed {
                assert_eq!(
                    fs::symlink_metadata(path).unwrap_err().raw_os_error(),
                    Some(libc::ENOENT)
                );
            } else {
                directory(&path);
            }
        }

        let selected = if removed { 0 } else { self.shape.roots.len() };
        assert_eq!(listing_len(&root), 1 + self.remainder.len() + selected);
    }
}

include!("../workload.rs");

fn remainder(index: usize) -> String {
    format!("root/stay-{index:05}")
}

pub fn listing_len(path: &Path) -> usize {
    fs::read_dir(path)
        .unwrap()
        .try_fold(0, |n, entry| entry.map(|_| n + 1))
        .unwrap()
}

fn directory(path: &Path) -> u64 {
    let meta = fs::symlink_metadata(path).unwrap();
    assert!(meta.is_dir());
    assert_eq!(meta.mode() & 0o777, 0o755);

    #[cfg(target_os = "linux")]
    {
        let flags = rustix::fs::ioctl_getflags(fs::File::open(path).unwrap()).unwrap();
        assert!(sweep::platform::linux::live::name_confirmed(
            0xef53,
            Some(flags.bits())
        ));
    }

    meta.ino()
}

fn inspect_selected(
    dir: &Path,
    counts: &mut (usize, usize),
    control: &Identity,
    names: &mut HashSet<PathBuf>,
) {
    directory(dir);
    counts.1 += 1;

    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();

        if entry.file_type().unwrap().is_dir() {
            inspect_selected(&path, counts, control, names);
            continue;
        }

        assert!(names.remove(&path), "unexpected name");
        counts.0 += 1;

        if entry.file_name() == "alias" {
            assert_eq!(fs::read_link(path).unwrap(), Path::new("../control"));
        } else if entry.file_name() == "partner" {
            assert_eq!(&Identity::read(&path, b"survivor", 2), control);
        } else {
            let id = Identity::read(&path, b"x", 1);
            assert_eq!(id.2 & 0o777, 0o644);
        }
    }
}
