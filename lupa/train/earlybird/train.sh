#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
lupa_path() {
  python3 -c 'import sys; sys.path.insert(0, sys.argv[1]); import paths; print(getattr(paths, sys.argv[2])())' "$HERE/.." "$1"
}
DATA_ROOT="$(lupa_path data)"
TRAIN_ROOT="$(lupa_path train)"
MODELS_ROOT="$(lupa_path models)"
ROOT="${LUPA_EARLYBIRD_DIR:-$TRAIN_ROOT/earlybird}"
VENV="$ROOT/venv"
export HF_HOME="${HF_HOME:-$TRAIN_ROOT/hf}"
export TMPDIR="${TMPDIR:-$DATA_ROOT/tmp}"
export TOKENIZERS_PARALLELISM=false
DATA="$ROOT/data"
RUNS="$ROOT/runs"
RESULTS="$ROOT/results"
OUT="${LUPA_EARLYBIRD_OUT:-$MODELS_ROOT/stt/earlybird-lupa}"
N_CMD_TRAIN="${LUPA_CMD_TRAIN:-3000}"
N_CMD_TEST="${LUPA_CMD_TEST:-400}"
N_PIPER_TRAIN="${LUPA_PIPER_TRAIN:-2000}"
N_PIPER_TEST="${LUPA_PIPER_TEST:-120}"
N_LIBRI_CLEAN="${LUPA_LIBRI_CLEAN:-1800}"
N_LIBRI_OTHER="${LUPA_LIBRI_OTHER:-2000}"
STEPS="${LUPA_STEPS:-1000}"
BATCH="${LUPA_BATCH:-48}"
LR="${LUPA_LR:-1e-5}"
TRAIN_DEVICE="${LUPA_DEVICE:-cuda}"
EVAL_WORKERS="${LUPA_EVAL_WORKERS:-2}"
AUG_VARIANTS="${LUPA_AUG_VARIANTS:-2}"
LEAD="${LUPA_LEAD:-0.14}"
EVAL_LIMIT="${LUPA_EVAL_LIMIT:-150}"
EVAL_DEVICE="${LUPA_EVAL_DEVICE:-cuda}"

mkdir -p "$ROOT" "$DATA" "$RUNS" "$RESULTS" "$TRAIN_ROOT"

if [ ! -x "$VENV/bin/python" ]; then
  mkdir -p "$ROOT/.uv"
  if command -v uv >/dev/null 2>&1; then
    UV="$(command -v uv)"
  elif [ -x "$TRAIN_ROOT/earlybird/venv/bin/uv" ]; then
    UV="$TRAIN_ROOT/earlybird/venv/bin/uv"
  else
    python3 -m venv "$ROOT/.boot"
    "$ROOT/.boot/bin/pip" install -q --disable-pip-version-check uv
    UV="$ROOT/.boot/bin/uv"
  fi
  PY="$("$UV" python find 3.12 2>/dev/null || true)"
  if [ -z "$PY" ]; then
    "$UV" python install 3.12
    PY="$("$UV" python find 3.12)"
  fi
  "$PY" -m venv "$VENV"
fi
if ! "$VENV/bin/python" -c "import torch, transformers, kokoro, piper_tts, onnx, onnxruntime, jiwer, soxr, scipy, datasets, pyarrow, soundfile" >/dev/null 2>&1; then
  "$VENV/bin/pip" install -q --disable-pip-version-check -r "$HERE/requirements.txt"
fi
PY="$VENV/bin/python"

if [ ! -f "$ROOT/stock_pt/config.json" ]; then
  "$PY" "$HERE/prep_model.py" "$ROOT/stock_pt"
fi

if [ ! -f "$DATA/cmd_texts/test.jsonl" ] || [ "$(wc -l < "$DATA/cmd_texts/test.jsonl")" -lt "$N_CMD_TEST" ] || [ "$(wc -l < "$DATA/cmd_texts/train.jsonl")" -lt "$N_CMD_TRAIN" ]; then
  "$PY" "$HERE/make_commands.py" "$DATA/cmd_texts" --train "$N_CMD_TRAIN" --test "$N_CMD_TEST" --seed 0
fi

