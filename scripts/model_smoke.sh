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
# `--sim`（2026-12-10 加）再加「能仿真」半场，每机型多跑两条：
#   ⑤ 无头 3D：`rgx-studio-selftest --def <库>/<m>-3d.def --fixtures <临时> --rgx <rgx>`
#      必须 **14 PASS / 0 FAIL**（14 步跑完；NOTE 不算失败）；
#   ⑥ `.rrd` 回放导出：`rgx-replay <临时>.rrd tests/fixtures/golden_synth.json`
#      退出码 0 且 `.rrd` 字节 > 0。
#
# 「无头口径」边界（不许拿它冒充真显示器验过）：⑤ 是软光栅 + 无窗口业务链，
# Bevy 窗口层未在真显示器上跑过（WSL 受 ALSA 限制）；⑥ 只证写出合法 `.rrd`，
# 不证 Rerun Viewer 真打开渲染正确。
#
# ⑤ 用的轨迹程序：脚本在临时目录生成一份 **纯 J 段** 的 `moves_synth.json` 喂给
# `--fixtures`，而不是仓内那份。原因是仓内夹具是给 ~0.9m 级小机造的**笛卡尔**程序，
# 2.9m 级的 `M-900iB_400L` 目标点落在近基座不可达区（IK 残差 1977mm）⇒ 9 步必挂；
# 纯 J 段按构造对任何 6 轴机型可达，仍覆盖 4→5→6→7→8→9 的整条链
# （z 批次 2026-12-09 handoff 记过这只坑）。
#
# 用法：
#   RGX_ROBOT_LIB="C:/ProgramData/FANUC/ROBOGUIDE/Robot Library" bash scripts/model_smoke.sh
#   bash scripts/model_smoke.sh --all     # 扫全部可解析机型（慢）
#   bash scripts/model_smoke.sh --sim     # 加跑无头 3D 9 步 + .rrd 导出
#   MODELS="R2000iC_210F M-900iB_360" bash scripts/model_smoke.sh --sim
#
# 退出码：0 = 全过；1 = 有 FAIL；2 = 用法/环境错（非法参数、缺二进制、缺 RGX_ROBOT_LIB）。
set -uo pipefail

usage() {
  cat <<'EOS'
用法: bash scripts/model_smoke.sh [--all] [--sim]

  --all   扫全部可解析机型（`rgx kin models` 里 -3d 的那些，慢）
  --sim   加跑「能仿真」半场：每机型 rgx-studio-selftest 14 步（要 14 PASS / 0 FAIL）
          + rgx-replay 写 .rrd（要退出 0 且字节 > 0）。这是**无头口径**，不等于真显示器验过。
  -h, --help  本帮助

环境变量：
  RGX_ROBOT_LIB        必填，ROBOGUIDE 的 Robot Library 目录
  RGX_BIN              rgx 可执行文件（默认 PATH 里的 rgx，再退回 <repo>/target/debug/rgx）
  RGX_SELFTEST_BIN     rgx-studio-selftest（默认取 RGX_BIN 同目录，再退回 PATH）
  RGX_REPLAY_BIN       rgx-replay（同上）
  MODELS               机型表（默认用户点名的 7 台；与 --all 互斥，--all 优先）
EOS
}

ALL=0
SIM=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --all) ALL=1 ;;
    --sim) SIM=1 ;;
    -h | --help) usage; exit 0 ;;
    *)
      echo "不认识的参数：$1" >&2
      usage >&2
      exit 2
      ;;
  esac
  shift
done

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="${RGX_BIN:-$(command -v rgx || true)}"
[[ -z "${BIN}" ]] && BIN="$REPO/target/debug/rgx"
[[ -x "$BIN" ]] || { echo "找不到 rgx 二进制（设 RGX_BIN 或先 cargo build）" >&2; exit 2; }
[[ -n "${RGX_ROBOT_LIB:-}" ]] || { echo "需要 RGX_ROBOT_LIB（ROBOGUIDE 的 Robot Library 目录）" >&2; exit 2; }

