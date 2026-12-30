#!/bin/sh
rustc=$1 state=$2 tool=$3
shift 3
[ -n "$DOME_DIR" ] && [ -n "$state" ] || exec "$rustc" "$@"
exec python3 "$tool" "$rustc" "$state" "$@"