if [ ! -f "$ROOT/piper_voices/en_GB-vctk-medium.onnx" ] || [ ! -f "$ROOT/piper_voices/en_US-libritts_r-medium.onnx" ]; then
  "$PY" "$HERE/prep_piper.py" "$ROOT/piper_voices"
fi

count_manifest() { [ -f "$1/manifest.jsonl" ] && wc -l < "$1/manifest.jsonl" || echo 0; }

if [ "$(count_manifest "$DATA/kokoro_train")" -lt "$N_CMD_TRAIN" ]; then
  "$PY" "$HERE/synth.py" "$DATA/kokoro_train" --texts "$DATA/cmd_texts/train.jsonl" --split train --n "$N_CMD_TRAIN" --seed 0 --device "${LUPA_TTS_DEVICE:-cuda}"
fi
if [ "$(count_manifest "$DATA/lupa_cmd_test")" -lt "$N_CMD_TEST" ]; then
  "$PY" "$HERE/synth.py" "$DATA/lupa_cmd_test" --texts "$DATA/cmd_texts/test.jsonl" --split test --n "$N_CMD_TEST" --seed 0 --device "${LUPA_TTS_DEVICE:-cuda}"
fi
if [ "$(count_manifest "$DATA/piper_train")" -lt "$N_PIPER_TRAIN" ]; then
  "$PY" "$HERE/synth_piper.py" "$DATA/piper_train" --texts "$DATA/cmd_texts/train.jsonl" --split train --n "$N_PIPER_TRAIN" --voices-dir "$ROOT/piper_voices" --seed 0
fi
if [ "$(count_manifest "$DATA/lupa_cmd_test_piper")" -lt "$N_PIPER_TEST" ]; then
  "$PY" "$HERE/synth_piper.py" "$DATA/lupa_cmd_test_piper" --texts "$DATA/cmd_texts/test.jsonl" --split test --n "$N_PIPER_TEST" --voices-dir "$ROOT/piper_voices" --seed 0
fi

if [ "$(count_manifest "$DATA/kokoro_train_aug")" -lt "$((N_CMD_TRAIN * AUG_VARIANTS))" ]; then
  "$PY" "$HERE/augment.py" "$DATA/kokoro_train" "$DATA/kokoro_train_aug" --variants "$AUG_VARIANTS" --seed 0
fi
if [ "$(count_manifest "$DATA/piper_train_aug")" -lt "$((N_PIPER_TRAIN * AUG_VARIANTS))" ]; then
  "$PY" "$HERE/augment.py" "$DATA/piper_train" "$DATA/piper_train_aug" --variants "$AUG_VARIANTS" --seed 1
fi

fetch_libri() {
  local f="$1"
  if [ ! -f "$ROOT/dl/data/$(basename "$f")" ]; then
    mkdir -p "$ROOT/dl"
    "$PY" -c 'from huggingface_hub import hf_hub_download; import sys; hf_hub_download(repo_id="gilkeyio/librispeech-alignments", repo_type="dataset", filename=sys.argv[1], local_dir=sys.argv[2])' "$f" "$ROOT/dl"
  fi
}

if [ "$(count_manifest "$DATA/libri_test_clean")" -lt 100 ]; then
  fetch_libri "data/test_clean-00000-of-00001.parquet"
  "$PY" "$HERE/prep_librispeech.py" "$ROOT/dl/data/test_clean-00000-of-00001.parquet" "$DATA/libri_test_clean" --n 100 --seed 0
fi
if [ "$(count_manifest "$DATA/libri_test_other")" -lt 150 ]; then
  fetch_libri "data/test_other-00000-of-00001.parquet"
  "$PY" "$HERE/prep_librispeech.py" "$ROOT/dl/data/test_other-00000-of-00001.parquet" "$DATA/libri_test_other" --n 150 --seed 0
fi
if [ "$(count_manifest "$DATA/libri_train_clean_a")" -lt "$N_LIBRI_CLEAN" ]; then
  fetch_libri "data/train_clean_100-00000-of-00014.parquet"
  "$PY" "$HERE/prep_librispeech.py" "$ROOT/dl/data/train_clean_100-00000-of-00014.parquet" "$DATA/libri_train_clean_a" --n "$N_LIBRI_CLEAN" --seed 0 --flac
