#!/bin/sh
home=$1 minutes=$2 python=$3 entry=$4
shift 4
"$@" &
child=$!
finish() {
	kill -TERM "$child" 2>/dev/null
	for _ in 1 2 3 4 5 6 7 8 9 10; do
		kill -0 "$child" 2>/dev/null || return
		sleep 1
	done
	kill -KILL "$child" 2>/dev/null
}
trap 'finish; exit 0' TERM INT HUP
rm -rf "$home/closing"
while kill -0 "$child" 2>/dev/null; do
	sleep 20 &
	wait $!
	[ -n "$(ls -A "$home/work" 2>/dev/null)" ] && touch "$home/used"
	[ -n "$(find "$home/used" -mmin "-$minutes" 2>/dev/null)" ] && continue
	mkdir "$home/closing"
	sleep 1
	if [ -z "$(find "$home/used" -mmin "-$minutes" 2>/dev/null)" ]; then
		finish
		"$python" "$entry" cache gc --quiet
		rm -rf "$home/closing"
		exit 0
	fi
	rmdir "$home/closing"
done
wait "$child"
