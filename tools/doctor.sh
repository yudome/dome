#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

daemon=$BIN/daemon/yudaemond missing=0 json=()
[ "${1:-}" != --json ] || json=(--json)

mark() {
	local label=$1
	shift
	if "$@" >/dev/null 2>&1; then
		echo "ok   $label"
	else
		echo "miss $label"
		missing=1
	fi
}

if [ ${#json[@]} = 0 ]; then
	for tool in buck2 nativelink zig make qemu-system-x86_64 qemu-img mkosi pasta nft unshare; do
		mark $tool command -v $tool
	done
	for tool in virtiofsd passt; do
		PATH=$PATH:/usr/lib:/usr/bin mark $tool command -v $tool
	done
	for path in /dev/kvm /dev/vhost-vsock /dev/dri/renderD128; do
		mark $path test -e $path
	done
	mark 'daemon binary' test -f "$daemon"
	mark 'libghostty-vt (terminal wallpapers)' grep -q libghostty-vt "$ROOT/.buckconfig.local"
	mark 'luajit (terminal wallpapers)' command -v luajit
	mark yudaemond.service systemctl --user is-enabled yudaemond
	echo
fi
[ -f "$daemon" ] || {
	echo 'build yudaemond first: nix run .#build -- daemon' >&2
	exit 1
}
cd "$ROOT"
"$daemon" "${json[@]}" vm doctor
[ $missing = 0 ] || {
	echo 'doctor found missing pieces' >&2
	exit 1
}
