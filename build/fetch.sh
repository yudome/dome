set -eu
python=$1 tool=$2 kind=$3 store=$4 out=$5 sha=$6 prefix=$7
shift 7
if [ "$kind" = git ]; then
    exec "$python" "$tool" git "$store" "$out" "$sha" "$prefix" "$@"
fi
if [ ! -f "$store/$sha" ] || [ "$(sha256sum < "$store/$sha")" != "$sha  -" ]; then
    "$python" "$tool" download "$store" "$out" "$sha" "$prefix" "$@"
fi
if [ "$kind" = file ]; then
    mkdir -p "${out%/*}"
    exec cp "$store/$sha" "$out"
fi
mkdir -p "$out"
exec tar -xzf "$store/$sha" -C "$out" --strip-components=1 -- "$prefix"
