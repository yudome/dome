#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

DATA=${XDG_DATA_HOME:-$HOME/.local/share}
UNITS=/usr/lib/systemd/system
MODELS=(
	007a59761e9258779f189df396b50d12b83bb5b79e66df4b955c230d2f2a0a59 https://huggingface.co/handy-computer/parakeet-ultra-gguf/resolve/a1539be1b849ea7463b88343e5277b373d0c4ea9/parakeet-ultra-Q8_0.gguf
	0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6 https://huggingface.co/handy-computer/silero-vad-v6.2-gguf/resolve/a9b2d61c20ae4ddf3644edb34969e8185a485448/silero-vad-v6.2-F32.gguf
)

put() {
	mkdir -p "$(dirname "$2")"
	install -m "${3:-755}" "$1" "$2.new"
	mv -f "$2.new" "$2"
}

install_daemon() {
	local link=$PREFIX/bin/yudae
	dome build --release //daemon:yudaemond //tools:yudae-clock.so //assets:launcher-index
	put "$BIN/daemon/yudaemond" "$PREFIX/bin/yudaemond"
	[ ! -f "$BIN/tools/yudae-clock.so" ] || put "$BIN/tools/yudae-clock.so" "$PREFIX/lib/yudae/yudae-clock.so"
	[ ! -e "$link" ] || [ -L "$link" ] || die "refused $link: a real file is there"
	ln -sfn "$PREFIX/bin/yudaemond" "$link"
	echo "installed $PREFIX/bin/yudaemond and linked $link"
	if [ "$(realpath "$PREFIX/bin")" = "$(realpath -m "$HOME/.local/bin")" ]; then
		"$link" restart || echo 'yudae restart failed; run it by hand'
	fi
}

install_shell() {
	dome build --release //desktop/shell:shell
	put "$BIN/desktop/shell/dome-shell" "$PREFIX/bin/dome-shell"
}

install_lupa() {
	local file
	dome build --release //daemon/agent/crates/{agentd:agentd,lupa:lupa-bin,voice:dome-speech,remote:dome-remote}
	for file in agentd/agentd lupa/lupa voice/dome-speech remote/dome-remote; do
		put "$BIN/daemon/agent/crates/$file" "$PREFIX/bin/${file#*/}"
	done
}

install_dome_app() {
	local place=$PREFIX/lib/dome/dome-app
	dome build --release //:dome-app
	if [ "$(uname)" = Darwin ]; then
		place=$HOME/Applications/Dome.app
		mkdir -p "$HOME/Applications"
		rm -rf "${HOME:?}/Applications/Dome.app"
		cp -RL "$BIN/apps/dome/Dome.app" "$place"
		chmod -R u+w "$place"
	else
		put "$BIN/apps/dome/dome-app" "$place"
	fi
	echo "installed $place"
}

