#!/bin/bash
# Privileged fixtures for the ignored mount suite in tests/linux.rs
# (LINUX.0a finding L3) and the confined removal case
# execute::linux_fixtures::mounts_removal_boundaries (LINUX.4). Needs root;
# the tests themselves do not.
#
# usage: sudo scripts/linux_mounts.sh setup DIR OWNER   (OWNER is uid:gid)
#        sudo scripts/linux_mounts.sh teardown DIR
#
# setup mounts a fresh 64 MiB ext4 image (DIR.ext4) at DIR and builds:
#
#   DIR/tree/plain/f   an ordinary file
#   DIR/tree/tmp/      a tmpfs (another device) holding the file t
#   DIR/src/g          an ordinary file
#   DIR/tree/bind/     DIR/src bind-mounted (same device, another mount)
#   DIR/tree/leaf      DIR/src/g bind-mounted over a file
#   DIR/stack/         DIR/src bind-mounted, then hidden by a 2 MiB tmpfs
#                      (source sweep-upper) stacked on the same path
#   DIR/anon/          a 1 MiB tmpfs mounted with an empty source, which the
#                      mount table prints as an empty field
#   DIR/ro/            DIR/src bind-mounted read-only (per-mount option ro)
#   DIR/small/         a 16 MiB ext4 image (DIR.small.ext4) formatted with
#                      128-byte inodes, which record no creation time
#   DIR/epoch/         a 16 MiB ext4 image (DIR.epoch.ext4) on which every
#                      inode, the mount root included, reports a creation
#                      time of exactly the epoch: debugfs zeroes the stored
#                      time while the image is unmounted, as image builders
#                      do. kits/0 to kits/7 each hold one identical tree
#                      (see epoch_kit below). A removal case claims one kit
#                      by renaming it into its lab, so eight runs fit
#                      between a setup and a teardown
#   DIR/auto/point     only when systemd is running: an untriggered systemd
#                      automount (autofs) of a tmpfs, which no test may mount
#   DIR/fold/          only when the kernel supports ext4 case-folding: a
#                      second 16 MiB ext4 image (DIR.fold.ext4) formatted
#                      with casefold, holding ci/ (FS_CASEFOLD_FL set) with
#                      ci/sub/, and plain/ (case-sensitive)
#
# and beside DIR, only when systemd is running:
#
#   DIR.auto/home      a second untriggered automount, for the full scan
#                      study's previews in tests/full_scope.rs. The study
#                      looks nothing up on a disk image, so a point below DIR
#                      would be out of its reach. That case ends by mounting
#                      it, to show that the point was live, so it runs last
#
# DIR's mount is made private first, so none of these mounts propagates to
# another path (on systemd hosts and CI runners `/` is a shared mount).
#
# Then: SWEEP_LINUX_MOUNTS=DIR cargo test --locked --test linux -- --ignored
# and:  SWEEP_LINUX_MOUNTS=DIR cargo test --locked --lib \
#         execute::linux_fixtures::mounts -- --nocapture
# and last, with the built example:
#       SWEEP_LINUX_MOUNTS=DIR SWEEP_FULL_SCAN=PROGRAM cargo test --locked \
#         --test full_scope -- --ignored --test-threads=1
#
# Nothing outside DIR, DIR.auto, DIR.ext4, DIR.fold.ext4, DIR.small.ext4 and
# DIR.epoch.ext4 is created, mounted or removed, apart from the transient
# systemd units of the automounts. teardown stops those units, unmounts in
# reverse order, detaches the loop devices and removes the images; it
# succeeds on a partial setup and can be repeated.
set -euo pipefail

usage() {
  echo "usage: $0 setup DIR OWNER | teardown DIR" >&2
  exit 2
}

