#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

[ "$(uname)" = Darwin ] || die 'install is macOS only. Use the NixOS modules in docs/nixos.md'

put() {
	mkdir -p "$(dirname "$2")"
	install -m 755 "$1" "$2.new"
	mv -f "$2.new" "$2"
}

install_lupa() {
	local file
	dome build --release lupa
	for file in agentd/agentd lupa/lupa voice/dome-speech remote/dome-remote; do
		put "$BIN/daemon/agent/crates/$file" "$PREFIX/bin/${file#*/}"
	done
}

install_dome_app() {
	local place=$HOME/Applications/Dome.app
	dome build --release //:dome-app
	mkdir -p "$HOME/Applications"
	rm -rf "${HOME:?}/Applications/Dome.app"
	cp -RL "$BIN/apps/dome/Dome.app" "$place"
	chmod -R u+w "$place"
	echo "installed $place"
}

install_oculus() {
	local assets=$ROOT/apps/oculus/assets app=$HOME/Applications/Oculus.app link=$HOME/.local/bin/oculus register
	dome build --release //apps/oculus:oculus
	rm -rf "${HOME:?}/Applications/Oculus.app"
	mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "${link%/*}"
	cp "$assets/Info.plist" "$app/Contents/"
	cp "$assets/OFL-GoogleSansCode.txt" "$assets/oculus.icns" "$app/Contents/Resources/"
	put "$BIN/apps/oculus/oculus" "$app/Contents/MacOS/oculus"
	/usr/bin/codesign --force --sign - "$app" || true
	ln -sfn "$app/Contents/MacOS/oculus" "$link"
	register=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
	if [ -f $register ]; then $register -f "$app" || true; fi
	echo "installed $app"
	echo "linked $link"
}

case ${1:-all} in
	all)
		install_lupa
		install_dome_app
		;;
	lupa | lupa-agent) install_lupa ;;
	dome-app) install_dome_app ;;
	oculus) install_oculus ;;
	*) die "unknown install piece $1" ;;
esac
