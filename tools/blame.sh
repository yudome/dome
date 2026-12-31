#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

case ${1:-mem} in
	mem) verb=blame ;;
	cpu) verb=cpu ;;
	*) verb= ;;
esac
if [ -z "$verb" ] || [ $# -gt 2 ]; then
	echo 'usage: nix run .#blame -- [mem|cpu] [surface]' >&2
	exit 1
fi
dome build --release //daemon:yudaemond
cd "$ROOT"
exec "$BIN/daemon/yudaemond" mem "$verb" --budget daemon/mem.json "${@:2}"
