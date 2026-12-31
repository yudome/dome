changed_files() {
	local base=$1 name
	cd "$ROOT"
	if [ -e .jj ] && command -v jj >/dev/null; then
		jj diff --from "${base:-fork_point(trunk() | @)}" --to @ -T 'source.path() ++ "\0" ++ target.path() ++ "\0"' || die 'jj diff failed'
		return
	fi
	for name in origin/main main; do
		[ "$base" ] || base=$(git merge-base HEAD "$name" 2>/dev/null || true)
	done
	git diff --name-only --no-renames -z "${base:-HEAD}" || die 'git diff failed'
	git ls-files --others --exclude-standard -z || die 'git ls-files failed'
}

fingerprint() (
	cd "$ROOT"
	if [ -e .git ]; then
		git ls-files --cached --others --exclude-standard -z
	else
		jj file list -T 'path ++ "\0"'
	fi | { xargs -0 stat -c '%n %.Y %s' 2>/dev/null || true; } | sha256sum
)

query() {
	(cd "$ROOT" && "$BUCK2" uquery --json "$@" 2>"$SCRATCH/query") || {
		tail -c 600 "$SCRATCH/query" >&2
		die 'buck2 uquery failed'
	}
}

affected() {
	local since=$1 name package names seeds=() owned=() owners
	shift
	CHOSEN=()
	(changed_files "$since") >"$SCRATCH/changed" || exit
	mapfile -d '' -t names < <(sort -zu "$SCRATCH/changed")
	for name in "${names[@]}"; do
		case $name in
			'') continue ;;
			.buckconfig | BUCK | build/* | third-party/* | tools/buckify.py | tools/launcher/* | flake.nix | flake.lock | nix/* | *.bzl | *Cargo.lock)
				echo "dome: $name can change every target"
				CHOSEN=("$@")
				return
				;;
			docs/* | .github/* | .agents/* | .githooks/* | .claude/* | vm/* | system/*) continue ;;
			daemon/agent/*.md) ;;
			*.md) continue ;;
		esac
		if [[ $name != */BUCK ]] && [ -e "$ROOT/$name" ]; then
			owned+=("$name")
			continue
		fi
		package=${name%/*}
		while [ ! -f "$ROOT/$package/BUCK" ] && [[ $package = */* ]]; do package=${package%/*}; done
		if [ ! -f "$ROOT/$package/BUCK" ]; then
			echo "dome: $name was removed; checking every target"
			CHOSEN=("$@")
			return
		fi
		seeds+=("//$package:")
	done
	if [ ${#owned[@]} != 0 ]; then
		owners=$(query "owner('%s')" "${owned[@]}") || exit
		for name in "${owned[@]}"; do
			mapfile -t names < <(jq -r --arg name "$name" '.[$name][]?' <<<"$owners")
			if [ ${#names[@]} != 0 ]; then
				seeds+=("${names[@]}")
			elif [[ $name != *.md && $name != *.gitignore ]]; then
				echo "dome: no target owns $name; checking every target"
				CHOSEN=("$@")
				return
			fi
		done
	fi
	[ ${#seeds[@]} != 0 ] || return 0
	owners=$(query "rdeps(set($*), set($(printf "'%s' " "${seeds[@]}")))") || exit
	mapfile -t CHOSEN < <(jq -r 'sort[]' <<<"$owners")
}
