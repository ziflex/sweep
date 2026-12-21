# Verifying an Apple silicon candidate

Run from a reviewed Git checkout on an Apple silicon Mac as an ordinary
user. Install Apple's command line developer tools, Python 3.11 or newer
and rustup with the [pinned toolchain](../rust-toolchain.toml). The initial
build needs registry access. The [release PTY test](execution.md#production-release-on-a-pseudoterminal)
requires writable local APFS temporary storage and the macOS sandbox.

```sh
python3 -B scripts/release_candidate.py
```

This checks the **committed HEAD** and discards its temporary artifacts.
Compare the printed revision with the intended source before using the
result. To retain a copy for the next distribution task, run the same
command with `--output DIR`, supplying a new directory. The executable is
`DIR/bin/sweep`. Keep `DIR/symbols/sweep.dSYM` private and separate. A
nonzero exit leaves no verified candidate. Discard any partial output.

## What the command checks

1. Export the commit to a fresh temporary checkout with a synthetic home,
   Cargo registry and cache, temporary directory and checkout-local target
   directory. Supply the revision and commit date through the existing build
   metadata overrides. Check the compiler pin and build with
   `cargo build --locked --release --bin sweep`.
2. Remap source, dependency, toolchain and output prefixes for this build.
   Keep line tables in a separate packed dSYM and strip debug information
   from the executable. Remapping alone left linker object paths in a
   local trial. The ordinary release profile and compiler diagnostics
   remain unchanged.
3. Read the final bytes, check the arm64 Mach-O executable header, look
   for literal build prefixes and record SHA-256. Check the version,
   commit prefix, date, compiler, platform, help and a schema v1 scan of
   one synthetic file.
4. Run the exact confined production smoke in that checkout. The
   supervisor retains its default `target/release/sweep` location, Cargo
   dependency freshness checks and embedded commit check. The test must
   report a pass, including its confinement, sentinel and terminal checks.
   The executable digest must match before and after the test and on any
   retained copy. Stop on confinement failure. Never substitute an
   unconfined removal test.

The wrapper reports stage outcomes and provenance. It suppresses native
logs that could expose local paths. Use the ordinary build for compiler
diagnostics. Run `python3 -B scripts/test_release_candidate.py` for the
portable checker controls.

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

The [tag workflow](#unsigned-github-release) uses this same command.
Local runs stay private and never contact GitHub to create a release.

```sh
python3 -B scripts/release_candidate.py --package DIR
```

Supply a new `DIR` outside the checkout whose parent exists, and run as an
ordinary user. The command refuses an existing output and runs with umask
022. It reuses the export, locked build, path checks and provenance checks
above. Packaging inputs come from the same committed revision. There is no
second build path. Then it:

1. Records the evidence below and inspects the Mach-O load commands.
   Requires `codesign --verify --strict`, `Signature=adhoc` and
   `TeamIdentifier=not set`. The linker supplies the signature.
   This route needs no Apple account, Developer ID or notarization.
2. Checks [third-party notice](#third-party-notices) coverage and renders
   `THIRD-PARTY-NOTICES.txt`. Requires zero open obligations and only
   `None.` in the rendered `Open obligations` section.
3. Stages exactly one `sweep-VERSION-aarch64-apple-darwin/` directory and
   records the size and SHA-256 of each approved input.
4. Archives it once with `ditto -c -k --norsrc --noextattr --noqtn --noacl
   --keepParent`, writes `SHA256SUMS` and verifies it with Python and with
   `shasum -a 256 -c`. The [archive gate](#archive-contract) then inspects
   the finished ZIP.
5. Extracts it with `ditto -x -k` into an empty directory. Checks names,
   types, modes and link counts without repairing anything, then compares
   every payload with the staged input byte for byte.
6. Rehearses the packaged `INSTALL.txt` in synthetic homes. See
   [rehearsal](#rehearsal).
7. Runs the confined PTY smoke on the installed bytes. In the disposable
   export only, it replaces `target/release/sweep` with a fresh copy of the
   installed file. It checks the new file identity and the digest
   immediately before and after the test. The supervisor keeps its Cargo
   dependency freshness, embedded commit and sandbox checks. A failed or
   unavailable confinement check blocks native qualification. The run
   finishes the independent checks, then fails.
8. Creates `DIR` with mode 0700 and copies the ZIP, `SHA256SUMS` and
   `symbols/sweep.dSYM` into it without replacing anything. Verifies the
   copies again, including the archive gate, and writes
   the private `PACKAGE-REPORT.txt` last.

The packager keeps rollback active through temporary build cleanup
and the final console flush. On failure, the command removes the directory
it created. A forced termination or a filesystem error can leave output
behind. The command reports a failed rollback without printing local paths.
Use the output only after a zero exit, even if the report exists.

The built, staged, archived, extracted, installed and PTY-tested
executables have one SHA-256. The ZIP digest is separate. Only the tag
workflow attaches the verified ZIP and `SHA256SUMS` to a draft.

### Evidence

The private report records:

- the source SHA and date, and the `Cargo.lock` SHA-256
- the notices SHA-256, graph and compilation counts, build-only entries
  absent from Cargo dependency records and the open obligation count
- the rustc release, commit, LLVM version and host, and the Cargo version
- the macOS version and build of the build host, and the SDK version and build
- the Mach-O architecture, deployment target, SDK and linker version
- the linked libraries
- the code signature type and flags, the Team ID and the result of
  `codesign --verify --strict`
- the `spctl --assess` status, informational only (the expected
  rejection of an ad hoc signature does not block an unsigned release)

It contains no local paths. The deployment target is the value the linker
recorded, currently Rust's default of 11.0. It is not a tested minimum. The
oldest macOS tested is the build host until the
[qualification](#qualifying-a-trusted-download) records more.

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

### Rehearsal

The guide's commands run as written in `/bin/zsh -f`, under `sandbox-exec`
with a profile that denies writes outside the rehearsal directory. A probe
must show a write outside it fails and a write inside it succeeds. The
environment holds only a synthetic `HOME`, a temporary directory, `TERM`
and `PATH=/usr/bin:/bin:/usr/sbin:/sbin`. Cargo, rustup, rustc and Sweep
must not resolve on that PATH. Every command runs outside the checkout.
The developer's home, shell files and installations are never read for
the rehearsal or written.

| Check | Evidence |
| --- | --- |
| Download | Copies of the ZIP and `SHA256SUMS` pass the archive gate, the guide's `shasum` and `ditto` steps, and the tree inspection. |
| Install | The guide's step creates `~/.local/bin/sweep` as a regular 0755 file owned by the user, with the build digest and clean paths. |
| PATH | The session export puts the installed file before a competing copy in `which -a sweep`. The competing copy is never executed. |
| Profile | With no `~/.zprofile`, a newline-terminated profile or a final comment without a newline, the guide preserves existing bytes and appends a newline, the literal export and a final newline. A fresh shell sources the profile alone. The installed file resolves first and the original PATH follows unchanged. |
| First run | Exact version, commit prefix, date, compiler and platform. Help renders. A JSON scan of a synthetic fixture finds the expected file and size. The guide's text scan succeeds. |
| Reports | `scan`, `artifacts` and `plan` run with explicit fixture paths and `--json --no-progress`, with no probes and no default roots. The checks cover schema, kind, a recognized `rust.target` row and one potential Cargo unit. An excluded entry makes the plan incomplete with exactly one warning on stderr. Exit statuses are checked. |
| Side effects | After extraction, the home changes only by the installed file and the guide's profile line. First use and the reports create no settings or caches. |
| Collision | The install step refuses an existing file, a symlink and a dangling symlink at the destination and leaves each unchanged. |
| Occupied backup | A fresh install followed directly by uninstall preserves a regular file, valid symlink or dangling symlink at `sweep.previous`. Upgrade refuses each occupied path and preserves both entries. Checks include identity, type, contents or link text, and the valid link's target. |
| Upgrade and rollback | A successful upgrade creates `sweep.previous` from the old installation. Only then does the rehearsal roll back and verify the restored file's identity. |
| Uninstall | Only the manual `sweep` copy disappears. PATH no longer finds it. The competing copy, an unrelated file and the profile survive. Users can inspect and remove an intentionally retained backup separately. |

## Archive contract

`sweep-VERSION-aarch64-apple-darwin.zip` holds one directory of the same
name, mode 0755, with exactly these regular files. The directory entry
itself is required even when every file has the right prefix.

| Member | Mode | Content |
| --- | --- | --- |
| `sweep` | 0755 | The verified arm64 executable |
| `LICENSE` | 0644 | The repository license at the source revision |
| `INSTALL.txt` | 0644 | Rendered from `packaging/INSTALL.txt.in` |
| `THIRD-PARTY-NOTICES.txt` | 0644 | Rendered from the inventory and license material |

For each member, the local CRC-32 and compressed and uncompressed sizes
must match the central directory. With general-purpose bit 3 set, those
local fields may contain zero placeholders. A data descriptor must then
follow the compressed bytes and end at the next record. The gate checks
all three values in the 12-byte descriptor, with or without its optional
four-byte signature.

`SHA256SUMS` sits beside the ZIP. It has one line in `shasum` format with
the exact basename. Before extraction the gate rejects any of these:

- trailing or prepended data, or an archive or member comment
- members that are not contiguous
- local and central headers that disagree
- encryption, or compression other than stored or deflate
- extra fields other than ditto's Info-ZIP Unix field (times, plus numeric
  uid and gid in the local headers)
- non-Unix metadata
- absolute paths, `.` or `..` components, backslashes or non-ASCII names
- duplicate names, including case-folded duplicates
- links, devices and other special files
- unexpected or missing members, or wrong modes
- oversized or overcompressed members, or CRC errors
- text that is not UTF-8 with LF line endings
- a non-arm64 executable
- private prefixes in names, comments, extra fields or **decompressed**
  contents
- any payload whose size or SHA-256 differs from the approved staging input

Failures name a fixed category or member and never a local path. Run
`python3 -B scripts/test_release_archive.py` for the portable controls.
They use synthetic archives and never execute a fixture.

## Third-party notices

`packaging/third-party.toml` is the reviewed inventory of every crate in
`cargo tree -e normal,build --target aarch64-apple-darwin`. Crates outside
`-e normal,no-proc-macro` are marked `build-time`: procedural macros,
build-script dependencies and what only they use. Each entry gives the
declared license expression and every license-like file in the published
crate. Run this after any dependency or toolchain change. CI runs it in the
Linux job.

```sh
python3 -B scripts/release_candidate.py --check-notices
```

It fails on a missing, stale or version-changed entry, a changed license
expression, a changed set of license files or a toolchain mismatch. For a
new crate it prints a suggested entry. Review the license files before you
add it. The command compares the inventory with the independent compiler
pin in `rust-toolchain.toml`. The package run repeats the check against
the pin used to build the exported revision. It then reads
the dependency file of every compilation unit in that build. Each registry
crate the build compiled must be in the inventory, and every `linked` crate
must have been compiled.

`THIRD-PARTY-NOTICES.txt` lists each crate and reproduces all of its
license files. Byte-identical texts appear once. The notices for the
statically linked Rust standard library are rendered as plain text from
the pinned toolchain's `share/doc/rust/COPYRIGHT-library.html`. macOS
system libraries are not redistributed.

**Coverage and open obligations are separate.** A successful
`--check-notices` can still report unresolved entries. They block
`--package` and therefore prevent draft creation. Zero open entries
alone gives no distribution approval.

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
on the build host. It does not show who published a download.

- A checksum published beside the ZIP detects damage. It does not prove
  identity.
- The linker's ad hoc signature carries no identity. `spctl` rejects it.
  A browser download of an unsigned build is expected to be blocked by
  Gatekeeper. Never distribute a rehearsal ZIP, and never tell users to
  remove quarantine or change security settings.
- Other macOS versions, other Macs, a quarantined download and offline
  first launch remain untested.

The README offers the locked source install and, when a release provides
one, the [unsigned download](#unsigned-github-release). Its fallback is the
source install at the matching revision.
A manual install lives in `~/.local/bin`, and a Cargo install in
`~/.cargo/bin`. `which -a sweep` shows which one runs first. Each is
removed in its own way. First use is read-only. Permanent deletion is
optional, needs an explicit confirmation in the explorer, and has no Trash,
backup or undo.

## Unsigned GitHub release

1. Push a version tag such as `v0.1.0` on the reviewed commit. It must
   match `v` followed by the package version in `Cargo.toml`.
2. The [release workflow](../.github/workflows/release.yml) builds that
   commit once on Apple silicon with the same `--package` command and
   checks as the [local rehearsal](#local-package-rehearsal). It creates
   a GitHub **draft** with the notes and exactly two attached files,
   `sweep-VERSION-aarch64-apple-darwin.zip` and `SHA256SUMS`. GitHub adds
   separate source archives. The report and symbols stay on the runner.
3. Review the draft notes and both assets in GitHub. When ready, click
   **Publish release**. Only a maintainer publishes.

The job fails if a check fails, the tag moves, or a draft or published
release already exists for the tag. A failed upload can leave an
incomplete draft. Do not publish it. Inspect it before retrying.
The workflow never replaces or deletes a release.

## Homebrew publication

**Publish release** is the last manual step. A stable publication starts
[Homebrew](../.github/workflows/homebrew.yml) in `ziflex/sweep`. Drafts and
prereleases do not publish a formula. The first successful run creates
`Formula/sweep.rb` on `main`. The [tap command](../README.md#homebrew-on-apple-silicon)
specifies the repository URL because Homebrew otherwise looks for
`ziflex/homebrew-sweep`.

**One-time check.** GitHub Actions must be allowed to grant `contents: write`
to the publisher's `GITHUB_TOKEN`, and branch rules must allow its normal
fast-forward push to `main`. Keep the deletion and force-push protections.
If policy requires a PR or checks on every direct push, resolve that policy
with the maintainer before relying on automatic publication. No PAT, extra
repository, environment approval or release PR is needed. A push with
`GITHUB_TOKEN` normally does not trigger push CI. Validation runs before it.

1. The read-only job checks out `main` without persisting credentials.
   [The verifier](../scripts/release_homebrew.py) looks up the published
   release by exact `vX.Y.Z` tag, checks the peeled commit, release ID and
   tagged Cargo package, and requires the two expected uploaded assets.
   It downloads the public versioned URLs, compares both files with GitHub's
   SHA-256 digests and checks the ZIP against `SHA256SUMS`. It repeats the
   archive, Mach-O, notice and guide revision checks.
2. On a fresh Apple silicon runner, [the smoke test](../scripts/homebrew_smoke.py)
   taps a temporary Git repository containing the generated formula. Homebrew
   downloads the real ZIP. The test checks the installed program, license and
   notices against the archive, checks the version and commit, runs
   `brew test` (version, help and a synthetic JSON scan), uninstalls and
   untaps. This step has no release credentials. It never rebuilds Sweep.
3. Only a successful validation enables the write job. It checks out the
   tested `main` revision, reads current release metadata and regenerates
   the formula on Linux. A single digest binds that revision, the validated
   Ruby, tag version, tag commit, release ID, asset IDs, sizes and digests.
   No executable or Ruby from the first job runs in the write job.
   A private Git index starts at the fetched tip of `main`. The full diff
   must contain only `Formula/sweep.rb`. The job makes an ordinary push.
   If another commit wins the race, it repeats the checks on the new tip
   for up to three attempts. Equal content and newer versions need no commit.
   Changes to the validation or publication scripts require fresh validation.
   A modified formula, conflicting checksum at the same version or unexpected
   file type stops publication. After an uncertain push the writer checks
   whether the remote already contains the commit. The job summary links
   to the release and resulting commit and records both source revisions
   and the ZIP digest.

### Recovery and verification

The published release remains available if a check or push fails. Check the
Homebrew run log and the formula on `main` before retrying. For a transient
failure, rerun all jobs. To recover a missed event, select **Actions →
Homebrew → Run workflow**, choose `main` and supply the exact published
tag. Or run the command from the failure summary, replacing the example
tag below with the published tag.

```sh
gh workflow run homebrew.yml --repo ziflex/sweep --ref main -f tag=v0.1.0
```

Both paths repeat validation. Investigate changed tags, files or checksums
before proceeding. For a bad release, qualify a new version.
Never force a push or replace a published asset to make a check pass.

Run `python3 -B scripts/test_release_homebrew.py` for offline metadata,
checksum, generation and publication tests. They use synthetic assets and
a local bare Git remote, including concurrent advances, a denied push
and a lost response after the remote accepted a commit.
The Homebrew CI job runs `python3 -B scripts/homebrew_smoke.py --rehearse`
on a disposable GitHub-hosted Apple silicon runner. It qualifies two private
packages from a clone, bumping the patch version only in that clone.
A loopback HTTP server supplies the ZIPs to a local Git tap. The job
checks that Homebrew rejects a damaged download, restores the verified
ZIP, installs the first version, runs `brew update` and upgrades. It tests
both versions and removes the installation and tap. It creates no GitHub
release or tag and uploads no package.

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
