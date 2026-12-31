#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

cd "${TEST_SRCDIR:-$ROOT}"
exec luajit tests/hypr/versions.lua
