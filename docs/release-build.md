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

## Distribution handoff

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

V1.R2 still needs to inspect archive entries, verify the final packaged
and installed bytes, and qualify distribution and first launch. Compare
digests only across steps intended to preserve the same bytes. This check
makes no signing, notarization or minimum OS support claim.
