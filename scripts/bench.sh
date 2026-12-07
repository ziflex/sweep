#!/bin/bash
# Comparative performance qualification: Rust sweep vs the Go prototype vs
# the Bash/du baseline. Everything is read-only with respect to the scanned
# locations; fixtures are generated in a work directory that is created here.
#
# Warm-cache numbers (purging the filesystem cache needs root). Each case is
# run RUNS times; scripts/stats.py reports median, min, max and the
# coefficient of variation. See docs/performance.md.
#
# usage: scripts/bench.sh [-n RUNS] [-g GO_BINARY | -r GO_REF] [-w WORKDIR] [extra-dir ...]
#   -g  an already built Go prototype binary
#   -r  build the Go prototype from this commit with `git archive` (default 2d31372)
set -u
cd "$(dirname "$0")/.."
RUNS=5
GO_BIN=""
GO_REF=2d31372acd32ad954ddc513fe46883fd55f4b2fb
WORK="${TMPDIR:-/tmp}/sweep-bench"
while getopts "n:g:r:w:" o; do
  case $o in
    n) RUNS=$OPTARG ;; g) GO_BIN=$OPTARG ;; r) GO_REF=$OPTARG ;; w) WORK=$OPTARG ;;
    *) echo "usage: $0 [-n RUNS] [-g GO_BINARY | -r GO_REF] [-w WORKDIR] [dir ...]" >&2; exit 2 ;;
  esac
done
shift $((OPTIND - 1))
mkdir -p "$WORK"
OUT="$WORK/results"
rm -rf "$OUT"; mkdir -p "$OUT"
CSV="$OUT/runs.csv"
echo "case,impl,run,real,user,sys,rss" > "$CSV"

cargo build --release --quiet --bin sweep --example mkfixture || exit 1
RS="$(pwd)/target/release/sweep"
MK="$(pwd)/target/release/examples/mkfixture"

if [ -z "$GO_BIN" ] && command -v go >/dev/null; then
  if [ ! -x "$WORK/sweep-go-$GO_REF" ]; then
    rm -rf "$WORK/go-src"; mkdir -p "$WORK/go-src"
    git archive "$GO_REF" | tar -x -C "$WORK/go-src" && \
      (cd "$WORK/go-src" && go build -trimpath -o "$WORK/sweep-go-$GO_REF" ./cmd/sweep) || echo "Go reference build failed; skipping Go" >&2
  fi
  [ -x "$WORK/sweep-go-$GO_REF" ] && GO_BIN="$WORK/sweep-go-$GO_REF"
fi

FX="$WORK/fixtures"
if [ ! -f "$FX/.complete" ]; then
  rm -rf "$FX"; mkdir -p "$FX"
  "$MK" tree "$FX/tree" 8 5 5 && "$MK" deep "$FX/deep" 400 && "$MK" wide "$FX/wide" 200000 && \
    "$MK" hardlink "$FX/hardlink" 2000 4 && "$MK" sparse "$FX/sparse" 200 64 && touch "$FX/.complete" || exit 1
fi

# run CASE IMPL CMD... : RUNS timed executions, one CSV line each
# (scripts/runone.py: wait4 rusage, millisecond wall clock, failures abort).
run() {
  local c="$1" impl="$2"; shift 2
  local i m
  "$@" >/dev/null 2>&1 # warm-up
  for i in $(seq 1 "$RUNS"); do
    m=$(python3 -I "$(pwd)/scripts/runone.py" "$@") || { echo "bench: $c / $impl failed" >&2; exit 1; }
    echo "$c,$impl,$i,$m" >> "$CSV"
  done
}

compare() { # CASE DIR...
  local c="$1"; shift
  run "$c" "du baseline" "$(pwd)/scripts/baseline.sh" "$@"
  [ -n "$GO_BIN" ] && run "$c" "go" "$GO_BIN" scan "$@" --depth 0 --no-progress --json
  run "$c" "rust fstatat" "$RS" scan "$@" --depth 0 --no-progress --json --metadata-backend fstatat
  run "$c" "rust bulk (default)" "$RS" scan "$@" --depth 0 --no-progress --json --metadata-backend bulk
}

