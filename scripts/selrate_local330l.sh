#!/usr/bin/env bash
# G3.1① 的判据脚本：本机 330L 的 1000 点独立对拍（FK 精度）。
#
# ⚠ **口径已变更（2026-12-01 横扫发现）—— 本脚本不再代表门禁**
#
# 它用**等效模型**（`model_m900ib330l_local.json`）做 FK 精度对拍。而 G3.1① 的
# 真源后来改成**厂商 def 链**（等效模型当时在 J2∧J4∧J5 复合姿态上错到 0.67m）⇒
# 本脚本的结论**不代表门禁**。
#   **G3.1① 的判据脚本是 `scripts/selrate_local330l_def.sh`**。
# 保留本脚本仅作「等效模型路线」的历史对照用。
#
# ⚠ **2026-12-01 T-07 更正**：脚本头原写「991 点里 `model_ok=772` ⇒ FAIL（exit 1）」——
#   那是 **J4 链 bug（ff34751 修复前）**的读数，**已经陈旧**。修复后同一批 991 到位行实测：
#   **991 / 991 全过门，worst 位置残差 0.0018mm**（exit 0）；用 T-07 修后重拟的模型
#   worst 更低（0.0011mm）。⇒ 等效模型路线**现在是通的**，只是不是门禁真源。
#   （教训与 §二十九 同型：**引用旧读数前先复跑**，别把 bug 时代的数当现状。）
#
# 为什么要单独一个脚本（2026-11-30）：
#   ① **跨 shell 传参会被吃掉**（`$VAR` 在 Windows→WSL 的两层 shell 里被吃掉）
#      ⇒ 路径、参数一律写死在脚本里；
#   ② 判据必须**只算到位行**（`--require-arrived`）⇒ 没到位的行不进分母
#      （否则 FK 在「起点位姿」上白送过门 ⇒ 分母被灌水）。
#
# 用法：bash scripts/selrate_local330l.sh [samples.jsonl]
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
SAMPLES="${1:-$D/bulk330l_main.jsonl}"
"$RGX" kin selrate \
  --samples "$SAMPLES" \
  --equiv "$D/model_m900ib330l_local.json" \
  --convention "$D/config_convention_local.json" \
  --model-only --require-arrived --json
rc=$?
echo "EXIT=$rc"
# ⚠ 必须把这个码传出去：它就是判据（0=过门，非 0=没过）。
exit "$rc"
