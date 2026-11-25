#!/bin/bash
set -uo pipefail
SRC=/src/tests/arch
BIN=/out
AUR_URL=${MALTA_AUR_URL:?}
USER_NAME=gabe
say() { printf '\n\033[1m== %s\033[0m\n' "$*"; }
source "$SRC/setup.sh" >/dev/null 2>&1
"$@"
