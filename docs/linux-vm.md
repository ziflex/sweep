# Linux arm64 VM on Apple silicon

Run a Sweep revision natively on arm64 Linux in a disposable virtual
machine on an Apple silicon Mac. The guest is `aarch64-unknown-linux-gnu`
with glibc. Its own ext4 disk is the reference filesystem. No folder is
shared with macOS, because a host-shared folder is not ext4 and cannot show
Linux filesystem behavior. This is a source build for testing, not a package.

## Create the VM

You need an Apple silicon Mac with Homebrew, 8 GiB of memory and about
10 GiB of disk for the VM. Install [Lima](https://lima-vm.io/) (tested with
2.3.1), then create and enter the guest:

```sh
brew install lima
limactl start --name=sweep-arm64 --vm-type=vz --arch=aarch64 --plain \
  --cpus=4 --memory=8 --disk=30 --tty=false template:ubuntu-26.04
limactl shell sweep-arm64
```

`--vm-type=vz` uses Apple's virtualization, so the guest runs arm64 code
natively. `--plain` shares no host folder and forwards no ports. Ubuntu
26.04 matches the x86-64 CI runner. In the guest, `uname -m` prints
`aarch64` and `findmnt -no FSTYPE -T ~` prints `ext4`.

## Build

In the guest, install the build tools and rustup, check out the revision
you want to test and build it with the pinned toolchain:

```sh
sudo apt-get update && sudo apt-get install -y build-essential git curl
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain none --profile minimal
. "$HOME/.cargo/env"
git clone https://github.com/ziflex/sweep.git ~/sweep && cd ~/sweep
git checkout REV    # a commit, branch or tag
rustup toolchain install
cargo build --locked --release
target/release/sweep version
```

The binary is `~/sweep/target/release/sweep`. `sweep version` ends with
`rustc 1.100.1 linux/aarch64`.

## Try it

Create a disposable sample project in your home directory. Do not use
`/tmp`: Ubuntu 26.04 mounts it as tmpfs, and Sweep treats a Cargo build
directory below `/tmp` as part of a temporary location that it does not
review.

```sh
S=~/sweep-sample
mkdir -p $S/app/src $S/app/target/debug/deps $S/web/node_modules/pad $S/media
printf '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2024"\n' >$S/app/Cargo.toml
printf 'fn main() {}\n' >$S/app/src/main.rs
printf 'Signature: 8a477f597d28d172789f06886806bc55\n' >$S/app/target/CACHEDIR.TAG
head -c 6M /dev/zero >$S/app/target/debug/app
head -c 3M /dev/zero >$S/app/target/debug/deps/libapp.rlib
printf '{"name":"web","version":"1.0.0"}\n' >$S/web/package.json
head -c 1M /dev/zero >$S/web/node_modules/pad/index.js
head -c 8M /dev/zero >$S/media/disk.img
stty -g >~/stty.before
~/sweep/target/release/sweep explore $S
```

1. The explorer lists `app/` (`rust/project`), `media/` and `web/`
   (`node/project`).
2. Press `3` for Largest files. Press `t`, clear the field, type `1MB` and
   press Enter. It ranks `disk.img`, `app`, `libapp.rlib` and `index.js`.
3. Press `7` for Review. It shows one potential `cargo-build-output` unit,
   `~/sweep-sample/app/target`. Press Space to select it and `V` for the
   summary, which says no filesystem mutation occurred. Press `L` to
   inspect the selection live. The result is *Insufficient*: application
   stop and writer absence stay indeterminate, so nothing is established
   and nothing is authorized.
4. Press Esc twice, then `W`. The status line says
   `Sweep is not available on Linux · the explorer is read-only`.
5. Press `q`. Then `echo $?` prints `0`, and
   `stty -g | cmp - ~/stty.before` prints nothing, because the terminal was
   restored.

The reports work on the same sample. Each command reads metadata only.

```sh
cd ~/sweep
target/release/sweep files $S --min-size 1MB --top 4
target/release/sweep artifacts $S
target/release/sweep plan $S
target/release/sweep disk
```

## Native suites

The [Linux CI job](../.github/workflows/ci.yml) runs on x86-64 and arm64
and holds the exact selectors and skip checks. To repeat it in the guest,
run its `run:` steps in order as your ordinary user. Set `RUNNER_TEMP` to a
fresh directory. The suites need a few more tools:

```sh
sudo apt-get install -y jq python3 file
cd ~/sweep
mkdir -p ~/tmp && export TMPDIR=~/tmp    # fixtures on ext4, not tmpfs
SWEEP_LIVE_FIXTURES=required cargo test --locked --all-targets
cargo test --locked --test tui_pty -- --ignored --exact bare_sweep_on_a_terminal_opens_the_explorer
```

For mount fixtures, follow the [native verification procedure](architecture.md#native-verification),
which uses root only for setup and teardown. The restricted procfs cases are
the CI step of that name. The VM's systemd and kernel provide the automount
and case-folding fixtures.

## Stop or remove

```sh
exit                        # leave the guest
limactl stop sweep-arm64    # keep it for later: limactl start sweep-arm64
limactl delete sweep-arm64  # remove the VM and its disk
```
