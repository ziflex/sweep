//! Creates deterministic synthetic directory trees for benchmarks and
//! qualification. It only ever writes inside a directory it creates itself
//! and refuses to run if that directory already exists.
//!
//! ```text
//! cargo run --release --example mkfixture -- KIND DIR [N...]
//!   tree DIR [fanout=8] [depth=5] [files=5]   Go prototype shape (8,5,5 = 224,694 entries)
//!   deep DIR [depth=400]                      a single chain of nested directories
//!   wide DIR [files=200000]                   one directory with many files
//!   hardlink DIR [files=2000] [links=4]       files with several hard links each
//!   sparse DIR [files=200] [mib=64]           sparse files (logical ≫ allocated)
//! ```
// A fixture generator must create files; the read-only guard applies to the
// library and binary, which never call these functions.
#![allow(clippy::disallowed_methods)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

fn arg(args: &[String], i: usize, default: u64) -> u64 {
    args.get(i)
        .map(|s| s.parse().expect("numeric argument"))
        .unwrap_or(default)
}

fn tree(p: &Path, fanout: u64, depth: u64, files: u64, n: &mut u64) -> std::io::Result<()> {
    fs::create_dir_all(p)?;
    *n += 1;
    for f in 0..files {
        fs::write(p.join(format!("f{f}")), b"sweep")?;
        *n += 1;
    }
    if depth > 0 {
        for i in 0..fanout {
            tree(&p.join(format!("d{i}")), fanout, depth - 1, files, n)?;
        }
    }
    Ok(())
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        eprintln!("usage: mkfixture tree|deep|wide|hardlink|sparse DIR [N...]");
        std::process::exit(2);
    }
    let dir = PathBuf::from(&args[1]);
    if fs::symlink_metadata(&dir).is_ok() {
        eprintln!("{} already exists", dir.display());
        std::process::exit(1);
    }
    let mut n = 0u64;
    match args[0].as_str() {
        "tree" => tree(
            &dir,
            arg(&args, 2, 8),
            arg(&args, 3, 5),
            arg(&args, 4, 5),
            &mut n,
        )?,
        "deep" => {
            let depth = arg(&args, 2, 400);
            fs::create_dir(&dir)?;
            n += 1;
            let mut cur = dir.clone();
            // Two bytes per level ("d/"): 400 levels stay below macOS
            // PATH_MAX (1024) for a short base path. Deeper trees are
            // reported as unreadable (ENAMETOOLONG) by path-based readers,
            // which is itself worth measuring.
            for _ in 0..depth {
                cur.push("d");
                fs::create_dir(&cur)?;
                fs::write(cur.join("f"), b"x")?;
                n += 2;
            }
        }
        "wide" => {
            fs::create_dir(&dir)?;
            n += 1;
            for f in 0..arg(&args, 2, 200_000) {
                fs::write(dir.join(format!("f{f:06}")), b"w")?;
                n += 1;
            }
        }
        "hardlink" => {
            let (files, links) = (arg(&args, 2, 2000), arg(&args, 3, 4));
            for l in 0..links {
                fs::create_dir_all(dir.join(format!("l{l}")))?;
                n += 1;
            }
            fs::create_dir_all(&dir)?;
            for f in 0..files {
                let first = dir.join("l0").join(format!("f{f}"));
                fs::write(&first, vec![b'h'; 10_000])?;
                n += 1;
                for l in 1..links {
                    fs::hard_link(&first, dir.join(format!("l{l}")).join(format!("f{f}")))?;
                    n += 1;
                }
            }
        }
        "sparse" => {
            let (files, mib) = (arg(&args, 2, 200), arg(&args, 3, 64));
            fs::create_dir(&dir)?;
            n += 1;
            for f in 0..files {
                let mut fh = fs::File::create(dir.join(format!("s{f}")))?;
                fh.write_all(b"head")?;
                fh.set_len(mib << 20)?;
                n += 1;
            }
        }
        k => {
            eprintln!("unknown fixture kind {k}");
            std::process::exit(2);
        }
    }
    println!("{n} entries created in {}", dir.display());
    Ok(())
}