[ "$(id -u)" -eq 0 ] || { echo "$0: needs root (mount, losetup)" >&2; exit 1; }
[ $# -ge 2 ] || usage
cmd=$1
dir=$(realpath -m -- "$2")
img="$dir.ext4"
fold="$dir.fold.ext4"
small="$dir.small.ext4"
epoch="$dir.epoch.ext4"
auto="$dir.auto"
kits=8

mounted() { findmnt -rn --mountpoint "$1" >/dev/null 2>&1; }
systemd_running() { [ -d /run/systemd/system ] && command -v systemd-mount >/dev/null; }

teardown() {
  local m
  # Stops the automount and mount units; the loop below catches the rest.
  for m in "$dir/auto/point" "$auto/home"; do
    if systemd_running && mounted "$m"; then
      systemd-mount --umount -- "$m" || true
    fi
  done
  for m in "$dir/epoch" "$dir/small" "$dir/ro" "$dir/fold" "$dir/auto/point" "$auto/home" \
    "$dir/anon" "$dir/stack" "$dir/tree/leaf" "$dir/tree/bind" "$dir/tree/tmp" "$dir"; do
    while mounted "$m"; do umount -- "$m"; done
  done
  # `mount -o loop` sets autoclear; detach explicitly in case it did not.
  for i in "$epoch" "$small" "$fold" "$img"; do
    if [ -e "$i" ]; then
      losetup -j "$i" -O NAME -n | while read -r loop; do
        losetup -d "$loop"
      done
      rm -f -- "$i"
    fi
  done
  for m in "$auto/home" "$auto" "$dir"; do
    if [ -d "$m" ]; then rmdir -- "$m"; fi
  done
}

# One tree for the epoch removal case. Every name is one that case uses.
epoch_kit() {
  local k=$1
  mkdir -p -- "$k/tree/inner" "$k/keep" "$k/deep/root" "$k/home" "$k/swap/under" "$k/spare"
  printf 'file\n' >"$k/file"
  printf 'pair\n' >"$k/pair-a"
  ln -- "$k/pair-a" "$k/pair-b"
  ln -s -- file "$k/link"
  printf 'a\n' >"$k/tree/a"
  printf 'leaf\n' >"$k/tree/inner/leaf"
  printf 'child\n' >"$k/keep/child"
  printf 'stay\n' >"$k/keep/stay"
  printf 'x\n' >"$k/deep/root/x"
  printf 'data\n' >"$k/home/data"
  printf 'victim\n' >"$k/swap/under/victim"
  printf 'replaced\n' >"$k/replaced"
}

# The creation time of `path` as the kernel reports it, in UTC; `-` when
# the filesystem reports none.
birth() { TZ=UTC stat -c %w -- "$1"; }

setup() {
  local owner=$1
  case $owner in *:*) ;; *) echo "$0: OWNER must be uid:gid" >&2; exit 2 ;; esac
  if [ -e "$img" ] || [ -e "$fold" ] || [ -e "$small" ] || [ -e "$epoch" ] || [ -e "$auto" ] \
    || { [ -e "$dir" ] && [ -n "$(ls -A -- "$dir")" ]; }; then
    echo "$0: $dir or $img already exists; run teardown first" >&2
    exit 1
  fi
  trap 'teardown' ERR
  mkdir -p -- "$dir"
  truncate -s 64M -- "$img"
  mkfs.ext4 -q -F -- "$img"
  mount -o loop,nosuid,nodev -- "$img" "$dir"
  # A mount under a shared parent is shared too, and a bind mount joins its
  # source's peer group: the tmpfs stacked on DIR/stack would then also
  # appear over DIR/src and DIR/tree/bind and hide their files.
  mount --make-private -- "$dir"

  mkdir -p -- "$dir/tree/plain" "$dir/tree/tmp" "$dir/tree/bind" "$dir/src" "$dir/stack" \
    "$dir/anon" "$dir/auto" "$dir/ro" "$dir/small" "$dir/epoch"
  printf 'plain\n' >"$dir/tree/plain/f"
  printf 'source\n' >"$dir/src/g"
  : >"$dir/tree/leaf"
  chown -R -- "$owner" "$dir"

  mount -t tmpfs -o size=1m,mode=0755,nosuid,nodev -- sweep-fixture "$dir/tree/tmp"
  printf 'tmpfs\n' >"$dir/tree/tmp/t"
  chown -R -- "$owner" "$dir/tree/tmp"

  mount --bind -- "$dir/src" "$dir/tree/bind"
  mount --bind -- "$dir/src/g" "$dir/tree/leaf"
  mount --bind -- "$dir/src" "$dir/stack"
  mount -t tmpfs -o size=2m,mode=0755,nosuid,nodev -- sweep-upper "$dir/stack"
  mount -t tmpfs -o size=1m,mode=0755,nosuid,nodev -- '' "$dir/anon"
  # Read-only only for this mount: DIR/src itself stays writable.
  mount --bind -- "$dir/src" "$dir/ro"
  mount -o remount,bind,ro -- "$dir/ro"

  # ext4 without creation times (an explicit inode size: mke2fs defaults to
  # 256 bytes, which record them).
  truncate -s 16M -- "$small"
  mkfs.ext4 -q -F -I 128 -- "$small" 2>/dev/null
  mount -o loop,nosuid,nodev -- "$small" "$dir/small"
  chown -- "$owner" "$dir/small"

  # ext4 whose inodes all report an epoch creation time. The kernel stamps
  # every inode it allocates with the current time and offers no call to
  # change it, so the stored time is zeroed on the unmounted image.
  truncate -s 16M -- "$epoch"
  mkfs.ext4 -q -F -- "$epoch"
  mount -o loop,nosuid,nodev -- "$epoch" "$dir/epoch"
  mkdir -- "$dir/epoch/kits"
  for ((k = 0; k < kits; k++)); do epoch_kit "$dir/epoch/kits/$k"; done
  chown -- "$owner" "$dir/epoch"
  chown -hR -- "$owner" "$dir/epoch/kits"
  # The fixed kits fit in memory. Keep their inode list across unmount
  # and stream the commands without touching any sibling of the image.
  local inodes ino
  inodes=$(find "$dir/epoch" -xdev -printf '%i\n' | sort -un)
  umount -- "$dir/epoch"
  while read -r ino; do
    printf 'set_inode_field <%s> crtime 0\nset_inode_field <%s> crtime_extra 0\n' "$ino" "$ino"
  done <<<"$inodes" | debugfs -w -f /dev/stdin -- "$epoch" >/dev/null 2>&1
  mount -o loop,nosuid,nodev -- "$epoch" "$dir/epoch"
  for p in "$dir/epoch" "$dir/epoch/kits/0" "$dir/epoch/kits/0/file" "$dir/epoch/kits/0/link"; do
    if [ "$(birth "$p")" != '1970-01-01 00:00:00.000000000 +0000' ]; then
      echo "$0: $p reports the creation time '$(birth "$p")', not the epoch" >&2
      false
    fi
  done

  # Automount points nothing has accessed: autofs is mounted at the point,
  # the tmpfs only when something opens it.
  if systemd_running; then
    local point
    for point in "$dir/auto/point" "$auto/home"; do
      mkdir -p -- "$point"
      systemd-mount --automount=yes --type=tmpfs --options=size=1m,mode=0755 \
        -- tmpfs "$point"
    done
  else
    echo "$0: systemd is not running; no automount fixture" >&2
  fi

  # A case-folded directory for the live observer's name confirmation.
  if [ -e /sys/fs/ext4/features/casefold ]; then
    truncate -s 16M -- "$fold"
    mkfs.ext4 -q -F -O casefold -- "$fold"
    mkdir -- "$dir/fold"
    mount -o loop,nosuid,nodev -- "$fold" "$dir/fold"
    mkdir -- "$dir/fold/ci" "$dir/fold/plain"
    chattr +F -- "$dir/fold/ci"
    mkdir -- "$dir/fold/ci/sub" "$dir/fold/plain/sub"
    chown -R -- "$owner" "$dir/fold"
  else
    echo "$0: the kernel has no ext4 case-folding; no casefold fixture" >&2
  fi

  # The fixtures the suite expects, and nothing hidden by propagation. Never
  # look inside DIR/auto/point or DIR.auto/home: that would mount them.
  if [ ! -f "$dir/src/g" ] || [ ! -f "$dir/tree/bind/g" ] || [ -e "$dir/stack/g" ] \
    || [ ! -f "$dir/ro/g" ]; then
    echo "$0: unexpected mount topology under $dir (mount propagation?)" >&2
    false
  fi
  trap - ERR
  findmnt -R -o TARGET,FSTYPE,SOURCE -- "$dir"
}

case $cmd in
  setup) [ $# -eq 3 ] || usage; setup "$3" ;;
  teardown) [ $# -eq 2 ] || usage; teardown ;;
  *) usage ;;
esac
