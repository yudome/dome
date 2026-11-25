#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
DEBS=${MALTA_REAL_DEBS:-$(mktemp -d)}
get() { [ -f "$DEBS/$1" ] || curl -sSfL -o "$DEBS/$1" "$2"; }
get ripgrep.deb https://github.com/BurntSushi/ripgrep/releases/download/14.1.1/ripgrep_14.1.1-1_amd64.deb
get bat.deb https://github.com/sharkdp/bat/releases/download/v0.24.0/bat_0.24.0_amd64.deb
get fd.deb https://github.com/sharkdp/fd/releases/download/v10.2.0/fd_10.2.0_amd64.deb
get obsidian.deb https://github.com/obsidianmd/obsidian-releases/releases/download/v1.7.7/obsidian_1.7.7_amd64.deb
OUT=$(mktemp -d)
zig build -Drelease=true -Dtarget=x86_64-linux-musl --prefix "$OUT"
zig cc -target x86_64-linux-musl -static -O2 -o "$OUT/bin/rootrun" tests/arch/bin/rootrun.c
docker run --rm -v "$PWD:/src:ro" -v "$OUT/bin:/out:ro" -v "$DEBS:/debs:ro" -e MALTA_AUR_URL=http://127.0.0.1:1 \
    archlinux:latest bash /src/tests/arch/real_debs_in.sh
