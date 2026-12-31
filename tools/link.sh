#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

failed=0

link() {
	local from=$ROOT/$1 to=$HOME/$2
	if [ -L "$to" ]; then
		[ "$(readlink "$to")" != "$from" ] || return 0
		rm "$to"
	elif [ -e "$to" ]; then
		echo "refused $to: a real file is there"
		failed=1
		return
	fi
	mkdir -p "${to%/*}"
	ln -s "$from" "$to"
	echo "linked $to -> $from"
}

old=$HOME/.config/hyprland-mimeapps.list
if [ "$(readlink "$old" || true)" = "$ROOT/config/hyprland-mimeapps.list" ]; then rm "$old"; fi
for path in "$ROOT"/config/* "$ROOT/config/.claude"; do
	name=${path##*/}
	[ "$name" != hyprland-mimeapps.list ] && [ -e "$path" ] || continue
	link "config/$name" ".config/$name"
done
[ ! -d "$ROOT/.git" ] || git -C "$ROOT" config core.hooksPath .githooks
for unit in yudaemond.service yudae-plugins.service yudae-plugins.path agentd.service agentd.socket; do
	link "system/systemd/user/$unit" ".config/systemd/user/$unit"
done
share=.local/share
link config/hyprland-mimeapps.list $share/applications/hyprland-mimeapps.list
link config/applications/dome.desktop $share/applications/dome.desktop
link apps/dome/icons/dome.png $share/icons/hicolor/512x512/apps/dome.png
link system/systemd/user/org.kde.kded6.service $share/dbus-1/services/org.kde.kded6.service
for name in opencode claude codex; do
	link desktop/shell/assets/providers/$name.svg $share/icons/hicolor/scalable/apps/$name.svg
done
link desktop/shell/assets/providers/opencode-logo.png $share/icons/hicolor/256x256/apps/opencode.png
[ $failed = 0 ] || {
	echo 'link incomplete' >&2
	exit 1
}
