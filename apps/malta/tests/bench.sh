#!/usr/bin/env bash
set -euo pipefail
mt=${1:-mt}
runs=${2:-20}
"$mt" search --plain ripgrep >/dev/null
for args in "search --plain ripgrep" "search --json python" "search --json image editor" "list"; do
    read -ra words <<<"$args"
    start=$(date +%s%N)
    for ((i = 0; i < runs; i++)); do "$mt" "${words[@]}" >/dev/null 2>&1; done
    printf '%-32s %6.1f ms\n' "$args" "$(awk "BEGIN { print ($(date +%s%N) - $start) / $runs / 1000000 }")"
done
