#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
lupa_path() {
  python3 -c 'import sys; sys.path.insert(0, sys.argv[1]); import paths; print(getattr(paths, sys.argv[2])())' "$HERE/.." "$1"
}
DATA_ROOT="$(lupa_path data)"
TRAIN_ROOT="$(lupa_path train)"
ROOT="${LUPA_EARLYBIRD_DIR:-$TRAIN_ROOT/earlybird}"
VENV="$ROOT/venv"
INIT="${LUPA_REPLAY_INIT:-$ROOT/runs/fw_stage8/step500}"
OUT="${LUPA_REPLAY_OUT:-$ROOT/runs/fw_replay}"
STEPS="${LUPA_REPLAY_STEPS:-800}"
LR="${LUPA_REPLAY_LR:-2e-7}"
export HF_HOME="${HF_HOME:-$TRAIN_ROOT/hf}"
export TOKENIZERS_PARALLELISM=false
export TMPDIR="${TMPDIR:-$DATA_ROOT/tmp}"
exec "$VENV/bin/python" "$HERE/train.py" "$OUT" --init "$INIT" \
  --data "$ROOT/data/kokoro_train:4" --data "$ROOT/data/kokoro_train_aug:4" \
  --data "$ROOT/data/piper_train:4" --data "$ROOT/data/piper_train_aug:4" \
  --data "$ROOT/data/targeted_kokoro_train:4" --data "$ROOT/data/targeted_kokoro_aug:4" \
  --data "$ROOT/data/targeted_piper_train:4" --data "$ROOT/data/targeted_piper_aug:4" \
  --data "$ROOT/data/targeted2_kokoro_train:4" --data "$ROOT/data/targeted2_kokoro_aug:4" \
  --data "$ROOT/data/targeted2_piper_train:4" --data "$ROOT/data/targeted2_piper_aug:4" \
  --data "$ROOT/data/targeted3_kokoro_train:4" --data "$ROOT/data/targeted3_kokoro_aug:4" \
  --data "$ROOT/data/targeted3_piper_train:4" --data "$ROOT/data/targeted3_piper_aug:4" \
  --data "$ROOT/data/libri_train_clean_a:1" --data "$ROOT/data/libri_train_clean_b:1" \
  --data "$ROOT/data/libri_train_clean_c:1" --data "$ROOT/data/libri_train_clean_d:1" \
  --data "$ROOT/data/libri_train_clean_e:1" \
  --data "$ROOT/data/libri_train_other_a:2" --data "$ROOT/data/libri_train_other_b:2" \
  --data "$ROOT/data/libri_train_other_c:2" --data "$ROOT/data/libri_train_other_d:2" \
  --data "$ROOT/data/libri_train_other_e:2" --data "$ROOT/data/libri_train_other_f:2" \
  --data "$ROOT/data/libri_train_other_g:2" \
  --steps "$STEPS" --batch 48 --lr "$LR" --workers 2 --device cuda \
  --batch-secs 6 --lead 0.12 --command-lead 0.18 --command-min-heard 0.07 \
  --warmup 50 --eval-every 100 --save-every 100 "$@"
