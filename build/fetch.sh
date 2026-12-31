set -euo pipefail
kind=$1 store=$2 out=$3
shift 3

room() {
	mkdir -p "$store"
	tmp=$(mktemp -d "$store/tmp.XXXXXX")
	trap 'rm -rf "${tmp:?}"' EXIT
}

whole() {
	[ -f "$1" ] && [ "$(sha256sum <"$1")" = "$2  -" ]
}

download() {
	local sum=$1 url
	shift 2
	room
	for _ in 1 2 3; do
		for url; do
			curl --fail --location --silent --show-error --connect-timeout 60 --speed-limit 1 --speed-time 60 --output "$tmp/file" "$url" || continue
			if whole "$tmp/file" "$sum"; then
				mv -f "$tmp/file" "$store/$sum"
				return
			fi
			echo "$url: wrong checksum, expected $sum" >&2
		done
	done
	echo "could not download $sum" >&2
	return 1
}

repository() {
	room
	git -c init.defaultBranch=main init --quiet --bare "$tmp/git"
	for _ in 1 2 3 4; do
		if git -C "$tmp/git" -c http.lowSpeedLimit=1000 -c http.lowSpeedTime=15 fetch --quiet --depth=1 "$1" "$2"; then
			mv -T "$tmp/git" "$store/$2.git" || [ -d "$store/$2.git" ]
			return
		fi
	done
	echo "could not fetch $2 from $1" >&2
	return 1
}

mkdir -p "$(dirname "$out")"
if [ "$kind" = git ]; then
	repo=$1 rev=$2
	shift 2
	mkdir -p "$out"
	if [ -d "$store/$rev.src" ]; then
		tar -cf - -C "$store/$rev.src" -- "$@" | tar -xf - -C "$out"
	else
		[ -d "$store/$rev.git" ] || repository "$repo" "$rev"
		git -C "$store/$rev.git" archive --format=tar "$rev" -- "$@" | tar -xf - -C "$out"
	fi
	exit
fi
whole "$store/$1" "$1" || download "$@"
if [ "$kind" = file ]; then
	cp "$store/$1" "$out"
else
	mkdir -p "$out"
	tar -xf "$store/$1" -C "$out" --strip-components=1 -- "$2"
fi
