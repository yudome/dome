#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"
shopt -s extglob inherit_errexit
work=$(realpath "$(mktemp -d)")
trap 'rm -rf "${work:?}"' EXIT
code=$ROOT/tools/launcher
export HOME=$work/home XDG_CACHE_HOME=$work/cache XDG_CONFIG_HOME=$work/config PATH=$work/bin:$PATH
unset "${!DOME_@}" LD_LIBRARY_PATH
ROOT=$work/repo SCRATCH=$work/scratch PRELUDE=$work/store/abc-prelude NATIVELINK_CONFIG=$work/nativelink.json
export BUCK2=buck2 NATIVELINK=false SYSTEM=abc123 GC_ROOT='' GLIBC='' PATCHELF=$work/bin/patchelf VK_DRIVERS='' SLICE=x.slice SLICE_TASKS=1 BUCKCONFIG=$'[dome]\nrust = /nix/rust\n'
MAC=$([ "$(uname)" = Linux ] || echo 1)
declare -A SETTINGS=([cpus]=auto [memory_percent]=45 [disk_gb]=40 [idle_minutes]=10 [slice_memory_high]=58%)
mkdir -p "$HOME" "$ROOT" "$SCRATCH" "$work/cache/dome/buck2/builds" "$PRELUDE" "$work"/{bin,config/dome}
for part in setup service report cache affected release host main; do . "$code/$part.sh"; done

is() {
	[ "$2" = "$3" ] || die "$1: got '$2', not '$3'"
}

refused() {
	local status=0 told
	told=$("${@:2}" 2>&1 >/dev/null </dev/null) || status=$?
	is "${*:2}" "$status" 2
	[[ $told = *"$1"* ]] || die "${*:2} said '$told', not '$1'"
}

program() {
	{ echo '#!/bin/sh' && cat; } >"$work/bin/$1"
	chmod +x "$work/bin/$1"
}

lines() {
	printf '%s\n' "$@"
}

versions() {
	is 'first version' "$(next_version patch </dev/null)" 0.1.0
	is 'patch' "$(lines v0.1.9 v0.1.10 | next_version patch)" 0.1.11
	is 'minor' "$(lines v0.1.10 | next_version minor)" 0.2.0
	is 'major' "$(lines v0.2.3 | next_version major)" 1.0.0
	is 'other tags' "$(lines nightly v0.1.0 | next_version patch)" 0.1.1
	lines v1.2.2 | check_version 1.2.3
	for bad in 1.0 v1.0.0 01.0.0 1.0.0-rc1 $'1.0.0\n'; do refused 'must be X.Y.Z' check_version "$bad"; done
	taken() { lines "$1" | check_version 1.0.0; }
	refused 'already has a tag' taken v1.0.0
	refused 'already has a tag' taken 1.0.0
	refused 'cannot be combined' release --version 1.0.0 --minor
	refused 'cannot be combined' release --major --version=1.0.0
	refused 'only one of' release --major --minor
}

release_text() {
	local text=$'"; $(touch x)\n`id`'
	program gh <<<'printf "%s\0" "$@" >"$HOME/gh"; echo https://example.invalid/1'
	is 'release link' "$(release --notes "$text")" https://example.invalid/1
	mapfile -d '' -t sent <"$HOME/gh"
	is 'release notes' "${sent[-1]}" "notes=$text"
	is 'release part' "${sent[-3]}" part=patch
}

settings() {
	(load_settings && is 'default cpus' "${SETTINGS[cpus]}" "$(nproc)")
	lines '[build]' 'CPUs = 3' '; note' 'disk_gb: 08' '[other]' 'x = 1' >"$SETTINGS_FILE"
	(DOME_BUILD_IDLE_MINUTES=7 && load_settings && is 'settings' "${SETTINGS[cpus]} ${SETTINGS[disk_gb]} ${SETTINGS[idle_minutes]}" '3 8 7')
	lines '[build]' 'speed = 3' >"$SETTINGS_FILE"
	refused 'unknown settings: speed' load_settings
	lines '[build]' 'cpus = none' >"$SETTINGS_FILE"
	refused 'cpus must be a whole number' load_settings
	rm "$SETTINGS_FILE"
	load_settings
}

options() {
	read_options --release a --jobs=4 -c x=y --priority high --since main b -- --nocapture 'c d'
	is names "${NAMES[*]}" 'a b'
	is flags "${FLAGS[*]}" '-c x=y -c dome.priority=high'
	is after "${AFTER[1]}" 'c d'
	is switches "$RELEASE $JOBS $CHANGED $SINCE" '1 4 1 main'
	refused 'above zero' read_options --jobs 0
	refused 'needs a value' read_options --since
	refused 'low, normal or high' read_options --priority big
	targets shell daemon //x:y
	is targets "${CHOSEN[*]}" '//:dome //:daemon //x:y'
}

