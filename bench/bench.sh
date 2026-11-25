#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=$(mktemp -d)
zig build -Drelease=true -Dtarget=x86_64-linux-musl --prefix "$OUT"
DB=${MALTA_BENCH_DB:-bench/results/db}
[ -f "$DB/sync/extra.db" ] || python3 bench/gen_syncdb.py "$DB"
mkdir -p bench/results
docker run --rm -e N="${N:-15}" -v "$PWD/bench:/b:ro" -v "$(realpath "$DB"):/db:ro" -v "$OUT/bin:/out:ro" \
    archlinux:latest bash /b/run_in_container.sh | tee bench/results/latest.txt
