#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

ROOM=$ROOT/target/sim/run
PLUGINS=$ROOT/target/sim/plugins
LOG=$ROOT/target/sim/daemon.log
SHELL_BIN=$BIN/desktop/shell/dome-shell

jail() {
	local runtime=${XDG_RUNTIME_DIR:-/run/user/$UID}
	mkdir -p "$ROOM" "$PLUGINS"
	chmod 700 "$ROOM"
	rm -f "${ROOM:?}"/yudaemond*.sock
	exec bwrap --die-with-parent --unshare-pid --unshare-ipc \
		--ro-bind / / --dev /dev --proc /proc \
		--tmpfs /tmp --tmpfs /var/tmp --tmpfs /run \
		--ro-bind-try /run/systemd/resolve /run/systemd/resolve \
		--overlay-src "$HOME" --tmp-overlay "$HOME" \
		--bind "$ROOM" "$runtime" \
		--bind "$PLUGINS" "$HOME/.local/state/yudae/build" \
		--unsetenv HYPRLAND_INSTANCE_SIGNATURE --unsetenv WAYLAND_DISPLAY --unsetenv DISPLAY --unsetenv DBUS_SESSION_BUS_ADDRESS \
		--setenv XDG_RUNTIME_DIR "$runtime" --setenv DOTFILES_REPO "$ROOT" --setenv DOME_SIM 1 \
		dbus-run-session -- "$BIN/daemon/yudaemond-sim" run
}

if [ "${1:-}" = --jail ]; then jail; fi

server='' link=''
cleanup() {
	if [ "$server" ]; then
		kill "$server" 2>/dev/null || true
		wait "$server" 2>/dev/null || true
	fi
	[ -z "$link" ] || rm -rf "${link:?}"
}

serve() {
	outside_slice "$@" </dev/null >"$LOG" 2>&1 &
	server=$!
	tail -n +1 -f --pid="$server" "$LOG" &
	for _ in {1..3600}; do
		! grep -q 'listening on' "$LOG" || return 0
		kill -0 "$server" 2>/dev/null || die 'the daemon stopped'
		sleep 0.05
	done
	die 'the daemon did not start'
}

show() {
	local window
	outside_slice "$SHELL_BIN" "$@" &
	window=$!
	while kill -0 "$window" 2>/dev/null; do
		if [ "$server" ] && ! kill -0 "$server" 2>/dev/null; then
			kill "$window" 2>/dev/null || true
			die 'the daemon stopped'
		fi
		sleep 0.1
	done
	wait "$window" || die 'the shell failed'
}

pictures() {
	local place=$1 copies=$2 state='' limit
	for _ in {1..10}; do
		state=$(ssh -n "$DOME_SIM_HOST" "cd $place && XDG_RUNTIME_DIR=\$PWD/target/sim/run timeout 30 target/bin/daemon/yudaemond-sim --json state" 2>/dev/null || true)
		! jq -e '.github | .avatar != "" or .status != ""' <<<"$state" >/dev/null 2>&1 || break
		sleep 0.3
	done
	[ "$state" ] || return 0
	mkdir -p "$copies"
	for limit in 1m 100m; do
		jq -r --arg limit $limit '[paths(type == "string") as $path
			| select(([$path[] | strings] | last | IN("first", "rest")) == ($limit == "100m"))
			| getpath($path) | select(test("^/.*\\.(png|jpe?g|svg|webp)$"; "i"))] | unique[]' <<<"$state" |
			rsync -rtL --max-size=$limit --files-from=- "$DOME_SIM_HOST:/" "$copies/" >/dev/null 2>&1 || true
	done
}

mkdir -p "${LOG%/*}"
: >"$LOG"
[ $# != 0 ] || set -- sim
trap cleanup EXIT
trap 'exit 143' TERM
if [ "$(uname)" = Linux ]; then
	dome build //daemon:yudaemond-sim //tools:yudae-clock.so //desktop/shell:shell
	serve "$BASH" "$ROOT/tools/sim.sh" --jail
	SHELL_SOURCE=$ROOM/yudaemond.sock show "$@"
	exit
fi
dome build //desktop/shell:shell
if [ -z "${DOME_SIM_HOST:-}" ]; then
	echo 'made-up data: the daemon needs Linux, name one with: DOME_SIM_HOST=USER@HOST nix run .#sim -- dome'
	show "$@"
	exit
fi
place=$(ssh -n "$DOME_SIM_HOST" 'mkdir -p .cache/dome-sim && cd .cache/dome-sim && pwd')
rsync -az --exclude={/.git,/buck-out,/target,/.buckconfig.local,/cache,/.claude,/daemon/agent/target} "$ROOT/" "$DOME_SIM_HOST:.cache/dome-sim/"
ssh -n "$DOME_SIM_HOST" "cd $place && { git rev-parse --git-dir >/dev/null 2>&1 || git init -q; } && nix run . -- build //daemon:yudaemond-sim //tools:yudae-clock.so"
link=$(mktemp -d /tmp/dome-sim.XXXXXX)
serve ssh -tt -o ExitOnForwardFailure=yes -L "$link/daemon.sock:$place/target/sim/run/yudaemond.sock" "$DOME_SIM_HOST" "cd $place && bash tools/sim.sh --jail"
pictures "$place" "$ROOT/target/sim/copies"
SHELL_SOURCE=$link/daemon.sock SHELL_FILES=$ROOT/target/sim/copies show "$@"
