LOADER=/lib64/ld-linux-x86-64.so.2
HOST_FOLDERS=(/usr/lib /usr/lib64 /usr/lib/x86_64-linux-gnu)
HOST_LIBRARIES=(libc.so.6 libpam.so.0 libEGL.so.1 libvulkan.so.1)

glibc_version() {
	if [[ $1 =~ ([0-9]+)\.([0-9]+) ]]; then echo $((10#${BASH_REMATCH[1]} * 1000 + 10#${BASH_REMATCH[2]})); else echo 0; fi
}

supplied() {
	local name folder
	for name in "${HOST_LIBRARIES[@]}"; do
		for folder in "${HOST_FOLDERS[@]}"; do
			[ ! -e "$folder/$name" ] || {
				echo "$name"
				break
			}
		done
	done
}

host_ready() {
	local found
	[ "$GLIBC" ] && [ -e "$LOADER" ] && [[ $(supplied) = *libc.so.6* ]] || return 1
	found=$("$LOADER" --version 2>/dev/null) || return 1
	[ "$(glibc_version "$found")" -ge "$(glibc_version "$GLIBC")" ]
}

fit() {
	local source=$1 target=$2 fresh=${2%/*}/.${2##*/}.$$ shown folders folder name kept='' own
	[ -f "$source" ] || return 1
	[ ! -f "$target" ] || [ -L "$target" ] || [ "$source" -nt "$target" ] || [ "$source" -ot "$target" ] || return 0
	[ "$(head -c 4 "$source" | tr -d '\0')" = $'\x7fELF' ] || return 1
	shown=$("$PATCHELF" --print-interpreter --print-rpath "$source" 2>/dev/null) || return 1
	[[ $shown = /nix/* ]] || return 1
	mapfile -t own < <(supplied)
	IFS=: read -r -a folders <<<"${shown#*$'\n'}"
	for folder in "${folders[@]}"; do
		for name in "${own[@]}"; do [ ! -e "$folder/$name" ] || continue 2; done
		[ -z "$folder" ] || kept+=${kept:+:}$folder
	done
	mkdir -p "${target%/*}"
	{
		cp "$source" "$fresh" &&
			chmod 755 "$fresh" &&
			"$PATCHELF" --set-interpreter "$LOADER" --set-rpath "$kept" "$fresh" &&
			touch -r "$source" "$fresh" &&
			mv -fT "$fresh" "$target"
	} || die "could not fit $source to this system"
}
