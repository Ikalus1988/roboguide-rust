#!/usr/bin/env bash
# 机型冒烟门：常见机型的「能用 / 能仿真 / 能运动」最小判据。
#
# 为什么要有它（2026-12-08）：用户拍板「165F 不适配可以接受，但 210F/280/270/360/400L
# 这些常见机型要保证能用、能仿真、能运动」。光靠某次会话里手敲命令证明不了这件事——
# 换台机器、换个 Model Library 就可能缺 def。所以做成可复跑的 PASS/FAIL 表。
#
# 判据（每机型四条，任一失败即 FAIL）：
#   ① FK：`rgx kin fk <m> --j 10,20,30,40,50,60` 给出 tcp 行
#   ② IK：用①的 tcp 反解，至少 1 个解
#   ③ 可达：`rgx reach --poses <tcp>` 判 reachable
#   ④ 运动：`rgx kin traj` 能出采样（>0 samples）
#
# 用法：
#   RGX_ROBOT_LIB="C:/ProgramData/FANUC/ROBOGUIDE/Robot Library" bash scripts/model_smoke.sh
#   bash scripts/model_smoke.sh --all     # 扫全部可解析机型（慢）
#   MODELS="R2000iC_210F M-900iB_360" bash scripts/model_smoke.sh
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="${RGX_BIN:-$(command -v rgx || true)}"
[[ -z "${BIN}" ]] && BIN="$REPO/target/debug/rgx"
[[ -x "$BIN" ]] || { echo "找不到 rgx 二进制（设 RGX_BIN 或先 cargo build）" >&2; exit 2; }
[[ -n "${RGX_ROBOT_LIB:-}" ]] || { echo "需要 RGX_ROBOT_LIB（ROBOGUIDE 的 Robot Library 目录）" >&2; exit 2; }

MOVES="$REPO/tests/fixtures/moves_synth.json"
DEFAULT_MODELS="R2000iC_210F R2000iC_270F R2000iC_270R M-900iB_280 M-900iB_360 M-900iB_400L M-900iB_330L"

if [[ "${1:-}" == "--all" ]]; then
  # `kin models` 末尾还有一行 "<n>/<n> defs shown (library: …)"，不是机型：
  # 只认首列以 -3d 结尾的行，否则会把摘要行当成机型名去跑（2026-12-08 实测踩到）。
  MODELS="$($BIN kin models | awk '$1 ~ /-3d$/ {print $1}' | sed 's/-3d$//')"
else
  MODELS="${MODELS:-$DEFAULT_MODELS}"
fi

pass=0; fail=0; skip=0
printf '%-18s %-4s %-4s %-6s %-6s %s\n' MODEL FK IK REACH TRAJ VERDICT
for m in $MODELS; do
  # 判据只对 6 轴机型成立：先问 def 自报的 joints=N（`kin models <m>` 首行）。
  # 非 6 轴（4 轴码垛 / 7 轴 / SCARA / 变位机）⇒ SKIP 并写明原因，不算 PASS 也不算 FAIL；
  # def 解析不出来（例如 DH 参数化的 def 没有 <UnitLink>）⇒ 真 FAIL(def)。
  info="$($BIN kin models "$m" 2>&1 | head -1)"
  joints="$(sed -n 's/.*joints=\([0-9][0-9]*\).*/\1/p' <<<"$info")"
  if [[ -z "$joints" ]]; then
    printf '%-18s %-4s %-4s %-6s %-6s %s\n' "$m" "-" "-" "-" "-" "FAIL(def:不可解析)"
    fail=$((fail+1)); continue
  fi
  if [[ "$joints" != "6" ]]; then
    printf '%-18s %-4s %-4s %-6s %-6s %s\n' "$m" "-" "-" "-" "-" "SKIP(non-6axis:$joints)"
    skip=$((skip+1)); continue
  fi

  fk="$($BIN kin fk "$m" --j 10,20,30,40,50,60 2>&1)"
  if ! grep -q '^tcp' <<<"$fk"; then
    printf '%-18s %-4s %-4s %-6s %-6s %s\n' "$m" "-" "-" "-" "-" "FAIL(fk)"
    fail=$((fail+1)); continue
  fi
  # tcp 行形如 `tcp   : X=… Y=… Z=…  W=… P=… R=…`（Z 与 W 之间是**两个**空格）
  # ⇒ 不能按固定空格写死正则，先去掉标签再按空白拆。
  pose="$(grep '^tcp' <<<"$fk" | sed 's/^[^X]*//; s/[XYZWPR]=//g' \
          | awk '{print $1","$2","$3","$4","$5","$6}')"

  # JSON 解析一律交给 python3（bash 里抠 JSON 太脆，2026-12-08 第一版就抠错过）
  ik_n="$($BIN kin ik "$m" --pose "$pose" --json 2>/dev/null | python3 -c "
import sys, json
try:
    d = json.load(sys.stdin)
    sols = d.get('solutions') or d.get('all_solutions') or []
    print(len(sols))
except Exception:
    print(0)
")"

  rc="$($BIN reach --model "$m" --poses "$pose" --json 2>/dev/null | python3 -c "
import sys, json
try:
    print(json.load(sys.stdin)['points'][0]['verdict'])
except Exception:
    print('parse_error')
")"

  tj="$($BIN kin traj "$MOVES" --model "$m" --out /tmp/model_smoke_${m//\//_}.jsonl 2>&1 | grep -o 'samples=[0-9]*' | head -1 | cut -d= -f2)"
  tj="${tj:-0}"

  verdict="PASS"
  [[ "$ik_n" -ge 1 ]] || verdict="FAIL(ik)"
  [[ "$rc" == "reachable" ]] || verdict="FAIL(reach:$rc)"
  [[ "$tj" -gt 0 ]] || verdict="FAIL(traj)"
  printf '%-18s %-4s %-4s %-6s %-6s %s\n' "$m" "ok" "$ik_n" "${rc:-?}" "$tj" "$verdict"
  if [[ "$verdict" == "PASS" ]]; then pass=$((pass+1)); else fail=$((fail+1)); fi
done

echo
echo "MODEL SMOKE: pass=$pass fail=$fail skip=$skip"
[[ "$skip" -gt 0 ]] && echo "（SKIP = 非 6 轴机型 / 判据不适用，既不算 PASS 也不算 FAIL）"
[[ "$fail" -eq 0 ]] || { echo "FAILED - 有常见机型连基本功能都不齐" >&2; exit 1; }
echo "OK - 常见机型 FK/IK/可达/运动 四项齐全"
