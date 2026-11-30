#!/usr/bin/env bash
# G3.1① 的判据脚本：本机 330L 的 1000 点独立对拍（FK 精度）。
#
# 为什么要单独一个脚本（2026-11-30）：
#   ① **跨 shell 传参会被吃掉**（`$VAR` 在 Windows→WSL 的两层 shell 里被吃掉）
#      ⇒ 路径、参数一律写死在脚本里；
#   ② 判据必须**只算到位行**（`--require-arrived`）⇒ 没到位的行不进分母
#      （否则 FK 在「起点位姿」上白送过门 ⇒ 分母被灌水）。
#
# 用法：bash scripts/selrate_local330l.sh [samples.jsonl]
set -uo pipefail
RGX="${RGX_BIN:-$HOME/.cache/rgx-target-lively/debug/rgx}"
D=/mnt/d/roboguide-rust-data/kin_calib
SAMPLES="${1:-$D/bulk330l_main.jsonl}"
"$RGX" kin selrate \
  --samples "$SAMPLES" \
  --equiv "$D/model_m900ib330l_local.json" \
  --convention "$D/config_convention_local.json" \
  --model-only --require-arrived --json
echo "EXIT=$?"
