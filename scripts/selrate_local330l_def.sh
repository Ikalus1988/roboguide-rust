#!/usr/bin/env bash
# 用**厂商 def 链**（真运动学定义）当骨架，跑本机 330L 的独立点对拍
set -uo pipefail
# --- rgx 可执行文件解析（2026-12-01 横扫修）---------------------------------
# 原来写死一段构建缓存路径（`~/.cache/rgx-target-lively/debug/rgx`）—— 那是某台
# 机器某一次的目录，早已不存在（实测 No such file or directory）。而脚本末尾是
# echo "EXIT=$?" ⇒ **退出码恒为 0** ⇒ 这个判据脚本会在什么都没跑时报成功。
# 判据脚本假绿比没有更糟：它让「G3.1① 已过门」变成一句空话。
#
# ⇒ ① 按优先级探测（RGX_BIN > 已知构建目录 > 仓内 target）；
#    ② 找不到就**非零退出**并说清怎么补；
#    ③ 跑完**把 selrate 的退出码原样传出去**（它的退出码就是门禁结论：
#       model-only 看模型门，否则看等价类一致率）。
RGX="${RGX_BIN:-}"
if [ -z "$RGX" ]; then
    for cand in /mnt/d/rgx-target/debug/rgx "$PWD/target/debug/rgx" ./target/debug/rgx; do
        if [ -x "$cand" ]; then RGX="$cand"; break; fi
    done
fi
if [ -z "$RGX" ] || [ ! -x "$RGX" ]; then
    echo "FAIL：找不到 rgx 可执行文件（试过 RGX_BIN、/mnt/d/rgx-target/debug/rgx、./target/debug/rgx）" >&2
    echo "  构建：export CARGO_TARGET_DIR=/mnt/d/rgx-target && cargo build -p rgx-cli" >&2
    echo "  或显式指定：RGX_BIN=/path/to/rgx bash $0" >&2
    exit 2
fi
D=/mnt/d/roboguide-rust-data/kin_calib
DEF="/mnt/c/ProgramData/FANUC/ROBOGUIDE/Robot Library/M-900iB_330L-3d.def"
SAMPLES="${1:-$D/bulk330l_main.jsonl}"
"$RGX" kin selrate \
  --samples "$SAMPLES" \
  --model "$DEF" \
  --model-only --require-arrived --json
rc=$?
echo "EXIT=$rc"
# ⚠ 必须把这个码传出去：它就是判据（0=过门，非 0=没过）。
exit "$rc"
