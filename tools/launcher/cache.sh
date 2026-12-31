FREED=0

drop() {
	FREED=$((FREED + $(used_by "$1")))
	rm -rf "${1:?}"
}

daemon_folders() {
	find "$HOME/.buck/buckd" -name .unidaemons -prune -o -name buckd.info -printf '%h\n' 2>/dev/null || true
}

workspace_of() {
	local place=${1#"$HOME/.buck/buckd"}
	echo "${place%/*}"
}

trim_zig() {
	local kept spare part bytes path
	kept=$(used_by "$CACHE/zig")
	spare=$((SETTINGS[disk_gb] * GB / 8))
	for part in tmp o h z; do
		while read -r _ bytes path; do
			[ $part = tmp ] || [ "$kept" -gt "$spare" ] || break
			rm -rf "${CACHE:?}/zig/$part/${path:?}"
			kept=$((kept - bytes)) FREED=$((FREED + bytes))
		done < <(find "$CACHE/zig/$part" -mindepth 1 -printf '%d %T@ %b %P\n' 2>/dev/null | awk '{
			depth = $1; time = $2; blocks = $3
			sub(/^[^ ]+ [^ ]+ [^ ]+ /, ""); sub(/\/.*/, "")
			bytes[$0] += blocks * 512
			if (depth == 1) age[$0] = time
		} END { for (name in bytes) printf "%s %d %s\n", age[name], bytes[name], name }' | sort -n)
	done
}

gc() {
	local folder path stale=("$CACHE/prelude")
	if busy || [ -n "$(active | jq -r --arg own "${ROOT:-}" 'select(.workspace != $own) | .workspace')" ]; then
		echo 'dome: builds are running; only leftovers are cleaned'
	else
		trim_zig
		stale+=("$CACHE/rustc")
	fi
	while read -r path; do drop "$path"; done < <(
		find "${stale[@]}" -mindepth 1 -maxdepth 1 -mtime +13 2>/dev/null
		find "$CACHE" -maxdepth 1 -name 'keys.*' -mtime +0 2>/dev/null
		find "$CACHE/downloads" "$CACHE/toolchains" -maxdepth 1 -name 'tmp*' -mtime +0 2>/dev/null
	)
	while read -r folder; do
		path=$(workspace_of "$folder")
		[ ! -d "$path" ] || continue
		rm -rf "${folder:?}"
		echo "dome: forgot $path"
	done < <(daemon_folders)
	if [ -f "$HISTORY" ] && [ "$(stat -c %s "$HISTORY")" -gt 1000000 ]; then
		replace "$HISTORY" "$(tail -n 500 "$HISTORY")"
	fi
	echo "dome: freed $(size $FREED)"
}

forget() {
	local folder path
	while read -r folder; do
		path=$(workspace_of "$folder")
		[ "$path" = "$CACHE/anchor" ] || [ -d "$path/tools/launcher" ] || continue
		(cd "$path" && "$BUCK2" kill >/dev/null 2>&1) || true
	done < <(daemon_folders)
}

verify() {
	local code=0
	build --release //tools:cache-verify || return
	"$ROOT/target/bin/tools/cache-verify" "$SERVICE/cas" || {
		code=$?
		forget
	}
	return $code
}

cache() {
	local name
	case "$*" in
		stats | verify | gc) "$1" ;;
		'gc --quiet') gc ;;
		clean)
			if busy || [ -n "$(active)" ]; then die 'builds are running; the shared cache was left alone'; fi
			forget
			stop_service || die 'the build service did not stop; the shared cache was left alone'
			for name in service/{cas,ac}{,.exec,.tmp} service/work zig rustc; do
				rm -rf "${CACHE:?}/${name:?}"
			done
			echo 'dome: the shared cache is empty; downloads and toolchains were kept'
			;;
		*) die 'usage: nix run .#cache -- stats|verify|gc|clean' ;;
	esac
}
