#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
lupa_path() {
  python3 -c 'import sys; sys.path.insert(0, sys.argv[1]); import paths; print(getattr(paths, sys.argv[2])())' "$HERE/.." "$1"
}
DATA_ROOT="$(lupa_path data)"
DATA_ROOT="$(cd "$DATA_ROOT" && pwd)"
TRAIN_ROOT="$(lupa_path train)"
MODELS_ROOT="$(lupa_path models)"
CACHE_ROOT="$(lupa_path cache)"
ROOT="$TRAIN_ROOT/gemma"
VENV="${VENV:-$ROOT/venv-unsloth/bin/python}"
TRAINER="${TRAINER:-$HERE/train_qlora.py}"
MODEL="${MODEL:-$MODELS_ROOT/gemma-4-E2B-it}"
DEV="${DEV:-$ROOT/data/grounding_round3_dev}"
DEV_TRAIN_IMG="${DEV_TRAIN_IMG:-$ROOT/data/grounding_round3/images}"
STEPS="${1:-${STEPS:-500}}"
OUT_ROOT="${OUT_ROOT:-$ROOT/runs/round3_proj${STEPS}}"
LOCK="$DATA_ROOT/gpu.lock"
MARKER="$ROOT/runs/TRAINING"
if (( STEPS >= 500 )); then
  SAVE_EVERY=50
else
  SAVE_EVERY="$STEPS"
fi
EVAL_ARGS=()
if [[ "${IN_TRAINER_DEV_EVAL:-0}" == "1" && "$STEPS" -ge 500 ]]; then
  EVAL_ARGS=(--heldout-eval-at 100,250,500)
fi
if [[ -e "$MARKER" ]]; then
  echo "TRAINING marker already exists: $MARKER" >&2
  exit 1
fi
exec 9>"$LOCK"
flock 9
cleanup() { rm -f "$MARKER"; }
trap cleanup EXIT INT TERM
touch "$MARKER"
echo "marker set $(date -Is) steps=$STEPS out=$OUT_ROOT"
run_arm() {
  local arm="$1"
  shift
  local out="$OUT_ROOT/$arm"
  local free_mb
  free_mb="$(free -m | awk '/^Mem:/ {print $7}')"
  if (( free_mb < 3072 )); then echo "free RAM ${free_mb} MiB < 3072 MiB" >&2; exit 1; fi
  mkdir -p "$out"
  cd "$DATA_ROOT"
  systemd-run --user --scope --collect -p MemoryMax=8G -- \
    env UNSLOTH_COMPILE_LOCATION="$CACHE_ROOT/unsloth" \
        TORCHINDUCTOR_CACHE_DIR="$HOME/.cache/torchinductor" \
        TRITON_CACHE_DIR="$HOME/.cache/triton" \
        TORCH_EXTENSIONS_DIR="$HOME/.cache/torch_extensions" \
        TMPDIR="$DATA_ROOT/tmp" \
    "$VENV" -u "$TRAINER" \
      --model-dir "$MODEL" \
      --actions "$ROOT/data/actions/train.jsonl" \
      --action-repeat 0 \
      --grounding "$DEV/train.jsonl" \
      --image-root "$DEV_TRAIN_IMG" \
      --out "$out" \
      --image-soft-tokens 560 \
      --max-seq-len 1024 \
      --projector-lr 1e-4 \
      --rank 16 --alpha 32 --dropout 0.05 \
      --lr 2e-4 --weight-decay 0.01 --warmup-fraction 0.03 \
      --batch-size 8 --grad-accum 2 --seed 42 --log-every 10 \
      --save-every "$SAVE_EVERY" \
      --max-steps "$STEPS" \
      --resume \
      --heldout-desktop "$DEV/dev.json" \
      --heldout-image-root "$DEV/images" \
      "${EVAL_ARGS[@]}" \
      "$@"
}
if [[ "${2:-both}" == "both" || "${2:-both}" == "control" ]]; then
  run_arm control
fi
if [[ "${2:-both}" == "both" || "${2:-both}" == "projector" ]]; then
  run_arm projector --train-projector
fi
echo "done $(date -Is)"