MOVES="$REPO/tests/fixtures/moves_synth.json"
DEFAULT_MODELS="R2000iC_210F R2000iC_270F R2000iC_270R M-900iB_280 M-900iB_360 M-900iB_400L M-900iB_330L"

# 找同目录/ PATH 里的兄弟二进制（.exe 兼容 Windows 侧构建）。
find_bin() {
  local override="$1" name="$2" dir
  if [[ -n "${override:-}" ]]; then
    [[ -x "$override" ]] && { printf '%s' "$override"; return 0; }
    return 1
  fi
  dir="$(cd "$(dirname "$BIN")" 2>/dev/null && pwd)"
  local c
  for c in "$dir/$name" "$dir/$name.exe" "$(command -v "$name" || true)"; do
    [[ -n "$c" && -x "$c" ]] && { printf '%s' "$c"; return 0; }
  done
  return 1
}

if ((SIM)); then
  SELFTEST="$(find_bin "${RGX_SELFTEST_BIN:-}" rgx-studio-selftest)" || {
    echo "--sim 需要 rgx-studio-selftest（放在 rgx 同目录、进 PATH，或设 RGX_SELFTEST_BIN）" >&2
    exit 2
  }
  REPLAY="$(find_bin "${RGX_REPLAY_BIN:-}" rgx-replay)" || {
    echo "--sim 需要 rgx-replay（放在 rgx 同目录、进 PATH，或设 RGX_REPLAY_BIN）" >&2
    exit 2
  }
  SIM_DIR="$(mktemp -d "${TMPDIR:-/tmp}/rgx-model-smoke.XXXXXX")" || exit 2
  trap 'rm -rf "$SIM_DIR"' EXIT
  # 纯 J 段程序（按构造对任何 6 轴机型可达，替代仓内那份小机笛卡尔夹具）。
  cat >"$SIM_DIR/moves_synth.json" <<'EOS'
{
  "moves": [
    { "kind": "J", "from": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
      "to": [30.0, 20.0, -20.0, 15.0, 45.0, 10.0], "seconds": 1.5, "term": "FINE" },
    { "kind": "J", "from": [30.0, 20.0, -20.0, 15.0, 45.0, 10.0],
      "to": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0], "seconds": 1.5, "term": "FINE" }
  ]
}
EOS
fi

if ((ALL)); then
  # `kin models` 末尾还有一行 "<n>/<n> defs shown (library: …)"，不是机型：
  # 只认首列以 -3d 结尾的行，否则会把摘要行当成机型名去跑（2026-12-08 实测踩到）。
  MODELS="$($BIN kin models | awk '$1 ~ /-3d$/ {print $1}' | sed 's/-3d$//')"
else
  MODELS="${MODELS:-$DEFAULT_MODELS}"
fi

# 表格行：不带 --sim 时格式与 2026-12-08 版**逐字节一致**（多出列只在 --sim 时出现）。
row() { # $1=model $2=fk $3=ik $4=reach $5=traj $6=verdict $7=sim $8=rrd
  if ((SIM)); then
    printf '%-18s %-4s %-4s %-9s %-6s %-4s %-9s %s\n' \
      "$1" "$2" "$3" "$4" "$5" "${7:--}" "${8:--}" "$6"
  else
    printf '%-18s %-4s %-4s %-6s %-6s %s\n' "$1" "$2" "$3" "$4" "$5" "$6"
  fi
}

pass=0; fail=0; skip=0
if ((SIM)); then
  printf '%-18s %-4s %-4s %-9s %-6s %-4s %-9s %s\n' MODEL FK IK REACH TRAJ SIM RRD VERDICT
else
  printf '%-18s %-4s %-4s %-6s %-6s %s\n' MODEL FK IK REACH TRAJ VERDICT
