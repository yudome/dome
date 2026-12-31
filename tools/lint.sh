#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

dome build //desktop/check:gate
"$BIN/desktop/check/gate" --root "$ROOT/desktop"
echo 'lint clean'
