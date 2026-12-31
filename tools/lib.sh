set -euo pipefail
ROOT=${DOME_WORKSPACE:-$(realpath "${BASH_SOURCE[0]%/*}/..")}
BIN=$ROOT/target/bin
PREFIX=${PREFIX:-$HOME/.local}
. "$ROOT/tools/launcher/common.sh"
