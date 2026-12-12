#!/usr/bin/env bash
# Opt-in Task 7a.D.1 layouts. No project, target, image or fixture arguments.
set -euo pipefail
[[ $# == 0 && $(uname -sm) == "Linux x86_64" && -f tests/cargo_layouts.rs ]]
image=rust:1.100.1-slim-trixie@sha256:391b75c3f92c9be38199a8c5b93a4e05394f1b33e288aac99f327706f918a578
reader=$(cargo test --locked --test cargo_layouts --no-run --message-format=json-render-diagnostics |
    python3 -c 'import json, sys
paths = [m["executable"] for m in map(json.loads, sys.stdin)
         if m.get("target", {}).get("name") == "cargo_layouts" and m.get("executable")]
[exe] = paths
print(exe)')
[[ -x $reader && -f $reader && ! -L $reader ]]
# The only input is the test executable. No host mounts, project data or
# downloads during the experiment. tar preserves the owner's execute bit.
tar -C "$(dirname "$reader")" --transform='s/^cargo_layouts-[[:xdigit:]]*$/reader/' \
    -cf - "$(basename "$reader")" |
docker run --rm -i --init --network none --read-only --ipc none --user 65534:65534 \
    --cap-drop ALL --security-opt no-new-privileges --pids-limit 96 \
    --tmpfs /lab:rw,exec,nosuid,nodev,size=384m,mode=1777 --workdir /lab \
    "$image" /usr/bin/env -i HOME=/lab/home TMPDIR=/lab/tmp CARGO_HOME=/lab/cargo \
    PATH=/usr/local/rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin:/usr/bin:/bin \
    CARGO_NET_OFFLINE=true /bin/bash -euc '
[[ $(id -u) == 65534 && $(stat -f -c %T .) == tmpfs && ! -w / && ! -w /tmp ]]
[[ $(ls /sys/class/net) == lo && -z $(ls -A) ]]
tar -xf - --no-same-owner
mkdir home tmp cargo cases
cargo -V
rustc -V
package() {
    mkdir -p "$1/src"
    printf "[package]\nname=\"%s\"\nversion=\"0.1.0\"\nedition=\"2024\"\n" "$2" > "$1/Cargo.toml"
    printf "pub fn example() {}\n" > "$1/src/lib.rs"
}
for case in debug release both workspace alternate split notes modified external nested; do
    (
        cd cases
        if [[ $case == workspace ]]; then
            package workspace/one one
            package workspace/two two
            printf "[workspace]\nmembers=[\"one\",\"two\"]\nresolver=\"3\"\n" > workspace/Cargo.toml
        else
            package "$case" lab
        fi
        cd "$case"
        case $case in
            alternate|split)
                mkdir .cargo
                if [[ $case == alternate ]]; then
                    printf "[build]\ntarget-dir=\"other\"\n" > .cargo/config.toml
                else
                    printf "[build]\nbuild-dir=\"intermediate\"\n" > .cargo/config.toml
                fi ;;
            notes) mkdir target; printf x > target/personal-notes ;;
            nested) package target/independent independent ;;
        esac
        if [[ $case != release ]]; then
            setsid --wait cargo build --offline --quiet -j 1
        fi
        if [[ $case == release || $case == both ]]; then
            setsid --wait cargo build --offline --quiet -j 1 --release
        fi
        file=target/debug/liblab.d
        case $case in
            modified)
                [[ -f $file && ! -L $file && $(stat -c %h "$file") == 1 ]]
                size=$(stat -c %s "$file")
                [[ $size -gt 0 ]]
                head -c "$size" /dev/zero > "$file"
                [[ $(stat -c %s "$file") == "$size" ]] ;;
            external) ln "$file" surviving-name ;;
        esac
    )
    (( SECONDS < 120 ))
done
SWEEP_LAYOUT_LAB=1 ./reader --ignored --exact cargo_layouts --nocapture --test-threads=1
'
