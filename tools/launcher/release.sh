next_version() {
	local part=$1 last major minor patch
	last=$({ grep -E '^v?[0-9]+\.[0-9]+\.[0-9]+$' || true; } | sed 's/^v//' | sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)
	IFS=. read -r major minor patch <<<"$last"
	case $part in
		patch | minor | major) ;;
		*) die "unknown release part: $part" ;;
	esac
	case ${last:+$part} in
		'') echo 0.1.0 ;;
		major) echo "$((major + 1)).0.0" ;;
		minor) echo "$major.$((minor + 1)).0" ;;
		patch) echo "$major.$minor.$((patch + 1))" ;;
	esac
}

check_version() {
	local number='(0|[1-9][0-9]*)'
	[[ $1 =~ ^$number\.$number\.$number$ ]] || die "version must be X.Y.Z, not '$1'"
	! grep -qxE "v?${1//./\\.}" || die "version $1 already has a tag"
}

pick_version() {
	local tags version
	tags=$(git tag --list)
	version=${2:-$(next_version "${1:-patch}" <<<"$tags")}
	check_version "$version" <<<"$tags"
	echo "$version"
}

release() {
	local part='' version='' fields=() arg name value link output
	while [ $# != 0 ]; do
		arg=$1 name=${1%%=*}
		shift
		case $name in --version | --name | --notes)
			if [ "$name" != "$arg" ]; then
				value=${arg#*=}
			else
				[ $# != 0 ] || die "$name needs a value"
				value=$1
				shift
			fi
			;;
		esac
		case $name in
			--minor | --major)
				[ -z "$part" ] || die 'pick only one of --minor or --major'
				part=${name#--}
				;;
			--version) version=$value ;;
			--name | --notes) fields+=(-f "${name#--}=$value") ;;
			--draft) fields+=(-f draft=true) ;;
			*) die "unknown release option: $arg" ;;
		esac
	done
	[ -z "$version" ] || [ -z "$part" ] || die '--version cannot be combined with --minor or --major'
	cd "$ROOT"
	if [ "$version" ]; then
		check_version "$version" < <(git tag --list)
		fields=(-f "version=$version" "${fields[@]}")
	else
		fields=(-f "part=${part:-patch}" "${fields[@]}")
	fi
	output=$(gh workflow run release.yml --ref main "${fields[@]}")
	link=$(tail -n 1 <<<"$output")
	[[ $link = http* ]] || link=$(gh run list --workflow release.yml --limit 1 --json url --jq '.[0].url' || true)
	[ -z "$link" ] || echo "$link"
}

notes() {
	local version='' auto='' arg editor
	for arg; do
		case $arg in
			--auto) auto=1 ;;
			-*) die "unknown notes option: $arg" ;;
			*)
				[ -z "$version" ] || die 'usage: nix run .#notes -- VERSION [--auto]'
				version=v${arg#v}
				;;
		esac
	done
	[ "$version" ] || die 'usage: nix run .#notes -- VERSION [--auto]'
	cd "$ROOT"
	if [ "$auto" ]; then
		gh api --method POST 'repos/{owner}/{repo}/releases/generate-notes' -f "tag_name=$version" --jq .body >"$SCRATCH/notes.txt"
	else
		gh release view "$version" --json body --jq .body >"$SCRATCH/notes.txt"
		[ "${EDITOR:-}" ] || die 'EDITOR is not set'
		read -ra editor <<<"$EDITOR"
		cp "$SCRATCH/notes.txt" "$SCRATCH/before"
		"${editor[@]}" "$SCRATCH/notes.txt"
		! cmp -s "$SCRATCH/before" "$SCRATCH/notes.txt" || return 0
	fi
	gh release edit "$version" --notes-file "$SCRATCH/notes.txt"
}
