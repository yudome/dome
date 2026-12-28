#!/bin/sh
set -eu

areas() {
	all='daemon agent app desktop apps'
	picked=''
	while read -r file; do
		case $file in
			daemon/src/core/fixtures/*) picked="$picked daemon agent app" ;;
			daemon/src/c/*) picked="$picked daemon desktop app" ;;
			agent/*) picked="$picked agent app" ;;
			apps/*) picked="$picked apps" ;;
			app/*) picked="$picked app desktop" ;;
			desktop/*) picked="$picked desktop app" ;;
			docs/*|.agents/*|AGENTS.md|README.md|LICENSE) ;;
			MODULE.bazel|.bazelrc|.bazelversion|BUILD.bazel|platforms/*|tools/*) picked=$all ;;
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
	check 'daemon/src/c/video.c' '["daemon","app","desktop"]'
	check 'daemon/src/core/fixtures/catalog.json' '["daemon","agent","app"]'
	check 'agent/Cargo.lock' '["agent","app"]'
	check 'apps/malta/src/main.zig' '["apps"]'
	check 'desktop/README.md' '["app","desktop"]'
	check 'docs/perf.md MODULE.bazel' '["daemon","agent","app","desktop","apps"]'
	check 'something/new' '["daemon","agent","app","desktop","apps"]'
	exit
fi

if git diff --name-only --no-renames "$1...HEAD" >"${TMPDIR:-/tmp}/changed"; then areas <"${TMPDIR:-/tmp}/changed"; else echo something/new | areas; fi
