#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

. "$ROOT/tools/icons.sh"
cd "${TEST_SRCDIR:-$ROOT}"
work=$(mktemp -d)
trap 'rm -rf "${work:?}"' EXIT

used() {
	grep -oE '"#[^"]+"' "$1" | tr -d '"' | sort -u
}

for source in assets/icons/*.svg; do
	render "$source" png 16 >/dev/null
	grep -q 'viewBox="0 0 100 100"' "$source" || die "$source: wrong viewBox"
	expected=$(for color in $(used "$source"); do
		printf '%s\n' "${COLORS[@]}" | grep "^$color:" | cut -d: -f2 || die "$source: $color has no light color"
	done | sort -u)
	recolor "$source" light >"$work/light.svg"
	[ "$(used "$work/light.svg")" = "$expected" ] || die "$source: wrong light colors"
done

hex() {
	od -An -v -tx1 | tr -d ' \n'
}
printf abc >"$work/a"
printf defgh >"$work/b"
[ "$(pack_ico "16:$work/a" "256:$work/b" | hex)" = 0000010002001010000001002000030000002600000000000000010020000500000029000000616263""6465666768 ] || die 'wrong ico'
[ "$(pack_icns "ic07:$work/a" | hex)" = 69636e730000001369633037""0000000b616263 ] || die 'wrong icns'
[ "$(head -c 24 icon.png | hex)" = 89504e470d0a1a0a0000000d494844520000020000000200 ] || die 'icon.png is not a 512 pixel png'
cmp icon.png favicon.png
echo 'icons ok'
