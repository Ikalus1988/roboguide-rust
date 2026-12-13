#!/usr/bin/env bash
# G2.4「自研场景帧表」门禁：一键跑完「我方场景 → 帧表 → 与 RG 侧逐帧对拍」。
#
# 门原文（docs/acceptance-gates.md G2.4）：自研复建工位，位姿互导误差 ≤0.5mm / 0.1°。
#
# 本脚本把三段串成一条命令：
#   ① 我方侧：`rgx scene frames --scene <场景.gltf>` ⇒ 帧表（我方场景算出来的位姿）；
#   ② RG 侧  ：`.frw` 布局层（`frw_frames_extract.py`）**与**控制器层（`$MNUFRAME`）
#              合并成一份参考表（`rgx g24 merge`：两侧都有的分量必须一致，只有一侧
#              有的才补；不一致直接判 FAIL）；
#   ③ 判定  ：`rgx g24 interop`（Rust）与 `scripts/g24_interop.py`（Python，**另一份
#              独立实现**）各判一次 ⇒ 两个结论必须一致（对拍）。
#
# 用法：
#   bash scripts/g24_scene_gate.sh --selftest
#       用仓内合成夹具跑通整条链（CI 可跑；不碰任何工位数据）。
#   bash scripts/g24_scene_gate.sh --scene <ours.gltf> --rg <frames.json>
#       用现成的 RG 侧帧表对拍。
#   bash scripts/g24_scene_gate.sh --scene <ours.gltf> --frw <cell.frw> [--controller <mnuframe.json>]
#       从 `.frw` 抽布局层帧表（可再与控制器层合并）后对拍。
#
# 退出码：0 = 门过（两侧实现结论一致且都过门）；1 = 门没过；2 = 用法/环境错。
#
# ⚠ 环境事实：Rust 工具链**只在 WSL**（`~/.cargo/bin`）；本机 Windows 上跑要先进 WSL。
#    `RGX_BIN` 可指定已编译好的 `rgx` 可执行文件（不给就用 `cargo run -p rgx-cli`）。

set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO"

PY="$(command -v python3 || command -v python || true)"
if [ -z "$PY" ]; then
  echo "FAIL 找不到 python（需要 python3 或 python 来跑 frw_frames_extract.py / g24_interop.py）" >&2
  exit 2
fi

# rgx 可执行文件：优先 $RGX_BIN，否则 cargo run。
if [ -n "${RGX_BIN:-}" ]; then
  RGX=("$RGX_BIN")
elif command -v cargo >/dev/null 2>&1; then
  RGX=(cargo run --quiet -p rgx-cli --)
else
  echo "FAIL 找不到 cargo，也没有 RGX_BIN ⇒ 编不出 rgx" >&2
  exit 2
fi

scene=""
rg_frames=""
frw=""
controller=""
gate_mm="0.5"
gate_deg="0.1"
selftest=0
out_dir=""

while [ $# -gt 0 ]; do
  case "$1" in
    --selftest) selftest=1; shift ;;
    --scene) scene="$2"; shift 2 ;;
    --rg) rg_frames="$2"; shift 2 ;;
    --frw) frw="$2"; shift 2 ;;
    --controller) controller="$2"; shift 2 ;;
    --gate-mm) gate_mm="$2"; shift 2 ;;
    --gate-deg) gate_deg="$2"; shift 2 ;;
    --out-dir) out_dir="$2"; shift 2 ;;
    -h|--help)
      sed -n '2,30p' "$0"; exit 0 ;;
    *) echo "未知参数 $1" >&2; exit 2 ;;
  esac
done

if [ "$selftest" = 1 ]; then
  scene="tests/fixtures/g24/scene_synthetic.gltf"
  rg_frames="tests/fixtures/g24/rg_frames_synthetic.json"
  frw=""
  controller=""
fi

if [ -z "$scene" ] || { [ -z "$rg_frames" ] && [ -z "$frw" ]; }; then
  echo "用法: $0 --selftest | --scene <ours.gltf> (--rg <frames.json> | --frw <cell.frw> [--controller <mnuframe.json>])" >&2
  exit 2
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
if [ -n "$out_dir" ]; then
  mkdir -p "$out_dir"
  work="$out_dir"
  trap - EXIT
fi

echo "== ① 我方侧：自研场景 → 帧表"
if ! "${RGX[@]}" scene frames --scene "$scene" --out "$work/ours.json"; then
  echo "FAIL 场景帧表抽取失败（$scene）" >&2
  exit 1
fi

