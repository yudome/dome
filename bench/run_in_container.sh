#!/bin/bash
set -uo pipefail
N=${N:-15}
cp -r /db /tmp/db
cat > /tmp/bench.conf <<C
[options]
Architecture = auto
SigLevel = Never
[core]
Server = file:///nonexistent
[extra]
Server = file:///nonexistent
C
export MALTA_DBPATH=/tmp/db MALTA_PACMAN_CONF=/tmp/bench.conf MALTA_NO_FLATPAK=1 \
       MALTA_CACHE_DIR=/tmp/mcache MALTA_STATE_DIR=/tmp/mstate NO_COLOR=1
P=(pacman --config /tmp/bench.conf --dbpath /tmp/db --color never)
M=/out/malta
INFO_PKG=$(ls /tmp/db/local | grep -v ALPM | sed -n 7p | sed -E 's/-[^-]+-[^-]+$//')

median() { sort -n | awk '{a[NR]=$1} END {m=a[int((NR+1)/2)]; printf "%.1f", m}'; }
t() {
    local mode=$1 label=$2; shift 2
    "$@" >/dev/null 2>&1
    for ((i = 0; i < N; i++)); do
        [ "$mode" = cold ] && rm -rf /tmp/mcache
        local s=$EPOCHREALTIME; "$@" >/dev/null 2>&1; local e=$EPOCHREALTIME
        awk -v s="$s" -v e="$e" 'BEGIN {printf "%.3f\n", (e - s) * 1000}'
    done | median > /tmp/med
    printf '%-34s %8s ms\n' "$label" "$(cat /tmp/med)"
}

echo "db: $(ls /tmp/db/local | grep -vc ALPM) installed, $(du -h /tmp/db/sync/extra.db | cut -f1) extra.db, median of $N runs"
echo
echo "## search (two terms)"
t warm "pacman -Ss audio codec"            "${P[@]}" -Ss audio codec
t cold "malta search --repo (first run)"   $M search --repo audio codec
t warm "malta search --repo"               $M search --repo audio codec
echo "## search (one common term)"
t warm "pacman -Ss python"                 "${P[@]}" -Ss python
t warm "malta search --repo python"        $M search --repo python
echo "## info"
t warm "pacman -Si $INFO_PKG"              "${P[@]}" -Si "$INFO_PKG"
t cold "malta info (first run)"            $M info "$INFO_PKG"
t warm "malta info"                        $M info "$INFO_PKG"
echo "## list explicitly installed"
t warm "pacman -Qe"                        "${P[@]}" -Qe
t cold "malta list (first run)"            $M list
t warm "malta list"                        $M list
echo "## list everything"
t warm "pacman -Q"                         "${P[@]}" -Q
t warm "malta list --all"                  $M list --all
echo "## pending updates (no network)"
t warm "pacman -Qu"                        "${P[@]}" -Qu
t cold "malta update --check (first run)"  $M update --check
t warm "malta update --check"              $M update --check
echo
echo "sanity: pacman -Qu=$("${P[@]}" -Qu | wc -l) malta=$($M update --check 2>/dev/null | grep -c -- '->')"
echo "sanity: pacman -Qe=$("${P[@]}" -Qe | wc -l) malta list=$($M list --names 2>/dev/null | wc -l)"
echo "sanity: pacman -Ss audio codec=$("${P[@]}" -Ss audio codec | grep -vc '^ ') malta=$($M search --repo audio codec 2>/dev/null | grep -c '^[a-z].*/')"
