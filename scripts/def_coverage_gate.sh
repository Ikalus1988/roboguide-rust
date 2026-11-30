#!/usr/bin/env bash
# 多机型泛化门（防「模型过拟合到 330L」）——
# 拿本机 ROBOGUIDE 机器人库里的**全部** `*-3d.def` 过一遍零位 FK，
# 把结果分成四类并给出判据：
#
#   1. 通过         —— 零位 FK 出得了数（不需要任何机型硬编码）
#   2. 按轴数拒绝    —— 4/5/7 轴机型：报「needs N joint angles」= **正确行为**
#                      （rgx-kin 是 6 轴内核；多轴/少轴不该硬编）
#   3. 按口径拒绝    —— `PxyzRxyzIndex=N`（**2026-12-01 起为 0**：查清它表示「零位摆放
#                      用哪些字段」而不是旋转轴 ⇒ 1/2/4 也能算，见 fk.rs 模块文档）
#   4. 结构缺失     —— 没有 `<UnitLink>`（导轨/门体一类非机器人 def）
#
# 为什么这条门重要（2026-11-30）：G3.1① 的 1226 点全部来自 M-900iB/330L 一台。
# 若 def 链只对 330L 成立、别的机型全崩，那些数字就是过拟合。
# 跨机型覆盖面是「泛化」最便宜、最可复现的证据（不需要控制器、不需要采点）。
#
# 用法：bash scripts/def_coverage_gate.sh [rgx 可执行路径]
#       RGX_BIN=/path/to/rgx bash scripts/def_coverage_gate.sh
#       LIB_DIR="/mnt/c/ProgramData/FANUC/ROBOGUIDE/Robot Library" 可覆盖
set -uo pipefail

RGX="${RGX_BIN:-${1:-./target/release/rgx}}"
LIB="${LIB_DIR:-/mnt/c/ProgramData/FANUC/ROBOGUIDE/Robot Library}"

if [ ! -x "$RGX" ]; then
    echo "rgx 不可执行：$RGX（用 RGX_BIN 或第一个参数指定）" >&2
    exit 2
fi
if [ ! -d "$LIB" ]; then
    echo "机器人库目录不存在：$LIB（用 LIB_DIR 覆盖）" >&2
    exit 2
fi

pass=0; by_axes=0; by_orient=0; no_structural=0; unexpected=0
unexpected_list=""

for f in "$LIB"/*-3d.def; do
    out=$("$RGX" kin fk "$f" --j 0,0,0,0,0,0 --json 2>&1)
    case "$out" in
    \{*)
        pass=$((pass + 1))
        ;;
    *"needs "*"joint angles"*)
        by_axes=$((by_axes + 1))
        ;;
    *"PxyzRxyzIndex="*)
        by_orient=$((by_orient + 1))
        ;;
    *"no <UnitLink>"*)
        no_structural=$((no_structural + 1))
        ;;
    *)
        unexpected=$((unexpected + 1))
        unexpected_list="$unexpected_list
  $(basename "$f"): $(echo "$out" | head -1 | cut -c1-110)"
        ;;
    esac
done

total=$((pass + by_axes + by_orient + no_structural + unexpected))
echo "机器人库：$LIB"
echo "def 文件总数：$total"
echo
printf '  %-6s %s\n' "$pass" "零位 FK 通过（无任何机型硬编码）"
printf '  %-6s %s\n' "$by_axes" "按轴数正确拒绝（4/5/7 轴；6 轴内核不该硬编）"
printf '  %-6s %s\n' "$by_orient" "按口径拒绝（PxyzRxyzIndex 非 5 —— 2026-12-01 起应为 0）"
printf '  %-6s %s\n' "$no_structural" "结构缺失（无 <UnitLink>：导轨/门体一类）"
printf '  %-6s %s\n' "$unexpected" "**未归类失败**（真缺口，必须有解释）"

if [ "$unexpected" -gt 0 ]; then
    echo
    echo "未归类的失败逐条：$unexpected_list"
fi

# 判据：通过数不许低于上次落卷的 117（回归门；2026-12-01 从 114 提到 117，
#       多的 3 个是 M-710iC_50T / M20iA_20MT / M20iA_35MT —— 此前被过度保守的
#       「index≠5 ⇒ 未校准」挡掉），且未归类失败必须为 0。
if [ "$unexpected" -gt 0 ]; then
    echo
    echo "FAIL：有 $unexpected 个机型失败但归不了类（不许留「待观察」，见 CLAUDE.md 红线）"
    exit 1
fi
if [ "$pass" -lt 117 ]; then
    echo
    echo "FAIL：通过数 $pass < 117（回归：2026-12-01 基线是 117）"
    exit 1
fi
echo
echo "PASS：$pass 个机型零位 FK 通过、0 个未归类失败"
