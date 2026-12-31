#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

gate=$BIN/desktop/check/gate base=$ROOT
if [ "${TEST_SRCDIR:-}" ]; then
	gate=$TEST_SRCDIR/desktop/check/gate base=$(mktemp -d)
	trap 'rm -rf "${base:?}"' EXIT
	for path in check examples kit kit/macro kit/theme run shell source starter; do
		mkdir -p "$base/desktop/$path"
		cp -RL "$TEST_SRCDIR/pkg/${path/\//-}/." "$base/desktop/$path/"
		chmod -R u+w "$base/desktop"
	done
	cp -L "$TEST_SRCDIR/pkg-allowed.toml" "$base/desktop/allowed.toml"
fi
"$gate" --root "$base/desktop"
"$gate" --root "$base/desktop/starter"
echo 'desktop code gate clean'