install_lupa_speech() {
	local venv=$DATA/dome/speech models=$DATA/dome/models sum url file
	python3 -m venv "$venv"
	"$venv/bin/pip" install transcribe-cpp==0.6.0
	"$venv/bin/pip" install --force-reinstall --no-deps onnxruntime-gpu
	mkdir -p "$models"
	set -- "${MODELS[@]}"
	while [ $# != 0 ]; do
		sum=$1 url=$2 file=$models/${2##*/}
		shift 2
		[ ! -e "$file" ] || continue
		curl --fail --location --silent --show-error --output "$file.new" "$url"
		if ! sha256sum --check --status <<<"$sum  $file.new"; then
			rm "$file.new"
			die "refused $url: the download does not match its checksum"
		fi
		mv "$file.new" "$file"
	done
	echo "installed speech environment at $venv and its models in $models"
}

install_lupa_cursors() {
	python3 "$ROOT/tools/lupa_cursors.py" "$DATA/yudae/lupa-cursors"
}

install_malta() {
	dome build --release //apps/malta:mt
	put "$BIN/apps/malta/mt" "$PREFIX/bin/mt"
	put "$BIN/apps/malta/mt" "$PREFIX/bin/malta"
}

install_oculus() {
	local assets=$ROOT/apps/oculus/assets app=$HOME/Applications/Oculus.app link=$HOME/.local/bin/oculus register
	dome build --release //apps/oculus:oculus
	if [ "$(uname)" = Darwin ]; then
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
	else
		put "$BIN/apps/oculus/oculus" "$PREFIX/bin/oculus"
		put "$assets/oculus.desktop" "$PREFIX/share/applications/oculus.desktop" 644
		put "$ROOT/assets/icons/oculus.svg" "$PREFIX/share/icons/hicolor/scalable/apps/oculus.svg" 644
		update-desktop-database "$PREFIX/share/applications" || true
		echo "installed $PREFIX/bin/oculus"
		echo "installed $PREFIX/share/applications/oculus.desktop"
	fi
}

as_root() {
	exec sudo env "DOME_WORKSPACE=$ROOT" "$BASH" "$ROOT/tools/install.sh" "$1"
}

confirm() {
	local answer=
	read -r -p "$1 [y/N] " answer || true
	[[ $answer = [yY]* ]] || {
		echo 'nothing installed'
		exit 1
	}
}

put_units() {
	local unit
	for unit; do put "$ROOT/system/systemd/system/$unit" "$UNITS/$unit" 644; done
}

install_fsd() {
	if [ "$EUID" != 0 ]; then
		dome build --release //daemon:yudaemond
		confirm 'Install yudae-fsd and its polkit action?'
		as_root fsd
	fi
	put "$BIN/daemon/yudaemond" /usr/local/lib/yudae/yudaemond
	put_units yudae-fsd.socket yudae-fsd.service
	put "$ROOT/system/systemd/system/org.yudae.policy" /usr/share/polkit-1/actions/org.yudae.policy 644
	systemctl daemon-reload
	systemctl enable --now yudae-fsd.socket
	echo 'installed yudae-fsd'
}

install_seat() {
	if [ "$EUID" != 0 ]; then
		dome build --release //daemon:yudaemond
		confirm "Install dome-seat, a root helper that holds this PC's keyboards and mice while its screen is hidden?"
		as_root seat
	fi
	[ "${SUDO_USER:-root}" != root ] || die 'run this as the user who may use dome-seat'
	put "$BIN/daemon/yudaemond" /usr/local/lib/yudae/dome-seat
	put_units dome-seat.socket dome-seat.service
	mkdir -p /etc/systemd/system/dome-seat.socket.d
	printf '[Socket]\nSocketUser=%s\n' "$SUDO_USER" >/etc/systemd/system/dome-seat.socket.d/user.conf
	systemctl daemon-reload
	systemctl enable --now dome-seat.socket
	echo "installed dome-seat for $SUDO_USER"
}

greeter_polkit() {
	cat <<END
polkit.addRule(function (action, subject) {
	if (action.id == "org.freedesktop.systemd1.manage-units" &&
		subject.user == "$1" &&
		action.lookup("unit") == "greetd.service" &&
		action.lookup("verb") == "start") {
		return polkit.Result.YES;
	}
	if (subject.user == "greeter" &&
		(action.id == "org.freedesktop.login1.power-off" ||
		 action.id == "org.freedesktop.login1.power-off-multiple-sessions" ||
		 action.id == "org.freedesktop.login1.reboot" ||
		 action.id == "org.freedesktop.login1.reboot-multiple-sessions")) {
		return polkit.Result.YES;
	}
});
END
}

greeter_greetd() {
	cat <<END
[terminal]
vt = 1
switch = false
[default_session]
command = "sh -c 'printf \\"\\\\033[2J\\\\033[H\\\\033[?25l\\"; exec env HOME=/var/lib/greetd DOTFILES_REPO=$ROOT QS_GREETER_USER=$1 start-hyprland -- --config $ROOT/system/lockscreen/hypr/greeter.lua >/var/lib/greetd/hyprland.log 2>&1'"
user = "greeter"
[initial_session]
command = "env YUDAE_LOCK_AT_START=1 $ROOT/system/lockscreen/session $2/.local/state/session.log /usr/bin/start-hyprland"
user = "$1"
END
}

install_greeter() {
	local target home config=$ROOT/system/lockscreen/hypr/greeter.lua shell=$BIN/desktop/shell/dome-shell
	if [ "$EUID" != 0 ]; then
		dome build --release //desktop/shell:shell
		as_root greeter
	fi
	IFS=: read -r target _ _ _ _ home _ < <(getent passwd | awk -F: '$3 >= 1000 && $3 < 65534') || die 'no login user found'
	command -v start-hyprland >/dev/null || die 'missing start-hyprland'
	chmod o+x "$home"
	runuser -u greeter -- test -r "$config" || die "greeter cannot read $config"
	runuser -u greeter -- test -x "$shell" || die "the greeter cannot run $shell: run nix run .#build -- dome first"
	rm -rf /etc/greetd/quickshell /var/lib/quickshell/greeter
	rmdir /var/lib/quickshell || true
	rm -f /etc/greetd/hyprland.lua /etc/greetd/start-greeter /etc/sudoers.d/greeter-power /etc/sudoers.d/greeter-logout \
		/usr/local/bin/qs-logout /etc/tmpfiles.d/greetd-greeter.conf /etc/polkit-1/rules.d/49-quickshell-greeter.rules
	usermod -aG video,render,input greeter
	install -d -m 700 -o greeter -g greeter /var/lib/greetd
	install -d -m 755 /etc/polkit-1/rules.d /etc/greetd
	greeter_polkit "$target" >/etc/polkit-1/rules.d/49-dome-greeter.rules
	chmod 644 /etc/polkit-1/rules.d/49-dome-greeter.rules
	[ -e /etc/security/faillock.conf.bak ] || cp -a /etc/security/faillock.conf /etc/security/faillock.conf.bak
	printf 'deny = 3\nunlock_time = 3\n' >/etc/security/faillock.conf
	[ -e /etc/greetd/config.toml.bak ] || cp -a /etc/greetd/config.toml /etc/greetd/config.toml.bak
	echo 'kernel.printk = 1 4 1 7' >/etc/sysctl.d/60-greeter-quiet.conf
	sysctl -q -p /etc/sysctl.d/60-greeter-quiet.conf || true
	greeter_greetd "$target" "$home" >/etc/greetd/config.toml
	faillock --user "$target" --reset >/dev/null 2>&1 || true
	systemctl disable sddm >/dev/null 2>&1 || true
	systemctl enable greetd >/dev/null 2>&1 || true
	echo "greeter installed for $target; boot logs straight in and starts locked"
	echo 'your current session is untouched; reboot to test.'
	echo 'rollback: restore /etc/greetd/config.toml.bak and /etc/security/faillock.conf.bak, disable greetd and enable sddm'
}

main() {
	case ${1:-all} in
		all)
			install_daemon
			install_shell
			install_lupa
			install_dome_app
			install_lupa_cursors
			;;
		dome) install_shell ;;
		lupa-agent) install_lupa ;;
		daemon | shell | lupa | dome-app | lupa-cursors | lupa-speech | malta | oculus | fsd | seat | greeter) "install_${1//-/_}" ;;
		*) die "unknown install piece $1" ;;
	esac
}

[ "${BASH_SOURCE[0]}" != "$0" ] || main "$@"
