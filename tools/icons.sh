#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

FORMATS=(svg png pdf ico icns)
TONES=(dark light)
PNG_SIZES=(16 32 48 64 128 256 512 1024)
ICO_SIZES=(16 32 48 64 128 256)
ICNS_SIZES=(ic11:32 ic12:64 ic07:128 ic08:256 ic13:256 ic09:512 ic14:512 ic10:1024)
COLORS=('#0b0b0c:#f4f4f5' '#ffffff:#0b0b0c' '#8b8b90:#909096' '#3a3a3e:#cfcfd4')

recolor() {
	local pair pattern=()
	if [ "$2" = dark ]; then
		cat "$1"
		return
	fi
	for pair in "${COLORS[@]}"; do pattern+=(-e "s/${pair%:*}/@${pair#*:#}/g"); done
	sed "${pattern[@]}" -e 's/@\([0-9a-f]\{6\}\)/#\1/g' "$1"
}

render() {
	rsvg-convert --format "$2" --width "$3" --height "$3" "$1"
}

bytes() {
	local count=$1 value=$2 order=$3 hex pairs='' i
	printf -v hex "%0$((count * 2))x" "$value"
	for ((i = 0; i < count; i++)); do
		if [ "$order" = big ]; then pairs+="\\x${hex:i*2:2}"; else pairs="\\x${hex:i*2:2}$pairs"; fi
	done
	printf '%b' "$pairs"
}

pack_ico() {
	local entry length offset=$((6 + 16 * $#))
	bytes 2 0 little && bytes 2 1 little && bytes 2 $# little
	for entry; do
		length=$(stat -c %s "${entry#*:}")
		bytes 1 $((${entry%%:*} % 256)) little && bytes 1 $((${entry%%:*} % 256)) little
		bytes 2 0 little && bytes 2 1 little && bytes 2 32 little && bytes 4 "$length" little && bytes 4 $offset little
		offset=$((offset + length))
	done
	cat "${@#*:}"
}

pack_icns() {
	local entry total=8
	for entry; do total=$((total + 8 + $(stat -c %s "${entry#*:}"))); done
	printf icns && bytes 4 $total big
	for entry; do
		printf '%s' "${entry%%:*}" && bytes 4 $((8 + $(stat -c %s "${entry#*:}"))) big
		cat "${entry#*:}"
	done
}

wants() {
	[[ " ${formats[*]} " = *" $1 "* ]]
}

export_icon() {
	local svg=$1 stem=$2 size entry images=()
	! wants svg || cp "$svg" "$stem.svg"
	! wants png || for size in "${sizes[@]}"; do render "$svg" png "$size" >"$stem-$size.png"; done
	! wants pdf || render "$svg" pdf 1024 >"$stem.pdf"
	if wants ico; then
		for size in "${ICO_SIZES[@]}"; do
			render "$svg" png "$size" >"$work/ico$size"
			images+=("$size:$work/ico$size")
		done
		pack_ico "${images[@]}" >"$stem.ico"
	fi
	if wants icns; then
		images=()
		sed 's/viewBox="0 0 100 100"/viewBox="-12.136 -12.136 124.272 124.272"/' "$svg" >"$work/mac.svg"
		for entry in "${ICNS_SIZES[@]}"; do
			render "$work/mac.svg" png "${entry#*:}" >"$work/${entry%:*}"
			images+=("${entry%:*}:$work/${entry%:*}")
		done
		pack_icns "${images[@]}" >"$stem.icns"
	fi
}

main() {
	local names=() formats=() tones=() sizes=() out=$ROOT/build/icons into=names word name tone icons known
	icons=("$ROOT"/assets/icons/*.svg)
	icons=("${icons[@]##*/}") icons=("${icons[@]%.svg}")
	for word; do
		case $word in
			-h | --help)
				echo "usage: nix run .#icons -- [ICON...] [--format ${FORMATS[*]}] [--tone ${TONES[*]}] [--size N...] [--out FOLDER]"
				echo "icons: ${icons[*]}; all by default"
				return
				;;
			--format) into=formats ;;
			--tone) into=tones ;;
			--size) into=sizes ;;
			--out) into=out ;;
			-*) die "unknown option: $word" ;;
			*)
				case $into in
					names) known=${icons[*]} ;;
					formats) known=${FORMATS[*]} ;;
					tones) known=${TONES[*]} ;;
					sizes) known=$([[ $word =~ ^[1-9][0-9]*$ ]] && echo "$word" || echo 'whole numbers above zero') ;;
					out)
						out=$word into=names
						continue
						;;
				esac
				[[ " $known " = *" $word "* ]] || die "no $word in $into; there is $known"
				declare -n list=$into
				list+=("$word")
				;;
		esac
	done
	[ ${#names[@]} != 0 ] || names=("${icons[@]}")
	[ ${#formats[@]} != 0 ] || formats=("${FORMATS[@]}")
	[ ${#tones[@]} != 0 ] || tones=("${TONES[@]}")
	[ ${#sizes[@]} != 0 ] || sizes=("${PNG_SIZES[@]}")
	work=$(mktemp -d)
	trap 'rm -rf "${work:?}"' EXIT
	for name in "${names[@]}"; do
		mkdir -p "$out/$name"
		for tone in "${tones[@]}"; do
			recolor "$ROOT/assets/icons/$name.svg" "$tone" >"$work/icon.svg"
			export_icon "$work/icon.svg" "$out/$name/$name-$tone"
		done
	done
	if wants png && [[ " ${names[*]} " = *' dome '* ]]; then
		render "$ROOT/assets/icons/dome.svg" png 512 >"$ROOT/icon.png"
		cp "$ROOT/icon.png" "$ROOT/favicon.png"
	fi
	echo "exported to $out"
}

[ "${BASH_SOURCE[0]}" != "$0" ] || main "$@"
