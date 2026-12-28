#!/bin/sh
set -eu
tests=$PWD/$1
cp -RL "$(dirname "$tests")" "$TEST_TMPDIR/malta"
cd "$TEST_TMPDIR/malta"
exec "$tests"
