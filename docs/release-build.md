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
| Apple silicon | 79 | 55 | 24 | 0 |
| Linux, both architectures | 80 | 56 | 24 | 0 |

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

[CI](../.github/workflows/ci.yml) checks the source. On `main`, **CI passed**
requires both Linux architectures, macOS, Linux ASan, cargo-deny and full
Miri. Scheduled and manual runs also rehearse
[Qualification](../.github/workflows/qualify.yml), the read-only workflow
that [Release](../.github/workflows/release.yml) runs afresh on the tag.

The table counts runner jobs on a successful first attempt, excluding
skips and reusable workflow callers. **CI passed** adds one Ubuntu job
to each push, scheduled run and manual run on `main`.

| Event | Total jobs | macOS jobs | Work |
| --- | --- | --- | --- |
| Ordinary PR to `main` | 7 | 1 | Formula review, both Linux architectures, macOS, Linux ASan, cargo-deny and Miri. Drafts check Miri discovery. Ready PRs run Miri, including when marked ready without a push. |
| Verified formula-only PR | 3 | 0 | [Trusted review](#what-automation-checks) and both Linux check names. An uncertain diff takes the ordinary path. |
| Push to `main` | 7 | 1 | Source checks, including source-crate checks on all three platforms, then **CI passed**. Each commit keeps its own run. |
| Nightly or manual CI on `main` | 16 | 4 | Same as a push, then two-version upgrades and package qualification with simulated draft. Nightly runs at 04:23 UTC and may be delayed. |
| Manual CI on another branch | 15 | 4 | Source checks and records-only rehearsal. Skips **CI passed**. |
| Pushed stable tag | 8 | 2 | Gate, transfer selection, macOS ASan, three package jobs with native installs, simulation and attested draft. |
| Pushed prerelease tag | 11 | 3 | Keeps the private upgrade rehearsal. No stable formula proposal. |
| Stable publication or new manual Homebrew run | 1 | 0 | Verify all four public files and reconcile the formula PR on Ubuntu x86-64. |

A retry of the single Homebrew job checks the public files again. It needs
no build or native install. Formula PR CI and the separate
[crates.io workflow](crates.md) are outside the publication count.

A newer PR run supersedes its predecessor. CI runs Linux → macOS → cargo-deny
alongside Linux ASan → Miri. Each chain can continue after a failure, so
**CI passed** checks every prerequisite directly when the chains join.
Rehearsals wait for both chains even when the aggregate is skipped.
Qualification runs at most one private upgrade alongside macOS ASan. Stable
tags skip that upgrade matrix. Once both paths finish, at most two package
jobs run together. The two-runner limit is per run, including called workflows.

The tradeoff is later detection. macOS ASan or distribution regressions
may surface after merge. Nightly and tag jobs cost runner time too. Compare
completed jobs on like events and attempts, summing start-to-finish times
per runner type. Record waiting time separately. Job counts alone cannot
predict minutes or billing.

Keep the native checks, formula review and [full Miri](miri.md) requirements
for PRs. **CI passed**, macOS ASan, Homebrew rehearsal, package and draft
jobs do not run on ordinary PRs.

## Unsigned GitHub release

Before tagging, confirm distribution approval, including the
[C library startup code](#c-library-startup-code), and check
[package transfer](#package-transfer). One successful push, scheduled run
or manual run of CI on `main` for the intended commit suffices. A separate
[rehearsal](#rehearsing-a-draft) is optional.

1. Push a new version tag such as `v0.2.0` on the reviewed commit. It must
   match `v` followed by the package version in `Cargo.toml`. The commit
   must be on `main`, and its [CI](../.github/workflows/ci.yml) run on
   `main` must have succeeded.
2. The [release workflow](../.github/workflows/release.yml) checks the tag
   and runs the [tag gate](../scripts/release_gate.py). The gate fetches
   `main`, requires the tagged commit in its history, and asks GitHub for
   a completed, successful run of this repository's `ci.yml` on `main`
   for that exact SHA. Its current attempt must have exactly one completed,
   successful **CI passed** job for the same run and SHA. GitHub can carry
   successes forward on a retry. A failed rehearsal disqualifies that run
   alone. Release prints the accepted attempt's URL. The transfer
   certificate must be present and readable before builds start.
3. On that SHA, even if `main` advances, require macOS ASan and three
   [package jobs](../.github/workflows/package.yml). Each read-only job builds
   once with the same `--package` command as the [local rehearsal](#local-package-rehearsal).
   For a stable tag it must [install and test that archive](#what-automation-checks)
   through Homebrew before staging its record and [encrypted archive](#package-transfer).
   Prerelease tags retain the private two-version upgrade matrix and check the
   prerelease package separately. Only stable packages earn an install proof.
4. Only after all suites pass, a read-only job decrypts those packages,
   simulates draft creation and validates the simulated stable release
   for Homebrew. Only successful simulation passes the record digests and
   applicable install proofs to the Ubuntu draft job. It decrypts the
   same run's artifacts again and repeats the checks without rebuilding
   or importing earlier rehearsals. It writes the three archives and
   `SHA256SUMS`, then records signed
   [build provenance](#build-provenance) for those four files. Only then
   does it repeat the checks and create a GitHub **draft** with the notes
   and the same bytes. It is the only job that can write. GitHub adds
   separate source archives. Reports and symbols stay on the runners.
5. Wait for **Confirm draft** to record the receipt and for the entire
   Release attempt to succeed. Then review the draft notes and all four
   assets in GitHub. Only a maintainer clicks **Publish release**.

Before calling GitHub, the [draft job](../scripts/release_draft.py) checks the transferred packages.

- It requires a record digest from every package job. The digest travels as a
  job output, apart from the artifact, so an artifact cannot vouch for itself.
- It checks each `record.json` against that digest and each archive against its
  record. For stable versions it also reconstructs and matches the install
  proof for that exact archive and formula.
- It rejects another target, version or revision, including the revision inside
  the packaged guide.
- It runs the archive and executable gates again on the transferred bytes.
- It writes `SHA256SUMS`, reads it back and verifies it with `sha256sum`.

It then checks that the tag still points to the packaged commit and that no
release or draft exists for it. One request creates the draft with four
files and a unique upload marker in a comment in the release notes.
The job reads back the marker, checks for four distinct positive asset IDs
and compares every name, size and digest. This lets it recover a lost
response without accepting an earlier draft hidden by a stale listing.
The **Confirm draft** step records a digest of the version, commit, release
ID and four asset names, IDs, sizes and SHA-256 values in the job history.
Public verification uses that receipt independently of the editable notes.
The workflow never replaces, deletes or publishes a release.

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
download is unchanged. The [Homebrew verifier](#what-automation-checks)
checks the statement for every file and separately matches the draft's
asset IDs. A replacement with identical bytes could still have valid
provenance but would have a different ID. Anyone can check the origin of a
download with the GitHub CLI.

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

If **tag** reports `no successful CI run`, check the SHA and the listed
attempts under **Actions → CI**. No package builds have started.

- **CI pending.** Wait for a successful run on that commit. If any eligible
  run has already succeeded, retry only the failed **Release** job.
- **Failed or cancelled CI check.** For a runner problem, choose **Re-run
  failed jobs** in CI or re-run the affected job and its dependents. For
  example, retrying macOS repeats cargo-deny and **CI passed** while GitHub
  retains successful Linux, Linux ASan and Miri results. Wait for the whole
  run, including any rehearsal, to succeed. Then retry **Release** if it
  already stopped. A source fix needs a new tested commit and version tag.
- **Missing, skipped or duplicate CI passed.** Inspect the workflow and its
  prerequisites at the tagged SHA. A green summary alone is insufficient.
  Use a qualifying run of that SHA on `main`. A manual run on a newer tip
  cannot qualify an older commit. Existing tags keep their original gate.
- **GitHub API error or incomplete listing.** Check Actions access and retry
  **Release** once GitHub can report the complete results. There is no
  reason to repeat successful source checks.

If **draft** is skipped, start with **tag**, then open **qualify**. Inspect
macOS ASan, all three package legs and the simulation. On stable tags expect
one **Test Homebrew** step per package and a skipped private upgrade matrix.
On prereleases require all three upgrade jobs. Check for cancelled jobs,
empty outputs, expired artifacts and pending environment approvals.
Use only the tag run's own packages. A full retry below means **Re-run
all jobs** in **Release**. A CI rehearsal with expired or inconsistent
transfer artifacts also needs fresh packages if you want to repeat it.

| Result | What to do |
| --- | --- |
| `is not on main` | Nothing was built. The tag points at a commit that `main` does not contain. Merge the change through review, then tag the merged commit under a new version, or move nothing and delete the mistaken tag. |
| Missing or invalid certificate at **tag** | Correct the certificate and retry the failed Release job. No package was built. |
| Failed transfer or expired artifacts | Check the repository certificate and the matching private key in the `package-transfer` environment. After correcting a broken transfer, or if artifacts have expired, run a full retry to produce a fresh encrypted set. |
| The draft job is not allowed to deploy | The environment's rules reject this branch or tag. Allow `main` and `v*`, then use **Re-run failed jobs** within one day. After that, re-run all jobs. |
| The attestation step failed | No draft was created. Check that the repository allows attestations and that the job has its three write scopes, then **Re-run failed jobs**. An outage of the signing service only needs the retry. |
| `attested files differ from the release files` | No draft was created. The two assemblies of one job disagreed, which the same inputs cannot produce. Treat the runner as compromised or broken: do not retry on it, and investigate before a new attempt. |
| A package job failed | This run did not attempt an upload to Releases. Fix a runner or network problem with **Re-run failed jobs**. The encrypted packages that passed are kept for one day. After that, re-run all jobs. A code change needs a new version and tag. |
| `not qualified` or a mismatch | This run stopped before creating a draft. Re-run all jobs so each package and its digest come from the same attempt. |
| `a release or draft already exists` | Nothing changed. Inspect that release first. |
| Draft uploaded but receipt or Release attempt missing, failed or cancelled | Hold the draft unpublished for maintainer investigation. Another run cannot supply the missing receipt. If the original attempt cannot be confirmed, qualify a new version. |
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
branch in place of `main`. The same rehearsal runs nightly.

To rehearse a stable release with real archives, choose `main` with
[package transfer](#package-transfer) configured. Verify full Miri, both
sanitizers and all three private upgrade jobs. In each package job on
`macos-latest`, `ubuntu-26.04-arm` and `ubuntu-latest`, compare the **Test
Homebrew** target and digest with the record, check the installed revision
and successful cleanup, and require **Release draft rehearsal** to decrypt
and assemble the real archives. A missing or mismatched key stops this run.
A tag still needs fresh qualification, signing and draft confirmation.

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

Run `python3 -B scripts/test_release_draft.py` for offline controls covering
missing, swapped, corrupted and mismatched packages, a failed package job, a
moved tag, an existing draft and interrupted uploads.
`python3 -B scripts/test_release_gate.py` checks ancestry, run and attempt
identity, partial retries and incomplete or ambiguous results.
Run `/usr/bin/python3 -B scripts/test_qualification.py` with Ubuntu's
`python3-yaml`, Bash, jq and OpenSSL to check workflow routing, matrix
coverage, **CI passed**, transfer modes and release dependencies.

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
One Ubuntu x86-64 job verifies all four downloads and the three native
installations recorded during packaging. It can open one ready-for-review
PR changing only `Formula/sweep.rb`. The [tap](../README.md#homebrew) uses
this repository's explicit URL instead of `ziflex/homebrew-sweep`.

**What this proves.** Native Homebrew installed a loopback copy of each
final archive. Ubuntu independently fetched the same bytes from the public
GitHub URLs. This leaves Homebrew's own connection to GitHub on each
native host untested.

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
  job history and provenance with `actions: read` and `attestations: read`.
  It uses only `GITHUB_TOKEN`.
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
  release. Open the three native package jobs and the separate public
  verification job. Confirm the single formula diff and the latest passing
  check before merging. If only
  unrelated files advanced, use **Update branch** with a merge commit to
  retain the original proposal, then review the new run. Automation leaves
  such manually updated branches for maintainers to manage.

### What automation checks

1. **Install during packaging.** After the build, each disposable native
   runner pins its original record and archive. The [test](../scripts/homebrew_smoke.py)
   runs without credentials. A private tap uses the [production renderer](../scripts/homebrew_formula.py)
   with just the host URL changed to loopback and the other two SHA-256
   values set to the hashes of their archive names. The host checksum is real.
   The tap, cache, server and byte-identical copy stay outside the transfer.
   The test checks Homebrew's platform selections, linked program,
   installed bytes, license, notices, version, commit and platform.
   `brew test` exercises version, help and a synthetic JSON scan. Uninstall,
   untap and final checks against the original checkout and record must
   all succeed. The step summary identifies the loopback archive and digest.

   The **Test Homebrew** step name carries the target, archive SHA-256 and
   a digest binding the stable version, tag commit, target, archive name,
   size, SHA-256 and complete Ruby with the canonical URL and stand-in
   checksums. Only the successful step supplies the qualification output.
   Staging requires a successful step and the original build's record digest.
   Staging, simulation and both draft assemblies check the full qualification
   against the record.
   The three archives and `SHA256SUMS` remain the only release assets.

2. **Verify after publication.** Drafts and prereleases are ineligible.
   The Ubuntu job checks out `main` without persisting credentials. The
   [verifier](../scripts/release_homebrew.py) checks the published release
   ID, peeled tag and that commit's Cargo version. Its **proof** binds the
   checked-out `main` SHA, tag commit, release ID, version, ordered asset
   IDs, sizes and digests, and final Ruby. Each name must have its exact
   public URL. The verifier downloads each of the four files once into an
   empty directory, compares sizes, GitHub digests and every checksum row,
   then runs the [archive and executable gates](#archive-contract) for all
   platforms, including the embedded revision. It checks the formula's
   platform mapping and verifies that filling the other two checksum fields
   of every native recipe yields the exact public Ruby.

   For each file, `gh attestation verify` must verify [provenance](#build-provenance)
   for all four subjects from the hosted Release workflow at this tag and
   commit. The [history check](../scripts/homebrew_evidence.py) follows
   the signed invocation to its exact Release run and attempt. Exactly one
   must have signed, uploaded and confirmed these asset IDs in its own
   successful draft job. Each platform must have one successful package
   job with one matching successful install. Neither a green run on the
   same SHA nor an attestation alone proves installation. This check
   remains possible after transfer artifacts expire.

   On a partial retry GitHub gives copied jobs new IDs but preserves the
   original job and step intervals. The verifier traces each copied success
   back one attempt at a time within the same run, up to 50 earlier attempts.
   This includes the tag gate, transfer selection, macOS ASan and draft
   simulation. Each job's outcome and interval must match throughout.
   For a package, the platform, proof and install interval must match too.
   Earlier attempts must have finished. At the original build, transfer
   selection precedes macOS ASan, which finishes before packaging. A package
   can run after a failed sanitizer in that attempt. A copied sanitizer
   success must trace back to its own execution even if the sanitizer ran
   again before simulation. A gap, ambiguous time, contradictory order or
   missing original blocks the proposal. The summary and PR link each
   native execution and the distinct Ubuntu public verification.

3. **Propose in that same job.** Only the [proposal code](../scripts/homebrew_pr.py)
   writes. It requires a successful **Verify public assets** step for the
   proof in this Homebrew attempt. At first lookup, the proposal can briefly
   wait for GitHub to report that step's success. Immediately before each
   GitHub write, it checks that the same workflow attempt and job are still
   running and that the successful step is unchanged. A completed job can
   supply evidence for an existing signed proposal. A retry must pass its
   own checks before writing. Missing or conflicting evidence stops the write.
   It compares the qualification tooling with the tag, verifies ancestry
   and tap state, and rechecks release identity and current `main` before
   writes. Unrelated commits may advance. It never executes a download,
   candidate Ruby or PR code.

   The signed proposal records the checked-out `main`, public proof,
   separate Release and Homebrew run and attempt numbers, and a digest of
   the public job ID and three native job links. Recovery checks those
   identities even if PR creation failed. Before opening a PR, the writer
   checks again for competing proposals, holds and changes to the branch.
   If an open PR uses different evidence, the summary lists
   the triggering checks and signed proposal separately.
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
   the three native tests. It downloads and verifies all four files anew,
   rechecks the original signed attempts even after later retries, and
   requires the exact regenerated PR title and body. It rechecks the PR
   number, ownership, state, head and text after verifying the downloads.
   Recovery and supersession share this verifier. Earlier successes in a different run
   cannot repair missing history.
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

- **Transient error or denied PR creation.** After access is restored,
  retry the failed Homebrew job. An HTTP 403 can leave the verified, signed
  branch in place. Keep it intact. The one Ubuntu job verifies the four
  downloads again, checks the original successful public verification step
  (even in a failed job), then reuses the branch. Another retry reuses the
  PR. No builds, native installs or macOS runners are needed.
- **Cancelled proposal.** A request already in flight can still take effect.
  Check the branch, PR and any supersession comment before retrying. A new
  active job can reuse the signed branch or existing comment and finish the
  remaining work. Closing an older PR requires a fresh check after linking it.
- **Missed publication or stale checkout.** Choose **Actions → Homebrew →
  Run workflow** on `main` with the exact stable tag, or replace the example
  below. This works only while the release qualification still matches.
  Changes to the tested formula or packaging machinery require a newly
  qualified release. A dispatch cannot update an existing branch's evidence.

```sh
gh workflow run homebrew.yml --repo ziflex/sweep --ref main -f tag=v0.10.0
```

- **Legacy tags and proposals.** [v0.1.0](https://github.com/ziflex/sweep/actions/runs/52207551407)
  predates package installs. Its [Homebrew run](https://github.com/ziflex/sweep/actions/runs/52431933801)
  tested three public archives and left a signed branch after PR creation
  was denied. The retry reused it for [#135](https://github.com/ziflex/sweep/pull/135).
  That merged proposal stands under its original rules. Never infer package
  installs or a draft receipt from a legacy matrix. Keep legacy proposals
  intact for maintainer inspection against the original tooling. Use a new
  qualified version for a new proposal.
- **Missing or contradictory history.** Check access to both exact attempts
  and the original package jobs. Retry verification when GitHub can supply
  the records. If the draft confirmation, attestation or successful steps
  remain unverifiable, stop for maintainer investigation. Neither rerunning
  a later job nor dispatching a new one can repair the signed evidence.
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
  preserve the old commit. Only retry from `main` if the release qualification
  is still current. Opening the PR by hand fails the bot check.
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
checksum and install controls, and `python3 -B scripts/test_homebrew_pr.py`
for bare Git remotes, simulated GitHub responses and the end-to-end
rehearsal. The latter uses fixture archives and doubles for Homebrew,
transfer, signing and publication. It checks the loopback bytes, job
history, denied write, retries and read-only review. To exercise the native
installs on hosted runners before tagging, use the [full rehearsal](#rehearsing-a-draft).

Nightly and manual **CI** and gated prerelease tags keep the two-version
upgrade rehearsal, one platform at a time. Each disposable runner executes
`python3 -B scripts/homebrew_smoke.py --rehearse --target TARGET`. In a
private clone it starts at `0.2.0-rc.1`, then sets both Cargo files to `0.9.0`
and `0.10.0` before their respective builds. The program embeds its version,
so these need separate builds. A loopback server and private tap exercise
damaged-checksum rejection, recovery, installation, `brew update`, upgrade,
tests of both versions, uninstall and untap. This exercise creates no
GitHub release, tag or PR and uploads no package. Stable tag pushes skip
it and require the three final-archive installs instead.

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
