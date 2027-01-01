#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

dome build --release //daemon:dome
cd "$ROOT"
for manifest in plugins/*/plugin.toml; do
	name=$(basename "${manifest%/*}")
	DOTFILES_REPO=$ROOT "$BIN/daemon/dome" plugin build "$name"
	echo "built $name"
done
