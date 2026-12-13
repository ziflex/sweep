# Distribution and versioning recommendation

[Decision and backlog](README.md) · [Installation evidence](verification.md#installation-and-executable)

Ship one versioned **Apple silicon ZIP through GitHub Releases**, with
the locked Git install as a fallback. Make installing without Rust a V1
acceptance test. All steps below that require a tag, signing identity,
notarization service or publication are proposals for a later approved
release. This assessment created none of them.

## Native archive trial

The Git-installed executable and existing [MIT license](../../../LICENSE)
were staged in a temporary directory, archived with `ditto -c -k --keepParent`,
hashed with `shasum -a 256`, checked with `shasum -a 256 -c` and extracted
with `ditto -x -k` into a fresh root. The trial ZIP was 1,609,147 bytes.
`cmp` confirmed the extracted executable matched the original. It retained
0755 mode and printed the expected version. Its fixture scan returned
schema 1, complete, 21 entries. No artifact or checksum was published.

| Check on local arm64 executable | Result and limit |
| --- | --- |
| `codesign -dv --verbose=2` and `codesign --verify --strict` | Valid linker ad hoc signature, no Team ID. No Developer ID identity was used. |
| `spctl --assess --type execute --verbose=2` | Rejected, status 3, despite successful local execution. This static assessment cannot establish the behavior of a quarantined browser download. |
| Archive integrity | SHA-256 and executable byte comparison passed. A checksum distributed alongside an archive alone gives no independent proof of publisher identity. |
| Path disclosure | Both source installations embedded the build home prefix. The ZIP preserves those bytes. Never attach these local builds. |

### macOS acceptance

Source builds worked here without a distribution identity. For downloaded
software, [Apple's default checks](https://support.apple.com/en-us/102445)
consider publisher identity, integrity and notarization. Local compilation,
a passing ad hoc signature check and a downloaded executable are different
test cases. The requirement for this product is a verified launch on
standard settings without privacy or security workarounds.

For the direct-download path, sign the executable with Developer ID
Application, hardened runtime and secure timestamp, verify the signature,
then submit the ZIP with `notarytool` and require acceptance. Review
[Apple's prerequisites](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)
and [signing guidance](https://developer.apple.com/documentation/security/resolving-common-notarization-issues).
The ZIP cannot itself be signed. A standalone executable and ZIP cannot
carry a stapled ticket. Plan for online ticket lookup and test first launch
with and without connectivity. See [packaging](https://developer.apple.com/documentation/xcode/packaging-mac-software-for-distribution)
and [ticket handling](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow).
If offline first launch becomes a requirement, evaluate a signed, stapled
installer or disk image separately.

Use a clean Mac without Rust or development tools and the intended download
client. Preserve normal quarantine behavior, extract normally, check the hash
and mode, launch from a terminal, install to a user-owned PATH directory,
run the fixture and remove the test copy. Record OS, client, connectivity,
prompts and outcome. No signing credentials, notarization, actual internet
download test or offline validation were available for this trial. Do not
disable Gatekeeper or SIP.

## Distribution choices

| Path | User and maintainer costs | Recommendation |
| --- | --- | --- |
| [GitHub Releases](https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases) | Download, verify and place one binary on PATH. The project owns build, trust, checksums and updates. GitHub's generated source archives do not install the executable. | First channel. Include the binary, license, required third-party notices and a short installation and removal guide. |
| [Homebrew tap](https://docs.brew.sh/How-to-Create-and-Maintain-a-Tap) | Easier installation, upgrades and removal for existing Homebrew users. Requires a separate maintained tap, architecture and OS constraints, release URL and SHA updates, install tests and rollback. | Follow up after one verified release. Consume that same arm64 artifact, test `sweep version` and a synthetic scan, then review each version/hash update. No external tap change here. |
| [Cargo Git](https://doc.rust-lang.org/cargo/commands/cargo-install.html) | Needs Rust, a linker, source and dependencies. A moving main may differ from the latest release. | Keep `--locked` and document the chosen tag or revision once available. The [crates.io registry record](https://crates.io/api/v1/crates/sweep) is an unrelated project. The public API on 2026-12-13 listed its yanked 1.0.1 and a different repository. This manifest also sets `publish = false`. A future registry package needs a separately reviewed available name and publishing policy. |
| Checkout | Allows inspection, testing and local builds. Cargo and platform tools are still required. | Preserve the committed lockfile, toolchain pin and [contributor checks](../../../AGENTS.md). Compare source, SDK and compiler metadata before comparing binary size or timing. |

## Compatibility and release notes

Treat V1 as the first stable **CLI and report** milestone. Keep `0.1.0`
for this assessment. Once the contract and delivery path are ready, rehearse
`1.0.0-rc.1` on its own reviewed revision. Prepare `1.0.0` as a separate
versioned commit after acceptance, then verify the exact final build again.
Follow [Semantic Versioning](https://semver.org/) for the documented public
contract. No stable Rust library support commitment is proposed.

- Preserve public command names, defaults, path scopes, opt-in probing, stream
  separation, terminal selection and [exit meanings](../../json-output.md#exit-codes).
  Deprecate deliberately before breaking behavior in a later major release.
  Human-readable wording, layouts, performance and timings may evolve.
  Keep hidden diagnostics (`--timings` and `--metadata-backend`) outside
  this commitment. The parser also accepts `--no-probe` as a compatibility
  override and explicitly rejects `--follow-symlinks`.
- Preserve [JSON schema v1](../../json-output.md#versioning-and-compatibility-rules)
  field meanings and types. Continue accepting additive fields and enum
  values. Incompatible changes require a schema bump, migration notes
  and an explicit compatibility review. Version classification, planning
  and policy semantics independently. Keep golden compatibility checks.
- Start a concise changelog with the first candidate. Release notes should
  give the version and revision, supported and tested macOS versions, install,
  upgrade and uninstall steps, checksums, trust and provenance instructions,
  user-visible changes, compatibility changes, limitations, privacy and
  reporting guidance. Explicitly identify unfinished live requirements.

## Release pipeline proposal

Keep [PR CI](../../../.github/workflows/ci.yml) read-only. Add a separate
release workflow only after authorization.

1. **Select the revision.** Require the maintainer's explicit version and a
   protected `vVERSION` tag on a reviewed main revision with passing checks.
   Resolve it to a commit and reject mismatches with the package, lockfile,
   or previously published versions. Treat tags and assets as immutable.
2. **Build once per version.** Use a clean native arm64 runner. Pin actions
   by commit, select and record the runner image, Xcode/SDK, deployment
   target and Rust version. Check `uname -m`, the lockfile digest, dependency
   advisories, licenses, bans, sources and redistribution notices. Build with
   `cargo build --locked --release --target aarch64-apple-darwin`. Remap
   checkout, home, dependency and toolchain paths, and verify the resulting
   binary against the actual build prefixes. Record reproducible inputs.
   Different local sizes and signing timestamps preclude a byte-identity claim.
3. **Verify and package.** Verify `sweep version` against the package, commit
   prefix, date and compiler. Inspect architecture, deployment target and
   runtime libraries. Sign and package `sweep-VERSION-aarch64-apple-darwin.zip`,
   notarize, then hash the final bytes into `SHA256SUMS`. Re-extract, verify
   checksum, permissions and signature, then run version, help, JSON scan,
   artifacts, plan and PTY smoke tests on disposable data. Qualify the actual
   download on the claimed OS range before general availability.
4. **Review and publish.** Keep build jobs at `contents: read`. Restrict signing
   to a protected environment, outside PRs. Grant `contents: write` only
   to the approved release job. Stage the tested assets and release notes
   for review. Only publish after approval. If enabled,
   [GitHub build attestations](https://docs.github.com/en/actions/how-tos/secure-your-work/use-artifact-attestations/use-artifact-attestations)
   should bind the final ZIP digest to its source and workflow. Scope
   `id-token: write` and `attestations: write` to that job. Attestations
   are optional. Recheck download hashes after publication and withdraw a
   bad release in favor of a separately versioned correction.
