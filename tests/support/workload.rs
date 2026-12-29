// Shared with the opt-in marked-folder comparison and native diagnostics.
/// Count directories separately so the expected operation count does not
/// come from Sweep. None of these layouts invokes a package manager.
fn workload(tree: &Path, shape: &str, files: usize) -> usize {
    let mut dirs = std::collections::BTreeSet::new();

    for i in 0..files {
        let file = workload_file(tree, shape, i);
        let dir = file.parent().unwrap();

        if !dirs.contains(dir) {
            fs::create_dir_all(dir).unwrap();

            for p in dir.ancestors().take_while(|p| p.starts_with(tree)) {
                dirs.insert(p.to_owned());
            }
        }

        fs::write(file, b"x").unwrap();
    }

    files + dirs.len()
}

fn workload_file(tree: &Path, shape: &str, i: usize) -> std::path::PathBuf {
    let layouts = [
        "rust/target/debug/deps",
        "rust/target/debug/incremental/hash",
        "go/build/ab",
        "go/pkg/mod/example.org/mod@v1",
        "node/node_modules/pkg/lib",
        "node/dist",
        "Library/Caches/app/blobs",
        "Documents/photos",
        "Documents/.notes",
    ];
    let names = [
        "dep.rlib",
        "part.o",
        "hash-a",
        "main.go",
        "index.js",
        "bundle.map",
        "cache",
        "img.jpg",
        "note.txt",
    ];
    let idx = i % layouts.len();

    let dir = match shape {
        "wide" => tree.to_owned(),
        "deep" => tree.join("d/".repeat(100)),
        _ => tree.join(layouts[idx]).join(format!("{:04}", i / 900)),
    };

    dir.join(format!("{i:06}-{}", names[idx]))
}