echo "== ② RG 侧参考帧表"
if [ -n "$frw" ]; then
  if ! "$PY" scripts/frw_frames_extract.py "$frw" --out "$work/layout.json"; then
    echo "FAIL .frw 帧表抽取失败（$frw）" >&2
    exit 1
  fi
  if [ -n "$controller" ]; then
    if ! "${RGX[@]}" g24 merge --layout "$work/layout.json" --controller "$controller" --out "$work/rg.json"; then
      echo "FAIL 布局层与控制器层不一致 ⇒ 不合并" >&2
      exit 1
    fi
  else
    cp "$work/layout.json" "$work/rg.json"
  fi
else
  cp "$rg_frames" "$work/rg.json"
fi

echo "== ③ 判定：Rust 实现（rgx g24 interop）"
"${RGX[@]}" g24 interop --ours "$work/ours.json" --rg "$work/rg.json" \
  --gate-mm "$gate_mm" --gate-deg "$gate_deg" --json "$work/report_rust.jsonl"
rust_rc=$?

echo "== ③' 判定：Python 独立实现（scripts/g24_interop.py）"
"$PY" scripts/g24_interop.py "$work/ours.json" "$work/rg.json" \
  --gate-mm "$gate_mm" --gate-deg "$gate_deg" --json "$work/report_py.jsonl"
py_rc=$?

echo "== ④ 两套实现对拍（结论必须一致）"
"$PY" - "$work/report_rust.jsonl" "$work/report_py.jsonl" <<'PYEOF'
import json, sys

def load(path):
    with open(path, encoding="utf-8") as f:
        return json.loads(f.readline())

rust, py = load(sys.argv[1]), load(sys.argv[2])
problems = []
if rust["verdict"] != py["verdict"]:
    problems.append(f"verdict 不一致: rust={rust['verdict']} py={py['verdict']}")
rw = {f["name"]: f for f in rust["frames"]}
pw = {f["name"]: f for f in py["frames"]}
if set(rw) != set(pw):
    problems.append(f"帧集合不一致: rust={sorted(rw)} py={sorted(pw)}")
for name, r in rw.items():
    p = pw.get(name)
    if p is None:
        continue
    if r["status"] != p["status"]:
        problems.append(f"{name} status 不一致: rust={r['status']} py={p['status']}")
    for key in ("d_mm", "d_deg"):
        rv, pv = r.get(key), p.get(key)
        if rv is None and pv is None:
            continue
        if rv is None or pv is None:
            problems.append(f"{name} {key}: 一侧缺值 rust={rv} py={pv}")
            continue
        # Python 实现把差值四舍五入到 4 位小数 ⇒ 容差 1e-4。
        if abs(rv - pv) > 1e-4:
            problems.append(f"{name} {key}: rust={rv} py={pv}")
if problems:
    for p in problems:
        print(f"  FAIL {p}")
    sys.exit(1)
print(f"  ok  两套独立实现结论一致：verdict={rust['verdict']} "
      f"worst={rust['worst_mm']}mm / {rust['worst_deg']}°")
PYEOF
cross_rc=$?

echo "== ⑤ 负控：把 RG 侧一帧挪 1mm ⇒ 必须判 FAIL"
if [ "$selftest" = 1 ]; then
  "$PY" - "$work/rg.json" "$work/rg_bad.json" <<'PYEOF'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
for f in doc["frames"]:
    if f["name"] == "FR_A":
        f["xyzwpr"][0] += 1.0
json.dump(doc, open(sys.argv[2], "w", encoding="utf-8"))
PYEOF
  "${RGX[@]}" g24 interop --ours "$work/ours.json" --rg "$work/rg_bad.json" >/dev/null 2>&1
  neg_rc=$?
  if [ "$neg_rc" != "1" ]; then
    echo "FAIL 负控没生效：挪 1mm 后判定退出码 $neg_rc（要 1 = FAIL）" >&2
    exit 1
  fi
  echo "  ok  负控生效（1mm 扰动 ⇒ FAIL）"
else
  echo "  （跳过：真实工位数据不做扰动）"
  neg_rc=0
fi

if [ "$rust_rc" != "$py_rc" ]; then
  echo "FAIL 两套实现退出码不一致: rust=$rust_rc py=$py_rc" >&2
  exit 1
fi
if [ "$cross_rc" != "0" ]; then
  echo "FAIL 两套实现结论不一致" >&2
  exit 1
fi
if [ "$rust_rc" != "0" ]; then
  echo "FAIL 门没过（rust 退出码 $rust_rc：1 = FAIL，2 = INCOMPLETE）" >&2
  exit 1
fi

echo "PASS：G2.4 自研场景帧表门过（scene=$scene）"
