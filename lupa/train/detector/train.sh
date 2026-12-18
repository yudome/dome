#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DATA_ROOT="${LUPA_DATA:-$HOME/lupa-data}"
WORK="${LUPA_DETECTOR_WORK:-$DATA_ROOT/train/detector}"
VENV="${LUPA_DETECTOR_VENV:-$WORK/venv}"
DFINE="${LUPA_DFINE_DIR:-$WORK/D-FINE}"
MODELS="${LUPA_MODELS_DIR:-$DATA_ROOT/models/detector}"
VM="${LUPA_VM:-detector}"
DATA="$WORK/data/dataset"
DATA_R2="${LUPA_DATA_R2:-$WORK/data/dataset_r2}"
OUTPUT="$WORK/output/dfine_n_ui"
PY="$VENV/bin/python"

stage="${1:-all}"
export PYTHONPATH="$DFINE:${PYTHONPATH:-}"

setup() {
  python3 -m venv "$VENV" >/dev/null 2>&1 || true
  "$VENV/bin/pip" install --quiet torch torchvision --index-url https://download.pytorch.org/whl/cu132
  "$VENV/bin/pip" install --quiet -r "$HERE/requirements.txt" pycocotools tensorboard
  if [ ! -d "$DFINE/.git" ]; then
    mkdir -p "$WORK"
    git clone --depth 1 https://github.com/Peterande/D-FINE.git "$DFINE"
  fi
  if [ ! -f "$WORK/dfine_n_coco.pth" ]; then
    curl -L -o "$WORK/dfine_n_coco.pth" https://github.com/Peterande/storage/releases/download/dfinev1.0/dfine_n_coco.pth
  fi
  if [ ! -d "$WORK/data/ui-elements-detection/train" ]; then
    "$PY" - "$WORK" <<'PYEOF'
import sys
from pathlib import Path
from huggingface_hub import snapshot_download
work = Path(sys.argv[1])
snapshot_download("YashJain/UI-Elements-Detection-Dataset", repo_type="dataset",
                  allow_patterns=["train/**", "val/**", "test/**", "dataset.yaml", "statistics.json"],
                  local_dir=str(work / "data/ui-elements-detection"))
PYEOF
  fi
  mkdir -p "$DFINE/configs/dfine/custom" "$MODELS"
  cp "$HERE/dfine_n_ui.yml" "$DFINE/configs/dfine/custom/dfine_n_ui.yml"
  cp "$HERE/dfine_n_ui_stage2.yml" "$DFINE/configs/dfine/custom/dfine_n_ui_stage2.yml"
}

data() {
  "$PY" "$HERE/collect_vm.py"
}

prepare() {
  "$PY" "$HERE/prepare_dataset.py"
}

stage_args() {
  local config="$1" ckpt="$2" seed="$3" out="$4"
  shift 4
  cd "$DFINE"
  "$PY" "$HERE/train_dfine.py" train.py \
    -c "$config" -t "$ckpt" --device cuda --use-amp --seed "$seed" --output-dir "$out" -u "$@"
}

train() {
  mkdir -p "$OUTPUT" "$WORK/output/dfine_n_ui_s2"
  cp "$HERE/dfine_n_ui.yml" "$DFINE/configs/dfine/custom/dfine_n_ui.yml"
  cp "$HERE/dfine_n_ui_stage2.yml" "$DFINE/configs/dfine/custom/dfine_n_ui_stage2.yml"
  local updates=(
    "train_dataloader.dataset.img_folder=$DATA/train/images"
    "train_dataloader.dataset.ann_file=$DATA/train/annotations/instances_train.json"
    "val_dataloader.dataset.img_folder=$DATA/val/images"
    "val_dataloader.dataset.ann_file=$DATA/val/annotations/instances_val.json"
  )
  stage_args configs/dfine/custom/dfine_n_ui.yml "$WORK/dfine_n_coco.pth" 42 "$OUTPUT" "${updates[@]}"
  local init
  if [ -f "$OUTPUT/best_stg2.pth" ]; then init="$OUTPUT/best_stg2.pth"
  elif [ -f "$OUTPUT/best_stg1.pth" ]; then init="$OUTPUT/best_stg1.pth"
  else init="$OUTPUT/last.pth"; fi
  stage_args configs/dfine/custom/dfine_n_ui_stage2.yml "$init" 43 "$WORK/output/dfine_n_ui_s2" "${updates[@]}"
}

pick_checkpoint() {
  local s2="$WORK/output/dfine_n_ui_s2"
  if [ -f "$s2/best_stg2.pth" ]; then
    echo "$s2/best_stg2.pth"
  elif [ -f "$s2/best_stg1.pth" ]; then
    echo "$s2/best_stg1.pth"
  elif [ -f "$s2/last.pth" ]; then
    echo "$s2/last.pth"
  elif [ -f "$OUTPUT/best_stg2.pth" ]; then
    echo "$OUTPUT/best_stg2.pth"
  elif [ -f "$OUTPUT/best_stg1.pth" ]; then
    echo "$OUTPUT/best_stg1.pth"
  else
    echo "$OUTPUT/last.pth"
  fi
}

final_config() {
  if [ -f "$DFINE/configs/dfine/custom/dfine_n_ui_stage2.yml" ]; then
    echo "$DFINE/configs/dfine/custom/dfine_n_ui_stage2.yml"
  else
    echo "$DFINE/configs/dfine/custom/dfine_n_ui.yml"
  fi
}