configuration() {
	echo one >"$PRELUDE/file"
	chmod 555 "$PRELUDE/file"
	export DOME_NO_RUST_STATE=1 DOME_NIX_DOWNLOADS=/nix/sources
	configure ''
	is prelude "$(cat "$ROOT/prelude/file")" one
	[ -w "$ROOT/prelude/file" ] && [ ! -x "$ROOT/prelude/file" ] || die 'the prelude copy has the wrong mode'
	for line in 'rust = /nix/rust' 'downloads = /nix/sources' "zig_cache = $CACHE/zig" "system = $(system_id)"; do
		grep -qx "$line" "$ROOT/.buckconfig.local" || die "no $line"
	done
	! grep -q 'service\|rust_state' "$ROOT/.buckconfig.local" || die 'a build alone names the service'
	configure "$ADDRESS"
	grep -qxE 'service = (on|cache)' "$ROOT/.buckconfig.local" && grep -qx "cas_address = $ADDRESS" "$ROOT/.buckconfig.local" || die 'no service'
	PRELUDE=$work/store/def-prelude
	refused 'could not copy the prelude' prelude
}

service() {
	echo '{"bytes": "@cas_bytes@", "port": "@port@:@worker_port@", "keys": "@keys@", "memory": "@memory_kb@"}' >"$NATIVELINK_CONFIG"
	is 'service config' "$(service_config | jq -c '[.bytes, .port, .keys]')" "[30000000000,\"$PORT:$((PORT + 1))\",\"$KEYS\"]"
	make_keys 2>/dev/null
	openssl verify -CAfile "$KEYS/ca.crt" "$KEYS/server.crt" "$KEYS/client.crt" >/dev/null
	[ ! -e "$KEYS/ca.key" ] || die 'the authority key was kept'
	is 'readable by others' "$(find "$KEYS" -perm /077)" ''
}

links() {
	local place=buck-out/v2/art/root/0a1b/desktop/shell/__shell__
	mkdir -p "$ROOT/$place" "$ROOT/buck-out/v2/art/root/0a1b/__top-name__"
	echo x >"$ROOT/$place/shell"
	echo y >"$ROOT/buck-out/v2/art/root/0a1b/__top-name__/top_name"
	jq -n --arg one "$place/shell" '{a: $one, b: "buck-out/v2/art/root/0a1b/__top-name__/top_name\nelsewhere", c: ""}' >"$SCRATCH/built"
	publish
	is 'named link' "$(readlink "$ROOT/buck-out/bin/desktop/shell/dome-shell")" "../../../${place#buck-out/}/shell"
	is 'top link' "$(cat "$ROOT/target/bin/top-name")" y
}

fitting() {
	local own=$work/own other=$work/other source=$work/source target=$work/fit/shell calls=$HOME/calls
	[ "$(glibc_version 'ld.so (GNU libc) stable release version 2.44.')" -ge "$(glibc_version 2.44-94)" ] || die 'the same glibc is refused'
	[ "$(glibc_version 'ld.so (Ubuntu GLIBC 2.39-0ubuntu8) stable release version 2.39.')" -lt "$(glibc_version 2.44-94)" ] || die 'an older glibc is accepted'
	! host_ready || die 'a build without a glibc version is fitted'
	mkdir -p "$own" "$other"
	touch "$own/libpam.so.0"
	program patchelf <<END
echo "\$@" >>"$calls"
[ "\$1" = --set-interpreter ] || printf '/nix/ld\n$own:$other\n'
END
	printf '\x7fELF' >"$source"
	HOST_FOLDERS=("$own")
	! fit "$other" "$target" || die 'a folder was fitted'
	fit "$source" "$target"
	grep -qF -- "--set-interpreter $LOADER --set-rpath $other " "$calls" || die 'the system library was not preferred'
	: >"$calls"
	fit "$source" "$target"
	is 'a second fit' "$(cat "$calls")" ''
	rm "$target"
	HOST_FOLDERS=()
	fit "$source" "$target"
	grep -qF -- "--set-rpath $own:$other " "$calls" || die 'a library the system lacks was dropped'
	echo '#!/bin/sh' >"$source"
	touch -d @1 "$source"
	! fit "$source" "$target" || die 'a script was fitted'
}

signals() {
	local status=0 told signal
	program buck2 <<<'echo "$*"; exit 3'
	cat >"$work/launcher" <<END
$(declare -f systemd in_slice buck replace)
systemd() { false; }
$(declare -p ROOT SCRATCH BUILDS SERVICE BUCK2 GROUP SLICE)
SHARED= MAC=
buck build x
END
	told=$(bash "$work/launcher") || status=$?
	is 'exit code' "$told $status" 'build x 3'
	program buck2 <<<'trap "echo stopped; exit 7" TERM INT; echo $$ >"$HOME/child"; while :; do sleep 0.1; done'
	for signal in TERM INT; do
		rm -f "$HOME/child"
		set -m
		bash "$work/launcher" >"$work/told" &
		set +m
		until [ -s "$HOME/child" ]; do sleep 0.05; done
		if [ $signal = INT ]; then kill -INT -- -$!; else kill -TERM $!; fi
		status=0
		wait $! || status=$?
		is "$signal" "$(cat "$work/told") $status" 'stopped 7'
		! kill -0 "$(cat "$HOME/child")" 2>/dev/null || die "$signal left the build running"
	done
	is 'build records' "$(ls "$BUILDS")" ''
}

for name in versions release_text settings options configuration service links fitting signals; do
	"$name"
	echo "ok $name"
done
