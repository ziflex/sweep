# Sweep

Explore disk usage in your terminal. Find large files and compare build
directories, dependencies and caches. Scans and reports are read-only.
Only a separately confirmed manual Sweep in the explorer deletes files.
Deletion is permanent, with no Trash or undo.

## Install from crates.io

Use Rust 1.100 or later with Cargo and a native linker.
On Apple silicon macOS install Xcode Command Line Tools. On glibc Linux
(x86-64 or arm64) install your distribution's C build tools and use Linux
5.8 or later with `openat2` and `statx` mount IDs.

The `sweep-disk` package installs the `sweep` executable. The crate named
`sweep` is unrelated. If you already have a `sweep` command, check
`which -a sweep` and `cargo install --list`. Follow the
[migration guide](https://github.com/ziflex/sweep/blob/main/docs/cli.md#installation)
before replacing any copy.

```sh
cargo install sweep-disk --locked
```

Check the installation and try Sweep in a small project directory.

```sh
sweep version
sweep --help
sweep scan . --depth 1
sweep explore .
```

Press **1** to see the scanned locations and any gaps. **O** previews a
different scope without restarting. In Explorer, **f** combines size and
age filters. **Entry** uses a folder's own date. **Tree** uses the latest
modification seen on it or a scanned descendant. Press **s** to cycle to
**Tree modified**, then **I** and ↓ to find the contributing path in
Details. A modification time cannot establish last use or whether to delete
something.

To remove this package run `cargo uninstall sweep-disk`.

The supported product is the `sweep` CLI. Its Rust library is an
implementation detail with no independent API stability guarantee.

[Command reference](https://github.com/ziflex/sweep/blob/main/docs/cli.md) ·
[Explorer guide](https://github.com/ziflex/sweep/blob/main/docs/tui.md) ·
[MIT license](https://github.com/ziflex/sweep/blob/main/LICENSE)
