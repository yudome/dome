die() {
	echo "dome: $*" >&2
	exit 2
}

dome() {
	"$DOME_LAUNCHER" "$@"
}

exists() {
	[ -e "$1" ]
}

outside_slice() {
	if command -v systemd-run >/dev/null && [ -e "${XDG_RUNTIME_DIR:-/run/user/$UID}/systemd/private" ]; then
		systemd-run --user --scope --quiet --collect --slice=app.slice -- "$@"
	else
		"$@"
	fi
}

replace() {
	[ ! -f "$1" ] || [ "$(<"$1")" != "$2" ] || return 0
	mkdir -p "${1%/*}"
	printf '%s\n' "$2" >"$1.$$"
	mv -f "$1.$$" "$1"
}
