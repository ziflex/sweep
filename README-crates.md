# Sweep

Explore disk usage in your terminal. Find large files and compare build
directories, dependencies and caches. Scans and reports are read-only.
Only a separately confirmed manual Sweep in the explorer deletes files.
Deletion is permanent, with no Trash or undo.

## Install from crates.io

Once published, use Rust 1.100 or later with Cargo and a native linker.
On Apple silicon macOS install Xcode Command Line Tools. On glibc Linux
(x86-64 or arm64) install your distribution's C build tools and use Linux
5.8 or later with `openat2` and `statx` mount IDs.

```sh
cargo install sweep-disk --locked
sweep version
sweep --help
sweep scan . --depth 1
sweep explore .
```

To remove this package run `cargo uninstall sweep-disk`. If a command
called `sweep` already exists, check `which -a sweep` and `cargo install --list`.
Follow the [migration guide](https://github.com/ziflex/sweep/blob/main/docs/cli.md#installation)
before replacing any copy.

The supported product is the `sweep` CLI. Its Rust library is an
implementation detail with no independent API stability guarantee.

[Command reference](https://github.com/ziflex/sweep/blob/main/docs/cli.md) ·
[Explorer guide](https://github.com/ziflex/sweep/blob/main/docs/tui.md) ·
[MIT license](https://github.com/ziflex/sweep/blob/main/LICENSE)
