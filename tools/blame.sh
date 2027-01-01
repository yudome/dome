#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

verb=${1:-mem}
[ $# -le 2 ] && [[ $verb = mem || $verb = cpu ]] || { echo 'usage: nix run .#blame -- [mem|cpu] [surface]' >&2; exit 1; }
[ "$verb" != mem ] || verb=blame
dome build --release //daemon:dome
cd "$ROOT"
exec "$BIN/daemon/dome" mem "$verb" --budget daemon/mem.json "${@:2}"
