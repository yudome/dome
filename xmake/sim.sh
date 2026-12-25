#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
room=build/sim/run

if [ "${1:-}" = daemon ]; then
	xmake build yudaemond-sim
	mkdir -p "$room" build/sim/plugins
	chmod 700 "$room"
	rm -f "$room"/yudaemond*.sock
	runtime=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}
	exec bwrap --die-with-parent --unshare-pid --unshare-ipc \
		--ro-bind / / --dev /dev --proc /proc --tmpfs /tmp --tmpfs /var/tmp --tmpfs /run \
		--ro-bind-try /run/systemd/resolve /run/systemd/resolve \
		--overlay-src "$HOME" --tmp-overlay "$HOME" --bind "$root/$room" "$runtime" \
		--bind "$root/build/sim/plugins" "$HOME/.local/state/yudae/build" \
		--unsetenv HYPRLAND_INSTANCE_SIGNATURE --unsetenv WAYLAND_DISPLAY --unsetenv DISPLAY --unsetenv DBUS_SESSION_BUS_ADDRESS \
		--setenv XDG_RUNTIME_DIR "$runtime" --setenv DOTFILES_REPO "$root" --setenv DOME_SIM 1 \
		dbus-run-session -- "$root/build/bin/yudaemond-sim" run
fi

host=${DOME_SIM_HOST:-}
far=.cache/dome-sim
socket=$root/$room/yudaemond.sock
daemon=
window=
link=
log=$root/build/sim/daemon.log
mkdir -p build/sim
: > "$log"
trap 'kill $window $daemon 2>/dev/null || true; [ -z "$link" ] || rm -rf "$link"' EXIT
trap 'exit 130' INT TERM HUP

if [ "$(uname)" = Linux ]; then
	bash xmake/sim.sh daemon > >(tee "$log") 2>&1 &
	daemon=$!
elif [ -n "$host" ]; then
	link=$(mktemp -d /tmp/dome-sim.XXXXXX)
	socket=$link/daemon.sock
	git ls-files -co --exclude-standard -- xmake.lua xmake daemon plugins vm settings hypr templates |
		while read -r file; do [ ! -f "$file" ] || echo "$file"; done > build/sim/files
	ssh "$host" mkdir -p "$far"
	rsync -az --files-from=build/sim/files ./ "$host:$far/"
	there=$(ssh "$host" pwd)/$far
	ssh -tt -o ExitOnForwardFailure=yes -L "$socket:$there/$room/yudaemond.sock" "$host" "cd $far && bash xmake/sim.sh daemon" < /dev/null > >(tee "$log") 2>&1 &
	daemon=$!
else
	echo "made-up data: the daemon needs Linux, name one with: xmake f --sim-host=USER@HOST"
fi

CARGO_TARGET_DIR=$root/build/desktop cargo build --locked --manifest-path desktop/Cargo.toml -p dome-shell
alive() {
	[ -z "$daemon" ] || kill -0 "$daemon" 2>/dev/null || { echo "the daemon stopped"; exit 1; }
}
if [ -n "$daemon" ]; then
	export SHELL_SOURCE=$socket
	until grep -q "listening on" "$log"; do alive; sleep 0.1; done
fi
[ $# -gt 0 ] || set -- sim
build/desktop/debug/dome-shell "$@" &
window=$!
while kill -0 "$window" 2>/dev/null; do
	alive
	sleep 0.3
done
wait "$window"
