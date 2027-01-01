#!/bin/sh
set -eu

areas() {
	all='daemon agent app desktop'
	picked=''
	while read -r file; do
		case $file in
			Cargo.toml|Cargo.lock) picked="$picked daemon agent app desktop" ;;
			daemon/src/core/fixtures/*) picked="$picked daemon agent app" ;;
			daemon/src/c/*) picked="$picked daemon desktop app" ;;
			daemon/agent/*) picked="$picked agent app" ;;
			apps/dome/*) picked="$picked app desktop" ;;
			desktop/*) picked="$picked desktop app" ;;
			docs/*|.agents/*|AGENTS.md|README.md|LICENSE) ;;
			flake.nix|flake.lock|nix/*) picked=$all ;;
			tools/*) picked=$all ;;
			daemon/*|plugins/*|settings/*|templates/*|tests/*|vm/*|system/*|config/*) picked="$picked daemon" ;;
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
	check 'daemon/src/main.zig config/hypr/hyprland.lua' '["daemon"]'
	check 'daemon/src/c/video.c' '["daemon","app","desktop"]'
	check 'daemon/src/core/fixtures/catalog.json' '["daemon","agent","app"]'
	check 'Cargo.lock' '["daemon","agent","app","desktop"]'
	check 'desktop/README.md' '["app","desktop"]'
	check 'apps/dome/src/main.rs' '["app","desktop"]'
	check 'docs/perf.md build/rust.bzl' '["daemon","agent","app","desktop"]'
	check 'something/new' '["daemon","agent","app","desktop"]'
	exit
fi

if git diff --name-only --no-renames "$1...HEAD" >"${TMPDIR:-/tmp}/changed"; then areas <"${TMPDIR:-/tmp}/changed"; else echo something/new | areas; fi
