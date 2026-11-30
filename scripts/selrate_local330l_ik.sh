#!/usr/bin/env bash
# G3.1② 的判据（IK 选解一致率）：本机 330L 的数据 + 本机模型 + 本机约定
set -uo pipefail
RGX="${RGX_BIN:-$HOME/.cache/rgx-target-lively/debug/rgx}"
D=/mnt/d/roboguide-rust-data/kin_calib
SAMPLES="${1:-$D/bulk330l_main.jsonl}"
"$RGX" kin selrate \
  --samples "$SAMPLES" \
  --equiv "$D/model_m900ib330l_local.json" \
  --convention "$D/config_convention_local.json" \
  --require-arrived --json
echo "EXIT=$?"