evaluate() {
  local ck cfg
  ck="$(pick_checkpoint)"
  cfg="$(final_config)"
  mkdir -p "$MODELS"
  cp -f "$ck" "$MODELS/dfine_n_ui.pth"
  cd "$HERE"
  "$PY" eval_detector.py --dfine "$DFINE" --config "$cfg" \
    --checkpoint "$MODELS/dfine_n_ui.pth" --dataset "$DATA" --split test --out "$MODELS/metrics.json"
}

export_onnx() {
  local cfg
  cfg="$(final_config)"
  cd "$HERE"
  "$PY" export_onnx.py --dfine "$DFINE" --config "$cfg" \
    --checkpoint "$MODELS/dfine_n_ui.pth" --out "$MODELS/dfine_n_ui.onnx"
}

bench() {
  local cfg
  cfg="$(final_config)"
  cd "$HERE"
  "$PY" bench_onnx.py --onnx "$MODELS/dfine_n_ui.onnx" --dfine "$DFINE" \
    --config "$cfg" \
    --checkpoint "$MODELS/dfine_n_ui.pth" --out "$MODELS/dfine_n_ui.bench.json"
}

r2_updates() {
  echo "train_dataloader.dataset.img_folder=$DATA_R2/train/images train_dataloader.dataset.ann_file=$DATA_R2/train/annotations/instances_train.json val_dataloader.dataset.img_folder=$DATA_R2/val/images val_dataloader.dataset.ann_file=$DATA_R2/val/annotations/instances_val.json"
}

train_r2() {
  mkdir -p "$WORK/output/dfine_n_ui_r2"
  cp "$HERE/dfine_n_ui_r2.yml" "$DFINE/configs/dfine/custom/dfine_n_ui_r2.yml"
  cd "$DFINE"
  read -r -a updates <<< "$(r2_updates)"
  "$PY" "$HERE/train_dfine.py" train.py -c configs/dfine/custom/dfine_n_ui_r2.yml \
    -t "$WORK/dfine_n_coco.pth" --device cuda --use-amp --seed 42 \
    --output-dir "$WORK/output/dfine_n_ui_r2" -u "${updates[@]}"
}

train_r2_s() {
  mkdir -p "$WORK/output/dfine_s_ui_r2"
  cp "$HERE/dfine_s_ui_r2.yml" "$DFINE/configs/dfine/custom/dfine_s_ui_r2.yml"
  cd "$DFINE"
  read -r -a updates <<< "$(r2_updates)"
  "$PY" "$HERE/train_dfine.py" train.py -c configs/dfine/custom/dfine_s_ui_r2.yml \
    -t "$WORK/dfine_s_coco.pth" --device cuda --use-amp --seed 42 \
    --output-dir "$WORK/output/dfine_s_ui_r2" -u "${updates[@]}"
}

deim_setup() {
  local DEIM="$WORK/DEIM"
  if [ ! -d "$DEIM/.git" ]; then
    git clone --depth 1 https://github.com/Intellindust-AI-Lab/DEIM.git "$DEIM"
  fi
  mkdir -p "$DEIM/configs/deim_dfine/custom"
  cp "$HERE/deim_n_ui_r2.yml" "$DEIM/configs/deim_dfine/custom/deim_n_ui_r2.yml"
  cp "$HERE/deim_s_ui_r2.yml" "$DEIM/configs/deim_dfine/custom/deim_s_ui_r2.yml"
}

train_r2_deim() {
  deim_setup
  local DEIM="$WORK/DEIM"
  mkdir -p "$WORK/output/deim_n_ui_r2"
  cd "$DEIM"
  read -r -a updates <<< "$(r2_updates)"
  "$PY" "$HERE/train_deim.py" train.py -c configs/deim_dfine/custom/deim_n_ui_r2.yml \
    -t "$WORK/deim_n_coco.pth" --device cuda --use-amp --seed 42 \
    --output-dir "$WORK/output/deim_n_ui_r2" -u "${updates[@]}"
}

train_r2_deim_s() {
  deim_setup
  local DEIM="$WORK/DEIM"
  mkdir -p "$WORK/output/deim_s_ui_r2"
  cd "$DEIM"
  read -r -a updates <<< "$(r2_updates)"
  "$PY" "$HERE/train_deim.py" train.py -c configs/deim_dfine/custom/deim_s_ui_r2.yml \
    -t "$WORK/deim_s_coco.pth" --device cuda --use-amp --seed 42 \
    --output-dir "$WORK/output/deim_s_ui_r2" -u "${updates[@]}"
}

case "$stage" in
  setup) setup ;;
  data) data ;;
  prepare) prepare ;;
  train) train ;;
  evaluate) evaluate ;;
  export) export_onnx ;;
  bench) bench ;;
  train_r2) train_r2 ;;
  train_r2_s) train_r2_s ;;
  train_r2_deim) train_r2_deim ;;
  train_r2_deim_s) train_r2_deim_s ;;
  all) setup; prepare; train; evaluate; export_onnx; bench ;;
  *) echo "usage: $0 [setup|data|prepare|train|evaluate|export|bench|train_r2|train_r2_s|train_r2_deim|train_r2_deim_s|all]" >&2; exit 2 ;;
esac
