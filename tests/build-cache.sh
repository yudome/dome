#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work"/{daemon/src,agent/src,xmake,plugins,vm,shell}
cp xmake.lua "$work/"
cp daemon/xmake.lua "$work/daemon/"
cp xmake/rust_dev.lua "$work/xmake/"
cd "$work"
export LUPA_DIR="$work/no-lupa"
unset YUDA_FAST_BUILD YUDA_ZIG_SERIAL CARGO_INCREMENTAL
touch {plugins,vm,shell}/xmake.lua
printf 'pub fn main() void { @import("std").debug.print("one", .{}); }\n' >daemon/src/headless.zig
printf '[package]\nname="probe"\nversion="0.1.0"\nedition="2021"\n' >agent/Cargo.toml
printf 'fn main() { println!("first"); }\n' >agent/src/main.rs

xmake f --headless=y --llvm=n -y
daemon=build/bin/yudaemond-headless
agent=build/rust/agent/debug/probe
xmake build yudaemond-headless
first=$(stat -c %y "$daemon")
xmake build yudaemond-headless
test "$first" = "$(stat -c %y "$daemon")"
mkdir -p daemon/src/c
printf 'int probe(void) { return 1; }\n' >daemon/src/c/clockshim.c
xmake build yudaemond-headless
test "$first" = "$(stat -c %y "$daemon")"
touch -r daemon/src/headless.zig timestamp
sed -i 's/one/two/' daemon/src/headless.zig
touch -r timestamp daemon/src/headless.zig
xmake build yudaemond-headless
test "$("$daemon" 2>&1)" = two
mkdir -p build/zig-cache-headless/o
dd if=/dev/zero of=build/zig-cache-headless/o/padding bs=1M count=3 status=none
printf bad >"$daemon"
YUDA_BUILD_CACHE_MB=1 xmake build yudaemond-headless
test ! -f build/zig-cache-headless/o/padding
test -f build/zig-cache-headless/yudaemond-headless.inputs
test "$("$daemon" 2>&1)" = two

xmake build agent-dev
test "$("$agent")" = first
first=$(stat -c %y "$agent")
xmake build agent-dev
test "$first" = "$(stat -c %y "$agent")"
sed -i 's/first/second/' agent/src/main.rs
xmake build agent-dev
test "$("$agent")" = second
test -d build/cargo-cache/agent/debug/incremental
dd if=/dev/zero of=build/cargo-cache/agent/debug/incremental/padding bs=1M count=2 status=none
YUDA_RUST_CACHE_MB=1 xmake build agent-dev
test "$("$agent")" = second
test ! -d build/cargo-cache/agent/debug/incremental
xmake build agent-dev
test "$("$agent")" = second
dd if=/dev/zero of=build/cargo-cache/agent/padding bs=1M count=2 status=none
YUDA_RUST_CACHE_MB=1 xmake build agent-dev
test ! -d build/cargo-cache/agent
test "$("$agent")" = second
xmake build agent-dev
test "$("$agent")" = second
