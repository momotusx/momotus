#!/usr/bin/env bash
# Measures each set of plugin repositories in defaults-sets.json (or the file
# given) on the 14 test titles of 2026-11-02, two release bridges at a time,
# each with a fresh data dir. Writes repos-<date>.jsonl next to this script
# (counts and timings only: no stream URL, no site name) and prints the table.
# The full rows, with the providers that played and the played names, stay in
# $WORK for diagnosis.
#
# Needs a release mq-bridge with plugins and the TMDB read token baked in:
#   set -a; source .env.tmdb.local; set +a
#   CARGO_TARGET_DIR=<own dir> cargo build --release -p mq-bridge -j 4
#   MQ_BRIDGE_BIN=<dir>/release/mq-bridge bench/plugins/defaults-bench.sh
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
sets="${1:-$here/defaults-sets.json}"
bin="${MQ_BRIDGE_BIN:?set MQ_BRIDGE_BIN to a release mq-bridge built with the TMDB token}"
work="${WORK:-$(mktemp -d -t mq-defaults-bench)}"
full="$work/full.jsonl"
out="$here/repos-$(date +%F).jsonl"
commit="$(git -C "$here" rev-parse --short HEAD)"
echo "work dir: $work"

run_set() {
  local label=$1 port=$2 repos=$3 data="$work/data-$1" pid
  mkdir -p "$data"
  MQ_BRIDGE_PORT=$port MQ_DATA=$data "$bin" >"$work/bridge-$label.log" 2>&1 &
  pid=$!
  for _ in $(seq 50); do
    curl -s -o /dev/null "http://127.0.0.1:$port/" && break
    sleep 0.2
  done
  bun "$here/defaults-bench.ts" "$port" "$pid" "$label" "$repos" "$full" >"$work/log-$label.txt" 2>&1 ||
    echo "set $label failed: see $work/log-$label.txt"
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
  rm -rf "${data:?}"
}

count=$(jq length "$sets")
for ((i = 0; i < count; i++)); do
  run_set "$(jq -r ".[$i].label" "$sets")" $((7900 + i)) "$(jq -c ".[$i].repos" "$sets")" &
  if ((i % 2 == 1)); then wait; fi
done
wait

notes="release mq-bridge at $commit, 2 bridges at once, Mac caps, language tr, playable = first of top 3 plugin rows read through the loopback server (200/206 and #EXTM3U or >= 16 KiB), playedMin = HLS playlist length of the played row, runtime from Cinemeta, net = nettop per process (floor)"
jq -c --arg n "$notes" '{date, repo, manifest, title, videoId, group, providers, rows, tried, playable,
  firstRowMs, passMs, cpuS, peakRssMb, netMb, playedMin, runtime, notes: $n}' "$full" >>"$out"
echo "rows: $out"
bun "$here/defaults-summary.ts" "$full"
