CACHE=${XDG_CACHE_HOME:-$HOME/.cache}/dome/buck2
SETTINGS_FILE=${XDG_CONFIG_HOME:-$HOME/.config}/dome/build.conf
GB=1000000000

load_settings() {
	local line section='' name unknown=()
	SETTINGS[cpus]=$(nproc)
	if [ -f "$SETTINGS_FILE" ]; then
		while read -r line || [ -n "$line" ]; do
			case $line in
				'' | '#'* | ';'*) continue ;;
				'['*']')
					section=$line
					continue
					;;
			esac
			[ "$section" = '[build]' ] || continue
			[[ $line =~ ^([^=:[:space:]]+)[[:space:]]*[=:][[:space:]]*(.*)$ ]] || die "$SETTINGS_FILE: cannot read: $line"
			name=${BASH_REMATCH[1],,}
			if [ -n "${SETTINGS[$name]:-}" ]; then SETTINGS[$name]=${BASH_REMATCH[2]}; else unknown+=("$name"); fi
		done <"$SETTINGS_FILE"
	fi
	[ ${#unknown[@]} = 0 ] || die "$SETTINGS_FILE has unknown settings: ${unknown[*]}"
	for name in "${!SETTINGS[@]}"; do
		line=DOME_BUILD_${name^^}
		SETTINGS[$name]=${!line:-${SETTINGS[$name]}}
	done
	for name in cpus memory_percent disk_gb idle_minutes; do
		[[ ${SETTINGS[$name]} =~ ^0*[1-9][0-9]*$ ]] || die "$name must be a whole number above zero, not '${SETTINGS[$name]}'"
		SETTINGS[$name]=$((10#${SETTINGS[$name]}))
	done
}

memory_total() {
	if [ "$MAC" ]; then
		/usr/sbin/sysctl -n hw.memsize
	else
		awk '/^MemTotal:/ { printf "%d\n", $2 * 1024; exit }' /proc/meminfo
	fi
}

system_id() {
	if [ "$MAC" ]; then
		{
			/usr/bin/clang --version
			xcrun --show-sdk-version
		} 2>/dev/null | sha256sum | cut -c1-16
	else
		echo "$SYSTEM"
	fi
}

prelude() {
	local place=$ROOT/prelude key=${PRELUDE##*/} fresh=$ROOT/.prelude.$$
	mounted() { [ -f "$place/.dome-prelude" ] && [ "$(<"$place/.dome-prelude")" = "$key" ]; }
	mounted && return
	(
		flock 9
		mounted && exit
		rm -rf "$fresh"
		cp -R --no-preserve=mode,ownership "$PRELUDE" "$fresh" || die 'could not copy the prelude'
		echo "$key" >"$fresh/.dome-prelude"
		rm -rf "$place"
		mv "$fresh" "$place"
	) 9>"$CACHE/prelude.lock"
}

gc_root() {
	local root=$CACHE/gcroots/environment
	[ "$GC_ROOT" ] && [ "$(readlink "$root")" != "$GC_ROOT" ] && command -v nix-store >/dev/null || return 0
	mkdir -p "${root%/*}"
	rm -rf "$root"
	nix-store --add-root "$root" --realise "$GC_ROOT" >/dev/null 2>&1 || true
}

configure() {
	local service=$1 text system
	mkdir -p "$CACHE/zig"
	prelude
	gc_root
	system=$(system_id)
	text=$BUCKCONFIG
	text+="downloads = ${DOME_NIX_DOWNLOADS:-$CACHE/downloads}"$'\n'
	if [ -z "${DOME_NO_RUST_STATE:-}" ] && { [ "$MAC" ] || unshare --user --map-root-user --mount true 2>/dev/null; }; then
		text+="rust_state = $CACHE/rustc"$'\n'
	fi
	text+="zig_cache = $CACHE/zig"$'\n'
	text+="system = $system"$'\n'
	text+="ld_library_path = ${LD_LIBRARY_PATH:-}"$'\n'
	text+="vk_driver_files = $VK_DRIVERS"$'\n'
	[ -z "$service" ] || text+="service = $([ "$MAC" ] && echo cache || echo on)"$'\n'
	[ -z "${DOME_DAEMON_IDLE_TIMEOUT:-}" ] || text+=$'\n[buck2]\n'"daemon_idle_timeout_s = $DOME_DAEMON_IDLE_TIMEOUT"$'\n'
	[ -z "$service" ] || [ -z "$MAC" ] || text+=$'\n[buck2]\ndefault_allow_cache_upload = true\n'
	if [ "$service" ]; then
		text+="
[buck2_re_client]
engine_address = $service
action_cache_address = $service
cas_address = $service
tls = true
tls_ca_certs = $CACHE/keys/ca.crt
tls_client_cert = $CACHE/keys/client.pem
instance_name = main"
	fi
	replace "$ROOT/.buckconfig.local" "$text"
}
