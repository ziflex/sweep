# Building and verifying release packages

One version tag produces one GitHub **draft** with three separately tested
packages and one checksum file. A maintainer publishes it.

| Package | Built and tested on | Needs |
| --- | --- | --- |
| `sweep-VERSION-aarch64-apple-darwin.zip` | Apple silicon runner | macOS on Apple silicon |
| `sweep-VERSION-x86_64-unknown-linux-gnu.tar.gz` | x86-64 runner, in Ubuntu 22.04 | glibc 2.35, Linux 5.8 |
| `sweep-VERSION-aarch64-unknown-linux-gnu.tar.gz` | arm64 runner, in Ubuntu 22.04 | glibc 2.35, Linux 5.8 |

VERSION is the version in `Cargo.toml` without a prefix. The tag is
`vVERSION`. The Cargo package is `sweep-disk`, but the program and every
archive are named `sweep`.

| To change | Read |
| --- | --- |
| Build, package or test one platform | [Local package rehearsal](#local-package-rehearsal) |
| What an archive may contain | [Archive contract](#archive-contract) |
| Dependencies or licenses | [Third-party notices](#third-party-notices) |
| Tags, drafts and failed uploads | [Unsigned GitHub release](#unsigned-github-release) |
| The formula and its PR | [Homebrew publication](#homebrew-publication) |

## Verifying a candidate

Run from a reviewed Git checkout as an ordinary user, with Python 3.11 or
newer and rustup with the [pinned toolchain](../rust-toolchain.toml). The
initial build needs registry access.

- **macOS on Apple silicon** needs Apple's command line developer tools,
  writable local APFS temporary storage and the macOS sandbox for the
  [release PTY test](execution.md#production-release-on-a-pseudoterminal).
- **Linux on x86-64 or arm64** needs Docker, a C compiler for the test
  harness, Landlock and an ext4 temporary directory that records creation
  times. Set `TMPDIR` to one outside `/tmp` and `/var/tmp`, because Sweep
  reports build output below those as temporary files.

```sh
python3 -B scripts/release_candidate.py
```

This checks the **committed HEAD** for this computer's own platform and
discards its temporary artifacts. Compare the printed revision with the
intended source before using the result. To retain a copy, run the same
command with `--output DIR`, supplying a new directory. The executable is
`DIR/bin/sweep`. On macOS, keep `DIR/symbols/sweep.dSYM` private and
separate. A nonzero exit leaves no verified candidate. Discard any partial
output.

## What the command checks

1. Export the commit to a fresh temporary checkout with a synthetic home,
   Cargo registry and cache, temporary directory and checkout-local target
   directory. Supply the revision and commit date through the existing build
   metadata overrides. Check the compiler pin and build with
   `cargo build --locked --release --bin sweep`. Linux builds
   [inside a pinned image](#linux-build-environment).
2. Remap source, dependency, toolchain and output prefixes for this build.
   macOS keeps line tables in a separate packed dSYM. Both systems strip
   debug information from the executable. The ordinary release profile and
   compiler diagnostics remain unchanged.
3. Read the final bytes, check the executable format and architecture, look
   for literal build prefixes and record SHA-256. Check the version, commit
   prefix, date, compiler, platform, help and a schema v1 scan of one
   synthetic file.
4. Run the exact confined production smoke in that checkout. The
   supervisor retains its default `target/release/sweep` location, Cargo
   dependency freshness checks and embedded commit check. The test must
   report a pass, including its confinement, sentinel and terminal checks.
   On Linux the command also requires the test's own name and removal line
   and rejects a skip. The executable digest must match before and after
   the test and on any retained copy. Stop on confinement failure. Never
   substitute an unconfined removal test.

The wrapper reports stage outcomes and provenance. It suppresses native
logs that could expose local paths. Use the ordinary build for compiler
diagnostics. Run `python3 -B scripts/test_release_candidate.py` for the
portable checker controls.

### Linux build environment

The runner's distribution must not decide which glibc a release needs. The
command fetches the locked crates, then builds once in `buildpack-deps:22.04`
with glibc 2.35 and GCC 11. The container has no network, no capabilities and
an ordinary user. It mounts the pinned Rust toolchain read-only. Rust links
its standard library statically, so the image supplies only the linker,
the glibc stubs and the [startup objects](#c-library-startup-code).

A plain `ubuntu:22.04` image is the clean userland for the package tests. It
has no compiler, Rust or Python. Both images are pinned by digest in
`scripts/release_candidate.py`, and one digest covers both architectures.
To move them, take the new index digest for the same tag, run `--package` on
both architectures and review the reported glibc, compiler and linked
libraries. A newer Ubuntu release raises the glibc requirement and is a
support change.

## Checking an existing executable

Run the checker on the exact executable after each change to the distribution
bytes, including extraction and installation. Supply additional original
build roots when checking on another host.

```sh
python3 -B scripts/release_candidate.py --check DIR/bin/sweep
```

The checker includes local checkout, home, Cargo, rustup and target
roots, resolved spellings, common Darwin aliases and the synthetic lab
marker. The executable contains system paths such as `/usr/local` and
`/tmp`, so the current directory is not treated as a build root. Repeat
`--prefix PATH` for additional locations, such as a build outside your
home directory and this checkout.
Keep the input paths out of shared logs. A missing, unreadable, empty or
unexpected input fails. Check mode reads bytes only.

The search cannot rule out arbitrary fragments, encoded paths or other
sensitive data. A repeatable procedure does not imply identical digests
across builds. Record each digest and the associated source and toolchain.
Ordinary builds and Cargo installs do not use this procedure.

Compare digests only across steps intended to preserve the same bytes.
This check makes no signing, notarization or minimum OS support claim.

## Local package rehearsal

The [tag workflow](#unsigned-github-release) uses this same command on each
platform's own runner. Local runs stay private and never contact GitHub to
create a release.

```sh
python3 -B scripts/release_candidate.py --package DIR
```

Supply a new `DIR` outside the checkout whose parent exists, and run as an
ordinary user. The command refuses an existing output and runs with umask
022. It reuses the export, locked build, path checks and provenance checks
above. Packaging inputs come from the same committed revision. There is no
second build path and no cross-compilation. Then it:

1. Records the evidence below and inspects the executable. macOS requires
   `codesign --verify --strict`, `Signature=adhoc` and
   `TeamIdentifier=not set`. The linker supplies that signature. This route
   needs no Apple account, Developer ID or notarization. Linux requires the
   [ELF rules](#linux-executable), and `readelf` must agree.
2. Checks [third-party notice](#third-party-notices) coverage for this
   target and renders `THIRD-PARTY-NOTICES.txt`. Requires zero open
   obligations and only `None.` in the rendered `Open obligations` section.
3. Stages exactly one `sweep-VERSION-TARGET/` directory and records the size
   and SHA-256 of each approved input.
4. Archives it once. macOS uses `ditto -c -k --norsrc --noextattr --noqtn
   --noacl --keepParent`. Linux writes a tar.gz with fixed order, owner 0 and
   the commit time. The [archive gate](#archive-contract) then inspects the
   finished file.
5. Extracts it with the documented command into an empty directory. Checks
   names, types, modes and link counts without repairing anything, then
   compares every payload with the staged input byte for byte.
6. Rehearses the packaged `INSTALL.txt` in synthetic homes. See
   [rehearsal](#rehearsal).
7. Runs the confined PTY smoke on the installed bytes. In the disposable
   export only, it replaces `target/release/sweep` with a fresh copy of the
   installed file. It checks the new file identity and the digest
   immediately before and after the test. The supervisor keeps its Cargo
   dependency freshness, embedded commit and sandbox checks. A failed or
   unavailable confinement check blocks native qualification. The run
   finishes the independent checks, then fails.
8. Creates `DIR` with mode 0700 and copies the archive and `record.json` into
   it without replacing anything. macOS adds `symbols/sweep.dSYM`. Verifies
   the copies again, including the archive gate, and writes the private
   `PACKAGE-REPORT.txt` last.

`record.json` names the target, version, revision, archive, every member's
size and SHA-256, and the evidence below. It has no local paths. The
[draft job](#unsigned-github-release) uses it to check the transferred
archive.

The packager keeps rollback active through temporary build cleanup
and the final console flush. On failure, the command removes the directory
it created. A forced termination or a filesystem error can leave output
behind. The command reports a failed rollback without printing local paths.
Use the output only after a zero exit, even if the report exists.

The built, staged, archived, extracted, installed and PTY-tested
executables have one SHA-256. The archive digest is separate.

### Evidence

Every record has:

- the source SHA and date, and the `Cargo.lock` SHA-256
- the notices SHA-256, graph and compilation counts, build-only entries
  absent from Cargo dependency records and the open obligation count
- the rustc release, commit, LLVM version and host, and the Cargo version
- the systems that ran the packaged executable

macOS adds:

- the macOS version and build of the build host, and the SDK version and build
- the Mach-O architecture, deployment target, SDK and linker version
- the linked libraries
- the code signature type and flags, the Team ID and the result of
  `codesign --verify --strict`
- the `spctl --assess` status, informational only (the expected
  rejection of an ad hoc signature does not block an unsigned release)

Linux adds:

- the build image, its distribution, glibc and GCC versions
- the ELF machine, interpreter, linked libraries and symbol versions, and the
  newest glibc version that the executable needs
- the clean userland's image, distribution and glibc
- the runner's distribution, glibc, kernel and architecture

The kernel always belongs to the runner. A container changes only the
userland, so its glibc is recorded separately. The Ubuntu 22.04 userland
test shows that glibc 2.35 is enough. It says nothing about Ubuntu 22.04's
own kernel. The Linux 5.8 requirement comes from
[the system calls Sweep uses](cli.md#linux), not from a test on 5.8.

The macOS deployment target is the value the linker recorded, currently
Rust's default of 11.0. It is not a tested minimum. The oldest macOS tested
is the build host until the [qualification](#qualifying-a-trusted-download)
records more.

The executable may link three exact macOS system install names.

- `/usr/lib/libSystem.B.dylib` provides the system runtime.
- `/usr/lib/libiconv.2.dylib` is a Rust standard library dependency.
- `/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation`
  provides the public C API for the [important-write capacity key](https://developer.apple.com/documentation/corefoundation/kcfurlvolumeavailablecapacityforimportantusagekey).
  The key is available from macOS 10.13, before the current 11.0 deployment
  target. The OS supplies the framework. No library is bundled and the
  locked crate graph and notice coverage are unchanged.

Sweep displays disk capacity locally. It ships as a standalone macOS CLI.
Apple flags [the capacity API](https://developer.apple.com/documentation/foundation/urlresourcekey/volumeavailablecapacityforimportantusagekey)
for required reasons. Reassess the [privacy manifest requirements](https://developer.apple.com/documentation/bundleresources/describing-use-of-required-reason-api)
before distributing this code in an app or third-party SDK.

Removing the Apple dispatch backend dropped direct links to libobjc
and Foundation. The inspector still rejects both. Dispatch semaphore
imports still resolve through libSystem. The packaged executable calls
them from Rust thread creation, scoped thread completion and
`park_timeout`. The pinned standard library imports them independently
of the `dispatch2` crate.

The inspection also requires:

- a macOS build platform
- `/usr/lib/dyld` as the dynamic linker
- a position-independent executable
- a code signature load command
- no run-path entries and no dyld environment

A new library fails with `unexpected runtime dependency` until it is
reviewed here and in `scripts/release_archive.py`.

### Linux executable

The ELF gate reads the file's own dynamic section and requires:

- the package's architecture, 64-bit little-endian and position-independent
- `/lib64/ld-linux-x86-64.so.2` or `/lib/ld-linux-aarch64.so.1` as the
  interpreter
- only `libc.so.6`, `libm.so.6`, `libgcc_s.so.1` and the interpreter as
  linked libraries
- no `RPATH`, `RUNPATH`, audit or filter entries and no executable stack
- no glibc symbol version newer than 2.35, no libgcc version newer than
  `GCC_4.2.0` and no `GLIBC_PRIVATE` symbol

A new library or a newer symbol fails until it is reviewed here and in
`scripts/release_linux.py`. glibc and libgcc come from the user's system and
are not bundled.

Debug information is stripped and not kept for Linux. A Linux build of the
same commit in the pinned image can recreate it if needed.

### Rehearsal

The guide's commands run as written, and the environment holds only a
synthetic `HOME`, a temporary directory, `TERM` and
`PATH=/usr/bin:/bin:/usr/sbin:/sbin`. Cargo, rustup, rustc and Sweep
must not resolve on that PATH. Every command runs outside the checkout.
The developer's home, shell files and installations are never read for
the rehearsal or written.

- **macOS** uses `/bin/zsh -f` under `sandbox-exec` with a profile that denies
  writes outside the rehearsal directory.
- **Linux** uses `/bin/sh` in the clean Ubuntu 22.04 userland with a
  read-only root, no network, no capabilities and one writable directory. The
  installed bytes then repeat the first run and reports directly on the
  runner.

A probe must show that a write outside the directory fails and a write
inside it succeeds.

| Check | Evidence |
| --- | --- |
| Download | The archive and a `SHA256SUMS` with all three rows are the only files. The guide's check passes, then its extraction and the tree inspection. |
| Refused download | A missing, repeated or renamed row, a malformed digest and a changed digest each fail the guide's check. Nothing is extracted. |
| Install | The guide's step creates `~/.local/bin/sweep` as a regular 0755 file owned by the user, with the build digest and clean paths. |
| PATH | The session export puts the installed file before a competing copy in `which -a sweep`. The competing copy is never executed. |
| Profile | With no `~/.zprofile` or `~/.profile`, a newline-terminated profile or a final comment without a newline, the guide preserves existing bytes and appends a newline, the literal export and a final newline. A fresh shell sources the profile alone. The installed file resolves first and the original PATH follows unchanged. |
| First run | Exact version, commit prefix, date, compiler and platform. Help renders. A JSON scan of a synthetic fixture finds the expected file and size. The guide's text scan succeeds. |
| Reports | `scan`, `artifacts` and `plan` run with explicit fixture paths and `--json --no-progress`, with no probes and no default roots. The checks cover schema, kind, a recognized `rust.target` row and one potential Cargo unit. An excluded entry makes the plan incomplete with exactly one warning on stderr. Exit statuses are checked. |
| Side effects | After extraction, the home changes only by the installed file and the guide's profile line. First use and the reports create no settings or caches. |
| Collision | The install step refuses an existing file, a symlink and a dangling symlink at the destination and leaves each unchanged. |
| Occupied backup | A fresh install followed directly by uninstall preserves a regular file, valid symlink or dangling symlink at `sweep.previous`. Upgrade refuses each occupied path and preserves both entries. Checks include identity, type, contents or link text, and the valid link's target. |
| Upgrade and rollback | A successful upgrade creates `sweep.previous` from the old installation. Only then does the rehearsal roll back and verify the restored file's identity. |
| Uninstall | Only the manual `sweep` copy disappears. PATH no longer finds it. The competing copy, an unrelated file and the profile survive. Users can inspect and remove an intentionally retained backup separately. |

Run `python3 -B scripts/test_release_download.py` on macOS or Linux to test
the check and extraction commands of the README, the packaged guides and the
release notes with that system's tools and synthetic archives.

## Archive contract

Each archive holds one directory of the same name without the file
extension, mode 0755, with exactly these regular files. The directory entry
itself is required even when every file has the right prefix.

| Member | Mode | Content |
| --- | --- | --- |
| `sweep` | 0755 | The verified executable for this target |
| `LICENSE` | 0644 | The repository license at the source revision |
| `INSTALL.txt` | 0644 | Rendered from `packaging/INSTALL.txt.in` or `packaging/INSTALL-linux.txt.in` |
| `THIRD-PARTY-NOTICES.txt` | 0644 | Rendered from the inventory and license material |

Before extraction, both gates reject any of these:

- trailing or prepended data and comments
- absolute paths, `.` or `..` components, backslashes or non-ASCII names
- duplicate names, including case-folded duplicates
- links, devices and other special files
- unexpected or missing members, or wrong modes
- oversized or overcompressed members, or CRC errors
- text that is not UTF-8 with LF line endings
- an executable for another target
- private prefixes in names, comments, extra fields or **decompressed**
  contents
- any payload whose size or SHA-256 differs from the approved staging input

**ZIP.** For each member, the local CRC-32 and compressed and uncompressed
sizes must match the central directory. With general-purpose bit 3 set, those
local fields may contain zero placeholders. A data descriptor must then
follow the compressed bytes and end at the next record. The gate checks
all three values in the 12-byte descriptor, with or without its optional
four-byte signature. It also rejects members that are not contiguous, local
and central headers that disagree, encryption, compression other than stored
or deflate, non-Unix metadata, and extra fields other than ditto's Info-ZIP
Unix field (times, plus numeric uid and gid in the local headers).

**tar.gz.** The file must be one gzip member without a name, comment or
extra field, holding a plain USTAR archive. The gate reads each header
directly. It rejects PAX and GNU extensions, owners other than 0:0, user or
group names, wrong checksums, nonzero padding, and anything after the two
closing zero blocks except zero padding.

`SHA256SUMS` lists exactly the three archives, one row each, sorted by file
name, in the format of `sha256sum` and `shasum`. Only the draft job writes
it. People download one archive, so a plain `-c SHA256SUMS` would fail on the
other two. Every guide uses this command instead, with its own archive name
and `shasum -a 256` on macOS:

```sh
LC_ALL=C awk -v name=sweep-VERSION-x86_64-unknown-linux-gnu.tar.gz '
  length($1) != 64 || $0 !~ /^[0-9a-f]+  [A-Za-z0-9._-]+$/ { bad = 1 }
  $2 == name { rows++; row = $0 }
  END { if (!bad && rows == 1) print row }
' SHA256SUMS | sha256sum -c -
```

Each line must contain 64 lowercase hexadecimal digits, two spaces and a
basename. A malformed line, including a binary-mode entry with a `*` marker,
invalidates the check even if a valid row also names the archive. Exactly
one row must match. Otherwise the checksum tool receives empty input and
fails. With `--ignore-missing`, another file could satisfy the check.

Gate failures name a fixed category or member and never a local path. Run
`python3 -B scripts/test_release_archive.py` and
`python3 -B scripts/test_release_linux.py` for the portable controls.
They use synthetic archives and never execute a fixture.

## Third-party notices

`packaging/third-party.toml` is the reviewed inventory of every crate in
`cargo tree -e normal,build --target TARGET` for the three released targets.
Crates outside `-e normal,no-proc-macro` are marked `build-time`: procedural
macros, build-script dependencies and what only they use. Each entry gives
the declared license expression and every license-like file in the published
crate. An entry with `targets` belongs only to those packages. Without it, the
crate must be in all of them with the same role. Run this after any
dependency or toolchain change. CI runs it in the Linux job.

```sh
python3 -B scripts/release_candidate.py --check-notices
```

It checks all three targets on any host. It fails on a missing, stale or
version-changed entry, a changed license expression, a changed set of license
files or a toolchain mismatch. For a new crate it prints a suggested entry.
Review the license files before you add it. The command compares the
inventory with the independent compiler pin in `rust-toolchain.toml`. The
package run repeats the check against the pin used to build the exported
revision. It then reads the dependency file of every compilation unit in that
build. Each registry crate the build compiled must be in the inventory, and
every `linked` crate must have been compiled.

| Package | Inventory | Linked | Build-time | Open |
|---|---:|---:|---:|---:|
| Apple silicon | 78 | 54 | 24 | 0 |
| Linux, both architectures | 79 | 55 | 24 | 0 |

The one difference is `linux-raw-sys 0.12.1`, which rustix links on Linux.

`THIRD-PARTY-NOTICES.txt` lists each crate and reproduces all of its
license files. Byte-identical texts appear once. The notices for the
statically linked Rust standard library are rendered as plain text from
the pinned toolchain's `share/doc/rust/COPYRIGHT-library.html`. System
libraries are not redistributed.

**Coverage and open obligations are separate.** A successful
`--check-notices` can still report unresolved entries. They block
`--package` and therefore prevent draft creation. Zero open entries
alone gives no distribution approval.

### C library startup code

A Linux executable uses glibc and libgcc from the user's system, but the
linker also copies small startup objects into every program. A linker map of
the x86-64 build and the arm64 image's objects show these:

| Objects | License | Handling |
| --- | --- | --- |
| glibc `Scrt1.o`, `crti.o`, `crtn.o` | LGPL-2.1-or-later. Most files add [unlimited permission to link](https://github.com/bminor/glibc/blob/glibc-2.35/sysdeps/x86_64/start.S). | Notice and complete license in both Linux packages |
| GCC `crtbeginS.o`, `crtendS.o` | GPL-3.0-or-later with the [GCC Runtime Library Exception 3.1](https://www.gnu.org/licenses/gcc-exception-3.1.html) | The exception covers programs compiled this way |

Two glibc 2.35 files have no added permission: `csu/init.c`, one 4-byte
constant, and [the arm64 entry point](https://github.com/bminor/glibc/blob/glibc-2.35/sysdeps/aarch64/start.S),
52 bytes of code. glibc 2.37 [added it to the entry point](https://github.com/bminor/glibc/blob/glibc-2.37/sysdeps/aarch64/start.S).
The packages therefore include `packaging/glibc-startup.txt` and the
unmodified license text, name the library source and point to the public
source and build script for relinking. A new build image needs a fresh look at
these files.

### Why the dispatch backend was removed

At [the packaging baseline](https://github.com/ziflex/sweep/commit/072b6d6e9c042b85a085e86995ba7937e9484167)
with rustc 1.100.1 and lock SHA-256
`01931c6d3999efaa7504bfd10b54a37061a1c8eed6bd2360d8a111077200905e`,
`--check-notices` passed with four open entries. Each crates.io archive
matched its lock checksum and its `.cargo_vcs_info.json` commit matched
the release tag (peeled for `objc2-encode`). None shipped license files.

| Removed linked crate | Declared license | Upstream revision | Route |
|---|---|---|---|
| dispatch2 0.3.1 | Zlib OR Apache-2.0 OR MIT | [8852b42](https://github.com/madsmtm/objc2/tree/8852b424193ca41602281b3d7540d7c8ed51e49a) | ctrlc 3.5.4 on Apple |
| block2 0.6.2 | MIT | [b4167b5](https://github.com/madsmtm/objc2/tree/b4167b582b2f75f9a1be75495c41b765344fd03c) | dispatch2 |
| objc2 0.6.5 | MIT | [d7d2fa2](https://github.com/madsmtm/objc2/tree/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df) | dispatch2 directly and via block2 |
| objc2-encode 4.1.0 | MIT | [8d214f5](https://github.com/madsmtm/objc2/tree/8d214f5477365ffcbcbb7de058c86ed9a518efb7) | objc2 |

All four trees share [LICENSE.md](https://github.com/madsmtm/objc2/blob/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df/LICENSE.md)
(blob `540ae4c81adb5f64a9f61e222b688880da24300e`), which describes the
licenses without attribution. The [exact MIT release question](https://github.com/madsmtm/objc2/issues/23#issuecomment-6432494864)
led back to [the maintainer's uncertainty about other contributors](https://github.com/madsmtm/objc2/issues/826#issuecomment-6107377999).
The [later texts](https://github.com/madsmtm/objc2/commit/ee9a7ada2131f5944b8750428e265c15632f2a19)
therefore do not establish complete earlier notices. Choosing Zlib for
dispatch2 would still leave the three MIT-only entries.

The [SDK discussion](https://github.com/madsmtm/objc2/issues/895#issuecomment-6876834113)
concerns generated framework bindings. The baseline contained no
`objc2-foundation` crate. The [dispatch2 source](https://github.com/madsmtm/objc2/blob/8852b424193ca41602281b3d7540d7c8ed51e49a/crates/dispatch2/src/generated/mod.rs)
does include generated declarations. The executable imported dispatch
semaphore functions and [objc2 requested both system links](https://github.com/madsmtm/objc2/blob/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df/crates/objc2/src/lib.rs#L228-L235).
Imports alone do not establish which SDK-derived material survives
compilation or the rights to redistribute it. That question remains
unsettled for the old path. No retroactive attribution was assumed.

The [new listener](architecture.md#process-signals) adds a direct edge
to the already linked `signal-hook 0.3.18`. Removing `ctrlc` also removes
linked `nix 0.32.0` and its build dependency `cfg_aliases 0.2.2`. All seven
packages disappeared from Cargo.lock and the full native graph. The six
linked removals also disappeared from the linked graph. No versions or
roles changed among survivors. Windows dependencies shared with other
crates remain outside the Apple package.

| Locked arm64 build | Inventory | Linked | Build-time | Compiled registry crates | Open |
|---|---:|---:|---:|---:|---:|
| Packaging baseline | 82 | 58 | 24 | 80 | 4 |
| Direct signal-hook | 75 | 52 | 23 | 73 | 0 |

In both builds the two inventory entries absent from Cargo dep-info were
`rustc_version 0.4.1` and its dependency `semver 1.0.28`. The published
`derive_more-impl 2.1.1` manifest declares the build dependency but sets
`build = false`. Keep both in the inventory because the full
`normal,build` graph contains them.

## Trust decision

A successful rehearsal shows that one committed revision produced
exactly the reviewed bytes, with no local paths, and that the packaged
guide installs, runs and removes them without Rust or elevated privileges
on the tested systems. It does not show who published a download.

- A checksum published beside an archive detects damage. It does not prove
  identity.
- [Build provenance](#build-provenance) shows which workflow run produced
  a release file. It is not a code signature, and no system checks it
  when a download is opened.
- The linker's ad hoc signature carries no identity. `spctl` rejects it.
  A browser download of an unsigned build is expected to be blocked by
  Gatekeeper. Never distribute a rehearsal archive, and never tell users to
  remove quarantine or change security settings.
- The Linux archives have no signature.
- Other macOS versions, other Macs, a quarantined download and offline
  first launch remain untested. So do Linux distributions and kernels that
  the release notes do not name.

The README offers the locked source install and, when a release provides
one, the [unsigned download](#unsigned-github-release). Its fallback is the
source install at the matching revision.
A manual install lives in `~/.local/bin`, and a Cargo install in
`~/.cargo/bin`. `which -a sweep` shows which one runs first. Each is
removed in its own way. First use is read-only. Permanent deletion is
optional, needs an explicit confirmation in the explorer, and has no Trash,
backup or undo.

## CI and release qualification

[CI](../.github/workflows/ci.yml) checks the source. Full runs also call
[Qualification](../.github/workflows/qualify.yml), the same read-only
workflow that [Release](../.github/workflows/release.yml) requires on the
tagged commit. Counts compare macOS jobs on a successful first attempt
before and after moving installs into packaging.

| Event | Before → now | Work |
| --- | --- | --- |
| Ordinary PR | 1 → 1 | Native Apple silicon and both Linux architectures, Linux ASan, cargo-deny and release controls. Drafts check Miri discovery. Ready PRs run Miri, including when marked ready without a push. |
| Verified formula-only PR | 0 → 0 | [Trusted review](#what-automation-checks) and both Linux check names. An uncertain diff takes the ordinary path. |
| Push to `main` | 1 → 1 | Ordinary jobs with full Miri and source-crate checks on all three platforms. Each commit keeps its own run. |
| Nightly on `main` | 4 → 4 | At 04:23 UTC, full CI and qualification with simulated draft. GitHub may delay scheduled runs. |
| Manual CI | 4 → 4 | Full non-publishing rehearsal on the selected revision. |
| Stable tag | 3 → 2 | Gate, macOS ASan and native package installs, simulation, attestation and draft. |
| Prerelease tag | 3 → 3 | Keep the two-version rehearsal and archive gates. No stable formula. |
| Stable publication or manual Homebrew run | 1 → 0 | Five jobs become one Ubuntu x86-64 job. |

A newer PR run supersedes its predecessor. CI runs Linux → macOS → cargo-deny
alongside Linux ASan → Miri. Full runs join those chains before qualification.
On full CI and prerelease tags, qualification pairs macOS ASan with one
Homebrew platform at a time, then runs at most two package jobs together.
The limit applies per run, including called workflows.

The tradeoff is later detection. macOS ASan or distribution regressions
may surface after merge. Nightly and tag jobs cost runner time too. Compare
completed jobs on like events and attempts, summing start-to-finish times
per runner type. Record waiting time separately. Job counts alone cannot
predict minutes or billing.

Before rollout, check branch protection and rulesets for the old macOS
ASan, Homebrew, package or draft contexts. They no longer run on PRs.
Keep the native checks, formula review and [full Miri](miri.md) requirements.
To restore the old frequency, add the shared macOS ASan job back to ordinary
PRs with the same formula exclusion, and call full qualification on pushes
to `main` too. Allow encrypted main pushes in the transfer selector, require
the rehearsal jobs for push evidence in the gate and update the graph tests.
Remove the nightly trigger only after verifying the replacements. Keep
fresh tag qualification and the writer dependencies throughout.

## Unsigned GitHub release

Before tagging, confirm distribution approval, including the
[C library startup code](#c-library-startup-code), and complete a
[rehearsal with encrypted packages](#rehearsing-a-draft) on `main`.

1. Push a version tag such as `v0.1.0` on the reviewed commit. It must
   match `v` followed by the package version in `Cargo.toml`. The commit
   must be on `main`, and its [CI](../.github/workflows/ci.yml) run on
   `main` must have succeeded.
2. The [release workflow](../.github/workflows/release.yml) checks the tag
   and runs the [tag gate](../scripts/release_gate.py). The gate fetches
   `main`, requires the tagged commit in its history, and asks GitHub for
   a completed, successful CI run of that exact commit on `main` in which
   both Linux legs, macOS, Linux ASan, cargo-deny and full Miri passed
   in one attempt. A manual CI run on `main` must also have its complete
   rehearsal. A nightly run cannot satisfy the gate. The PR-only formula
   review and the push's unused qualification call may be skipped.
   The certificate must be present and readable before builds start.
3. On that SHA, even if `main` advances, require macOS ASan. Stable tags
   skip the private upgrade matrix. Prereleases retain that rehearsal.
   The [package workflow](../.github/workflows/package.yml)
   builds the tag's commit once per target with the same `--package` command
   as the [local rehearsal](#local-package-rehearsal), at most two jobs at a
   time. For stable versions, [Homebrew must install that very archive](#what-automation-checks)
   on each native host. These jobs can only read. Each uploads its
   qualification record and an [encrypted archive](#package-transfer).
4. Only after all suites pass, a read-only job decrypts those packages,
   simulates draft creation and validates the simulated stable release
   for Homebrew. Only successful simulation passes the record digests to
   the Ubuntu draft job. It decrypts the same run's artifacts again and
   repeats the checks without rebuilding or importing earlier rehearsals.
   It writes the three archives and `SHA256SUMS`, then records signed
   [build provenance](#build-provenance) for those four files. Only then
   does it repeat the checks and create a GitHub **draft** with the notes
   and the same bytes. It is the only job that can write. GitHub adds
   separate source archives. Reports and symbols stay on the runners.
5. First confirm that **Confirm draft** recorded a receipt and that
   the same Release attempt succeeded. Review the draft notes and all
   four assets in GitHub. Only a maintainer clicks **Publish release**.

Before the draft job calls GitHub, `scripts/release_draft.py`:

- requires a record digest from every package job. The digest travels as a
  job output, apart from the artifact, so an artifact cannot vouch for itself
- checks each `record.json` against that digest and each archive against its
  record
- rejects another target, version or revision, including the revision inside
  the packaged guide
- runs the archive and executable gates again on the transferred bytes
- writes `SHA256SUMS`, reads it back and verifies it with `sha256sum`

It then checks that the tag still points to the packaged commit and that no
release or draft exists for it. One request creates the draft with four
files. The job appends a unique HTML comment to the draft notes for that
request. It reads the draft back and checks the comment, names, sizes and
digests before recording the receipt. This lets a lost response recover
without adopting an earlier upload that was temporarily missing from the
listing. Public verification uses the recorded receipt independently of
the editable notes. The workflow never replaces, deletes or publishes a
release.

### Build provenance

The draft job runs the script twice. With `--assemble` it makes every
check above and writes the four files without calling GitHub.
[`actions/attest-build-provenance`](https://github.com/actions/attest-build-provenance)
then signs one statement for them through GitHub's Sigstore instance:
these digests were produced by the release workflow of this repository,
at this tag and commit, on a GitHub-hosted runner. The second run, with
`--attested`, assembles again and requires the attested directory to hold
exactly the same names and bytes before it creates the draft. Attestation
comes first, so a failure there leaves no draft and the job can run again.

The job holds three write scopes: `contents` for the draft, and `id-token`
and `attestations` for the statement. No other job in the workflow can
write.

Provenance records origin. It is neither a code signature nor
notarization, and the [trust decision](#trust-decision) for a browser
download is unchanged. The attestation covers the file digests. A
byte-identical re-upload retains valid provenance but changes the asset
ID, so [Homebrew validation](#what-automation-checks) rejects it against
the draft receipt. Anyone can repeat the provenance check on a download
with the following command.

```sh
gh attestation verify sweep-0.1.0-aarch64-apple-darwin.zip \
  --repo ziflex/sweep \
  --signer-workflow ziflex/sweep/.github/workflows/release.yml \
  --source-ref refs/tags/v0.1.0
```

### Pinned actions and toolchains

Every workflow names a third-party action by commit, with its release in
a trailing comment. A tag can be moved, and a commit cannot. The nightly
toolchain for [Miri](miri.md) and the sanitizers is named by date in
[CI](../.github/workflows/ci.yml) and
[Qualification](../.github/workflows/qualify.yml). `python3 -B scripts/test_workflows.py`
fails on a tag, a branch, an abbreviated commit or an undated nightly.

To update an action, resolve the new release to its commit, read the
changes between the two commits, then change the commit and the comment
together in every workflow.

```sh
git ls-remote https://github.com/actions/checkout 'refs/tags/v6.1.0' 'refs/tags/v6.1.0^{}'
```

Use the second line when the command prints two: it is the commit behind
an annotated tag. To move the nightly, change `SWEEP_NIGHTLY` in both files in one PR and
verify full Miri and both sanitizers with a manual branch run.

### Package transfer

[Repository readers can download Actions artifacts](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/download-workflow-artifacts).
The [transfer script](../scripts/release_transfer.py) stages only
`record.json` and, for a real transfer, `archive.cms`. The record contains
public build evidence and digests. The CMS envelope protects the archive
in transit and in the artifact store. Reports, symbols and plaintext
packages stay out of the upload directory.

Set up a dedicated RSA certificate and key once. In a new private directory
outside the checkout, run with OpenSSL 3 or later.

```sh
umask 077
openssl req -x509 -newkey rsa:3072 -noenc -days 365 \
  -subj /CN=sweep-package-transfer -keyout key.pem -out certificate.pem
```

1. Under **Settings → Environments** in the repository, create
   `package-transfer`. Store the contents of `key.pem` as its **secret**
   `SWEEP_PACKAGE_KEY`.
2. Limit the environment's deployments to the branch `main` and, as a
   separate tag rule, `v*`. Required reviewers can pause encrypted rehearsals
   and both decryption jobs on a release. Custom protection rules fail the job.
3. Under **Settings → Secrets and variables → Actions**, store the contents
   of `certificate.pem` as the repository **variable** `SWEEP_PACKAGE_CERT`.

Keep the private key confidential. Rotate the pair before the certificate
expires, after any pending retries finish.

The read-only package jobs use only the public certificate. They run
OpenSSL CMS with AES-256-GCM and RSA-OAEP, using Homebrew's `openssl@3`
on macOS. Only the simulation and draft jobs name the environment, without
[recording a deployment](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/control-deployments),
and only their decryption steps receive the secret. A rehearsal that uploads
only records names no environment and cannot read the key. CI and the release
workflow must name `SWEEP_PACKAGE_KEY` when they call the qualification.
[GitHub passes an empty value otherwise](https://docs.github.com/en/actions/how-tos/reuse-automations/reuse-workflows),
although the environment holds the key.
The draft checks the independent digests after decryption. The transfer
key grants no signing identity or distribution approval.

### Recovering from a failure

If **draft** is skipped, start with **tag**, then open **qualify**. Inspect
macOS ASan, the three package jobs and their Homebrew steps, and the
simulation. On prereleases check the private upgrade matrix as well. Check
for cancelled jobs, empty outputs, expired artifacts and pending environment
approvals. A green summary alone cannot authorize a draft. Re-run **all**
jobs for incomplete CI evidence or missing outputs. GitHub copies earlier
successes into partial retries under the new attempt number. The gate
rejects any required job that started before the current CI attempt. Never download a nightly artifact to
repair a tag run.

| Result | What to do |
| --- | --- |
| `is not on main` | Nothing was built. The tag points at a commit that `main` does not contain. Merge the change through review, then tag the merged commit under a new version, or move nothing and delete the mistaken tag. |
| `no successful CI run` | Nothing was built. Open **Actions → CI** for that commit on `main`. Wait for a run in progress or select **Re-run all jobs** on CI. Then retry the release's failed job. A commit whose suites fail needs a fix and a new tag. |
| Missing certificate or failed transfer | Check the certificate and matching private key, then re-run all jobs. If the draft job reports a missing key, the `package-transfer` environment does not hold it. Tags always require encrypted packages. No release was created by this run. |
| The draft job is not allowed to deploy | The environment's rules reject this branch or tag. Allow `main` and `v*`, then use **Re-run failed jobs** within one day. After that, re-run all jobs. |
| The attestation step failed | No draft was created. Check that the repository allows attestations and that the job has its three write scopes, then **Re-run failed jobs**. An outage of the signing service only needs the retry. |
| `attested files differ from the release files` | No draft was created. The two assemblies of one job disagreed, which the same inputs cannot produce. Treat the runner as compromised or broken: do not retry on it, and investigate before a new attempt. |
| A package job failed | This run did not attempt an upload to Releases. Fix a runner or network problem with **Re-run failed jobs**. The encrypted packages that passed are kept for one day. After that, re-run all jobs. A code change needs a new version and tag. |
| `not qualified` or a mismatch | This run stopped before creating a draft. Re-run all jobs so each package and its digest come from the same attempt. |
| Draft uploaded but receipt or Release attempt missing, failed or cancelled | Hold the draft unpublished for maintainer investigation. Another run cannot adopt this upload or supply its missing receipt. If the original attempt cannot be confirmed, qualify a new version. |
| `a release or draft already exists` | Nothing changed. Inspect that release first. |
| `incomplete draft` | Inspect the ID, author, tag and missing or changed files in the summary. A concurrent writer may own the draft. Leave it intact and resolve the discrepancy with its author before continuing. |
| Published or multiple releases | Stop. Check the listed IDs and publication history with the other maintainers. |
| Unconfirmed draft, missing upload marker or no release visible | The upload may have succeeded. Check the Releases page and compare the tag and files with the job summary. Wait until the outcome is clear before retrying. |
| The tag moved | Do not publish. Find out who moved it and restore it, or release a new version. |

For the independent source package, follow the [crates.io procedure](crates.md).
The three archives and `SHA256SUMS` remain the only uploaded native assets.

### Rehearsing a draft

Select **Actions → CI → Run workflow**, choose `main` or a development
branch and verify the run's SHA. Equivalently, run
`gh workflow run ci.yml --repo ziflex/sweep --ref main` with the desired
branch in place of `main`. Check full Miri, both sanitizer results, all
Homebrew and package targets and **Release draft rehearsal**. Before a
stable tag, use the stable manifest version and require a successful
**Test package** step with the expected digest on each of the three
platforms. A skipped check, ordinary PR or push provides no release
evidence. The same
rehearsal runs nightly. With [package transfer](#package-transfer) configured,
a run on `main` decrypts and assembles the actual archives. A missing or
mismatched key stops this run.

Other branches and runs without a configured certificate upload only the
records. CI checks each record against its job digest, target, version and
commit, then exercises assembly with synthetic packages. This checks the
workflow without distributing rehearsal builds. It leaves verification of
the transferred native bytes to a configured run on `main`.

In either mode `scripts/draft_smoke.py` uses the same
assembly and draft code with a simulated GitHub and no token, prints the
calls that a real release would make, and passes the simulated release to the
[Homebrew validation](#what-automation-checks) of every platform. It creates no tag, release or
PR. For prereleases the simulation stops before stable-only Homebrew validation.

Run `python3 -B scripts/test_release_draft.py` for the offline controls:
missing, swapped, corrupted and mismatched packages, a failed package job, a
moved tag, an existing draft and interrupted uploads.
`python3 -B scripts/test_release_gate.py` covers the tag gate: a commit
outside `main`, a failed, cancelled, running or foreign CI run, a skipped
suite and a truncated answer. Run `/usr/bin/python3 -B scripts/test_qualification.py`
with Ubuntu's `python3-yaml`, Bash, jq and OpenSSL to check workflow routing,
job names, transfer modes and release dependencies.

The gate guards against a mistaken tag. The workflow and the gate come
from the tagged commit itself, so restricting who can create `v*` tags
remains a repository setting.

### Other installers

The archive names also suit [mise's GitHub backend](https://mise.jdx.dev/dev-tools/backends/github.html).
mise 2026.12.15 was tested on x86-64 against a loopback copy of the four
assets, in both asset orders. Without any filter it chose the Linux archive
for x86-64 and, with `MISE_ARCH=arm64`, the one for arm64. It checked GitHub's
digest, removed the outer folder and found `sweep`. The x86-64 program ran.
The arm64 archive was a synthetic stand-in and was not run.

This is **not verified against a published release** and is not a supported
install route or a release check. After the first release, run this on each
Linux architecture and compare the commit with the release notes:

```sh
mise exec github:ziflex/sweep@VERSION -- sweep version
```

## Homebrew publication

**A maintainer distributes an update by merging its formula PR into
`main`.** Publishing a stable GitHub Release starts the
[Homebrew workflow](../.github/workflows/homebrew.yml) in `ziflex/sweep`.
Each native package runner has already installed a loopback copy of its
final archive. One Ubuntu job checks the public downloads and proves they
match those installs. This drops direct testing of Homebrew fetching from
GitHub on each native host. Only after verification does it open one PR
changing only `Formula/sweep.rb`. The first merge makes the
[tap](../README.md#homebrew) available. The explicit
repository URL points Homebrew here instead of `ziflex/homebrew-sweep`.

| Homebrew on | Installs |
| --- | --- |
| macOS, Apple silicon | `sweep-VERSION-aarch64-apple-darwin.zip` |
| Linux, x86-64 | `sweep-VERSION-x86_64-unknown-linux-gnu.tar.gz` |
| Linux, arm64 | `sweep-VERSION-aarch64-unknown-linux-gnu.tar.gz` |

The one formula names all three archives with their own URL and SHA-256.
Each branch requires its architecture, so Homebrew refuses any other
system before it downloads anything. An Intel Mac
still sees the Apple silicon URL next to that requirement. Homebrew loads a
formula for every system when it checks a tap, and one without a URL there
fails on all of them. `brew style` flags `url` inside `on_macos` as a
homebrew-core ordering rule, which this tap does not follow.

Leave the PR open to wait, or close it to decline that version. Either
choice leaves the live tap unchanged. The published download remains
available even if validation or PR creation fails.

### Maintainer setup and review

- Under **Settings → Actions → General → Workflow permissions**, enable
  [Allow GitHub Actions to create and approve pull requests](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/enabling-features-for-your-repository/managing-github-actions-settings-for-a-repository#preventing-github-actions-from-creating-or-approving-pull-requests).
  The workflow never approves or merges. Keep the default token read-only.
  Allow the proposal job to create `automation/homebrew/vX.Y.Z` branches
  with `contents: write`, manage PRs with `pull-requests: write` and read
  validation results with `actions: read` and provenance with
  `attestations: read`. It uses only `GITHUB_TOKEN`. Permissions apply to
  the entire job. Only the trusted proposal code makes write requests.
- When the built-in token opens, updates or reopens a PR, GitHub can
  [hold the PR workflows for approval](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/trigger-a-workflow#triggering-a-workflow-from-a-workflow).
  A collaborator with write access should inspect the diff and select
  **Approve workflows to run** in the merge box. This starts CI. Merging
  remains a separate decision.
- For enforcement on `main`, [require a PR and status checks](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-protected-branches/about-protected-branches#require-status-checks-before-merging).
  Require **Homebrew formula review** from GitHub Actions and **Require
  branches to be up to date before merging**. Keep deletion and force
  pushes blocked, restrict bypasses and reserve merges for maintainers.
  Retain the project's other required checks. The workflow alone cannot
  enforce those rules or invalidate an old green check when the base moves.
- Read the PR's version change, release link, peeled commit and tested `main`
  revision. Check the table's three archive names and digests against the
  release. Open its three native jobs and the Ubuntu verification. Confirm the single
  formula diff and the latest passing check before merging. If only
  unrelated files advanced, use **Update branch** with a merge commit to
  retain the original proposal, then review the new run. Automation leaves
  such manually updated branches for maintainers to manage.

### What automation checks

1. **Install during packaging.** For a stable version each existing
   [package job](../.github/workflows/package.yml) checks its target,
   checkout, original record, archive name, size and SHA-256. The
   [native test](../scripts/homebrew_smoke.py) uses no token. It serves
   byte-identical archive bytes on loopback and loads a private tap. The
   production renderer uses the real checksum for this host and the SHA-256
   of each unavailable archive's name for the other two. Only the local
   URL changes. The copy, private checksum file and tap stay off the
   transfer path. Homebrew must select the correct URL and checksum for
   every known system. The test checks the link, installed bytes, license,
   notices, version, commit and platform. `brew test` checks version, help
   and a JSON fixture scan. Uninstall, untap and rechecking the original
   record and archive must succeed before the independent record digest
   goes to simulation and the draft writer.

   The successful step name includes the target, archive digest and a
   digest over target, name, size, SHA-256, version, revision and the
   formula before the loopback URL substitution. In public verification,
   restoring just the two stand-in checksum lines must reproduce those
   exact formula bytes. A change to install logic requires fresh native
   qualification. The draft job records a second digest after upload,
   covering the release ID, version, revision and all four names, asset
   IDs, sizes and checksums. This distinguishes a replacement even when
   its bytes are identical.

2. **Verify public downloads.** One Ubuntu x86-64 job checks out full
   `main` history once without persisting credentials. The
   [verifier](../scripts/release_homebrew.py) requires a published stable
   release, peels the tag and checks the package name and version in that
   commit's Cargo manifest. The proof in the public verification step
   binds the checked-out `main`, tag commit, version, release ID, all four
   asset IDs, sizes and digests, and the production Ruby. Names and URLs
   must match the canonical set. The job downloads all four files once
   into a fresh directory. It checks sizes, GitHub digests, all checksum
   rows, [archive contents and executable formats](#archive-contract),
   architecture and embedded revision. Downloaded files are data only.

   `gh attestation verify` must verify all four files for the hosted
   Release workflow at that tag and commit. The
   [evidence verifier](../scripts/homebrew_evidence.py) takes the run and
   attempt from the verified SLSA invocation for the four subjects. Only
   one successful invocation may have confirmed this draft. Its package
   jobs must each contain the successful test of the exact public bytes.
   A green run for the commit alone proves nothing about these downloads.

   On a partial Release retry GitHub can copy a successful job with a new
   ID. The verifier follows it back one attempt at a time in that run.
   Every copy must match both the job and test intervals, proof and
   successful results. It stops at the execution in its own attempt, even
   if a different target failed there. A gap, conflicting history,
   ambiguous timing or more than 50 prior attempts stops verification.
   This evidence survives expiration of the encrypted artifacts. It still
   requires the original Actions history and signed provenance.

3. **Propose.** The [proposal script](../scripts/homebrew_pr.py) checks
   the successful public verification step of this Homebrew attempt.
   The enclosing job can still be running or have failed later while
   opening the PR. The signed proposal pins the proof, both workflow runs
   and attempts and the job links. The summary and PR link the actual
   native executions separately from Ubuntu's public verification. A
   later retry cannot reinterpret a signed branch. The job rechecks
   release identity, current `main`, tooling and the tap before writing.
   It never runs a downloaded program, proposed Ruby or PR code.

   A private Git index and GitHub must agree on the tree, with one regular
   `100644` formula matching the validated bytes. The job only creates a
   new branch, never updates an existing ref or pushes to `main`. The
   proposal and review jobs require a single-parent commit authored by
   `github-actions[bot]` with a signature GitHub verifies as valid. The
   committer can be the bot or GitHub's signing account (`web-flow`).
   The bot must also open the PR. The summary links to the PR.
4. **Review.** [Read-only PR CI](../.github/workflows/ci.yml) uses code
   from `main` and reads the PR head as Git objects. It checks the actual
   diff from the common ancestor, file mode, the whole file against bytes
   regenerated from fresh release metadata, version order, current base and
   the three native tests. It downloads and verifies the four files again,
   rebuilding the evidence from the pinned Release and Homebrew attempts,
   even if a later retry exists. Branch recovery and supersession use
   the same check. The PR title and body must match the regenerated text.
   An edit to any platform branch changes the formula bytes.
   Only an isolated formula change skips the Rust, Miri
   and sanitizer jobs. Both Linux check names still resolve.
   Mixed or uncertain changes get the normal PR checks. Those checks
   never inspect what Homebrew loads from the tap, so such a change fails
   here for every author unless it is the isolated formula above: the
   formula beside another file, a second file under `Formula/`, a cask,
   an alias, an external command, a tap table or a Ruby file at the
   repository root. A branch that only carries the bytes `main` already
   has changes nothing and passes.

### Recovery and verification

Check the published release, current tap, proposal branch and PRs before
retrying. These options apply only to the **Homebrew** workflow.

- **Transient failure or PR creation denied (HTTP 403).** Check the
  [repository permissions](#maintainer-setup-and-review) with a
  maintainer. Leave the bot branch intact. Re-run the failed job or start
  a new Homebrew run on `main` with the exact tag. Ubuntu verifies all
  four files again, checks the original evidence and reuses an intact
  branch. Even a full Homebrew rerun requires no builds, native installs
  or macOS runners. A failed native Release check cannot be repaired here.
- **Legacy releases including v0.1.0.** Their two-version rehearsal
  covered private packages. Only the old post-publication matrix tested
  their public downloads. An existing signed proposal needs those original
  Homebrew jobs and unchanged tooling. [PR #135](https://github.com/ziflex/sweep/pull/135)
  merged under those rules. Once tooling changes, leave any interrupted
  legacy proposal for maintainer review. Never treat a legacy tag as
  qualified by the new package checks or
  dispatch the new workflow to retrofit them. Qualify a new version.
- **Missed event or stale checkout.** Inspect existing branches first.
  For a release with package evidence and no stale proposal, use
  **Actions → Homebrew → Run workflow** on `main` with the exact stable
  tag, or replace the example tag below.

```sh
gh workflow run homebrew.yml --repo ziflex/sweep --ref main -f tag=v0.10.0
```

- **Missing history for a signed proposal.** An existing branch pins its
  original run and attempt, even if PR creation failed. Neither a full
  rerun nor a new dispatch can replace that evidence. Check access to the
  original attempt and its earlier jobs. Retry verification when GitHub
  can supply the records. If verification still fails, leave the branch
  and any PR untouched for maintainer investigation.
- **Duplicate or interrupted run.** The workflow reads remote state after
  writes, including lost responses. It can finish an intact branch without
  a PR if the validation tooling is unchanged. It reuses an identical
  open PR and leaves a merged or newer version alone. A moving base gets
  at most three attempts. Investigate a denied write or a conflicting
  branch before retrying.
- **Interrupted before PR creation and tooling has changed.** An old
  branch still refers to the earlier validation. Wait for any runs for
  that version to finish. Confirm there is no open or closed PR for the
  branch and verify its exact head, bot commit, validation run and
  formula-only diff. If any check fails, stop and investigate. Otherwise
  a maintainer can rename the branch outside `automation/homebrew/` to
  preserve the old commit. Run the complete workflow on `main` again to
  create a fresh proposal. Opening the PR by hand fails the bot check.
- **Closed PR.** A retry respects an unmerged closure. To resume, explicitly
  reopen the original PR on GitHub, restore its original branch first if
  needed, and approve and review fresh checks. Check for a newer version
  before reopening.
- **Overlapping versions.** Versions compare numerically, so `0.10.0` wins
  over `0.9.0`. Once the newer verified PR is open, the workflow links it
  in a comment on each older untouched proposal, then closes that PR.
  It checks the repository, author, target, branch, head, diff and PR
  text. The close request changes only the state. If an edit arrives
  during the close, the edit survives and the workflow reports the
  conflict. Review the PR and reopen it if appropriate. No branch is
  force-pushed.
- **Tap files in an ordinary PR.** The formula check fails when a PR
  changes tap files beside other work, or tap files other than the
  formula. Split the formula into its own PR, or rebase so the branch
  carries the tap files of `main`. Removing the formula or adding any
  other tap file needs a maintainer's manual review of that PR.
- **`no valid build provenance`.** The published file was not attested
  by the release workflow at that tag. Compare the release's files and
  upload times with the release run's summary. A file replaced or added
  by hand cannot be repaired: qualify a new version. If the files are the
  run's own and the attestation service was unavailable, retry the
  validation.
- **Withdrawal or conflict.** A missing formula with prior Git history
  stops automation, even on a fresh retry. Investigate the withdrawal.
  If distribution should resume, have maintainers review the recovery
  separately, document the decision and restore the known-good formula
  from its verified release on `main` before retrying. A withdrawal
  simultaneous with PR creation can leave a stale PR visible. Its
  formula check fails against the withdrawal. Leave it unmerged.
  Regressions, unexpected edits and conflicting checksums also stop the workflow.
  Changed validation code requires a new validation. If the release is
  wrong, qualify a new version. Never replace an asset to make checks pass.

Run `python3 -B scripts/test_release_homebrew.py` for offline release,
checksum and fixture controls, and `python3 -B scripts/test_homebrew_pr.py`
for bare Git remotes, simulated GitHub responses and PR checks.

The Homebrew rehearsal runs during nightly and manual **CI** runs and
on gated prerelease tags, one platform at a time.
To test a branch before merging, select
**Actions → CI → Run workflow** and choose the branch.

Each disposable runner executes
`python3 -B scripts/homebrew_smoke.py --rehearse --target TARGET`. In a
private clone it starts at `0.2.0-rc.1`, then sets both Cargo files to `0.9.0`
and `0.10.0` before their respective builds. The program contains its version,
so the packages that CI qualifies for the current version cannot replace
these two. A loopback server and private tap exercise
checksum rejection, recovery, installation, `brew update`, upgrade, tests
of both versions, uninstall and untap. This rehearsal creates no GitHub
release, tag or PR and uploads no package.

The upgrade rehearsal uses private versions. A stable CI checkout also
rehearses the single-archive test in each package job. Only the stable
tag's package tests and the public verification together establish the
link to the shipped bytes.

## Qualifying a trusted download

This procedure needs separate authorization for the signing identity,
notarization, clean test systems and a release draft. Do not run it as
part of an ordinary change. Publishing needs its own approval. See Apple's
guidance on [packaging](https://developer.apple.com/documentation/xcode/packaging-mac-software-for-distribution),
[notarization](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)
and [ticket handling](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow).

1. **Sign.** Add a signing stage to the builder between verification and
   staging. The current builder has none. Sign the executable with the
   Developer ID Application identity, hardened runtime and a secure
   timestamp (`codesign --sign IDENTITY --options runtime --timestamp`).
   Require `codesign --verify --strict --verbose=2`. Check that
   `codesign -dvv` shows the expected authority chain and Team ID, the
   `runtime` flag and a timestamp. Repeat `--check`, the load-command
   inspection and every package gate on the signed bytes. Signing changes
   the executable digest. Record the unsigned and signed digests, and
   compare digests only between later stages.
2. **Notarize.** Submit the final ZIP with
   `xcrun notarytool submit ZIP --keychain-profile PROFILE --wait` and
   require `Accepted`. Retrieve the log with `xcrun notarytool log` and
   review every issue. Bind the submission ID to the signed executable and
   final ZIP digests. Apple cannot staple a ticket to this ZIP or to the
   standalone executable, so first launch looks the ticket up online.
3. **Download on clean systems.** Use independent fresh Apple silicon Macs
   or snapshots, without developer tools or Rust and with default security
   settings. Download with a normal browser and confirm the quarantine
   attribute is present. Follow `INSTALL.txt`. Launch once online, and
   once on another fresh system that is offline before first launch.
   Record each prompt and outcome. Never remove quarantine or disable
   Gatekeeper or System Integrity Protection. If offline first launch
   fails, decide whether to accept and document that or to evaluate a
   signed and stapled installer or disk image.
4. **Support range.** Test the oldest and newest macOS versions to be
   claimed, and record the evidence for each. Keep untested versions
   provisional. The deployment target is not evidence.
5. **Repeat on the final bytes.** Run the archive gate, install, reports,
   confined PTY smoke and uninstall on the signed and notarized ZIP in
   appropriate test environments.