fi
for m in $MODELS; do
  # 判据只对 6 轴机型成立：先问 def 自报的 joints=N（`kin models <m>` 首行）。
  # 非 6 轴（4 轴码垛 / 7 轴 / SCARA / 变位机）⇒ SKIP 并写明原因，不算 PASS 也不算 FAIL；
  # def 解析不出来（例如 DH 参数化的 def 没有 <UnitLink>）⇒ 真 FAIL(def)。
  info="$($BIN kin models "$m" 2>&1 | head -1)"
  joints="$(sed -n 's/.*joints=\([0-9][0-9]*\).*/\1/p' <<<"$info")"
  if [[ -z "$joints" ]]; then
    row "$m" "-" "-" "-" "-" "FAIL(def:不可解析)"
    fail=$((fail+1)); continue
  fi
  if [[ "$joints" != "6" ]]; then
    row "$m" "-" "-" "-" "-" "SKIP(non-6axis:$joints)"
    skip=$((skip+1)); continue
  fi

  fk="$($BIN kin fk "$m" --j 10,20,30,40,50,60 2>&1)"
  if ! grep -q '^tcp' <<<"$fk"; then
    row "$m" "-" "-" "-" "-" "FAIL(fk)"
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

  # ---- 「能仿真」半场（只在 --sim 时跑，非 --sim 路径一行都不多执行）----
  sim_col="-"
  rrd_col="-"
  if ((SIM)); then
    def="$RGX_ROBOT_LIB/$m-3d.def"
    st_out="$("$SELFTEST" --def "$def" --fixtures "$SIM_DIR" --rgx "$BIN" 2>&1)"
    st_rc=$?
    st_sum="$(grep -oE '[0-9]+ PASS / [0-9]+ FAIL' <<<"$st_out" | tail -1)"
    if ((st_rc == 0)) && [[ "$st_sum" == "14 PASS / 0 FAIL" ]]; then
      sim_col="14/14"
    else
      sim_col="FAIL(${st_sum:-rc=$st_rc})"
      [[ "$verdict" == "PASS" ]] && verdict="FAIL(sim)"
      echo "  ── $m rgx-studio-selftest 失败详情 ──" >&2
      grep -E '\] FAIL' <<<"$st_out" | sed 's/^/  /' >&2
    fi
    rrd="$SIM_DIR/${m//\//_}.rrd"
    "$REPLAY" "$rrd" "$REPO/tests/fixtures/golden_synth.json" >"$SIM_DIR/replay.log" 2>&1
    rrd_rc=$?
    rrd_n="$(wc -c <"$rrd" 2>/dev/null || echo 0)"
    rrd_n="${rrd_n//[!0-9]/}"; rrd_n="${rrd_n:-0}"
    if ((rrd_rc == 0)) && ((rrd_n > 0)); then
      rrd_col="${rrd_n}B"
    else
      rrd_col="FAIL(rc=$rrd_rc)"
      [[ "$verdict" == "PASS" ]] && verdict="FAIL(rrd)"
      echo "  ── $m rgx-replay 失败详情（$rrd_rc 字节=$rrd_n）──" >&2
      sed 's/^/  /' "$SIM_DIR/replay.log" >&2
    fi
  fi

  row "$m" "ok" "$ik_n" "${rc:-?}" "$tj" "$verdict" "$sim_col" "$rrd_col"
  if [[ "$verdict" == "PASS" ]]; then pass=$((pass+1)); else fail=$((fail+1)); fi
done

echo
echo "MODEL SMOKE: pass=$pass fail=$fail skip=$skip"
[[ "$skip" -gt 0 ]] && echo "（SKIP = 非 6 轴机型 / 判据不适用，既不算 PASS 也不算 FAIL）"
if ((SIM)); then
  echo "（--sim：每机型另跑 rgx-studio-selftest 14 步 + rgx-replay 写 .rrd，判据见脚本头注释）"
  echo "（无头口径：软光栅 + 无窗口业务链，不等于真显示器/真 Rerun Viewer 验过）"
fi
[[ "$fail" -eq 0 ]] || { echo "FAILED - 有常见机型连基本功能都不齐" >&2; exit 1; }
if ((SIM)); then
  echo "OK - 常见机型 FK/IK/可达/运动 四项齐全 + 无头 14/14 仿真链 + .rrd 导出（无头口径）"
else
  echo "OK - 常见机型 FK/IK/可达/运动 四项齐全"
fi
