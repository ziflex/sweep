#!/bin/bash
# Reconstruction of the original Bash approach, used as the performance
# baseline: one serial `du -sk` per location, sorted by size.
#
# Ported unchanged from the Go prototype (ziflex/sweep#1, scripts/baseline.sh
# at 2d31372). The original script is not part of this repository; this file
# reproduces its method (a loop over a fixed list of directories calling du) so
# that `scripts/bench.sh` has something to compare against.
#
# usage: baseline.sh PATH...
set -u
for p in "$@"; do
  [ -e "$p" ] || continue
  du -sk "$p" 2>/dev/null | tail -1
done | sort -rn
