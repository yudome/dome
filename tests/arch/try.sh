#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
PORT=${MALTA_TEST_PORT:-8099}
OUT=$(mktemp -d)
zig build -Drelease=true -Dtarget=x86_64-linux-musl --prefix "$OUT" >&2
zig cc -target x86_64-linux-musl -static -O2 -o "$OUT/bin/rootrun" tests/arch/bin/rootrun.c
AUR_TMP=$(mktemp -d)
cp -r tests/arch/aur/. "$AUR_TMP/"
python3 tests/arch/mock_aur.py "$AUR_TMP" "$PORT" 2>/dev/null & MOCK=$!
trap 'kill $MOCK 2>/dev/null || true' EXIT
HOST_IP=$(docker network inspect bridge -f '{{(index .IPAM.Config 0).Gateway}}')
docker run --rm -it -e TERM="${TERM:-xterm-256color}" -v "$PWD:/src:ro" -v "$OUT/bin:/out:ro" \
    -e MALTA_AUR_URL="http://$HOST_IP:$PORT" archlinux:latest bash /src/tests/arch/tui.sh "$@"
