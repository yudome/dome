#!/usr/bin/env bash
set -euo pipefail
MT=${MT:-mt}
NAME=${1:-smoke}
$MT -y temp install "$NAME" cowsay
$MT temp run "$NAME" cowsay hello >/dev/null
$MT temp run "$NAME" -- mt list | grep -q cowsay
$MT temp run "$NAME" fusermount -V >/dev/null
$MT temp env "$NAME" 2>&1 | grep -q 'localhost/malta-temp-base:'
$MT temp base 2>&1 | grep -q 'localhost/malta-temp-base:'
set +e
$MT temp run "$NAME" sh -c 'exit 7'
code=$?
set -e
[ "$code" -eq 7 ]
if pacman -Q cowsay >/dev/null 2>&1; then
	echo "cowsay leaked into the guest package database" >&2
	exit 1
fi
$MT temp rm "$NAME"
if $MT temp list | grep -q "$NAME"; then
	echo "temp environment still listed after rm" >&2
	exit 1
fi
