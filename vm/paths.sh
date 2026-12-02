#!/usr/bin/env bash
# Prints the repo's cache folder, read from shell/config/paths.toml.
cache_dir() {
	local root=${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)} rel
	rel=$(sed -n 's/^[[:space:]]*cacheDir[[:space:]]*=[[:space:]]*"\(.*\)".*/\1/p' "$root/shell/config/paths.toml" 2>/dev/null | head -1)
	printf '%s/%s\n' "$root" "${rel:-cache/.shell}"
}
