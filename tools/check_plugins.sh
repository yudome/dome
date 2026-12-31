#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

repo=${TEST_SRCDIR:-$ROOT}
daemon=${DOME_DAEMON:-${TEST_SRCDIR:+$TEST_SRCDIR/daemon/yudaemond}}
daemon=${daemon:-$BIN/daemon/yudaemond}
[ -f "$daemon" ] || die 'build yudaemond first: it validates the manifest'
work=$(mktemp -d)
trap 'rm -rf "${work:?}"' EXIT
hyprland=$(pkg-config --modversion hyprland 2>/dev/null || true)
colors=$(sed -nE 's/^[[:space:]]*([A-Za-z0-9_]+)[[:space:]]*=[[:space:]]*"#([0-9a-fA-F]{6}|[0-9a-fA-F]{8})".*/\1/p' "$repo"/settings/*.toml | sort -u)

fail() {
	echo "plugin check failed: $name: $*"
	exit 1
}

field() {
	jq -r "$1" <<<"$manifest"
}

files() {
	(cd "$plugin" && find -L . -type f | sort)
}

normal() {
	local major minor patch
	IFS=. read -r major minor patch _ <<<"${1//[!0-9.]/}"
	echo "$((10#${major:-0})).$((10#${minor:-0})).$((10#${patch:-0}))"
}

check_version() {
	local have want older
	[[ $1 =~ ^[[:space:]]*([\<\>]?=?)[[:space:]]*([0-9]+(\.[0-9]*){0,2})[[:space:]]*$ ]] || fail "bad requires.hyprland constraint $1"
	[ "$hyprland" ] || return 0
	have=$(normal "$hyprland") want=$(normal "${BASH_REMATCH[2]}")
	older=$(printf '%s\n' "$have" "$want" | sort -V | head -n 1)
	case ${BASH_REMATCH[1]} in
		'' | '=') [ "$have" = "$want" ] ;;
		'>=') [ "$older" = "$want" ] ;;
		'<=') [ "$older" = "$have" ] ;;
		'>') [ "$older" = "$want" ] && [ "$have" != "$want" ] ;;
		'<') [ "$older" = "$have" ] && [ "$have" != "$want" ] ;;
	esac || fail "hyprland $hyprland does not satisfy $1"
}

check_wallpaper() {
	local word
	while read -r word; do
		case $word in
			'' | /* | -*) ;;
			*[./]*)
				if [[ $word = *..* ]] || [ ! -f "$plugin/$word" ]; then fail "command references a missing file: $word"; fi
				;;
		esac
	done < <(field '.command[]?')
	[ ! -f "$plugin/preview.png" ] || [ "$(head -c 8 "$plugin/preview.png" | od -An -tx1 | tr -d ' ')" = 89504e470d0a1a0a ] || fail 'preview.png is not a png'
}

build() {
	local command item before
	command=$(field '.build // ""')
	out=$work/$name
	mkdir -p "$out"
	before=$(files)
	if [ "$command" ]; then
		(cd "$plugin" && OUT=$out sh -c "$command") >"$work/log" 2>&1 || fail "build failed:"$'\n'"$(tail -n 12 "$work/log")"
	fi
	for item in "${provides[@]}"; do
		if [ -z "$command" ]; then
			[ -f "$plugin/$item" ] || fail "missing $item"
			install -D "$plugin/$item" "$out/$item"
		fi
		[ -f "$out/$item" ] || fail "build did not write $item"
	done
	[ "$before" = "$(files)" ] || fail 'build wrote into the plugin folder'
}

check_theme() {
	local problem
	[ -f "$out/theme.toml" ] || fail 'theme plugin must provide theme.toml'
	problem=$(jq -r --arg colors "$colors" '($colors | split("\n")) as $known
		| [.theme | objects | to_entries[] | select(.value | type == "object") | .key as $section
			| .value | to_entries[] | {name: "\($section).\(.key)", key, value}] as $entries
		| if ($entries | length) == 0 then "theme.toml needs at least one color table" else
			first($entries[] | select(.value | type != "boolean")
				| if (.key | IN($known[]) | not) then "theme color \(.name) is not a shell setting"
				  elif (.value | type == "string" and test("^#([0-9a-fA-F]{6}|[0-9a-fA-F]{8})$") | not) then "theme color \(.name) is not #rrggbb or #aarrggbb"
				  else empty end) end' <<<"$manifest")
	[ -z "$problem" ] || fail "$problem"
}

check_zsh() {
	local item found='' why
	for item in "${provides[@]}"; do
		[[ $item = *.zsh ]] || continue
		found=1
		why=$(zsh -n "$out/$item" 2>&1) || fail "zsh syntax error in $item:"$'\n'"$why"
	done
	[ "$found" ] || fail 'zsh plugin must provide a .zsh file'
}

for group in plugins templates; do
	count=0
	for plugin in "$repo/$group"/*/; do
		[ -d "$plugin" ] || continue
		plugin=${plugin%/} name=$(basename "$plugin") count=$((count + 1))
		manifest=$("$daemon" plugin manifest "$plugin" || true)
		jq -e .ok <<<"$manifest" >/dev/null 2>&1 || fail "$(field '.error // "yudaemond rejected plugin.toml"' 2>/dev/null)"
		mapfile -t provides < <(field '.provides[]?')
		wanted=$(field '.hyprland // ""')
		[ -z "$wanted" ] || check_version "$wanted"
		while read -r file; do
			case ${file,,} in
				*.so | *.bin | *.o | *.a | *.dylib | *.dll | *.exe) fail "binary in plugin folder: ${file#./}" ;;
			esac
			[ "$(head -c 4 "$plugin/$file" | od -An -tx1 | tr -d ' ')" != 7f454c46 ] || fail "binary in plugin folder: ${file#./}"
		done < <(files)
		kind=$(field .kind)
		case $kind in
			wallpaper) check_wallpaper ;;
			hypr)
				if [ "$hyprland" ]; then
					build
					[[ "${provides[*]} " =~ \.(so|bin)' ' ]] || fail 'hypr plugin must provide a .so or .bin'
				else
					echo "skip $name (hyprland missing)"
				fi
				;;
			theme | zsh)
				build
				"check_$kind"
				;;
			*) build ;;
		esac
		echo "ok $name ($kind$([ "$kind" != wallpaper ] || echo ', terminal'))"
	done
	echo "$group: $count checked"
done
