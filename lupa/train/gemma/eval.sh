#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
lupa_path() {
  python3 -c 'import sys; sys.path.insert(0, sys.argv[1]); import paths; print(getattr(paths, sys.argv[2])())' "$HERE/.." "$1"
}
DATA_ROOT="$(lupa_path data)"
TRAIN_ROOT="$(lupa_path train)"
MODELS_ROOT="$(lupa_path models)"
LLAMA_ROOT="$(lupa_path llama_mtmd)"
BENCH="${BENCH:-$DATA_ROOT/bench/gemma}"
ROOT="${ROOT:-$TRAIN_ROOT/gemma}"
DATA="${DATA:-$ROOT/data/grounding}"
VENV="${VENV:-$ROOT/venv-unsloth/bin/python}"
GGUF="${GGUF:-$ROOT/runs/export/gemma-4-E2B-it-lupa-Q4_0.gguf}"
MMPROJ="${MMPROJ:-$MODELS_ROOT/omni/mmproj-gemma-4-E2B-it-Q8_0.gguf}"
OUT="${OUT:-$ROOT/runs/eval}"
PORT="${PORT:-8099}"
BASE="${BASE:-}"
REPEATS="${REPEATS:-1}"
GROUNDING_RS="${GROUNDING_RS:-$HOME/dotfiles/lupa/mind/src/grounding.rs}"
if [[ ! -r "$GROUNDING_RS" ]] || ! grep -q 'pub const PROMPT_TEMPLATE' "$GROUNDING_RS"; then echo "runtime grounding source missing PROMPT_TEMPLATE: $GROUNDING_RS" >&2; exit 1; fi
IMAGE_MAX_TOKENS="${IMAGE_MAX_TOKENS:-560}"
IMAGE_MIN_TOKENS="${IMAGE_MIN_TOKENS:-$IMAGE_MAX_TOKENS}"
GEMMA_ANSWER_FORMAT="${GEMMA_ANSWER_FORMAT:-runtime}"
UBATCH="${UBATCH:-$IMAGE_MAX_TOKENS}"
if (( UBATCH < IMAGE_MAX_TOKENS )); then echo "UBATCH must be >= IMAGE_MAX_TOKENS" >&2; exit 1; fi
CHAT_TEMPLATE_KWARGS="${CHAT_TEMPLATE_KWARGS:-{\"enable_thinking\": false, \"thinking\": false}}"
LLAMA_SERVER="${LLAMA_SERVER:-$LLAMA_ROOT/build/bin/llama-server}"
SERVER_PID=""
cleanup() {
  if [[ -n "$SERVER_PID" ]]; then
    kill "$SERVER_PID" 2>/dev/null || true
    wait "$SERVER_PID" 2>/dev/null || true
  fi
}
trap cleanup EXIT
mkdir -p "$OUT"
if [[ -z "$BASE" ]]; then
  BASE="http://127.0.0.1:$PORT"
  "$LLAMA_SERVER" -m "$GGUF" --mmproj "$MMPROJ" --host 127.0.0.1 --port "$PORT" -ngl 99 -c 8192 -np 1 --temp 0 --image-min-tokens "$IMAGE_MIN_TOKENS" --image-max-tokens "$IMAGE_MAX_TOKENS" -ub "$UBATCH" > "$OUT/llama-server.log" 2>&1 &
  SERVER_PID=$!
  ready=0
  for _ in $(seq 120); do
    if curl -sf "$BASE/health" >/dev/null 2>&1; then
      ready=1
      break
    fi
    sleep 1
  done
  if [[ "$ready" != "1" ]]; then
    echo "llama-server failed to start" >&2
    tail -40 "$OUT/llama-server.log" >&2 || true
    exit 1
  fi
fi
printf '{"gguf":"%s","mmproj":"%s","image_min_tokens":%s,"image_max_tokens":%s,"ubatch":%s,"answer_format":"%s","grounding_rs":"%s"}\n' "$GGUF" "$MMPROJ" "$IMAGE_MIN_TOKENS" "$IMAGE_MAX_TOKENS" "$UBATCH" "$GEMMA_ANSWER_FORMAT" "$GROUNDING_RS" > "$OUT/eval_config.json"
export GROUNDING_RS IMAGE_MIN_TOKENS IMAGE_MAX_TOKENS GEMMA_ANSWER_FORMAT
echo "eval base=$BASE gguf=$GGUF image_min_tokens=$IMAGE_MIN_TOKENS image_max_tokens=$IMAGE_MAX_TOKENS ubatch=$UBATCH answer_format=$GEMMA_ANSWER_FORMAT"
REPEATS="$REPEATS" CHAT_TEMPLATE_KWARGS="$CHAT_TEMPLATE_KWARGS" "$VENV" "$BENCH/run_tasks.py" "$BASE" "$OUT/actions_bench.json" | tee "$OUT/actions_bench.txt"
mkdir -p "$OUT/heldout_actions"
ln -sf "$BENCH/run_tasks.py" "$OUT/heldout_actions/run_tasks.py"
ln -sf "$BENCH/grammar.gbnf" "$OUT/heldout_actions/grammar.gbnf"
ln -sf "$ROOT/data/actions/test_tasks.json" "$OUT/heldout_actions/tasks.json"
REPEATS="$REPEATS" CHAT_TEMPLATE_KWARGS="$CHAT_TEMPLATE_KWARGS" "$VENV" "$OUT/heldout_actions/run_tasks.py" "$BASE" "$OUT/actions_heldout.json" | tee "$OUT/actions_heldout.txt"
IMAGE_MAX_TOKENS="$IMAGE_MAX_TOKENS" SAMPLE_FILE=sample100.json IMAGE_DIR=images100 "$VENV" "$BENCH/run_grounding.py" "$BASE" gemma "$OUT/grounding_bench100.json" | tee "$OUT/grounding_bench100.txt"
mkdir -p "$OUT/heldout_grounding"
ln -sf "$BENCH/run_grounding.py" "$OUT/heldout_grounding/run_grounding.py"
for p in desktop mobile web; do
  IMAGE_MAX_TOKENS="$IMAGE_MAX_TOKENS" SAMPLE_FILE="$DATA/test_samples_${p}.json" IMAGE_DIR="$DATA/images" "$VENV" "$OUT/heldout_grounding/run_grounding.py" "$BASE" gemma "$OUT/grounding_heldout_${p}.json" | tee "$OUT/grounding_heldout_${p}.txt"
done
IMAGE_MAX_TOKENS="$IMAGE_MAX_TOKENS" SAMPLE_FILE="$DATA/test_samples.json" IMAGE_DIR="$DATA/images" "$VENV" "$OUT/heldout_grounding/run_grounding.py" "$BASE" gemma "$OUT/grounding_heldout.json" | tee "$OUT/grounding_heldout.txt"
"$VENV" "$ROOT/compare_eval.py" "$OUT"
