#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

scan() {
	awk '
		{
			line = $0
			if (match(line, /^[A-Za-z0-9_ \t-]*[ \t](fn|const|var)[ \t]+[A-Za-z_][A-Za-z0-9_]*[ \t]*[=:(]/) || match(line, /^(fn|const|var)[ \t]+[A-Za-z_][A-Za-z0-9_]*[ \t]*[=:(]/)) {
				head = substr(line, RSTART, RLENGTH)
				if (head !~ /export/ && (head ~ /fn[^=:(]*\($/ || head ~ /(const|var)[^=:(]*[=:]$/)) {
					sub(/[ \t]*[=:(]$/, "", head)
					sub(/.*[ \t]/, "", head)
					declared[head]++
					name[++count] = head
					place[count] = FILENAME ":" FNR
				}
			}
			while (match(line, /[A-Za-z0-9_]+/)) {
				word = substr(line, RSTART, RLENGTH)
				sub(/^[0-9]+/, "", word)
				if (word != "") words[word]++
				line = substr(line, RSTART + RLENGTH)
			}
		}
		END { for (i = 1; i <= count; i++) if (name[i] != "main" && words[name[i]] == declared[name[i]]) print place[i] ": " name[i] }
	' "$@"
}

check=$(printf '%s\n' 'pub fn used() void {}' 'pub fn dead() void {}' 'fn caller() void { used(); }' 'pub fn main() void { caller(); }' | scan -)
[[ $check = *': dead' && $check != *$'\n'* ]] || die 'dead code scan self-check failed'

cd "$ROOT"
mapfile -t files < <(find daemon/src -name '*.zig' | LC_ALL=C sort)
unused=$(scan "${files[@]}")
if [ -z "$unused" ]; then
	echo 'dead code clean'
	exit
fi
echo "$unused"
echo "$(wc -l <<<"$unused") unused declarations"
if [ "${1:-}" = --strict ]; then
	echo 'unused declarations found' >&2
	exit 1
fi
