#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

seconds=5 flags=() rest=()
while [ $# != 0 ]; do
	case $1 in
		--seconds | -s)
			seconds=${2:?--seconds needs a value}
			shift
			;;
		--seconds=*) seconds=${1#*=} ;;
		--files)
			flags+=("--files=${2:?--files needs a value}")
			shift
			;;
		--cold | --real | --files=*) flags+=("$1") ;;
		*) rest+=("$1") ;;
	esac
	shift
done
case "${rest[*]}" in
	'' | mem | 'mem host' | disk* | files* | wallpaper*) ;;
	mem*) die 'usage: nix run .#bench -- mem [host]' ;;
	*) die "unknown benchmark: ${rest[0]}" ;;
esac

cd "$ROOT"
daemon=$BIN/daemon/yudaemond headless=$BIN/daemon/yudaemond-headless failed=0
dome build --release //daemon:yudaemond
if [ "${rest[0]:-}" = mem ]; then
	"$daemon" mem check --profile host || failed=1
	[ "${rest[1]:-}" = host ] || "$daemon" vm scenario mem-budget || failed=1
	[ $failed = 0 ] || die 'mem over budget'
	exit
fi
[ ${#rest[@]} = 0 ] || exec "$daemon" bench "${rest[@]}" "${flags[@]}"

idle=$("$daemon" bench --json --seconds "$seconds" | jq .idleRssKb)
started=${EPOCHREALTIME/[.,]/}
dome build --release //daemon:yudaemond-headless
cold=$(((${EPOCHREALTIME/[.,]/} - started) / 1000))
XDG_RUNTIME_DIR=$(mktemp -d /tmp/ydheadless-XXXXXX)
export XDG_RUNTIME_DIR
"$headless" run >/dev/null 2>&1 &
server=$!
stop() {
	kill $server 2>/dev/null || true
	timeout 2 tail --pid=$server -f /dev/null || kill -KILL $server 2>/dev/null || true
	rm -rf "${XDG_RUNTIME_DIR:?}"
}
trap stop EXIT

gate() {
	local state='ok  '
	if [ "$2" -gt "$3" ]; then state=FAIL failed=1; fi
	printf '%s %-20s %10s %s  budget %s\n' "$state" "$1" "$2" "$4" "$3"
}

for _ in {1..500}; do
	[ ! -S "$XDG_RUNTIME_DIR/yudaemond.sock" ] || break
	sleep 0.02
done
if [ -S "$XDG_RUNTIME_DIR/yudaemond.sock" ]; then
	probe=$("$daemon" bench --json --seconds "$seconds")
	gate 'cold build' $cold 20000 ms
	gate 'headless binary' "$(stat -Lc %s "$headless")" $((3 * 1024 * 1024)) B
	gate 'headless start' "$(jq '.listenMs // 0' <<<"$probe")" 10 ms
	gate 'headless idle rss' "$(jq '.idleRssKb // 0' <<<"$probe")" $((8 * 1024)) kB
	if spawns=$("$daemon" spawn-check --seconds "$seconds" 2>&1); then
		echo "ok   headless spawns    $spawns"
	else
		echo "FAIL headless spawns    $spawns"
		failed=1
	fi
	echo "info full daemon idle rss $idle kB (not a gate)"
else
	echo 'FAIL headless daemon did not open its socket'
	failed=1
fi
if [ $failed != 0 ]; then
	echo 'bench over budget'
	exit 1
fi
echo 'bench within budget'
