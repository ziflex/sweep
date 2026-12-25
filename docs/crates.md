# Publishing Sweep on crates.io

The supported product is the `sweep` CLI. Its package is `sweep-disk` and
its Rust library `sweep` is internal. See [installation and migration](cli.md#installation).
The [native release](release-build.md#unsigned-github-release) for macOS and
Linux and the Homebrew formula have separate approvals and recovery. A GitHub
Release holds exactly the three native archives and SHA256SUMS. Keep the
source crate out of both.

## Qualify the source

Use a fresh checkout of the reviewed stable **release commit**, with Python
3.11.4+ (tar extraction filters), rustup and native build tools. Replace
COMMIT with the full reviewed SHA. Run in Bash and stop on any error.
Verify that the published stable GitHub Release and the peeled tag both
refer to this commit. The release notes record the original commit.

```sh
set -eu
git checkout --detach COMMIT
test -z "$(git status --porcelain)"
rustup toolchain install
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml","rb"))["package"]["version"])')
tag="v$version"
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]
gh release view "$tag" --repo ziflex/sweep --json tagName,isDraft,isPrerelease,publishedAt,body
test "$(gh api "repos/ziflex/sweep/commits/refs/tags/$tag" --jq .sha)" = "$(git rev-parse HEAD)"
cargo metadata --locked --no-deps --format-version 1
cargo package --locked --list
python3 -B scripts/crate_smoke.py --verify
```

Review the release status, normalized Cargo.toml, license, README and file
list. The script runs `cargo package --locked` and
`cargo publish --locked --dry-run --registry crates-io`, compares digests,
checks the packaged lock and installs from the extracted archive outside Git.
It checks conflict refusal, version, help, read-only JSON and uninstall.
Cargo stores the source SHA in .cargo_vcs_info.json. The installed CLI
reports version, compiler and platform without a checkout date or commit.
Native release exports supply both explicitly.

Require passing checks on Apple silicon macOS and glibc Linux x86-64 and
arm64 for the exact commit. Compare the reported SHA-256 and size on all
three. Pushes to `main`, nightly and manual **CI** runs rehearse all three and add
the publishing dry run on Linux x86-64. A PR rehearses only its head archive
on Linux x86-64, so requalify a different merge or release revision. If the
release commit has no such run, start one from its tag with
**Actions → CI → Run workflow**. These are local source installs.

## First publication by a maintainer

1. Leave the Actions repository variable `CRATES_ENABLED` unset. Complete
   the checks above and review the dry run before proceeding. Confirm a
   verified email on your crates.io account. Recheck both spellings just
   before upload. Require two explicit crate-does-not-exist 404 responses.
   A lookup error is inconclusive. If either exists, stop and check its
   published versions and its owners at
   `https://crates.io/api/v1/crates/NAME/owners` before any further action.
   Neither request needs a token. The registry name `sweep` is taken.

   ```sh
   for name in sweep-disk sweep_disk; do
     curl -sS -A 'Sweep release (https://github.com/ziflex/sweep)' -w '\nHTTP %{http_code}\n' \
       "https://crates.io/api/v1/crates/$name"
   done
   ```

2. Only after explicit publication approval, use a short-lived maintainer
   API token authorized to publish a new crate on the local machine.
   Use an unrecorded terminal. Never put the token in GitHub secrets, a
   project file, a command argument, history or logs. From the same clean
   checkout, run this once. Revoke the bootstrap token after use.

   ```sh
   (
     set +x
     test -z "$(git status --porcelain)"
     read -rs -p 'Local crates.io token: ' CARGO_REGISTRY_TOKEN
     echo
     export CARGO_REGISTRY_TOKEN
     cargo publish --locked --registry crates-io
     cargo owner --list --registry crates-io sweep-disk
   )
   ```

3. Verify ownership, the published digest and the exact registry version
   before advertising it. Wait for index propagation if necessary.

   ```sh
   curl -fsS -A 'Sweep release (https://github.com/ziflex/sweep)' \
     "https://crates.io/api/v1/crates/sweep-disk/$version" |
     jq -e '.version | select(.yanked == false) | {crate, num, checksum}'
   shasum -a 256 "target/package/sweep-disk-$version.crate"
   prefix=$(mktemp -d)
   cargo install sweep-disk --locked --registry crates-io --version "=$version" --root "$prefix"
   "$prefix/bin/sweep" version
   "$prefix/bin/sweep" --help
   cargo uninstall sweep-disk --root "$prefix"
   ```

   Then open a PR that replaces the "not on crates.io yet" notes in the
   [README](../README.md#install-from-source) and the
   [CLI guide](cli.md#installation) with `cargo install sweep-disk --locked`.
   Never advertise the command earlier. Until the first upload anyone can
   register the name.

4. Create the GitHub environment `crates-io` under the repository's
   **Settings → Environments** before the steps below. GitHub creates a
   missing environment without any protection when a job first names it.

   - Add yourself as a required reviewer. Leave **Prevent self-review** off
     while you are the only maintainer.
   - Do not allow administrators to bypass the rules.
   - Limit deployments to the branch `main` and tags matching `v*`.

5. As an owner, open **sweep-disk → Settings → Trusted Publishing** on
   crates.io. [Add a GitHub publisher](https://crates.io/docs/trusted-publishing)
   for owner `ziflex`, repository `sweep`, workflow filename `crates.yml`
   (the file is [.github/workflows/crates.yml](../.github/workflows/crates.yml))
   and environment `crates-io`. Never leave the environment blank. crates.io
   does not check the branch, so an edited workflow on any branch could
   otherwise request a token. Review who can change workflows, publish
   releases, dispatch workflows and move tags. Protect those operations.
   Only then create the repository **Actions variable** `CRATES_ENABLED`
   with value `true` under Settings → Secrets and variables → Actions →
   Variables. This enables subsequent releases. No registry secret is needed.

## Later releases and recovery

Publishing a stable GitHub Release starts validation. A read-only job
resolves the current release ID and peeled revision, checks the tagged
manifest and qualifies the archive with the tagged toolchain. The run then
waits for approval in the `crates-io` environment. Read the tag, revision and
digest in the validation log before you approve. A separate publisher uses
the same verifier revision, short-lived OIDC authentication and a fresh
checkout of the same source. It repackages without executing the tagged
build script, checks the digest, release and registry again, then lets Cargo
perform one upload. The authentication action revokes its token when the job
ends. Attempts serialize by tag.

For **any interrupted or failed upload**, first query the exact version
as above. Compare the checksum with the qualified digest in the log.
Matching, unyanked bytes are complete. Different bytes or a yanked record
are a conflict. Stop and investigate. For timeouts, malformed responses,
rate limits or other uncertain results wait for propagation and recheck.
A missing crate cannot bootstrap automation. Only after confirming that
the version is absent from the existing crate and the stable release is
unchanged, retry from main with the original full release SHA.

```sh
gh workflow run crates.yml --repo ziflex/sweep --ref main -f tag="$tag" -f revision=COMMIT
```

Never overwrite, yank or bump a version to recover. A moved tag or changed
release needs maintainer investigation. Unset the variable to pause the
workflow as committed. It is a switch, not a security control. To revoke
access, remove the publisher on crates.io.

Run `python3 -B scripts/test_release_crate.py` for offline event, registry
and recovery simulations.
