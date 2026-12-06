# sweep

A **read-only** storage analyzer for developer machines. `sweep` shows where
disk space goes — caches, build artifacts, package-manager stores, Xcode data,
AI-tool state, large files — with honest accounting and explicit statements about
what it could not see.

> **Status: foundation release.** `sweep` only *measures*. It never modifies,
> moves or deletes anything, and it has no cleanup, classification or
> recommendation features yet. Primary platform: **macOS on Apple silicon**.

## Install

Requires Go 1.27 or newer.

```bash
go install github.com/ziflex/sweep/cmd/sweep@latest
```

or from a checkout:

```bash
make build        # produces ./sweep
```

## Usage

```bash
sweep                              # scan the default targets (same as `sweep scan`)
sweep scan ~/Developer             # scan a directory
sweep scan ~/Developer ~/.cache    # several; overlapping roots are read once
sweep scan ~/Library/Caches --depth 3 --top 30
sweep scan --min-size 100MB        # hide small entries
sweep scan ~/Developer --sort logical
sweep scan ~/Developer --exclude node_modules   # names/globs match the base name; patterns with '/' match the full path
sweep files ~ --min-size 500MB     # largest files
sweep targets                      # list recognized targets and whether they exist
sweep disk                         # volume capacity and free space
sweep scan --json                  # machine-readable output
sweep version
```

Sizes are shown in decimal units (1 KB = 1000 B, as Finder does); `--min-size`
accepts `100MB`, `1.5GB`, `64MiB`, … JSON always uses bytes.

### Example

```text
$ sweep scan ~/Library/Caches --depth 1 --top 3
Scanned 520,152 entries in 4.23s (INCOMPLETE - some locations could not be read)

  ALLOCATED     LOGICAL      FILES  LOCATION
 ≥ 109.7 GB  ≥ 108.1 GB    490,467  ~/Library/Caches
    61.0 GB     60.0 GB    275,793    go-build
    37.0 GB     36.8 GB    109,294    JetBrains
     4.0 GB      3.9 GB      4,187    Homebrew
     7.7 GB                           ... 250 more (hidden by --top / --min-size)

 ≥ 109.7 GB  ≥ 108.1 GB    490,467  TOTAL (overlapping locations counted once)

Incomplete scan: 14 locations could not be read. Figures marked ≥ are lower bounds, not zero.
     14  operation not permitted - usually macOS privacy protection; grant Full Disk Access ...
```

### What the numbers mean

* **Allocated** — what the filesystem reports as allocated (`st_blocks`), the
  figure `du` reports. Sorting defaults to it.
* **Logical** — apparent file length (`ls -l`). Sparse and compressed files differ.
* **Unique** — allocated size with hard-linked files counted once.
* **Reclaimable** — *not provided.* APFS clones, snapshots and purgeable space
  make "how much would I free" unknowable from a file walk. See
  [docs/accounting.md](docs/accounting.md).

`≥` means the figure is a **lower bound** because something below it could not be
read. An unreadable directory is never presented as empty.

### Defaults and safety

* Symbolic links are not followed (`--follow-symlinks` opts in).
* Other filesystems are not entered (`--cross-devices` opts in).
* No elevated privileges are requested. Entries that cannot be read are reported
  and the scan continues.
* Ctrl+C stops the scan and prints what was found (exit status 130). A second
  Ctrl+C terminates immediately.
* Diagnostics and progress go to stderr; `--json` output on stdout is always a
  single clean document ([schema](docs/json-output.md)).

### macOS privacy (Full Disk Access)

macOS protects locations such as `~/Library/Messages`, `~/Library/Mail` and parts
of `~/Library/Containers`. Without *Full Disk Access* for your terminal app,
`sweep` reports them as unreadable (`operation not permitted`). Scanning
`~/Library/Containers` / `Group Containers` may also make macOS show an
"access data from other apps" prompt, and reads block until it is answered;
`sweep` shows "Waiting on ..." in its progress line and never answers prompts for
you. Granting Full Disk Access in *System Settings → Privacy & Security* avoids
both. Only metadata (names, sizes, timestamps) is ever read, never file contents.

## Development

```bash
make ci        # gofmt check, go vet, golangci-lint, tests, race tests, build
make test      # go test ./...
make race      # go test -race ./...
make bench     # scanner benchmarks
scripts/bench.sh   # compare against the du-based baseline (see docs/performance.md)
```

Documentation: [architecture](docs/architecture.md) ·
[accounting](docs/accounting.md) · [targets](docs/targets.md) ·
[JSON output](docs/json-output.md) · [performance](docs/performance.md) ·
[contributor rules](AGENTS.md).

## License

See [LICENSE](LICENSE).
