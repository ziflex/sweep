# RETAIN — Sweep V1.R2b release tooling

Keep [the current local package rehearsal](../release-build.md) for V1.
GoReleaser OSS built Sweep correctly and checksummed its ZIP. **All four
payloads matched, but the archive failed two independent requirements.**
Repacking the original inputs with `ditto` passed, including the confined
PTY test on the installed bytes. That hybrid would replace a Cargo invocation
with a larger integration and leave Sweep responsible for the entire package.

**Local packaging GO** on the tested Apple silicon host. **Trusted distribution
HOLD** for all three options. The next task is to resolve the four open
notice entries with reviewed material. No release-tool migration is needed
to do that.

## Evidence from 16 December 2026

One committed source, [072b6d6e9c042b85a085e86995ba7937e9484167](https://github.com/ziflex/sweep/commit/072b6d6e9c042b85a085e86995ba7937e9484167)
(2026-12-16), version 0.1.0. [PR #28](https://github.com/ziflex/sweep/pull/28)
was open against `main` at `edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c`.
All five [CI #94 jobs](https://github.com/ziflex/sweep/actions/runs/49799342690)
passed. **A** below uses #28's prior local `--package` evidence at that
exact head. CI ran the ordinary release smoke. **B** and **C** are new
observations from one serial trial here. C reused B's build.

| Check | A · Sweep, prior | B · OSS snapshot | C · same inputs, ditto |
|---|---|---|---|
| Locked arm64 build, provenance, paths, dSYM, libraries | Pass | Pass | Same build |
| Guide, license, notices and compiled dependency coverage | Pass | Pass with manual preparation and dep-info handoff | Same inputs |
| ZIP basename and one-line SHA256SUMS, including `shasum` | Pass | Pass | Pass with new checksum |
| Four regular files, modes, contents and CRCs | Pass | Pass, read in memory | Pass |
| Allowed extra fields / explicit 0755 directory | Pass / pass | **Fail / fail** | Pass / pass |
| Native extraction, installation, reports and lifecycle | Pass | Blocked before extraction | Pass |
| Installed bytes under the production PTY supervisor | Pass | Blocked | Pass with manual handoff |
| Trusted distribution | Hold | Hold | Hold |

### Inputs and byte identities

- Native macOS 26.7.3 (25G342), Darwin 25.6.0 arm64, local writable APFS,
  SDK 27.3 (26C57), Python 3.15.2. Installed Homebrew GoReleaser OSS 2.20.5
  (`1ec3e871b52d9b0783d55e07d05f456a6b461755`, Go 1.27.4, darwin/arm64),
  the same version as the preliminary trial.
- rustc 1.100.1 (`20ddd0171`, LLVM 23.1.5), host `aarch64-apple-darwin`,
  Cargo 1.100.1 (`3acc79c0c`). Manifest, lockfile workspace entry and
  `sweep version` agreed. Cargo.lock SHA-256 before and after the trial was
  `01931c6d3999efaa7504bfd10b54a37061a1c8eed6bd2360d8a111077200905e`.
- A used `cargo +1.100.1 build --locked --release --bin sweep`. B's verbose
  log showed `rustup target add aarch64-apple-darwin` (already installed),
  then one `cargo build --target=aarch64-apple-darwin --locked --release --bin sweep`.
  The [Rust builder](https://goreleaser.com/customization/builds/builders/rust/)
  used native Cargo with `command: build`. Neither Zig nor cargo-zigbuild was
  installed. The snapshot version was `0.0.0-SNAPSHOT-none` in the Git export.
  The manifest supplied the package name's version independently.

Both ZIPs in the trial were named `sweep-0.1.0-aarch64-apple-darwin.zip`
in separate directories. Hashes below are SHA-256. Independent builds need
not be byte-identical.

| Object | Bytes | Digest |
|---|---:|---|
| A executable, prior | 3,997,872 | `36add9c278c8cb3e5c60358758916fc7d5ad7e0152aded51c775d5878b127fae` |
| A ZIP, prior | 1,769,428 | `c14def50b1775681ea579a639868a5e6a72ee57006d726361637efef29e040fc` |
| B and C executable | 3,997,920 | `c24546863b990a7394645fdc802024dd9cac9d3d07a4f87cf4d05e3ea3b11f2f` |
| LICENSE | 1,068 | `09f0ea3c025d32fc1faa3916fe54bb177693d57a475e2299ec18eff0cc2c3078` |
| INSTALL.txt | 5,130 | `1009180c5f6308dd9c69dbef20e2bf6923efd0b75687d1f9c15e690779e4618b` |
| THIRD-PARTY-NOTICES.txt | 1,641,925 | `2e26c734ddd424b8a53b3eaf4dfded02a3883d1126af04a7533bb49489947db1` |
| B ZIP, rejected | 1,826,944 | `0b1aa4652b3dbc9e7321e9b3df5a372b0244a742a90284add033d075f8e42829` |
| C ZIP, accepted locally | 1,769,412 | `160e12266d4cbec615c77a213ea37ed3d5b0405491cb44846b78370ebcb54d05` |

The B/C executable digest held from `target/aarch64-apple-darwin/release/sweep`
through `dist/native_aarch64-apple-darwin/sweep`, approved staging, both ZIP
members, C's extracted tree, installed file and fresh PTY copy before and
after smoke. Byte comparisons also matched the original Cargo output. No
file from B's ZIP was extracted or run. Pairing **B's checksum with C's ZIP**
gave `checksum mismatch` despite the identical basename and payloads.

The executable was a thin arm64 Mach-O PIE with `/usr/lib/dyld`, no rpath
or dyld environment, deployment target 11.0, SDK 27.3 and linker 27200.0.
Only libSystem.B, libiconv.2, libobjc.A and Foundation were linked. The
deployment target is not a tested support floor. The private packed dSYM
and executable shared UUID `9A2A2E97-B45E-35F1-8162-015E3D27FC43`. The
DWARF file matched the retained private copy. The executable and staged
and decompressed inputs passed the build-prefix checks, including Darwin
aliases and the lab marker. This is a literal search with the
[existing limitations](../release-build.md#distribution-handoff).
The linker signature was ad hoc (0x20002, no Team ID), strict verification
passed and Gatekeeper assessment rejected it (status 3).

### Why the ZIP failed

Before extraction, `zipinfo`, `zipdetails`, Sweep's local-record parser and
in-memory member reads agreed. B had four Unix regular files under the
right prefix, `sweep` 0755 and the texts 0644. All used deflate, bit 3,
zero local CRC and sizes, and matching 16-byte descriptors with signature.
No extra member, payload mismatch or CRC error was found. The unmodified
gate stopped at `extra field in central directory`, with zero extractor
calls and an empty destination. The following are contract differences,
not evidence of corrupt compressed data.

| Requirement | Observed cause | Cost of changing policy later |
|---|---|---|
| Known extra fields only | Each B local and central record had one `0x5455` field with five data bytes, flags 1 and a four-byte mtime. Checking the local field separately also failed. C used `0x5855` with 12 local and 8 central data bytes. Sweep permits no extras or the allowed Unix field sizes. | A narrow mtime-only exception could preserve bounded metadata inspection, while admitting another encoding. Test both headers, matching times, bad flags and lengths, duplicates, unknown fields and private prefixes. Keep CRC, size and descriptor checks. Do not accept arbitrary extras. |
| Explicit enclosing directory | Set difference found exactly the missing `sweep-0.1.0-aarch64-apple-darwin/` record. C stored it as an empty 0755 directory. | An implicit parent would lose pre-extraction evidence of directory type and mode. Its creation would depend on the extractor and umask. Keep this requirement. Any reconsideration needs native tests under different umasks, missing/mixed prefixes, case collisions, wrong types/modes, and post-extraction checks without repair. It would reverse an explicit R2a regression control. |

The [archive setting](https://goreleaser.com/customization/package/archives/)
wraps names. In 2.20.5 the [wrapper](https://github.com/goreleaser/goreleaser/blob/v2.20.5/internal/pipe/archive/archive.go#L390-L401)
joins paths and the [ZIP writer](https://github.com/goreleaser/goreleaser/blob/v2.20.5/pkg/archive/zip/zip.go#L59-L87)
skips directory inputs. It starts from file metadata and can override a
nonzero mtime. [Go's ZIP writer](https://github.com/golang/go/blob/go1.27.4/src/archive/zip/writer.go#L325-L353)
emits the timestamp for a nonzero modification time. Changing that time
does not remove the field. Neither policy change alone would admit B.

### What the handoff proved

The [builder](https://github.com/goreleaser/goreleaser/blob/v2.20.5/internal/builders/rust/build.go)
copies the executable to `dist`. Two other consumers still need Cargo's
output. The notice check walks `target/release`, which contained 40 host
dependency files. The triple-specific tree had 61 more. We mirrored its
60 build-unit files byte for byte under a distinct subdirectory and
hard-linked the original `sweep.d` and executable at the default location.
All 101 records were visible. The locked graph covered 82 crates, 58
linked and 24 build-time, plus standard-library notices. All 80 observed
compiled registry crates were covered and every linked crate was compiled.

The [supervisor](../../tests/support/release_pty.rs) requires a regular
executable at the default path. It checks a rule ending in a colon and
each dependency input, without comparing the rule's target spelling.
We separately checked that the untouched rule names the **actual**
triple-specific binary and that all 90 distinct absolute inputs existed
and were no newer than the **original** Cargo output. We repeated freshness
against that original time around smoke. No rewritten rule, touched
timestamp or second release build. The rule's SHA-256 stayed
`c7ab338c2eb45fd19dd12bcf99a666e5edb05e2ea77aabd0a7f64ecb13f35556`
within this run. It includes local path spellings, so compare it only
within one export. The driver unlinked only the default
executable link, then copied the installed file to a new inode. The
original Cargo file remained available for comparison.

The exact ignored `tui::sweep::tests::pty::release::smoke` ran once and
passed (0.66 s). It retained the embedded commit check, APFS requirement,
denied outside create and write-open, successful inside write, sandboxed
launcher, outside sentinel and terminal restoration. The guide's separate
write sandbox also passed its probes. Synthetic homes used the system PATH
without Rust. Version, help, text and JSON scan, recognized `rust.target`
and incomplete plan with one potential unit and one warning passed.
The driver checked home changes, PATH precedence, absent/terminated/
unterminated profiles in fresh zsh, collisions and occupied backups
(file, symlink, dangling symlink), upgrade, rollback by identity and
uninstall preserving unrelated files. The private output was 0700 with
the rehearsal label written last.

## What would actually disappear?

At the pinned revision, `wc -l` gives 820 lines of
[driver](../../scripts/release_candidate.py) and 699 of
[portable checks](../../scripts/release_archive.py), including comments
and blank lines. The table counts displaced **implementation** lines
generously, even for calls that need a replacement. A retains everything.

| Current responsibility | B if the ZIP were compatible | C with a single final archive |
|---|---|---|
| `prepare`, `local_roots`, `remap`, `Build` | Replace the Cargo call (at most 2 lines, 139–140) with OSS release. Keep export, compiler/commit/date, build environment, symbols, version/help/scan and byte checks. | Replace the same call with OSS build only. |
| `dependency_graph`, `notices`, `check_notices`, lock/coverage checks, `depinfo_paths`, guide and notice rendering | Keep. Move rendering before archiving, independently verify compiled units after building. | Keep. Read both host and target dep-info trees. |
| `package` staging, `inspect_tree`, `check_text`, `verify`, `platform_evidence`, `inspect_macho` | Keep an independent manifest of approved inputs and inspect the actual build. Replace staging layout glue as needed. | Keep existing staging and checks. |
| `package` lines 543–544, 547 | Delete the two-line archive invocation and one checksum write. Use OSS archives and [checksums](https://goreleaser.com/customization/package/checksum/). | Keep all three. Sweep owns ditto and the final checksum. |
| `archive_name`, `package_name`, `sums_text`, `check_sums`, `inspect_zip`, `_extra_fields`, `_local_layout`, `verify_then_extract` | Keep independent expectations, hash and extraction checks. Even the two-line checksum formatter serves fixtures. | Keep unchanged. |
| `Rehearsal`, `first_run`, `check_collision`, `check_backup`, `check_profile`, `snapshot`, `smoke` | Keep. Add verified PTY handoff. | Same. |
| `candidate`, `main`, `package_destination`, `rehearsal_report`, `publish` | Keep existing modes and private output safeguards. Adapt paths and report wording. `publish` only copies verified local files. | Same. |

**No whole product function can be deleted today.** Even granting B all
five displaced lines, the 20-line configuration below adds 15 net lines
before glue. C displaces at most two and needs 11 configuration lines
(build section through flags plus disabled release), adding at least nine
on that basis. Both still need to select and pin the tool, pass the
environment, check outputs and bind the original dependencies to the
installed copy. Allow roughly 20–40 additional implementation lines for
that work (estimate, not a prototype count), plus new regression coverage.
B also needs to move input generation and resolve both archive policies.
No build hooks were used. The manual debugger, file preparation, dependency
mapping and gate invocations below are real integration work. Automating
them as hooks or wrappers would count in full. No new helper is warranted.

Retain **722 lines of release tests** (119 + 603, 38 tests), the separate
726-line Rust PTY support file, 160-line guide and 104-line inventory.
Switching packagers does not retire any of their guarantees.

**Runner cost.** #94 used two concurrent macOS jobs, 4m06s arm64 and
3m06s ASan (7m12s combined wall time on runners). The ordinary release
build step took 85s, its confined smoke 1s. B took 45s locally after
dependency preparation, excluding manual work, installation and test
compilation. These are different hosts and workloads, so no speedup is
established. Either migration adds a pinned OSS install/verification step
and config check, keeps Apple tools, Python, rustup and a native APFS
runner, and would replace the release step in the existing arm64 job.
Budget zero additional parallel macOS jobs. A separate packaging build
would duplicate compilation. This research changes no workflow.

**Other targets.** A future Linux release might benefit from one target
list and artifact naming scheme. It would still require its own runtime,
notice and install qualification. [dist configuration](https://axodotdev.github.io/cargo-dist/book/reference/config.html)
allows a Darwin target, static includes and `unix-archive = ".zip"`.
Its documented [ZIP layout](https://axodotdev.github.io/cargo-dist/book/artifacts/archives.html)
puts files at the root. Its [checksums](https://axodotdev.github.io/cargo-dist/book/artifacts/checksums.html)
include per-archive files and a unified `sha256.sum`. The
[CI model](https://axodotdev.github.io/cargo-dist/book/ci/index.html)
separates planning, local and global artifacts, hosting and publishing.
Adapting that workflow would still require Sweep's archive and installed-byte
checks. No documented fix for the explicit directory emerged. Documentation
only, no dist trial, Linux matrix or installer.

## Where distribution must stop

The snapshot skipped release validation and publishing. The
[2.20.5 pipeline](https://github.com/goreleaser/goreleaser/blob/v2.20.5/internal/pipeline/pipeline.go#L95-L171)
places binary signing and macOS notarization **before** archive creation,
then computes checksums before publishing. OSS
[cross-platform notarization](https://goreleaser.com/customization/sign/notarize/)
operates on binaries. Native notarization, per-archive hooks, templated
archive contents and the [before-publish gate](https://goreleaser.com/customization/publish/beforepublish/)
are Pro features. Ordinary files, build hooks and SHA-256 are available
in OSS. A build post-hook is too early to inspect the final archive.
Never rely on a check after a publishing command returns.

For a separately authorized release, retain one producer and a separate,
approval-controlled publisher. This is proposed ordering only.

1. **Sweep and Cargo** build once, verify provenance, dependencies, symbols
   and unsigned bytes. Stop now for the open `objc2-family` notices on
   `block2 0.6.2`, `dispatch2 0.3.1`, `objc2 0.6.5` and
   `objc2-encode 4.1.0`. Coverage succeeds with open entries. A distribution
   gate must explicitly require zero unresolved obligations.
2. **Apple codesign**, under separate authorization, signs the executable
   with Developer ID, hardened runtime and timestamp. Require strict
   verification, expected authority and team, flags and timestamp. Record
   a new executable digest, repeat provenance, path and load-command checks,
   and bind all following copies to the signed digest.
3. **Sweep** stages the four approved inputs, creates one final ZIP with
   ditto, writes its sole checksum and runs every package and installed-byte
   check. No publisher credentials here. For a hypothetical C, use only
   `goreleaser build --id native --parallelism=1` on a validated revision,
   with signing and notarization unconfigured, in place of the Cargo call.
   That command is a design option, not a second trial. Skip the entire
   GoReleaser release pipeline. Never replace a ZIP behind its artifact list.
4. **Apple notarytool** would receive that exact final ZIP. Require Accepted,
   review the log, bind its ID to the executable and ZIP hashes, and recheck
   the final bytes. Follow the [clean-Mac procedure](../release-build.md#qualifying-a-trusted-download)
   with quarantine intact, online and offline first launch and the claimed
   OS range. Repeat installation, reports, confined smoke and uninstall.
5. **A separately authorized publisher** can receive only the approved ZIP
   and `SHA256SUMS`. Bind approval to source, lock, signed executable, ZIP
   and checksum-file digests. Rehash both files and verify the one-line
   manifest immediately before upload. A failed, missing or stale result
   prevents this step. Never glob `dist/`, rebuild, repackage or include
   symbols. A checksum beside a download does not authenticate its author.

No credentials, signing, submissions, uploads, tags or clean-Mac trials
were used here. The private rehearsal label is not a release approval.

**Revisit only if maintenance changes.** The smallest archive experiment
would be a future OSS writer producing an explicit 0755 directory and
permitted metadata for the same four inputs under the unchanged gate.
Only then repeat the single-build installed-byte trial and recount deletions.
Before migration, qualify a build-only handoff on that revision, add
fail-closed tests for stale inputs, missing records and swapped artifacts,
then switch one producer in one reviewed change. Roll back by reverting
that change and running the existing `--package` procedure from a clean
revision. Discard earlier approvals. Keep no parallel release path.

## Reproduce the private trial

Use a clean checkout at the SHA above, an ordinary account, local APFS,
Apple command-line tools, the pinned rustup toolchain with standard-library
notices, and the versions above. Use a clean debugger session without
startup commands. Keep all paths and verbose logs local. The following
are manual debugger stops in the existing driver, specific to that SHA.
The only change to a driver invocation is the release command and its
environment. All controls run in place. Stop on unexpected errors or
mismatches. Never use debugger intervention as a release workflow.

### 1. Controls and isolated export

```sh
git status --porcelain
git log -1 --format='%H %cs'
shasum -a 256 Cargo.lock
goreleaser --version
rustc -vV
cargo -V
python3 -B scripts/test_release_candidate.py
python3 -B scripts/test_release_archive.py
python3 -B scripts/release_candidate.py --check-notices
CARGO_TERM_COLOR=always python3 -B scripts/test_release_candidate.py
CARGO_TERM_COLOR=always python3 -B scripts/test_release_archive.py
CARGO_TERM_COLOR=always python3 -B scripts/release_candidate.py --check-notices
```

The 6 + 32 tests and both notice checks passed. For A the earlier command
was `python3 -B scripts/release_candidate.py --package NEW_PRIVATE_DIR`.
Do not run it a second time for this comparison. For B and C, start the
driver once from the repository root.

```sh
D=$(mktemp -d /private/tmp/sweep-r2b.XXXXXXXX)
python3 -B -m pdb -c 'break 139' -c 'break 35, category == "locked release build"' \
  -c 'break 36, category == "locked release build"' -c 'break 143' \
  -c 'break 543' -c 'break 639' -c 'break 647' -c 'break 655' \
  -c 'break 708' -c continue scripts/release_candidate.py --package "$D/private"
```

At 139, `prepare` has exported HEAD, set synthetic home/cache/tmp,
checkout-local target, `SWEEP_GIT_COMMIT` and `SWEEP_GIT_DATE` from Git,
and verified the compiler.
In pdb use `p src` and `p sha,date,pin,version`. In a second terminal,
change to that printed **export** directory. Save exactly this as
`.goreleaser.yaml` there, with no pre-existing target or dist directory.

```yaml
version: 2
project_name: sweep
builds:
  - id: native
    builder: rust
    command: build
    binary: sweep
    targets: [aarch64-apple-darwin]
    flags: [--locked, --release, --bin, sweep]
archives:
  - ids: [native]
    formats: [zip]
    name_template: 'sweep-{{ .Env.SWEEP_VERSION }}-aarch64-apple-darwin'
    wrap_in_directory: true
    files: [LICENSE, INSTALL.txt, THIRD-PARTY-NOTICES.txt]
checksum:
  name_template: SHA256SUMS
  algorithm: sha256
release:
  disable: true
```

### 2. Render the inputs and run B

At 139, use the exported manifest version and independent compiler pin.
The pinned graph query populates the private registry. These are pdb
commands, entered one at a time. Verify the lock digest and four open
entries before continuing.

```text
!lock = (src/"Cargo.lock").read_bytes()
!inv = archive.load_inventory((src/"packaging/third-party.toml").read_text())
!archive.check_lockfile(inv,lock.decode(),version)
p archive.sha256(lock)
!guide0 = archive.render_guide((src/"packaging/INSTALL.txt.in").read_text(),version)
p list(archive.guide_steps(guide0,version))
!graph,linked,details,dirs = dependency_graph(cargo,src,env)
!opened,text0 = notices(inv,graph,linked,details,roots["sysroot"],version,archive.sha256(lock),pin=pin)
p opened
p (src/"INSTALL.txt").write_text(guide0,encoding="utf-8")
p (src/"THIRD-PARTY-NOTICES.txt").write_text(text0,encoding="utf-8")
p run("config","goreleaser","check",cwd=src,env=dict(env,SWEEP_VERSION=version,RUSTUP_TOOLCHAIN=pin))
!env.update(SWEEP_VERSION=version,RUSTUP_TOOLCHAIN=pin)
disable 1
continue
```

At 35 verify the pending Cargo argv. The driver has already applied
`CARGO_ENCODED_RUSTFLAGS=remap(roots)`, release strip `debuginfo` and
split debug info `packed`. Substitute only this invocation. The extra
`--verbose` records the actual Cargo command.

```text
p args
!args = ("goreleaser","release","--snapshot","--skip=publish,announce,sign,notarize","--parallelism=1","--verbose")
p args
continue
```

At 36 require `p result.returncode` to be zero. Save the private log with
`p (cwd.parent/"snapshot.log").write_bytes(result.stdout+result.stderr)`.
Use `disable 2 3` then `continue`. At 143 check the actual rule, original
mtime, full commit and copied executable before any handoff.

```text
!tr = src/"target"/archive.TARGET/"release"
!real = tr/"sweep"
!dep = tr/"sweep.d"
p dep.read_text().startswith(str(real)+": ")
!inputs = list(map(Path,archive.depinfo_paths(dep.read_text())))
p len(inputs),len(set(inputs)),all(x.is_absolute() and x.is_file() for x in inputs)
!built = real.stat().st_mtime_ns
p max(x.lstat().st_mtime_ns for x in inputs) <= built
p verify(real,roots),sha.encode() in real.read_bytes()
p real.read_bytes()==(src/"dist/native_aarch64-apple-darwin/sweep").read_bytes()
p digest_of(dep)
```

### 3. Preserve Cargo evidence

In the export terminal verify the single build command, matching UUIDs,
the host/target counts and absence of existing destinations. The target's
60 unit records were all under `build/`. Leave the host files in place.
Do not point the supervisor at a symlink or edit `sweep.d`.

```sh
grep -E 'cargo build --target|rustup target add|release succeeded' ../snapshot.log
T=target/aarch64-apple-darwin/release
H=target/release
dwarfdump --uuid "$T/sweep" "$T/sweep.dSYM"
otool -L "$T/sweep"
find "$H" -name '*.d' | wc -l
find "$T" -name '*.d' | wc -l
shasum -a 256 "$T/sweep" "$T/sweep.d" dist/native_aarch64-apple-darwin/sweep LICENSE INSTALL.txt THIRD-PARTY-NOTICES.txt
(cd dist && shasum -a 256 -c SHA256SUMS)
zipinfo -l dist/*.zip
zipdetails dist/*.zip
ln "$T/sweep" "$T/sweep.d" "$H/"
ln -s ../aarch64-apple-darwin/release/sweep.dSYM "$H/sweep.dSYM"
rsync -r --include='*/' --include='*.d' --exclude='*' "$T/build/" "$H/target-units/"
cmp "$H/sweep.d" "$T/sweep.d"
cmp "$H/sweep" "$T/sweep"
find "$H" -name '*.d' | wc -l
```

At 143 record `p built`, check `p real.stat().st_mtime_ns==built`,
then `continue`. Compare the recorded time with `stamp` at 543.
The driver independently re-renders and stages the inputs and checks
compiled dependencies. At 543 verify all mirrored records and run B's
unchanged gate using the approved staging manifest. The spy must have
zero calls and the destination must remain empty on rejection.

```text
!tr = b.src/"target"/archive.TARGET/"release"
!host = b.src/"target/release"
p all([x.read_bytes()==(host/"target-units"/x.relative_to(tr/"build")).read_bytes() for x in (tr/"build").rglob("*.d")])
!orig = tr/"sweep"
!dep = tr/"sweep.d"
!inputs = list(map(Path,archive.depinfo_paths(dep.read_text())))
!stamp = orig.stat().st_mtime_ns
p stamp,len(inputs),max(x.lstat().st_mtime_ns for x in inputs)<=stamp
p approved,evidence
!dist = b.src/"dist"
!z = dist/zipped.name
!zs = dist/"SHA256SUMS"
p archive.check_sums(zs,z)
p archive.inspect_zip(z,b.version,b.roots,approved)
!from unittest.mock import Mock
!spy = Mock(side_effect=AssertionError("extractor called"))
p archive.verify_then_extract(z,zs,b.version,b.roots,approved,out,spy,reference=stage)
p spy.call_count,list(out.iterdir())
```

### 4. Diagnose B in memory and continue with C

The preceding two archive calls both raised the expected central-field
failure. Inspect this locally generated ZIP in memory only. Check the
reported names, modes and size bounds before reading member contents.
Confirm all four files agree with the stage and the original inputs.

```text
!raw = z.read_bytes()
!zf = archive.zipfile.ZipFile(archive.io.BytesIO(raw))
!infos = zf.infolist()
p [(i.filename,i.create_system,oct(i.external_attr>>16),i.flag_bits,i.compress_type,i.file_size,i.compress_size) for i in infos]
p [(i.extra.hex(),e.hex()) for i,e in archive._local_layout(raw,infos,zf.start_dir)]
p [archive.private_matches(i.filename.encode()+i.extra+i.comment+e,b.roots) for i,e in archive._local_layout(raw,infos,zf.start_dir)]
p archive._extra_fields(next(archive._local_layout(raw,infos,zf.start_dir))[1],"local header")
!names = {top.name+"/"} | {top.name+"/"+n for n in archive.MODES}
p names-set(zf.namelist()),set(zf.namelist())-names
p all([i.file_size==approved[Path(i.filename).name][0] and i.file_size<=archive.MAX_RATIO*i.compress_size for i in infos])
p {n:archive.sha256(zf.read(top.name+"/"+n)) for n in archive.MODES}
p [(n,zf.read(top.name+"/"+n)==(top/n).read_bytes(),archive.private_matches(zf.read(top.name+"/"+n),b.roots)) for n in archive.MODES]
p [(n,(top/n).read_bytes()==(b.src/n).read_bytes()) for n in archive.MODES if n!="sweep"]
p (top/"sweep").read_bytes()==orig.read_bytes()==(dist/"native_aarch64-apple-darwin/sweep").read_bytes()
p zf.testzip(),zf.comment
!zf.close()
break 552
disable 5
continue
```

The local-field diagnostic also raises the expected rejection. Let
`package` create C from the approved stage, using
`ditto -c -k --norsrc --noextattr --noqtn --noacl --keepParent TOP ZIP`.
It writes a fresh checksum, checks it twice and inspects the ZIP. At 552,
`p archive.check_sums(zs,zipped)` must reject B's stale checksum and
`p archive.check_sums(sums,zipped)` must return C's digest. Inspect C
in the export terminal before extraction.

```sh
(cd ../out && shasum -a 256 -c SHA256SUMS && zipinfo -l *.zip && zipdetails *.zip)
```

### 5. Verify C through installation and PTY

Use `continue` for each successive stop. The driver gates extraction
again, runs `ditto -x -k`, compares the tree, then rehearses the packaged
commands in confined synthetic homes. At 639 (installed), 647 (fresh PTY
copy) and 655 (after smoke) repeat these observations. Require the same
original timestamp, unchanged dependency digest and all byte comparisons
true. The default executable must switch from the original inode to the
installed-byte copy between the first two stops.

```text
p orig.stat().st_mtime_ns==stamp,max(x.lstat().st_mtime_ns for x in inputs)<=stamp
p dep.samefile(b.binary.with_suffix(".d")),digest_of(dep)
p b.binary.samefile(orig),b.binary.read_bytes()==installed_path.read_bytes()==orig.read_bytes()
p digest_of(b.binary),digest_of(installed_path),digest_of(orig)
```

At 639 also check `p extracted_binary.read_bytes()==orig.read_bytes()`.
For an independent prefix check, from the repository root set `SRC`
to the absolute export path printed earlier and run these before the
driver discards the lab.

```sh
python3 -B scripts/release_candidate.py --check "$SRC/target/aarch64-apple-darwin/release/sweep" --prefix "${SRC%/*}"
python3 -B scripts/release_candidate.py --check "${SRC%/*}/extracted/sweep-0.1.0-aarch64-apple-darwin/sweep" --prefix "${SRC%/*}"
```

At 647 set `break 176` before continuing. At 176 use `p log` to verify
the exact smoke result and continue. The driver runs
`cargo +1.100.1 test --locked --lib tui::sweep::tests::pty::release::smoke -- --ignored --exact`.
Only the test harness is built here. Require `p blocked` to be empty at
655 and 708. Confinement failure blocks qualification even if independent
lifecycle checks succeed. Never broaden the sandbox.
At 708 check `p digest_of(b.src/"Cargo.lock")`, continue through the private
output check and require exit status 0. Type `quit` at the restart prompt.
The temporary lab is discarded. Check the labelled private directory from
the original terminal.

```sh
(cd "$D/private" && shasum -a 256 -c SHA256SUMS && dwarfdump --uuid symbols/sweep.dSYM)
```

Repository controls also passed locally at the pinned source. The locked
release compilation above was the trial's only release build.

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets
python3 -B scripts/test_miri.py
python3 -B scripts/miri.py --check
cargo deny check
```

30 Rust suites reported 768 passed and 16 ignored. Five Miri controls
passed and discovery verified 420 IDs, 324 selected. Cargo Deny 0.22.3
passed with the existing duplicate `syn` warning.
