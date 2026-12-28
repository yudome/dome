#!/usr/bin/env bash
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd -P)
slice=bazeltest$$.slice
tmp=$(mktemp -d "$HOME/.cache/bazel-slice.XXXXXX")
export XDG_CACHE_HOME=$tmp/store XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}
cleanup() {
	systemctl --user stop "$slice" 2>/dev/null || true
	rm -rf "$XDG_RUNTIME_DIR/systemd/user/$slice" "$XDG_RUNTIME_DIR/systemd/user.control/$slice.d"
	systemctl --user daemon-reload
	chmod -R u+w "$tmp"
	rm -rf "$tmp"
}
trap cleanup EXIT
ok() { echo "ok: $1"; }
fail() { echo "FAIL: $1"; exit 1; }

mkdir -p "$tmp"/main/{tools,systemd/user} "$tmp/store"
cd "$tmp/main"
sed "s/bazel\.slice/$slice/g" "$repo/tools/bazel" >tools/bazel
chmod +x tools/bazel
cp "$repo/systemd/user/bazel.slice" "systemd/user/$slice"
echo 9.4.0 >.bazelversion
printf 'cache\ntarget\n' | tee .gitignore >.bazelignore
echo 'common --symlink_prefix=target/' >.bazelrc
echo 'module(name = "t")' >MODULE.bazel
cat >BUILD.bazel <<'B'
genrule(name = "shared", outs = ["shared.txt"], cmd = "echo hi > $@")
[genrule(name = "cpu%d" % i, outs = ["cpu%d.txt" % i], cmd = "timeout 9 sh -c 'while :; do :; done' || true; echo > $@", tags = ["no-cache"]) for i in range(16)]
[genrule(name = "mem%d" % i, outs = ["mem%d.txt" % i], cmd = "/usr/bin/python3 -c 'import os,time; a=[os.urandom(1<<20) for i in range(700)]; time.sleep(3)'; echo > $@", tags = ["no-cache"]) for i in range(4)]
[genrule(name = n, outs = [n + ".sh"], cmd = "printf '#!/bin/sh\\necho %s \"$$*\"\\n' > $@" % n, executable = True) for n in ["sim-dome", "install-daemon", "install-all"]]
filegroup(name = "cpu", srcs = [":cpu%d" % i for i in range(16)])
filegroup(name = "mem", srcs = [":mem%d" % i for i in range(4)])
B
git init -q -b main
git add -A
git -c user.name=t -c user.email=t@t -c core.hooksPath=/dev/null commit -qm t
git worktree add -q ../other -b other

bazel build shared 2>/dev/null
grep -q -- '--experimental_disk_cache_gc_max_size=40G' "$tmp/store/dome/bazelrc" || fail "the disk cache has no 40G cap"
ok "the shared disk cache is capped at 40G"
group=$(systemctl --user show "$slice" -p ControlGroup --value)
cg=/sys/fs/cgroup$group
grep -q "$group/" "/proc/$(cat target/.bazel/server/server.pid.txt)/cgroup" || fail "server is outside the slice"
case $group in */user@*.service/"$slice") ok "server runs in the slice, next to app.slice" ;; *) fail "slice is nested: $group" ;; esac
[ "$(cat "$cg/memory.max")" != max ] && [ "$(cat "$cg/cpu.weight")" = 20 ] || fail "limits are not live"
ok "limits are live"

other=$(cd ../other && bazel build shared 2>&1)
grep -q '1 disk cache hit' <<<"$other" || fail "second worktree missed the shared cache"
ok "second worktree hits the shared cache"
[ "$(env -u XDG_RUNTIME_DIR -u DBUS_SESSION_BUS_ADDRESS bazel info output_base 2>/dev/null)" = "$PWD/target/.bazel" ] || fail "a bare shell skips the launcher"
ok "a bare shell still goes through the launcher"

mkdir -p sub
[ "$(cd sub && bazel sim dome --size 1x1 'a b' 2>/dev/null)" = "sim-dome --size 1x1 a b" ] || fail "bazel sim dome"
[ "$(bazel install daemon 2>/dev/null)" = "install-daemon " ] || fail "bazel install daemon"
[ "$(bazel install 2>/dev/null)" = "install-all " ] || fail "bazel install"
! bazel install nope 2>/dev/null || fail "bazel install takes an unknown name"
ok "bazel sim and bazel install work, from a subfolder too"

used() { awk '/^usage_usec/{print $2}' "$1/cpu.stat"; }
apps=${cg%/*}/app.slice
bazel build --jobs=16 cpu 2>/dev/null &
systemd-run --user --scope --quiet --collect --slice=app.slice -- timeout 8 sh -c 'for i in $(seq $(nproc)); do while :; do :; done & done; wait' &
sleep 3
app=$(used "$apps") build=$(used "$cg")
sleep 4
app=$(($(used "$apps") - app)) build=$(($(used "$cg") - build))
wait
[ "$build" -gt 0 ] && [ "$app" -ge $((build * 2)) ] || fail "apps got $((app / 1000)) ms of CPU, the build $((build / 1000)) ms"
ok "with both wanting every core, apps got $((app / 1000)) ms of CPU and the build $((build / 1000)) ms"

systemctl --user set-property --runtime "$slice" MemoryMax=1500M MemorySwapMax=0
code=0
timeout 60 bazel build -k --jobs=4 mem >/dev/null 2>&1 || code=$?
[ "$code" != 0 ] && [ "$code" != 124 ] || fail "over the memory cap the build returned $code"
[ "$(awk '/^oom_kill /{print $2}' "$cg/memory.events")" -gt 0 ] || fail "nothing was killed at the cap"
[ "$(cat "$cg/memory.peak")" -le $((1500 << 20)) ] || fail "memory went over the cap"
ok "a build over the cap fails fast (exit $code) and never passes the cap"
bazel build shared 2>/dev/null || fail "the next build does not recover"
ok "the next build works"
