#!/bin/sh
set -eu

areas() {
	all='daemon agent app desktop gate'
	picked=''
	while read -r file; do
		case $file in
			daemon/src/core/fixtures/*) picked="$picked daemon agent app" ;;
			daemon/src/c/*) picked="$picked daemon desktop gate app" ;;
			agent/*) picked="$picked agent app" ;;
			app/*) picked="$picked app desktop gate" ;;
			desktop/*) picked="$picked desktop gate app" ;;
			docs/*|.agents/*|AGENTS.md|README.md|LICENSE) ;;
			daemon/xmake.lua) picked=$all ;;
			daemon/*|plugins/*|hypr/*|settings/*|templates/*|tests/*|vm/*|systemd/*|lockscreen/*|config/*|bench/*) picked="$picked daemon" ;;
			*) picked=$all ;;
		esac
	done
	list=''
	for area in $all; do
		case " $picked " in *" $area "*) list="$list,\"$area\"" ;; esac
	done
	echo "[${list#,}]"
}

if [ "${1:-}" = test ]; then
	check() { got=$(printf '%s\n' $1 | areas); [ "$got" = "$2" ] || { echo "$1: $got, not $2"; exit 1; }; }
	check 'docs/perf.md README.md' '[]'
	check 'daemon/src/main.zig hypr/hyprland.lua' '["daemon"]'
	check 'daemon/src/c/video.c' '["daemon","app","desktop","gate"]'
	check 'daemon/src/core/fixtures/catalog.json' '["daemon","agent","app"]'
	check 'agent/Cargo.lock' '["agent","app"]'
	check 'desktop/README.md' '["app","desktop","gate"]'
	check 'docs/perf.md xmake.lua' '["daemon","agent","app","desktop","gate"]'
	check 'something/new' '["daemon","agent","app","desktop","gate"]'
	exit
fi

if git diff --name-only --no-renames "$1...HEAD" >"${TMPDIR:-/tmp}/changed"; then areas <"${TMPDIR:-/tmp}/changed"; else echo something/new | areas; fi
