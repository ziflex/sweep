#!/bin/bash
# Performance qualification: compares the Bash/du baseline with sweep.
#
# Everything is read-only. Numbers are warm-cache (the filesystem cache is not
# purged, because that needs root). Prints a table; see docs/performance.md.
#
# usage: scripts/bench.sh [extra-dir ...]
set -u
cd "$(dirname "$0")/.."
WORK="${TMPDIR:-/tmp}/sweep-bench.$$"
mkdir -p "$WORK"
trap 'rm -rf "$WORK"' EXIT

go build -o "$WORK/sweep" ./cmd/sweep || exit 1
go run ./scripts/mkfixture -dir "$WORK/fixture" -fanout 8 -depth 5 -files 5 || exit 1

# measure LABEL CMD... : best-of-3 wall seconds and peak RSS (MB) via
# /usr/bin/time -l. Best-of-N reduces noise from other processes.
measure() {
  local label="$1"; shift
  local best="" rss="" i real r
  for i in 1 2 3; do
    /usr/bin/time -l "$@" >/dev/null 2>"$WORK/time.txt"
    real=$(awk '/ real /{print $1}' "$WORK/time.txt")
    r=$(awk '/maximum resident set size/{printf "%.0f", $1/1048576}' "$WORK/time.txt")
    if [ -z "$best" ] || [ "$(echo "$real < $best" | bc)" = 1 ]; then best=$real; rss=$r; fi
  done
  printf '%-44s %8ss %8s MB\n' "$label" "$best" "$rss"
}

entries() { find "$1" 2>/dev/null | wc -l | tr -d ' '; }

echo "| case | wall | peak RSS |"
for target in "$WORK/fixture" "$HOME/Library/Caches" "$@"; do
  [ -d "$target" ] || continue
  name=$(basename "$target")
  echo "# $name: $(entries "$target") entries"
  measure "bash+du baseline"          "$(pwd)/scripts/baseline.sh" "$target"
  measure "sweep workers=1"           "$WORK/sweep" scan "$target" --depth 0 --workers 1 --no-progress --json
  measure "sweep workers=4"           "$WORK/sweep" scan "$target" --depth 0 --workers 4 --no-progress --json
  measure "sweep workers=default"     "$WORK/sweep" scan "$target" --depth 0 --no-progress --json
done

echo "# overlapping roots on fixture"
measure "sweep single root"           "$WORK/sweep" scan "$WORK/fixture" --depth 0 --no-progress --json
measure "sweep 4 nested/duplicate roots" "$WORK/sweep" scan "$WORK/fixture" "$WORK/fixture/d0" "$WORK/fixture/d0/d1" "$WORK/fixture" --depth 0 --no-progress --json

echo "# accounting agreement with du -sk (fixture)"
du_kb=$(du -sk "$WORK/fixture" | cut -f1)
sw_kb=$("$WORK/sweep" scan "$WORK/fixture" --depth 0 --no-progress --json | python3 -c 'import json,sys; print(json.load(sys.stdin)["totals"]["unique_bytes"]//1024)')
echo "du -sk: $du_kb KiB   sweep unique_bytes: $sw_kb KiB"

echo "# cancellation latency (SIGINT -> exit)"
"$WORK/sweep" scan "$HOME/Library/Caches" --depth 0 --no-progress >/dev/null 2>&1 &
pid=$!
sleep 0.5
t0=$(python3 -c 'import time; print(time.time())')
kill -INT $pid; wait $pid
t1=$(python3 -c 'import time; print(time.time())')
python3 -c "print('cancel latency: %.0f ms' % (($t1-$t0)*1000))"

echo "# peak open file descriptors (sampled with lsof every 20ms; lines include libraries, cwd, std streams)"
for w in 1 8; do
  "$WORK/sweep" scan "$WORK/fixture" --depth 0 --workers $w --no-progress >/dev/null 2>&1 &
  pid=$!
  peak=0
  while kill -0 $pid 2>/dev/null; do
    n=$(lsof -p $pid 2>/dev/null | wc -l | tr -d ' ')
    [ "$n" -gt "$peak" ] && peak=$n
    sleep 0.02
  done
  echo "workers=$w peak lsof lines: $peak"
done
