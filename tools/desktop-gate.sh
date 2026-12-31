#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

gate=$BIN/desktop/check/gate
if [ "${DESKTOP_DRAWN:-1}" = 0 ]; then
	dome build --release //desktop/check:gate
	"$gate" --root "$ROOT/desktop"
	"$gate" --root "$ROOT/desktop/starter"
else
	examples=(surfaces live edges gallery panel dock night)
	dome build --release //desktop/check:gate "${examples[@]/#///desktop/examples:}" //desktop/shell:shell //desktop/starter:my-shell
	DOME_GATE_BIN_DIR=$(mktemp -d)
	export DOME_GATE_BIN_DIR
	trap 'rm -rf "${DOME_GATE_BIN_DIR:?}"' EXIT
	for path in "${examples[@]/#/examples/}" shell/dome-shell starter/my-shell; do
		[ -f "$BIN/desktop/$path" ] || die "missing $BIN/desktop/$path"
		ln -s "$BIN/desktop/$path" "$DOME_GATE_BIN_DIR/"
	done
	"$gate" --root "$ROOT/desktop" "${examples[@]}" dome-shell
	"$gate" --root "$ROOT/desktop/starter" my-shell
fi
echo 'desktop gate clean'
