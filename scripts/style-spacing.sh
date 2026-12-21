#!/usr/bin/env bash
# Keep local checks and CI on the same release without replacing a user's CLI.
set -euo pipefail
cd "$(dirname "$0")/.."

version=0.1.0
root="target/rust-spacing/$version"
checker="$root/bin/rust-spacing"

# Only the checker may write to stdout: fix produces a patch there.
if [[ ! -x "$checker" ]]; then
    cargo install --locked --registry crates-io --version "=$version" \
        --root "$root" rust-spacing >&2 || exit 2
fi

if [[ $("$checker" --version) != "rust-spacing $version" ]]; then
    echo "Expected rust-spacing $version in $root. Remove that directory and try again." >&2
    exit 2
fi

exec "$checker" "$@"
