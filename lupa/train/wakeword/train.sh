#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
DATA_ROOT="${LUPA_DATA:-$HOME/lupa-data}"
TRAIN_ROOT="${LUPA_TRAIN_DIR:-$DATA_ROOT/train}"
VENV="$TRAIN_ROOT/venv"
QVENV="$TRAIN_ROOT/qwen-venv"
CBVENV="$TRAIN_ROOT/chatterbox-venv"
CACHE_LINK="$HOME/.cache/livekit-wakeword"
CACHE_TARGET="$TRAIN_ROOT/cache/livekit-wakeword"

mkdir -p "$TRAIN_ROOT" "$CACHE_TARGET" "$HOME/.cache" "$HOME/.cache/tmp"
if [ ! -e "$CACHE_LINK" ] || [ -L "$CACHE_LINK" ]; then
  ln -sfn "$CACHE_TARGET" "$CACHE_LINK"
fi

export TMPDIR="${TMPDIR:-$HOME/.cache/tmp}"
export PIP_CACHE_DIR="$TRAIN_ROOT/pip-cache"
export HF_HOME="$TRAIN_ROOT/hf"
export LUPA_TRAIN_DIR="$TRAIN_ROOT"
export LUPA_WAKE_STEPS="${LUPA_WAKE_STEPS:-20000}"
export LUPA_WAKE_CLIPS="${LUPA_WAKE_CLIPS:-2500}"
export LUPA_WAKE_SENTENCES="${LUPA_WAKE_SENTENCES:-750}"
export LUPA_WAKE_OUT="${LUPA_WAKE_OUT:-$DATA_ROOT/models/wake}"

if [ ! -x "$VENV/bin/python" ]; then
  python3 -m venv "$VENV"
fi
"$VENV/bin/python" -m pip install -q --disable-pip-version-check -r "$HERE/requirements.txt"

if [ ! -x "$QVENV/bin/python" ]; then
  python3 -m venv "$QVENV"
fi
"$QVENV/bin/python" -m pip install -q --disable-pip-version-check -r "$HERE/requirements-qwen.txt"

if [ ! -x "$CBVENV/bin/python" ]; then
  python3 -m venv "$CBVENV"
fi
"$CBVENV/bin/python" -m pip install -q --disable-pip-version-check -r "$HERE/requirements-chatterbox.txt"

exec "$VENV/bin/python" "$HERE/train.py" "$@"