fi
if [ "$(count_manifest "$DATA/libri_train_clean_b")" -lt "$N_LIBRI_CLEAN" ]; then
  fetch_libri "data/train_clean_100-00001-of-00014.parquet"
  "$PY" "$HERE/prep_librispeech.py" "$ROOT/dl/data/train_clean_100-00001-of-00014.parquet" "$DATA/libri_train_clean_b" --n "$N_LIBRI_CLEAN" --seed 1 --flac
fi
if [ "$(count_manifest "$DATA/libri_train_other_a")" -lt "$N_LIBRI_OTHER" ]; then
  fetch_libri "data/train_other_500-00000-of-00066.parquet"
  "$PY" "$HERE/prep_librispeech.py" "$ROOT/dl/data/train_other_500-00000-of-00066.parquet" "$DATA/libri_train_other_a" --n "$N_LIBRI_OTHER" --seed 2 --flac
fi

RUN="$RUNS/lupa"
if [ ! -f "$RUN/state.pt" ] || [ "$("$PY" -c "import torch; print(torch.load('$RUN/state.pt', weights_only=True)['step'])")" -lt "$STEPS" ]; then
  "$PY" "$HERE/train.py" "$RUN" --init "$ROOT/stock_pt" \
    --data "$DATA/kokoro_train:4" --data "$DATA/kokoro_train_aug:4" \
    --data "$DATA/piper_train:4" --data "$DATA/piper_train_aug:4" \
    --data "$DATA/libri_train_clean_a:1" --data "$DATA/libri_train_clean_b:1" --data "$DATA/libri_train_other_a:2" \
    --steps "$STEPS" --batch "$BATCH" --lr "$LR" --workers "${LUPA_TRAIN_WORKERS:-2}" \
    --device "$TRAIN_DEVICE" --batch-secs "${LUPA_BATCH_SECS:-6}" --lead "$LEAD" \
    --eval-every "${LUPA_EVAL_EVERY:-200}" --save-every "${LUPA_SAVE_EVERY:-200}"
fi

BEST="$RUN/step$STEPS"
if [ ! -d "$BEST" ]; then
  BEST="$(ls -d "$RUN"/step* | sort -t p -k2 -n | tail -1)"
fi

if [ ! -f "$RESULTS/stock/lupa_cmd_test.json" ]; then
  mkdir -p "$RESULTS/stock"
  "$PY" "$HERE/eval.py" --model "$ROOT/stock_pt" --out "$RESULTS/stock" --mode batch --batch-size 48 --device "$EVAL_DEVICE" --limit "$EVAL_LIMIT" --data "$DATA/lupa_cmd_test"
  "$PY" "$HERE/eval.py" --model "$ROOT/stock_pt" --out "$RESULTS/stock" --mode wer --batch-size 8 --device "$EVAL_DEVICE" --data "$DATA/libri_test_clean" --data "$DATA/libri_test_other" --data "$DATA/lupa_cmd_test_piper"
fi
mkdir -p "$RESULTS/final"
"$PY" "$HERE/eval.py" --model "$BEST" --out "$RESULTS/final" --mode batch --batch-size 48 --device "$EVAL_DEVICE" --limit "$EVAL_LIMIT" --data "$DATA/lupa_cmd_test"
"$PY" "$HERE/eval.py" --model "$BEST" --out "$RESULTS/final" --mode wer --batch-size 8 --device "$EVAL_DEVICE" --data "$DATA/libri_test_clean" --data "$DATA/libri_test_other" --data "$DATA/lupa_cmd_test_piper"

if "$PY" "$HERE/gate.py" "$RESULTS/stock" "$RESULTS/final" > "$RESULTS/gate.txt"; then
  cat "$RESULTS/gate.txt"
else
  cat "$RESULTS/gate.txt"
  echo "gate failed; keeping stock model, not exporting"
  exit 1
fi

"$PY" "$HERE/export.py" "$BEST" "$OUT" --parity-audio "$DATA/lupa_cmd_test/audio/$(ls "$DATA/lupa_cmd_test/audio" | head -1)"