for f in tree deep wide hardlink sparse; do compare "fixture:$f" "$FX/$f"; done
[ -d "$HOME/Library/Caches" ] && compare "real:Library/Caches" "$HOME/Library/Caches"
AI=(); for d in "$HOME/.claude" "$HOME/.codex"; do [ -d "$d" ] && AI+=("$d"); done
[ ${#AI[@]} -gt 0 ] && compare "real:AI dirs" "${AI[@]}"
for d in "$@"; do [ -d "$d" ] && compare "extra:$(basename "$d")" "$d"; done

for w in 1 2 4 8 12 16 32; do
  run "scaling:tree" "rust bulk w=$w" "$RS" scan "$FX/tree" --depth 0 --no-progress --json --workers $w --metadata-backend bulk
  run "scaling:tree" "rust fstatat w=$w" "$RS" scan "$FX/tree" --depth 0 --no-progress --json --workers $w --metadata-backend fstatat
  [ -n "$GO_BIN" ] && run "scaling:tree" "go w=$w" "$GO_BIN" scan "$FX/tree" --depth 0 --no-progress --json --workers $w
done

ROOTS=("$FX/tree" "$FX/tree/d0" "$FX/tree/d0/d1" "$FX/tree")
run "overlap:tree x4" "rust" "$RS" scan "${ROOTS[@]}" --depth 0 --no-progress --json
[ -n "$GO_BIN" ] && run "overlap:tree x4" "go" "$GO_BIN" scan "${ROOTS[@]}" --depth 0 --no-progress --json

python3 scripts/stats.py "$CSV" > "$OUT/summary.md"
cat "$OUT/summary.md"

echo
echo "## Accounting agreement (KiB)"
echo "| fixture | du -sk | rust unique | go unique |"
echo "|---|---|---|---|"
for f in tree deep wide hardlink sparse; do
  du_kb=$(du -sk "$FX/$f" | cut -f1)
  rs_kb=$("$RS" scan "$FX/$f" --depth 0 --no-progress --json | python3 -c 'import json,sys; print(json.load(sys.stdin)["totals"]["unique_bytes"]//1024)')
  go_kb="-"
  [ -n "$GO_BIN" ] && go_kb=$("$GO_BIN" scan "$FX/$f" --depth 0 --no-progress --json | python3 -c 'import json,sys; print(json.load(sys.stdin)["totals"]["unique_bytes"]//1024)')
  echo "| $f | $du_kb | $rs_kb | $go_kb |"
done

echo
echo "## Memory per entry (rust --timings, tree fixture)"
"$RS" scan "$FX/tree" --depth 0 --no-progress --json --timings 2>&1 >/dev/null | sed 's/^/    /'

echo
echo "## Peak open descriptors (lsof sampled every 10 ms; includes ~10 baseline lines for libraries, cwd, std streams)"
for impl in rust go; do
  bin="$RS"; [ $impl = go ] && bin="$GO_BIN"
  [ -z "$bin" ] && continue
  for w in 1 8 16; do
    "$bin" scan "$FX/tree" --depth 0 --workers $w --no-progress --json >/dev/null 2>&1 &
    pid=$!; peak=0
    while kill -0 $pid 2>/dev/null; do
      n=$(lsof -p $pid 2>/dev/null | grep -c DIR); [ "$n" -gt "$peak" ] && peak=$n
      sleep 0.01
    done
    wait $pid
    echo "$impl workers=$w peak DIR descriptors: $peak"
  done
done

echo
echo "## Cancellation latency (SIGINT after 300 ms -> process exit), $RUNS runs, ms"
CANCEL_TARGET="$HOME/Library/Caches"; [ -d "$CANCEL_TARGET" ] || CANCEL_TARGET="$FX/tree"
for impl in rust go; do
  bin="$RS"; [ $impl = go ] && bin="$GO_BIN"
  [ -z "$bin" ] && continue
  lat=()
  for i in $(seq 1 "$RUNS"); do
    lat+=("$(python3 - "$bin" "$CANCEL_TARGET" <<'PY'
import signal, subprocess, sys, time
p = subprocess.Popen([sys.argv[1], "scan", sys.argv[2], "--depth", "0", "--no-progress", "--json", "--workers", "2"],
                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
time.sleep(0.3)
if p.poll() is not None:
    print("finished-early"); sys.exit()
t = time.monotonic(); p.send_signal(signal.SIGINT); code = p.wait()
print("%.1f(exit %d)" % ((time.monotonic() - t) * 1000, code))
PY
)")
  done
  echo "$impl: ${lat[*]}"
done
echo
echo "raw runs: $CSV"
