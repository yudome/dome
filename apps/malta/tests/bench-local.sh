#!/usr/bin/env bash
# Runs the real network benchmark without Docker, in a rootless Arch chroot.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

work=$PWD/bench/local
root=$work/root.x86_64
runs=${RUNS:-5}
only=${ONLY:-}

die() { echo "bench-local: $*" >&2; exit 1; }
for c in unshare newuidmap bsdtar curl zig; do
    command -v "$c" >/dev/null || die "missing $c, install it first"
done
[ "$(uname -s)" = Linux ] || die "Linux only"
uid=$(id -u)
gid=$(id -g)
IFS=: read -r _ sub_start sub_count < <(grep "^$(id -un):" /etc/subuid) || true
[ "${sub_count:-0}" -ge 65535 ] || die "need at least 65535 subuids for $(id -un) in /etc/subuid"
IFS=: read -r _ subg_start subg_count < <(grep "^$(id -un):" /etc/subgid) || true
[ "${subg_count:-0}" -ge 65535 ] || die "need at least 65535 subgids for $(id -un) in /etc/subgid"

mkdir -p "$work"
if [ ! -x "$root/bin/bash" ]; then
    echo "bench-local: downloading the Arch bootstrap (first run only)"
    curl -fL --retry 3 -o "$work/bootstrap.tar.zst" https://geo.mirror.pkgbuild.com/iso/latest/archlinux-bootstrap-x86_64.tar.zst
    bsdtar -xf "$work/bootstrap.tar.zst" -C "$work"
    chmod -R u+rwX "$root"
    echo 'Server = https://geo.mirror.pkgbuild.com/$repo/os/$arch' > "$root/etc/pacman.d/mirrorlist"
    sed -i 's/^CheckSpace/#CheckSpace/' "$root/etc/pacman.conf"
fi
chmod u+rwx "$root"

cat > "$work/enter.sh" <<EOF
#!/bin/bash
set -euo pipefail
root=$root
mount -t proc proc "\$root/proc"
mount --rbind /dev "\$root/dev"
mount --make-rslave "\$root/dev"
mount -t tmpfs -o size=4g tmpfs "\$root/tmp"
mount --rbind /sys "\$root/sys" 2>/dev/null || true
cp /etc/resolv.conf "\$root/etc/resolv.conf"
exec chroot "\$root" "\$@"
EOF

cat > "$work/sandbox.sh" <<EOF
#!/bin/bash
set -euo pipefail
exec unshare --user \\
  --map-users=0:$uid:1 --map-users=1:$sub_start:65535 \\
  --map-groups=0:$gid:1 --map-groups=1:$subg_start:65535 \\
  --mount --pid --fork --kill-child \\
  "$work/enter.sh" "\$@"
EOF
chmod +x "$work/enter.sh" "$work/sandbox.sh"

echo "bench-local: building"
zig build -Dtarget=x86_64-linux-musl -Doptimize=ReleaseFast --prefix "$work/malta" install
zig build-exe -target x86_64-linux-musl -O ReleaseFast src/bench.zig -femit-bin="$work/bench"

[ -f bench/db/sync/extra.db ] || "$work/bench" --fixture
rm -rf "$root/db"
cp -a bench/db "$root/db"
install -m755 "$work/bench" "$root/bench"
install -m755 "$work/malta/bin/mt" "$root/malta"

echo "bench-local: running (median of 5, installs and uninstalls 3)"
"$work/sandbox.sh" /bin/bash -c '
userdel -r b 2>/dev/null || true
rm -rf /home/b /usr/local/bin/mt
args=(--inside --net --runs='"$runs"')
[ -n "${1:-}" ] && args+=(--only="$1")
exec env -i HOME=/root PATH=/usr/local/sbin:/usr/local/bin:/usr/bin:/bin NO_COLOR=1 \
  MALTA_DBPATH=/tmp/db MALTA_PACMAN_CONF=/tmp/bench.conf MALTA_NO_FLATPAK=1 \
  MALTA_CACHE_DIR=/tmp/mcache MALTA_STATE_DIR=/tmp/mstate \
  /bench "${args[@]}"
' _ "$only" > "$work/row.json" 2> "$work/log"

mkdir -p bench
cat "$work/row.json" >> bench/results.jsonl
"$work/bench" --from="$work/row.json" --md | tee "$work/last.md"
