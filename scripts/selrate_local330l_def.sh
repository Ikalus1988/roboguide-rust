#!/usr/bin/env bash
# 用**厂商 def 链**（真运动学定义）当骨架，跑本机 330L 的独立点对拍
set -uo pipefail
RGX="${RGX_BIN:-$HOME/.cache/rgx-target-lively/debug/rgx}"
D=/mnt/d/roboguide-rust-data/kin_calib
DEF="/mnt/c/ProgramData/FANUC/ROBOGUIDE/Robot Library/M-900iB_330L-3d.def"
SAMPLES="${1:-$D/bulk330l_main.jsonl}"
"$RGX" kin selrate \
  --samples "$SAMPLES" \
  --model "$DEF" \
  --model-only --require-arrived --json
echo "EXIT=$?"
